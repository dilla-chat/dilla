//! `voice`: Task 17's slice of [`super::AppState`]: who is in voice in every channel (types.ts `VoiceState`, calls/voice.ts
//! `VoiceBook`), this device's own call (types.ts `CallState`), its mute and deafen, who is speaking and what the media
//! layer reported.
//!
//! Nothing here holds key material: a call's media keys reach the media layer only through
//! [`crate::features::voice::MediaLink`], never through a slice (protocol/08, L-TS-52).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::{ChannelId, CommunityId, DeviceId, UserId};
use crate::calls::CallPhase;

/// calls/voice.ts `VOICE_MAX`: the most devices one call lists.
pub const VOICE_MAX: usize = 1024;

/// The bits of `voice_state`'s `flags` (protocol/02 § Gateway frames).
pub mod flags {
    pub const IN_CALL: u8 = 1;
    pub const SELF_MUTE: u8 = 2;
    pub const SELF_DEAF: u8 = 4;
    pub const VIDEO: u8 = 8;
    pub const SCREEN: u8 = 16;
}

/// One device in a channel's call (types.ts `VoiceParticipant`, the name left to the view: it reads the member list).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceParticipant {
    pub user_id: UserId,
    pub device_id: DeviceId,
    /// `voice_state` flags ([`flags`]).
    pub flags: u8,
    /// This device.
    pub own: bool,
}

impl VoiceParticipant {
    pub fn muted(&self) -> bool {
        self.flags & flags::SELF_MUTE != 0
    }
    pub fn deafened(&self) -> bool {
        self.flags & flags::SELF_DEAF != 0
    }
    pub fn video(&self) -> bool {
        self.flags & flags::VIDEO != 0
    }
    pub fn screen(&self) -> bool {
        self.flags & flags::SCREEN != 0
    }
}

/// A channel's live call (types.ts `VoiceCall`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceCall {
    pub call_id: [u8; 16],
    /// By user id, then device id (voice.ts `sorted`).
    pub participants: Vec<VoiceParticipant>,
}

/// What the media layer reported that the person should see (dilla-media `MediaEvent`, mirrored: this crate does not
/// link the media stack).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceNotice {
    EnhancedUnavailable,
    /// The microphone went away and System default took over (dilla-media `DevicesChanged(Side::Input)`).
    MicSwitched,
    /// The speaker went away and System default took over (`DevicesChanged(Side::Output)`).
    SpeakerSwitched,
    /// The speaker the person picked could not be opened (at the join or on a pick during the call), and System default
    /// plays instead (dilla-media `SpeakerNotOpened`): nothing went away.
    SpeakerNotOpened,
    MicLost,
    /// The OS denies the app the microphone: the call joined listen-only (Package 7, `voice.micDenied`).
    MicDenied,
    SpeakerLost,
    EnhancedFailed,
    /// A share was asked for and the selection was cancelled: nothing was published.
    ShareCancelled,
    /// The instance refused the share because all its sharing slots are taken (`E_CALL_SHARERS_FULL`).
    ShareSlotsFull,
    /// A screen share without sound (share-audio-advice.ts).
    ShareWithoutSound,
    /// The call's media did not start: the call was left.
    MediaFailed,
    /// A moderator lifted this member's server mute, and the microphone could not be published again: the call goes
    /// on listen-only (`voice.micFailed`).
    MicNotRepublished,
}

