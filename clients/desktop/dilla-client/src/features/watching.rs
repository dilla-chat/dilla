//! Who is watching a screen share (share quality badge Task 3, wire 10's call-state kind 2). Each device of the call
//! says which screen streams it is drawing, as its whole watched set ([`crate::features::share_quality`] sends it, under
//! the same pacer and bucket as a share's quality). Every device in the call counts a share's watchers from the sets.
//!
//! - **Receiving** ([`take`]): a set the core accepted (from the uploading device itself, which is not a Bot) replaces
//!   its device's last one, the own call's group only and from a device in the call's roster, newer by the sender's
//!   counter. A set that comes while the own call joins is kept with the share qualities and judged once it is in.
//! - **Counting** ([`watchers`]): the distinct users with a device in the roster whose newest set names the stream; the
//!   stream's own user never counts. A user counts while any of their devices watches.
//! - **Pruning** ([`prune_roster`]): a device that leaves the roster loses its set; the call's end clears them all.
//!
//! The sets travel over the call group only, never in LiveKit metadata, and nothing here logs who watches.

use std::collections::BTreeSet;

use crate::state::voice::{VoiceState, WatchedSet};
use crate::state::{DeviceId, UserId};

/// The call state's kind for a watched set.
pub const KIND_WATCHING: u64 = 2;
/// The most streams one watched set names.
pub const MAX_STREAMS: usize = 16;

/// The user the call's roster has for `device`, if it is in the roster.
fn roster_user(v: &VoiceState, device: DeviceId) -> Option<UserId> {
    v.call
        .roster
        .iter()
        .find(|(_, d, _)| *d == device)
        .map(|(u, _, _)| *u)
}

/// Takes the watched set `streams` of `sender_device` (of the user `sender_user`), its counter `seq`, into the own call
/// `v`. Whether it was taken: only from a device in the roster under its own user, at most [`MAX_STREAMS`], and newer
/// than that device's last.
pub(crate) fn take(
    v: &mut VoiceState,
    sender_user: [u8; 16],
    sender_device: [u8; 16],
    streams: &[[u8; 16]],
    seq: u64,
) -> bool {
    let device = DeviceId(sender_device);
    let Some(user) = roster_user(v, device) else {
        return false;
    };
    if user != UserId(sender_user) || streams.len() > MAX_STREAMS {
        return false;
    }
    if v.watching.get(&device).is_some_and(|had| had.seq >= seq) {
        return false;
    }
    v.watching.insert(
        device,
        WatchedSet {
            user,
            streams: streams.iter().copied().map(DeviceId).collect(),
            seq,
        },
    );
    true
}

/// The users watching the screen stream `stream` now, in the roster's order, each once: a device in the roster whose
/// newest set names it, of a user other than the stream's own.
pub fn watchers(v: &VoiceState, stream: DeviceId) -> Vec<UserId> {
    let owner = roster_user(v, stream);
    let mut seen = BTreeSet::new();
    v.call
        .roster
        .iter()
        .filter(|(user, device, _)| {
            Some(*user) != owner
                && v.watching
                    .get(device)
                    .is_some_and(|w| w.user == *user && w.streams.contains(&stream))
        })
        .filter_map(|(user, _, _)| seen.insert(*user).then_some(*user))
        .collect()
}

/// The streams `gone` stopped (a remote share whose stream left, the own share that ended): every set forgets them, so
/// a restarted share starts its count over.
pub fn forget_streams(v: &mut VoiceState, gone: impl IntoIterator<Item = DeviceId>) {
    for d in gone {
        for set in v.watching.values_mut() {
            set.streams.remove(&d);
        }
    }
}

