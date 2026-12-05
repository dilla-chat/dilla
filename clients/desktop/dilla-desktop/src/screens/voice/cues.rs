//! The join and leave ticks of the call this device is in (live bug T9): which ones a change of the voice slice plays.
//!
//! A port of the join/leave half of packages/web/src/screens/voice/useSounds.tsx. The rules:
//!
//! - The devices of the own call are diffed by device id, change by change. The first look at the call after joining
//!   is only a baseline: the people already there make no sound.
//! - A tick plays only when another person's device joins or leaves. The own account's other devices never tick (R2). The
//!   Bot is a person here, as on the web.
//! - Nothing plays while deafened or with the "Join and leave sounds" switch off; the baseline still moves on, so a
//!   change made meanwhile does not tick later.
//! - One change plays at most one join tick and one leave tick, however many devices it moves.
//!
//! The decision is pure ([`voice_cues`]); `ring::effects::watch_instance` calls it on every state of a running client,
//! window or not, and plays what it returns (`voice_settings::sounds::play`).

use std::collections::BTreeMap;

use dilla_client::calls::CallPhase;
use dilla_client::state::voice::VoiceState;
use dilla_client::state::{ChannelId, DeviceId, UserId};

use crate::screens::voice_settings::sounds::SoundKind;

/// What the last change showed of the own call (useSounds.tsx `known`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CueState {
    /// The channel of the call this device is in, `None` outside one.
    call: Option<ChannelId>,
    /// That call's devices and their users; `None` until the first look after joining.
    devices: Option<BTreeMap<DeviceId, UserId>>,
}

/// The ticks a new `voice` slice plays, given what `prev` saw last (updated here). `me` is the own account, `sounds_on`
/// the "Join and leave sounds" switch and `deafened` the own deafen.
pub fn voice_cues(
    prev: &mut CueState,
    voice: &VoiceState,
    me: Option<UserId>,
    sounds_on: bool,
    deafened: bool,
) -> Vec<SoundKind> {
    let call = voice
        .call
        .channel
        .filter(|_| voice.call.phase == CallPhase::In);
    let devices: Option<BTreeMap<DeviceId, UserId>> =
        call.and_then(|c| voice.calls.get(&c)).map(|room| {
            room.participants
                .iter()
                .map(|p| (p.device_id, p.user_id))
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
        return Vec::new();
    };
    let other_new = |from: &BTreeMap<DeviceId, UserId>, to: &BTreeMap<DeviceId, UserId>| {
        to.iter()
            .any(|(device, user)| !from.contains_key(device) && Some(*user) != me)
    };
    let joined = other_new(&before, &now);
    let left = other_new(&now, &before);
    if deafened || !sounds_on {
        return Vec::new();
    }
    let mut cues = Vec::new();
    if joined {
        cues.push(SoundKind::Join);
    }
    if left {
        cues.push(SoundKind::Leave);
    }
    cues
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
        voice_cues(prev, v, Some(ME), true, false)
    }

    #[test]
    fn first_snapshot_after_join_is_silent() {
        let mut prev = CueState::default();
        assert!(cues(&mut prev, &VoiceState::default()).is_empty());
        assert!(
            cues(&mut prev, &in_call(&[(1, 10), (2, 20), (3, 30)])).is_empty(),
            "the people already there make no sound"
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
        voice_cues(&mut prev, &in_call(&[(1, 10)]), Some(ME), true, true);
        assert!(
            voice_cues(
                &mut prev,
                &in_call(&[(1, 10), (2, 20)]),
                Some(ME),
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
                true,
                false
            ),
            [SoundKind::Join]
        );
    }

    #[test]
    fn sounds_off_hears_no_tick() {
        let mut prev = CueState::default();
        voice_cues(&mut prev, &in_call(&[(1, 10)]), Some(ME), false, false);
        assert!(
            voice_cues(
                &mut prev,
                &in_call(&[(1, 10), (2, 20)]),
                Some(ME),
                false,
                false
            )
            .is_empty()
        );
        assert!(voice_cues(&mut prev, &in_call(&[(1, 10)]), Some(ME), false, false).is_empty());
        assert_eq!(
            voice_cues(
                &mut prev,
                &in_call(&[(1, 10), (3, 30)]),
                Some(ME),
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
        assert!(cues(&mut prev, &left).is_empty());
        // Meanwhile a third person came. Rejoining: the people already there make no sound.
        assert!(cues(&mut prev, &in_call(&[(1, 10), (2, 20), (3, 30)])).is_empty());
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
}