/// This device's own call (types.ts `CallState`, the parts the desktop draws).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OwnCall {
    pub phase: CallPhase,
    pub channel: Option<ChannelId>,
    /// While `Idle`: the channel this device is about to join next, from a move (the leave that precedes a join, a
    /// moderator's move, the rejoin after a given-up room). The call is only between two channels, so the join and
    /// leave sounds wait: a join that then fails, or no join at all, clears it back to plain `Idle`.
    pub next: Option<ChannelId>,
    pub community: Option<CommunityId>,
    pub call_id: Option<[u8; 16]>,
    pub group_id: Option<[u8; 16]>,
    pub epoch: Option<u64>,
    /// The epoch's safety code (6 groups of 5 digits).
    pub code: Option<String>,
    /// The `E_*` code of the last join or leave that failed; while the call is `In`, the code its newest epoch was refused
    /// with (the call is paused: [`OwnCall::paused`]).
    pub error: Option<String>,
    /// The contact whose changed identity paused the call (controller.ts `changedUser`), only for an `E_UMK_CHANGED`
    /// pause and only among the call's own roster; `None` when none is known.
    pub changed_user: Option<UserId>,
    /// `(user, device, leaf)` of every member of the call group.
    pub roster: Vec<(UserId, DeviceId, u16)>,
    /// The link's ping to the SFU in ms (session.ts `link.rttMs`), read by the media every few seconds; `None` until
    /// one is measured (the dock and the call bar then draw no ping).
    pub ping_ms: Option<u32>,
    /// What this device sends and receives, kb/s (stats.ts `linkSample`'s `upKbps` / `downKbps`), from the media's link
    /// reads; `None` until two reads gave a rate (the dock and the call bar then say the ping alone).
    pub rate_kbps: Option<(u32, u32)>,
    /// The link's packet loss in percent (stats.ts `linkSample`'s `lossPct`), from the media's link reads; `None` until
    /// two reads gave one. With the ping it names the dock's link quality.
    pub loss_pct: Option<f32>,
}

impl OwnCall {
    /// The web's call phase `paused` (controller.ts `rekey`, RV-3): the call is joined but its newest epoch was refused,
    /// so every media key is dropped (`RefusedEpoch::Pause`), nothing is sent or played and the error stands until an
    /// epoch passes again.
    pub fn paused(&self) -> bool {
        self.phase == CallPhase::In && self.error.is_some()
    }
}

/// What this device publishes besides its microphone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LocalShare {
    pub camera: bool,
    pub screen: bool,
    /// The screen share carries its sound.
    pub screen_audio: bool,
}

/// The camera on its way up ("camera on takes forever", 2026-12-12): from the press until its track is published, so the
/// camera button answers the press at once and a second press cancels instead of opening it again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CameraStart {
    /// Not starting: the camera is off, or up ([`LocalShare::camera`]).
    #[default]
    Idle,
    /// The camera is opening, until its first frame.
    Opening,
    /// The camera sends frames to the own tile only, while the instance's sharing slot and the track's publish are
    /// asked for.
    Preview,
}

/// The user a tile of an unidentified stream carries (the web's `userId ''`): nobody known, no name.
pub const STRANGER_USER: UserId = UserId([0xff; 16]);

/// One remote of the call's SFU room: a device (its identity is the device id in hex), or a stream whose identity is not a
/// device id at all, which the stage shows as an unverified stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SfuRemote {
    Device(DeviceId),
    /// The raw identity the room reported.
    Other(String),
}

impl SfuRemote {
    /// The key the stage's tiles use for it: the device itself, or a stand-in made from the identity (stable within a
    /// run) for a stream that has no device id.
    pub fn device(&self) -> DeviceId {
        match self {
            SfuRemote::Device(d) => *d,
            SfuRemote::Other(identity) => {
                use std::hash::{Hash, Hasher};
                let mut out = [0u8; 16];
                for (i, half) in out.chunks_mut(8).enumerate() {
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    (i, identity).hash(&mut h);
                    half.copy_from_slice(&h.finish().to_le_bytes());
                }
                DeviceId(out)
            }
        }
    }
}

/// A screen share's quality as its sharer's device said it (wire 10's call state): the height the share is published
/// at and its frame rate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShareSetting {
    pub height: u16,
    pub fps: u8,
}

/// The newest share quality a call's sharer sent, and which receipt it was ([`VoiceState::share_settings`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReceivedShare {
    pub setting: ShareSetting,
    /// This client's count of call states taken when it came: a repeat of the same setting still moves it, so the view
    /// applies it again (a share whose stream restarted lost the setting it had).
    pub received: u64,
    /// The sender's counter of it: an older one is dropped.
    pub seq: u64,
}

/// A call state read from a call group before this device's call was in (a viewer joining mid-share): taken once the
/// call is in, for that group only ([`VoiceState::pending_call_states`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingCallState {
    pub group: [u8; 16],
    pub row: crate::sync::timeline::CallStateRow,
    pub received: u64,
}

