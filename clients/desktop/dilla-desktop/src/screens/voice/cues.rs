//! The join and leave ticks of the call this device is in (live bug T9): which ones a change of the voice slice plays.
//!
//! A port of the join/leave half of packages/web/src/screens/voice/useSounds.tsx. The rules:
//!
//! - The devices of the own call are diffed by device id, change by change. The first look at the call after joining
//!   is only a baseline: the people already there make no sound.
//! - A tick plays when another person's device joins or leaves, and when this device joins or leaves a call (T16: a
//!   move plays the join only, a resumed connection plays nothing). The own account's other devices never tick (R2),
//!   nor does the Bot.
//! - Nothing plays while deafened or with the "Join and leave sounds" switch off; the baseline still moves on, so a
//!   change made meanwhile does not tick later.
//! - One change plays at most one join tick and one leave tick, however many devices it moves.
//! - A device that stays in the call and starts or stops sharing its screen or its camera plays `ShareOn`, `ShareOff`,
//!   `CameraOn` or `CameraOff` (once per kind per change, the own device's too). What is already on at the baseline
//!   plays nothing; neither does a device that joins with it on.
//!
//! The decision is pure ([`voice_cues`]); `ring::effects::watch_instance` calls it on every state of a running client,
//! window or not, and plays what it returns (`voice_settings::sounds::play`).

use std::collections::BTreeMap;

use dilla_client::calls::CallPhase;
use dilla_client::state::voice::{VoiceState, flags};
use dilla_client::state::{ChannelId, DeviceId, UserId};

use crate::screens::voice_settings::sounds::SoundKind;

/// What a device showed of itself in the last look: whose it is and whether it shares its screen or its camera.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Seen {
    user: UserId,
    share: bool,
    camera: bool,
}

/// What the last change showed of the own call (useSounds.tsx `known`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CueState {
    /// The channel of the call this device is in, `None` outside one.
    call: Option<ChannelId>,
    /// That call's devices and their users; `None` until the first look after joining.
    devices: Option<BTreeMap<DeviceId, Seen>>,
    /// The channel this device has joined and not yet left (T16): only the first `In` of a stay sounds, and only an
    /// `Idle` that is not a move ends it.
    joined: Option<ChannelId>,
}

/// The ticks a new `voice` slice plays, given what `prev` saw last (updated here). `me` is the own account, `sounds_on`
/// the "Join and leave sounds" switch and `deafened` the own deafen.
pub fn voice_cues(
    prev: &mut CueState,
    voice: &VoiceState,
    me: Option<UserId>,
    is_bot: &dyn Fn(UserId) -> bool,
    sounds_on: bool,
    deafened: bool,
) -> Vec<SoundKind> {
    let own = own_cue(prev, voice);
    let call = voice
        .call
        .channel
        .filter(|_| voice.call.phase == CallPhase::In);
    let devices: Option<BTreeMap<DeviceId, Seen>> =
        call.and_then(|c| voice.calls.get(&c)).map(|room| {
            room.participants
                .iter()
                .map(|p| {
                    (
                        p.device_id,
                        Seen {
                            user: p.user_id,
                            share: p.flags & flags::SCREEN != 0,
                            camera: p.flags & flags::VIDEO != 0,
                        },
                    )
                })
                .collect()
        });
    let same = prev.call == call;
    let before = std::mem::take(&mut prev.devices);
    prev.call = call;
    // A call whose room is not known for a moment keeps its last look (useSounds.tsx: `devices ?? (same ? ...)`).
    prev.devices = match (&devices, same) {
        (Some(d), _) => Some(d.clone()),
        (None, true) => before.clone(),
        (None, false) => None,
    };
    let (Some(_), true, Some(before), Some(now)) = (call, same, before, devices) else {
        return gated(own, sounds_on, deafened);
    };
    let other_new = |from: &BTreeMap<DeviceId, Seen>, to: &BTreeMap<DeviceId, Seen>| {
        to.iter().any(|(device, seen)| {
            !from.contains_key(device) && Some(seen.user) != me && !is_bot(seen.user)
        })
    };
    // A device that stays and changes: one cue per kind, however many do (the own device's too, as its confirmation).
    let flipped = |pick: fn(&Seen) -> bool, to: bool| {
        now.iter().any(|(device, seen)| {
            !is_bot(seen.user)
                && before
                    .get(device)
                    .is_some_and(|was| pick(was) != to && pick(seen) == to)
        })
    };
    let joined = other_new(&before, &now);
    let left = other_new(&now, &before);
    let mut cues = gated(own, sounds_on, deafened);
    if deafened || !sounds_on {
        return cues;
    }
    if joined && !cues.contains(&SoundKind::Join) {
        cues.push(SoundKind::Join);
    }
    if left && !cues.contains(&SoundKind::Leave) {
        cues.push(SoundKind::Leave);
    }
    for (kind, pick, to) in [
        (
            SoundKind::ShareOn,
            (|s: &Seen| s.share) as fn(&Seen) -> bool,
            true,
        ),
        (SoundKind::ShareOff, |s| s.share, false),
        (SoundKind::CameraOn, |s| s.camera, true),
        (SoundKind::CameraOff, |s| s.camera, false),
    ] {
        if flipped(pick, to) {
            cues.push(kind);
        }
    }
    cues
}