/// Only devices in the call group's roster keep a watched set.
pub fn prune_roster(v: &mut VoiceState) {
    let roster: BTreeSet<DeviceId> = v.call.roster.iter().map(|(_, d, _)| *d).collect();
    v.watching.retain(|d, _| roster.contains(d));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calls::CallPhase;
    use crate::features::share_quality::{receive, take_pending};
    use crate::sync::timeline::{CallStateBody, CallStateRow};

    const GROUP: [u8; 16] = [9; 16];
    /// Alice shares; Bob has two devices; Carol one.
    const ALICE: [u8; 16] = [1; 16];
    const BOB_1: [u8; 16] = [2; 16];
    const BOB_2: [u8; 16] = [3; 16];
    const CAROL: [u8; 16] = [4; 16];
    const ALICE_U: [u8; 16] = [0xa; 16];
    const BOB_U: [u8; 16] = [0xb; 16];
    const CAROL_U: [u8; 16] = [0xc; 16];

    fn in_call() -> VoiceState {
        let mut v = VoiceState::default();
        v.call.phase = CallPhase::In;
        v.call.group_id = Some(GROUP);
        v.call.epoch = Some(3);
        v.call.roster = vec![
            (UserId(ALICE_U), DeviceId(ALICE), 0),
            (UserId(BOB_U), DeviceId(BOB_1), 1),
            (UserId(BOB_U), DeviceId(BOB_2), 2),
            (UserId(CAROL_U), DeviceId(CAROL), 3),
        ];
        v
    }

    fn set(user: [u8; 16], device: [u8; 16], streams: &[[u8; 16]], seq: u64) -> CallStateRow {
        CallStateRow {
            sender_user: user,
            sender_device: device,
            body: CallStateBody::Watching {
                streams: streams.to_vec(),
            },
            seq,
            recv_ts: 1_700_000_000,
        }
    }

    fn count(v: &VoiceState, stream: [u8; 16]) -> usize {
        watchers(v, DeviceId(stream)).len()
    }

    #[test]
    fn a_set_replaces_the_last_one() {
        let mut v = in_call();
        assert!(receive(&mut v, GROUP, &set(CAROL_U, CAROL, &[ALICE], 1), 1));
        assert_eq!(count(&v, ALICE), 1);
        assert!(receive(&mut v, GROUP, &set(CAROL_U, CAROL, &[BOB_1], 2), 2));
        assert_eq!(count(&v, ALICE), 0, "the new set replaced the old");
        assert_eq!(count(&v, BOB_1), 1);
        // An older or a repeated counter is dropped.
        assert!(!receive(
            &mut v,
            GROUP,
            &set(CAROL_U, CAROL, &[ALICE], 2),
            3
        ));
        assert!(!receive(
            &mut v,
            GROUP,
            &set(CAROL_U, CAROL, &[ALICE], 1),
            4
        ));
        assert_eq!(count(&v, ALICE), 0);
        // An empty set says it watches none.
        assert!(receive(&mut v, GROUP, &set(CAROL_U, CAROL, &[], 3), 5));
        assert_eq!(count(&v, BOB_1), 0);
    }

    #[test]
    fn watchers_are_distinct_users() {
        let mut v = in_call();
        receive(&mut v, GROUP, &set(BOB_U, BOB_1, &[ALICE], 1), 1);
        receive(&mut v, GROUP, &set(BOB_U, BOB_2, &[ALICE], 1), 2);
        assert_eq!(watchers(&v, DeviceId(ALICE)), vec![UserId(BOB_U)]);
        receive(&mut v, GROUP, &set(CAROL_U, CAROL, &[ALICE], 1), 3);
        assert_eq!(
            watchers(&v, DeviceId(ALICE)),
            vec![UserId(BOB_U), UserId(CAROL_U)]
        );
        // A user counts while any of their devices watches.
        receive(&mut v, GROUP, &set(BOB_U, BOB_1, &[], 2), 4);
        assert_eq!(count(&v, ALICE), 2);
        receive(&mut v, GROUP, &set(BOB_U, BOB_2, &[], 2), 5);
        assert_eq!(watchers(&v, DeviceId(ALICE)), vec![UserId(CAROL_U)]);
    }

    /// The sharer never counts toward their own stream, even from another of their devices.
    #[test]
    fn the_sharer_is_excluded() {
        let mut v = in_call();
        receive(&mut v, GROUP, &set(ALICE_U, ALICE, &[ALICE], 1), 1);
        assert_eq!(count(&v, ALICE), 0);
        // Bob shares from one device and watches it from the other.
        receive(&mut v, GROUP, &set(BOB_U, BOB_2, &[BOB_1], 1), 2);
        assert_eq!(count(&v, BOB_1), 0);
        receive(&mut v, GROUP, &set(CAROL_U, CAROL, &[BOB_1], 1), 3);
        assert_eq!(watchers(&v, DeviceId(BOB_1)), vec![UserId(CAROL_U)]);
    }

    /// A device outside the roster, or speaking under another user, is ignored; one that leaves the roster loses its
    /// set.
    #[test]
    fn the_roster_prunes() {
        let mut v = in_call();
        assert!(!receive(
            &mut v,
            GROUP,
            &set(CAROL_U, [7; 16], &[ALICE], 1),
            1
        ));
        assert!(!receive(&mut v, GROUP, &set(BOB_U, CAROL, &[ALICE], 1), 2));
        assert_eq!(count(&v, ALICE), 0);
        receive(&mut v, GROUP, &set(CAROL_U, CAROL, &[ALICE], 1), 3);
        receive(&mut v, GROUP, &set(BOB_U, BOB_1, &[ALICE], 1), 4);
        assert_eq!(count(&v, ALICE), 2);
        v.call.roster.retain(|(_, d, _)| *d != DeviceId(CAROL));
        assert_eq!(count(&v, ALICE), 1, "only roster devices count");
        crate::features::share_quality::prune_roster(&mut v);
        assert!(!v.watching.contains_key(&DeviceId(CAROL)));
        assert!(v.watching.contains_key(&DeviceId(BOB_1)));
    }

    /// A late joiner: the sets read while its call joined are taken once it is in, its own group's only.
    #[test]
    fn a_late_joiner_takes_what_came_while_joining() {
        let mut v = VoiceState::default();
        v.call.phase = CallPhase::Joining;
        assert!(!receive(&mut v, GROUP, &set(BOB_U, BOB_1, &[ALICE], 1), 1));
        assert!(!receive(
            &mut v,
            [8; 16],
            &set(CAROL_U, CAROL, &[ALICE], 1),
            2
        ));
        assert!(v.watching.is_empty());
        v.call = in_call().call;
        take_pending(&mut v);
        assert_eq!(watchers(&v, DeviceId(ALICE)), vec![UserId(BOB_U)]);
    }

    /// Fix round 1: a share that stops leaves every set (its viewers' entries for it go); the other streams stay.
    #[test]
    fn a_stopped_share_leaves_every_set() {
        let mut v = in_call();
        assert!(receive(
            &mut v,
            GROUP,
            &set(BOB_U, BOB_1, &[ALICE, CAROL], 1),
            1
        ));
        assert!(receive(&mut v, GROUP, &set(CAROL_U, CAROL, &[ALICE], 1), 2));
        forget_streams(&mut v, [DeviceId(ALICE)]);
        assert_eq!(count(&v, ALICE), 0);
        assert_eq!(watchers(&v, DeviceId(CAROL)), vec![UserId(BOB_U)]);
        // Through the remote streams' update: a stream that left the screen streams goes from every set.
        let mut v = in_call();
        v.screen_streams = [DeviceId(ALICE)].into();
        assert!(receive(&mut v, GROUP, &set(BOB_U, BOB_1, &[ALICE], 1), 1));
        crate::features::share_quality::prune_stopped(
            &mut v,
            &[DeviceId(ALICE)].into(),
            &BTreeSet::new(),
        );
        assert_eq!(count(&v, ALICE), 0);
    }

    /// More than [`MAX_STREAMS`] is never taken (the core refuses it first).
    #[test]
    fn a_set_over_the_limit_is_ignored() {
        let mut v = in_call();
        let many: Vec<[u8; 16]> = (0..17u8).map(|i| [i; 16]).collect();
        assert!(!receive(&mut v, GROUP, &set(CAROL_U, CAROL, &many, 1), 1));
        assert!(v.watching.is_empty());
    }
}