/// Wire 10, call-state kind 2: the screen streams one device of the own call is watching, its newest set
/// ([`VoiceState::watching`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WatchedSet {
    /// The device's user, as the call's roster has it.
    pub user: UserId,
    /// The screen streams (their devices) it draws now.
    pub streams: BTreeSet<DeviceId>,
    /// The sender's counter of it: an older one is dropped.
    pub seq: u64,
}

/// The voice slice.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VoiceState {
    /// `voice`: each channel's (and DM's) live call, by channel.
    pub calls: BTreeMap<ChannelId, VoiceCall>,
    /// `call`: this device's call.
    pub call: OwnCall,
    /// The person's own mute (kept before a join: the join starts muted).
    pub self_mute: bool,
    /// The person's own deafen (a deafened device is muted too).
    pub self_deaf: bool,
    /// Push to talk is held: the microphone sends while it is.
    pub ptt_held: bool,
    /// The devices heard speaking now (this device's own included while its microphone is live).
    pub speaking: BTreeSet<DeviceId>,
    /// The remotes in the call's SFU room, in the room's participant order, whether verified or not (session.ts
    /// `remotes()`): the stage draws a tile for each of them. Not the call group's roster, and not the instance's voice
    /// list.
    pub sfu_remotes: Vec<SfuRemote>,
    /// The SFU remotes whose frames authenticated (session.ts `verified`): their tile is `ok`, the others' `not-heard`
    /// (in the roster) or `unverified` (not in it).
    pub verified_peers: BTreeSet<DeviceId>,
    /// The remote devices a screen stream is arriving from: their screen tile needs it, not the voice list's flag.
    pub screen_streams: BTreeSet<DeviceId>,
    /// Wire 10: each remote sharer's screen-share quality, by its device, for the own call only. A device that stops
    /// sharing, leaves the call's roster or whose call this device leaves loses it; a sharer whose device sent none (an
    /// older version) has no entry, and its tile shows what arrives only.
    pub share_settings: BTreeMap<DeviceId, ReceivedShare>,
    /// Wire 10: call states read while the own call was joining, at most
    /// [`crate::features::share_quality::MAX_PENDING`], and as many lines; taken when the call is in, dropped when it
    /// ends.
    pub pending_call_states: Vec<PendingCallState>,
    /// The lines of the own call's chat ([`crate::features::call_chat`]); they go with the call.
    pub chat: crate::features::call_chat::CallChat,
    /// Wire 10: each device's newest watched set, for the own call only, by the watching device
    /// ([`crate::features::watching`]). A device that leaves the call's roster, or whose call this device leaves, loses
    /// it.
    pub watching: BTreeMap<DeviceId, WatchedSet>,
    /// Screen streams (their devices) that stopped, and when: the watched sets forget one once it has been gone more
    /// than 2 s, so a quick restart keeps its watchers ([`crate::features::watching::stream_stopped`]).
    pub streams_gone: BTreeMap<DeviceId, std::time::Instant>,
    pub share: LocalShare,
    /// The camera on its way up.
    pub camera_start: CameraStart,
    /// The last media notice, until the person dismisses it.
    pub notice: Option<VoiceNotice>,
    /// `voice-moderation`: each community's server-muted and server-deafened members (a [`moderation`] bit set), read from
    /// `GET /v1/communities/{id}/voice-moderation` on load and on every op 54 nudge, never from op 50's bits (R9).
    /// A member with no flag has no entry.
    pub moderation: HashMap<CommunityId, BTreeMap<UserId, u8>>,
}

/// The bits of a member's server moderation ([`VoiceState::moderation`]; the route's flags).
pub mod moderation {
    /// A moderator muted the member: no microphone (or screen share sound) is sent.
    pub const MUTED: u8 = 1;
    /// A moderator deafened the member: nothing is heard (a deafened member is muted as well).
    pub const DEAFENED: u8 = 2;
}

impl VoiceState {
    /// The phase other areas read (Task 19's `in_call`, Task 18's ring busy).
    pub fn phase(&self) -> CallPhase {
        self.call.phase
    }