/// The cue of this device's own join or leave, moving `prev.joined`. The first `In` of a channel plays `Join`. A move
/// (the client's In, then Idle with `next`, then Joining, then In) plays that `Join` only (T16-a); a move whose join
/// fails or never comes ends in a plain Idle, which plays the `Leave`. A resume after a dropped connection stays `In`
/// (the LiveKit SDK resumes without a phase change), so it is silent (T16-b). Any other `Idle` after a stay plays
/// `Leave`.
fn own_cue(prev: &mut CueState, voice: &VoiceState) -> Option<SoundKind> {
    match (voice.call.phase, voice.call.channel) {
        (CallPhase::In, Some(c)) => {
            let first = prev.joined != Some(c);
            prev.joined = Some(c);
            first.then_some(SoundKind::Join)
        }
        // The join of a move, between its Idle and its In.
        (CallPhase::Joining | CallPhase::WaitingForRemove, Some(_)) => None,
        // The Idle between two channels of a move: the client says where it goes on (`OwnCall::next`).
        _ if voice.call.next.is_some() => None,
        _ => prev.joined.take().map(|_| SoundKind::Leave),
    }
}

fn gated(own: Option<SoundKind>, sounds_on: bool, deafened: bool) -> Vec<SoundKind> {
    own.filter(|_| sounds_on && !deafened).into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dilla_client::state::voice::{OwnCall, VoiceParticipant, flags};

    const ROOM: ChannelId = ChannelId([9; 16]);
    const OTHER_ROOM: ChannelId = ChannelId([8; 16]);
    const ME: UserId = UserId([1; 16]);

    /// `(user, device)` pairs as a call's participants; device 10 is this device.
    fn people(rows: &[(u8, u8)]) -> Vec<VoiceParticipant> {
        rows.iter()
            .map(|(u, d)| VoiceParticipant {
                user_id: UserId([*u; 16]),
                device_id: DeviceId([*d; 16]),
                flags: flags::IN_CALL,
                own: *d == 10,
            })
            .collect()
    }

    /// This device in the call of `ROOM` with `rows` in it.
    fn in_call(rows: &[(u8, u8)]) -> VoiceState {
        let mut v = VoiceState::default();
        v.place(ROOM, Some(ROOM.0), people(rows));
        v.call = OwnCall {
            phase: CallPhase::In,
            channel: Some(ROOM),
            ..OwnCall::default()
        };
        v
    }

    fn cues(prev: &mut CueState, v: &VoiceState) -> Vec<SoundKind> {
        voice_cues(prev, v, Some(ME), &|_| false, true, false)
    }

    fn cues_with(
        prev: &mut CueState,
        v: &VoiceState,
        bots: &[u8],
        on: bool,
        deaf: bool,
    ) -> Vec<SoundKind> {
        voice_cues(prev, v, Some(ME), &|u| bots.contains(&u.0[0]), on, deaf)
    }

    fn phase(mut v: VoiceState, phase: CallPhase, channel: Option<ChannelId>) -> VoiceState {
        v.call.phase = phase;
        v.call.channel = channel;
        v
    }

    #[test]
    fn first_snapshot_after_join_is_silent() {
        let mut prev = CueState::default();
        assert!(cues(&mut prev, &VoiceState::default()).is_empty());
        assert_eq!(
            cues(&mut prev, &in_call(&[(1, 10), (2, 20), (3, 30)])),
            [SoundKind::Join],
            "only the own join sounds, once: the people already there make none"
        );
        assert_eq!(
            cues(&mut prev, &in_call(&[(1, 10), (2, 20), (3, 30), (4, 40)])),
            [SoundKind::Join],
            "the next one to come does"
        );
    }

    #[test]
    fn another_users_device_joining_ticks_up() {
        let mut prev = CueState::default();
        cues(&mut prev, &in_call(&[(1, 10), (2, 20)]));
        assert_eq!(
            cues(&mut prev, &in_call(&[(1, 10), (2, 20), (3, 30)])),
            [SoundKind::Join]
        );
        assert!(
            cues(&mut prev, &in_call(&[(1, 10), (2, 20), (3, 30)])).is_empty(),
            "the same roster again is silent"
        );
    }

    #[test]
    fn another_users_device_leaving_ticks_down() {
        let mut prev = CueState::default();
        cues(&mut prev, &in_call(&[(1, 10), (2, 20), (3, 30)]));
        assert_eq!(
            cues(&mut prev, &in_call(&[(1, 10), (3, 30)])),
            [SoundKind::Leave]
        );
    }

    #[test]
    fn own_other_device_joining_is_silent() {
        let mut prev = CueState::default();
        cues(&mut prev, &in_call(&[(1, 10), (2, 20)]));
        assert!(
            cues(&mut prev, &in_call(&[(1, 10), (1, 11), (2, 20)])).is_empty(),
            "R2: the own account's other device"
        );
        assert!(cues(&mut prev, &in_call(&[(1, 10), (2, 20)])).is_empty());
        assert_eq!(
            cues(&mut prev, &in_call(&[(1, 10), (2, 20), (3, 30)])),
            [SoundKind::Join],
            "another person's device does"
        );
    }

    #[test]
    fn deafened_hears_no_tick() {
        let mut prev = CueState::default();
        voice_cues(
            &mut prev,
            &in_call(&[(1, 10)]),
            Some(ME),
            &|_| false,
            true,
            true,
        );
        assert!(
            voice_cues(
                &mut prev,
                &in_call(&[(1, 10), (2, 20)]),
                Some(ME),
                &|_| false,
                true,
                true
            )
            .is_empty()
        );
        // Undeafened: the join made meanwhile does not tick late, the next one does.
        assert!(
            voice_cues(
                &mut prev,
                &in_call(&[(1, 10), (2, 20)]),
                Some(ME),
                &|_| false,
                true,
                false
            )
            .is_empty()
        );
        assert_eq!(
            voice_cues(
                &mut prev,
                &in_call(&[(1, 10), (2, 20), (3, 30)]),
                Some(ME),
                &|_| false,
                true,
                false
            ),
            [SoundKind::Join]
        );
    }

    #[test]
    fn sounds_off_hears_no_tick() {
        let mut prev = CueState::default();
        voice_cues(
            &mut prev,
            &in_call(&[(1, 10)]),
            Some(ME),
            &|_| false,
            false,
            false,
        );
        assert!(
            voice_cues(
                &mut prev,
                &in_call(&[(1, 10), (2, 20)]),
                Some(ME),
                &|_| false,
                false,
                false
            )
            .is_empty()
        );
        assert!(
            voice_cues(
                &mut prev,
                &in_call(&[(1, 10)]),
                Some(ME),
                &|_| false,
                false,
                false
            )
            .is_empty()
        );
        assert_eq!(
            voice_cues(
                &mut prev,
                &in_call(&[(1, 10), (3, 30)]),
                Some(ME),
                &|_| false,
                true,
                false
            ),
            [SoundKind::Join],
            "switched on again, the next join ticks"
        );
    }

    #[test]
    fn join_and_leave_in_one_change_play_both_once() {
        let mut prev = CueState::default();
        cues(&mut prev, &in_call(&[(1, 10), (2, 20), (3, 30)]));
        assert_eq!(
            cues(&mut prev, &in_call(&[(1, 10), (4, 40), (5, 50), (6, 60)])),
            [SoundKind::Join, SoundKind::Leave],
            "three joined and two left: one tick each"
        );
    }

    #[test]
    fn leaving_the_call_resets_the_baseline() {
        let mut prev = CueState::default();
        cues(&mut prev, &in_call(&[(1, 10), (2, 20)]));
        // This device leaves: the own call is gone, and the room's list still holds the others.
        let mut left = in_call(&[(2, 20)]);
        left.call = OwnCall::default();
        assert_eq!(cues(&mut prev, &left), [SoundKind::Leave], "the own leave");
        // Meanwhile a third person came. Rejoining: the people already there make no sound.
        assert_eq!(
            cues(&mut prev, &in_call(&[(1, 10), (2, 20), (3, 30)])),
            [SoundKind::Join]
        );
        assert_eq!(
            cues(&mut prev, &in_call(&[(1, 10), (3, 30)])),
            [SoundKind::Leave]
        );
    }

    #[test]
    fn changes_in_a_call_this_device_is_not_in_are_silent() {
        let mut prev = CueState::default();
        let mut v = in_call(&[(1, 10), (2, 20)]);
        cues(&mut prev, &v);
        v.place(OTHER_ROOM, Some(OTHER_ROOM.0), people(&[(3, 30)]));
        assert!(cues(&mut prev, &v).is_empty(), "another room filled");
        v.place(OTHER_ROOM, Some(OTHER_ROOM.0), people(&[(3, 30), (4, 40)]));
        assert!(cues(&mut prev, &v).is_empty());
        // The own room's change in the same slice does tick.
        v.place(ROOM, Some(ROOM.0), people(&[(1, 10)]));
        assert_eq!(cues(&mut prev, &v), [SoundKind::Leave]);
        // Outside any call, a room's changes are silent too.
        let mut outside = v.clone();
        outside.call = OwnCall::default();
        cues(&mut prev, &outside);
        outside.place(ROOM, Some(ROOM.0), people(&[(2, 20), (5, 50)]));
        assert!(cues(&mut prev, &outside).is_empty());
    }

    #[test]
    fn my_own_join_sounds_once() {
        let mut prev = CueState::default();
        assert_eq!(cues(&mut prev, &in_call(&[(1, 10)])), [SoundKind::Join]);
        assert!(cues(&mut prev, &in_call(&[(1, 10)])).is_empty());
        // The path through Joining sounds at the In, not before.
        let mut prev = CueState::default();
        let joining = phase(in_call(&[]), CallPhase::Joining, Some(ROOM));
        assert!(cues(&mut prev, &joining).is_empty());
        assert_eq!(cues(&mut prev, &in_call(&[(1, 10)])), [SoundKind::Join]);
    }

    #[test]
    fn my_own_leave_sounds_once() {
        let mut prev = CueState::default();
        cues(&mut prev, &in_call(&[(1, 10), (2, 20)]));
        let gone = phase(in_call(&[(2, 20)]), CallPhase::Idle, None);
        assert_eq!(cues(&mut prev, &gone), [SoundKind::Leave]);
        assert!(cues(&mut prev, &gone).is_empty());
    }

    /// A move as the client publishes it: Idle carrying `next`, Joining, then In.
    fn move_to(next: ChannelId) -> [VoiceState; 3] {
        let mut idle = phase(in_call(&[]), CallPhase::Idle, None);
        idle.call.next = Some(next);
        let mut joining = phase(in_call(&[]), CallPhase::Joining, Some(next));
        joining.call.next = None;
        let mut landed = in_call(&[(1, 10), (4, 40)]);
        landed.place(next, Some(next.0), people(&[(1, 10), (4, 40)]));
        landed.call.channel = Some(next);
        [idle, joining, landed]
    }

    #[test]
    fn a_move_between_channels_sounds_join_only() {
        let mut prev = CueState::default();
        cues(&mut prev, &in_call(&[(1, 10), (2, 20)]));
        let [idle, joining, landed] = move_to(OTHER_ROOM);
        assert!(cues(&mut prev, &idle).is_empty(), "no leave sound");
        assert!(cues(&mut prev, &joining).is_empty());
        assert_eq!(cues(&mut prev, &landed), [SoundKind::Join]);
        // A leave afterwards sounds once again.
        let gone = phase(in_call(&[]), CallPhase::Idle, None);
        assert_eq!(cues(&mut prev, &gone), [SoundKind::Leave]);
    }

    #[test]
    fn a_move_whose_join_fails_sounds_the_leave() {
        let mut prev = CueState::default();
        cues(&mut prev, &in_call(&[(1, 10)]));
        let [idle, joining, _] = move_to(OTHER_ROOM);
        assert!(cues(&mut prev, &idle).is_empty());
        assert!(cues(&mut prev, &joining).is_empty());
        // The refusal publishes a plain Idle.
        let refused = phase(in_call(&[]), CallPhase::Idle, None);
        assert_eq!(cues(&mut prev, &refused), [SoundKind::Leave]);
        // Or the join never starts: the pending move resolves to a plain Idle.
        let mut prev = CueState::default();
        cues(&mut prev, &in_call(&[(1, 10)]));
        assert!(cues(&mut prev, &idle).is_empty());
        assert_eq!(cues(&mut prev, &refused), [SoundKind::Leave]);
        assert!(cues(&mut prev, &refused).is_empty(), "once");
    }

    #[test]
    fn a_bot_joining_or_leaving_is_silent() {
        let mut prev = CueState::default();
        cues_with(&mut prev, &in_call(&[(1, 10), (2, 20)]), &[7], true, false);
        assert!(
            cues_with(
                &mut prev,
                &in_call(&[(1, 10), (2, 20), (7, 70)]),
                &[7],
                true,
                false
            )
            .is_empty(),
            "the Bot joins"
        );
        assert!(
            cues_with(&mut prev, &in_call(&[(1, 10), (2, 20)]), &[7], true, false).is_empty(),
            "the Bot leaves"
        );
        assert_eq!(
            cues_with(
                &mut prev,
                &in_call(&[(1, 10), (2, 20), (3, 30)]),
                &[7],
                true,
                false
            ),
            [SoundKind::Join],
            "a person still sounds"
        );
    }

    #[test]
    fn my_other_device_joining_is_silent() {
        let mut prev = CueState::default();
        cues(&mut prev, &in_call(&[(1, 10)]));
        assert!(cues(&mut prev, &in_call(&[(1, 10), (1, 11)])).is_empty());
        assert!(cues(&mut prev, &in_call(&[(1, 10)])).is_empty());
    }

    #[test]
    fn a_restart_into_the_same_channel_is_silent() {
        // A given-up room (`lost`, E_DISCONNECTED) that starts the call again: Idle(next = the same channel), Joining, In.
        let mut prev = CueState::default();
        cues(&mut prev, &in_call(&[(1, 10), (2, 20)]));
        let [idle, joining, landed] = move_to(ROOM);
        assert!(cues(&mut prev, &idle).is_empty(), "no leave sound");
        assert!(cues(&mut prev, &joining).is_empty());
        assert!(
            cues(&mut prev, &landed).is_empty(),
            "the same channel again: no join sound either"
        );
        // The restart that is not made settles to a plain Idle: the leave sounds once.
        let mut prev = CueState::default();
        cues(&mut prev, &in_call(&[(1, 10)]));
        assert!(cues(&mut prev, &idle).is_empty());
        let plain = phase(in_call(&[]), CallPhase::Idle, None);
        assert_eq!(cues(&mut prev, &plain), [SoundKind::Leave]);
    }

    #[test]
    fn a_resumed_connection_is_silent() {
        // The LiveKit SDK resumes without a phase change: the call stays In, and the roster may blink.
        let mut prev = CueState::default();
        cues(&mut prev, &in_call(&[(1, 10), (2, 20)]));
        assert!(cues(&mut prev, &in_call(&[(1, 10), (2, 20)])).is_empty());
        assert!(cues(&mut prev, &in_call(&[(1, 10), (2, 20)])).is_empty());
    }

    #[test]
    fn own_cues_respect_the_switch_and_deafen() {
        let mut prev = CueState::default();
        assert!(cues_with(&mut prev, &in_call(&[(1, 10)]), &[], false, false).is_empty());
        let gone = phase(in_call(&[]), CallPhase::Idle, None);
        assert!(cues_with(&mut prev, &gone, &[], false, false).is_empty());
        assert!(cues_with(&mut prev, &in_call(&[(1, 10)]), &[], true, true).is_empty());
        assert!(cues_with(&mut prev, &gone, &[], true, true).is_empty());
        assert_eq!(
            cues_with(&mut prev, &in_call(&[(1, 10)]), &[], true, false),
            [SoundKind::Join],
            "on and undeafened again"
        );
    }

    /// `in_call(rows)` with `(user, device, extra flags)` rows.
    fn flagged(rows: &[(u8, u8, u8)]) -> VoiceState {
        let mut v = in_call(&[]);
        let people = rows
            .iter()
            .map(|(u, d, f)| VoiceParticipant {
                user_id: UserId([*u; 16]),
                device_id: DeviceId([*d; 16]),
                flags: flags::IN_CALL | f,
                own: *d == 10,
            })
            .collect();
        v.place(ROOM, Some(ROOM.0), people);
        v
    }

    #[test]
    fn another_ones_share_starting_and_stopping_sounds() {
        let mut prev = CueState::default();
        cues(&mut prev, &flagged(&[(1, 10, 0), (2, 20, 0)]));
        assert_eq!(
            cues(&mut prev, &flagged(&[(1, 10, 0), (2, 20, flags::SCREEN)])),
            [SoundKind::ShareOn]
        );
        assert!(cues(&mut prev, &flagged(&[(1, 10, 0), (2, 20, flags::SCREEN)])).is_empty());
        assert_eq!(
            cues(&mut prev, &flagged(&[(1, 10, 0), (2, 20, 0)])),
            [SoundKind::ShareOff]
        );
    }

    #[test]
    fn the_own_share_and_camera_sound_too() {
        let mut prev = CueState::default();
        cues(&mut prev, &flagged(&[(1, 10, 0)]));
        assert_eq!(
            cues(&mut prev, &flagged(&[(1, 10, flags::SCREEN)])),
            [SoundKind::ShareOn]
        );
        assert_eq!(
            cues(&mut prev, &flagged(&[(1, 10, 0)])),
            [SoundKind::ShareOff]
        );
        assert_eq!(
            cues(&mut prev, &flagged(&[(1, 10, flags::VIDEO)])),
            [SoundKind::CameraOn]
        );
    }

    #[test]
    fn a_camera_turning_on_and_off_sounds() {
        let mut prev = CueState::default();
        cues(&mut prev, &flagged(&[(1, 10, 0), (2, 20, 0)]));
        assert_eq!(
            cues(&mut prev, &flagged(&[(1, 10, 0), (2, 20, flags::VIDEO)])),
            [SoundKind::CameraOn]
        );
        assert_eq!(
            cues(&mut prev, &flagged(&[(1, 10, 0), (2, 20, 0)])),
            [SoundKind::CameraOff]
        );
    }

    #[test]
    fn what_was_on_at_the_first_look_is_silent() {
        let mut prev = CueState::default();
        assert_eq!(
            cues(
                &mut prev,
                &flagged(&[(1, 10, 0), (2, 20, flags::SCREEN | flags::VIDEO)])
            ),
            [SoundKind::Join],
            "only the own join"
        );
        assert!(
            cues(
                &mut prev,
                &flagged(&[(1, 10, 0), (2, 20, flags::SCREEN | flags::VIDEO)])
            )
            .is_empty()
        );
        // Someone who joins with the camera on makes the join sound only.
        assert_eq!(
            cues(
                &mut prev,
                &flagged(&[
                    (1, 10, 0),
                    (2, 20, flags::SCREEN | flags::VIDEO),
                    (3, 30, flags::VIDEO)
                ])
            ),
            [SoundKind::Join]
        );
    }

    #[test]
    fn deafened_or_switched_off_hears_no_share_or_camera() {
        for (on, deaf) in [(true, true), (false, false)] {
            let mut prev = CueState::default();
            cues_with(
                &mut prev,
                &flagged(&[(1, 10, 0), (2, 20, 0)]),
                &[],
                on,
                deaf,
            );
            assert!(
                cues_with(
                    &mut prev,
                    &flagged(&[(1, 10, 0), (2, 20, flags::SCREEN | flags::VIDEO)]),
                    &[],
                    on,
                    deaf
                )
                .is_empty()
            );
            // The baseline moved on: it does not sound late.
            assert!(
                cues_with(
                    &mut prev,
                    &flagged(&[(1, 10, 0), (2, 20, flags::SCREEN | flags::VIDEO)]),
                    &[],
                    true,
                    false
                )
                .is_empty()
            );
        }
    }

    #[test]
    fn two_shares_in_one_update_sound_once() {
        let mut prev = CueState::default();
        cues(&mut prev, &flagged(&[(1, 10, 0), (2, 20, 0), (3, 30, 0)]));
        assert_eq!(
            cues(
                &mut prev,
                &flagged(&[(1, 10, 0), (2, 20, flags::SCREEN), (3, 30, flags::SCREEN)])
            ),
            [SoundKind::ShareOn]
        );
        assert_eq!(
            cues(
                &mut prev,
                &flagged(&[(1, 10, 0), (2, 20, flags::VIDEO), (3, 30, 0)])
            ),
            [SoundKind::ShareOff, SoundKind::CameraOn]
        );
    }

    #[test]
    fn a_bots_share_is_silent() {
        let mut prev = CueState::default();
        cues_with(
            &mut prev,
            &flagged(&[(1, 10, 0), (7, 70, 0)]),
            &[7],
            true,
            false,
        );
        assert!(
            cues_with(
                &mut prev,
                &flagged(&[(1, 10, 0), (7, 70, flags::SCREEN)]),
                &[7],
                true,
                false
            )
            .is_empty()
        );
    }
}