    /// In a call or on the way into one.
    pub fn in_call(&self) -> bool {
        self.call.phase != CallPhase::Idle
    }

    /// The own call becomes `call`, and everything that belonged to the one before goes: what was heard, seen, shared
    /// and written in it. The one place a call ends or starts anew in, so that no field is forgotten in one of them.
    pub fn end_call(&mut self, call: OwnCall) {
        self.call = call;
        self.speaking.clear();
        self.sfu_remotes.clear();
        self.verified_peers.clear();
        self.screen_streams.clear();
        self.share_settings.clear();
        self.pending_call_states.clear();
        self.chat = Default::default();
        self.watching.clear();
        self.streams_gone.clear();
        self.share = LocalShare::default();
        self.camera_start = CameraStart::Idle;
    }

    /// The flags this device asks the instance to show for it (`voice_self`: bit 0 mute, bit 1 deafen).
    pub fn self_flags(&self) -> u8 {
        u8::from(self.self_mute || self.self_deaf) | (u8::from(self.self_deaf) << 1)
    }

    /// Whether `device` is among the call's SFU remotes.
    pub fn in_room(&self, device: DeviceId) -> bool {
        self.sfu_remotes.iter().any(|r| r.device() == device)
    }

    /// The people of a channel's call.
    pub fn participants(&self, channel: ChannelId) -> &[VoiceParticipant] {
        self.calls
            .get(&channel)
            .map_or(&[][..], |c| c.participants.as_slice())
    }

    /// voice.ts `channelOf`: the channel whose call `call` is, else the channel of that id when `known` says it is one
    /// (a call id is its channel's id, protocol/09 § Voice).
    pub fn channel_of(
        &self,
        call: [u8; 16],
        known: impl Fn(ChannelId) -> bool,
    ) -> Option<ChannelId> {
        self.calls
            .iter()
            .find(|(_, c)| c.call_id == call)
            .map(|(ch, _)| *ch)
            .or_else(|| Some(ChannelId(call)).filter(|c| known(*c)))
    }

    /// voice.ts `apply`: one `voice_state` for `channel`. Flags 0 removes the device; any other adds or updates it. A
    /// device beyond [`VOICE_MAX`] is not added. Answers whether anything changed.
    pub fn apply(&mut self, channel: ChannelId, call: [u8; 16], row: VoiceParticipant) -> bool {
        let before = self.participants(channel).to_vec();
        let mut rest: Vec<VoiceParticipant> = before
            .iter()
            .filter(|p| p.device_id != row.device_id)
            .cloned()
            .collect();
        if row.flags != 0 && rest.len() == before.len() && rest.len() >= VOICE_MAX {
            return false;
        }
        if row.flags != 0 {
            rest.push(row);
            sort(&mut rest);
        }
        if rest.is_empty() {
            return self.calls.remove(&channel).is_some();
        }
        if rest == before {
            return false;
        }
        let call_id = self.calls.get(&channel).map_or(call, |c| c.call_id);
        self.calls.insert(
            channel,
            VoiceCall {
                call_id,
                participants: rest,
            },
        );
        true
    }

    /// voice.ts `place`: a snapshot of `channel`'s call (`None` or nobody in it: no call).
    pub fn place(
        &mut self,
        channel: ChannelId,
        call: Option<[u8; 16]>,
        rows: Vec<VoiceParticipant>,
    ) {
        match call {
            Some(call_id) if !rows.is_empty() => {
                let mut participants: Vec<VoiceParticipant> =
                    rows.into_iter().take(VOICE_MAX).collect();
                sort(&mut participants);
                self.calls.insert(
                    channel,
                    VoiceCall {
                        call_id,
                        participants,
                    },
                );
            }
            _ => {
                self.calls.remove(&channel);
            }
        }
    }

    /// voice.ts `dropDevice`: one device left a channel's call as far as this device knows.
    pub fn drop_device(&mut self, channel: ChannelId, device: DeviceId) -> bool {
        let Some(call) = self.calls.get_mut(&channel) else {
            return false;
        };
        let before = call.participants.len();
        call.participants.retain(|p| p.device_id != device);
        let changed = call.participants.len() != before;
        if call.participants.is_empty() {
            self.calls.remove(&channel);
        }
        changed
    }
}

fn sort(rows: &mut [VoiceParticipant]) {
    rows.sort_by(|a, b| {
        a.user_id
            .cmp(&b.user_id)
            .then(a.device_id.cmp(&b.device_id))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(user: u8, device: u8, flags: u8) -> VoiceParticipant {
        VoiceParticipant {
            user_id: UserId([user; 16]),
            device_id: DeviceId([device; 16]),
            flags,
            own: false,
        }
    }
    const CH: ChannelId = ChannelId([7; 16]);

    #[test]
    fn a_frame_adds_updates_sorts_and_flags_zero_removes() {
        let mut v = VoiceState::default();
        assert!(v.apply(CH, CH.0, row(2, 2, 1)));
        assert!(v.apply(CH, CH.0, row(1, 1, 1)));
        let users: Vec<u8> = v.participants(CH).iter().map(|p| p.user_id.0[0]).collect();
        assert_eq!(users, vec![1, 2], "sorted by user");
        assert!(v.apply(CH, CH.0, row(1, 1, 3)));
        assert!(v.participants(CH)[0].muted());
        assert!(
            !v.apply(CH, CH.0, row(1, 1, 3)),
            "the same row again changes nothing"
        );
        assert!(v.apply(CH, CH.0, row(1, 1, 0)));
        assert!(v.apply(CH, CH.0, row(2, 2, 0)));
        assert!(
            !v.calls.contains_key(&CH),
            "the last one out ends the entry"
        );
    }

    #[test]
    fn a_device_beyond_the_bound_is_not_added_but_a_listed_one_is_updated() {
        let mut v = VoiceState::default();
        let rows: Vec<VoiceParticipant> = (0..VOICE_MAX)
            .map(|i| VoiceParticipant {
                user_id: UserId([0; 16]),
                device_id: DeviceId(u128::try_from(i).unwrap().to_be_bytes()),
                flags: 1,
                own: false,
            })
            .collect();
        v.place(CH, Some(CH.0), rows);
        assert!(!v.apply(CH, CH.0, row(9, 9, 1)));
        let mut listed = v.participants(CH)[3].clone();
        listed.flags = 3;
        assert!(v.apply(CH, CH.0, listed));
    }

    #[test]
    fn a_snapshot_without_a_call_or_people_drops_the_entry() {
        let mut v = VoiceState::default();
        v.place(CH, Some(CH.0), vec![row(1, 1, 1)]);
        v.place(CH, Some(CH.0), vec![]);
        assert!(v.calls.is_empty());
        v.place(CH, Some(CH.0), vec![row(1, 1, 1)]);
        v.place(CH, None, vec![row(1, 1, 1)]);
        assert!(v.calls.is_empty());
    }

    #[test]
    fn a_frame_lands_in_the_channel_whose_call_it_is_else_a_known_channel_of_that_id() {
        let mut v = VoiceState::default();
        v.place(CH, Some([9; 16]), vec![row(1, 1, 1)]);
        assert_eq!(v.channel_of([9; 16], |_| false), Some(CH));
        assert_eq!(
            v.channel_of([5; 16], |c| c.0 == [5; 16]),
            Some(ChannelId([5; 16]))
        );
        assert_eq!(v.channel_of([6; 16], |_| false), None);
    }

    #[test]
    fn deafen_sends_mute_too() {
        let mut v = VoiceState::default();
        assert_eq!(v.self_flags(), 0);
        v.self_mute = true;
        assert_eq!(v.self_flags(), 1);
        v.self_mute = false;
        v.self_deaf = true;
        assert_eq!(v.self_flags(), 3);
    }

    #[test]
    fn drop_device_removes_one_and_the_last_ends_the_entry() {
        let mut v = VoiceState::default();
        v.place(CH, Some(CH.0), vec![row(1, 1, 1), row(2, 2, 1)]);
        assert!(v.drop_device(CH, DeviceId([1; 16])));
        assert!(!v.drop_device(CH, DeviceId([1; 16])));
        assert!(v.drop_device(CH, DeviceId([2; 16])));
        assert!(v.calls.is_empty());
    }
}
