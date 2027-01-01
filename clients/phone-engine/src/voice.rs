//! Voice, v1 (SURFACE.md, "Voice, v1", frozen 1 January 2027): the calls and records both phones build their voice
//! screens on, behind the crate's `voice` feature. Task E1 froze the shapes; until E2 runs the call driver
//! (`dilla-call-session`) under them, every call that would reach the call answers `E_VOICE_NOT_READY` and every view
//! is empty, so the phones' view-models and E2's gates can be written against the real signatures now.
//!
//! Nothing here is logged, and no record prints a name or an id in a log line: the phones' rules (SURFACE.md, "Rules
//! for every call") hold for voice too.

use crate::{EngineError, PersonView, PhoneClient, id, refused};

/// What E1's stubs answer for a call that would reach the call; E2 keeps the code for Android before `initAndroid`.
pub const VOICE_NOT_READY: &str = "E_VOICE_NOT_READY";

fn not_ready() -> EngineError {
    refused(VOICE_NOT_READY)
}

/// Somebody in a voice channel (Android `chat.dilla.home.VoicePerson`, iPhone `VoicePerson`).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct VoicePersonView {
    pub person: PersonView,
    /// This person (this device's own entry).
    pub is_you: bool,
    /// The ring is lit: this device's own only while its microphone sends; at most five changes a second reach
    /// `nextChange`.
    pub speaking: bool,
    /// The person muted themselves (a deafened person is muted too).
    pub muted: bool,
    pub deafened: bool,
    /// A moderator muted them (the iPhone's `mutedByModerator`, Android's microphone-off sign).
    pub muted_by_moderator: bool,
    /// Away for a while, as the instance says.
    pub idle: bool,
}

/// A voice channel with people, for Home (Android `HomeRow.Voice`, iPhone `VoiceRow`).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct VoiceRowView {
    pub channel_id: String,
    pub server_id: String,
    pub name: String,
    /// In the order the instance lists them; empty while only the count is known.
    pub people: Vec<VoicePersonView>,
    /// "n in voice": known before the people may be.
    pub count: u32,
    /// The server's AFK channel.
    pub is_afk: bool,
}

/// Why joining a channel waits (Android `chat.dilla.model.TrustStop`).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum TrustStop {
    /// A person's safety number changed: compare it first.
    PersonChanged {
        name: String,
    },
    UnknownDevice,
    OtherIdentity,
    NothingToCompare,
    /// A device failed the identity check for another reason.
    LeafFailed,
}

/// Whether the person can join, and if not, why (Android `chat.dilla.voice.Door`).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum Door {
    /// `leaves`: the call that joining ends first, by its channel's name. `failed`: the last try did not work.
    Open {
        leaves: Option<String>,
        failed: bool,
    },
    Joining,
    /// `here` of `max` are in it.
    Full {
        here: u32,
        max: u32,
    },
    HeldBack {
        stop: TrustStop,
    },
    /// Calls do not get through on this network to `instance` (its host).
    NetworkBlocks {
        instance: String,
    },
    /// The channel is gone, or the person can no longer see it.
    Gone,
}

/// A voice channel before joining it (J1, Android `VoicePreviewState`): reading it sends nothing.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct VoicePreviewView {
    pub channel_id: String,
    pub room: String,
    pub server: String,
    /// `None` until the voice list has come.
    pub people: Option<Vec<VoicePersonView>>,
    pub door: Door,
}

/// The dock's microphone (Android `chat.dilla.model.Mic`). `Off`: the phone has no microphone, or Dilla may not use it
/// (a join with `micAllowed` false).
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum MicView {
    On,
    Muted,
    Off,
    MutedByModerator,
}

/// The dock (Android `DockState` without `output`: the audio route is the phone's own, never the engine's).
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Record)]
pub struct DockView {
    pub mic: MicView,
    pub deafened: bool,
    /// A moderator deafened this person: Undeafen is locked.
    pub deafened_by_moderator: bool,
}

/// One banner at a time, under the header: v1's part of Android's fourteen (no share in v1).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum RoomBanner {
    /// `ping` in milliseconds.
    Weak {
        ping: u32,
    },
    Rejoining,
    /// To this room by a moderator; `back`: the room one came from.
    Moved {
        back: Option<String>,
    },
    MutedByModerator,
    NoMicrophone,
    MicrophoneBlocked,
    /// `name`'s safety number changed: nothing is sent or played until it is compared, or they leave.
    PausedSafetyNumber {
        name: String,
    },
    PausedUncheckedDevice,
    /// `voiceInterrupted(true)`: another call (GSM, another app, CallKit's hold) has the audio.
    OnHoldForPhoneCall,
}

/// Why the call is over for this phone (Android `RoomEnd`).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum RoomEnd {
    /// The connection dropped: the only end with Rejoin.
    Lost,
    /// For a reason the engine does not give.
    Over,
    Closed,
    /// `device`: where the call goes on, by the name the person gave it.
    TakenOver {
        device: String,
    },
    Disconnected,
    Removed,
}

/// Where the call stands. The iPhone's `CallBar.State`: `rejoining` for `Rejoining`, `muted` from the dock, else
/// `connected`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum CallPhaseView {
    Joining,
    Live,
    Rejoining,
    Ended,
}

/// Inside a voice channel (Android `RoomState`, v1: no chat, sounds, share or camera).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct RoomView {
    pub channel_id: String,
    pub room: String,
    pub server: String,
    pub phase: CallPhaseView,
    /// The call's media is in.
    pub connected: bool,
    /// The person among them (`isYou`).
    pub people: Vec<VoicePersonView>,
    /// In milliseconds; `None` until one is measured.
    pub ping: Option<u32>,
    pub dock: DockView,
    pub banner: Option<RoomBanner>,
    /// Set once the call is over for this phone: the room gives way to why.
    pub end: Option<RoomEnd>,
    /// Nothing is sent or played for this phone (a changed safety number, an unchecked device, a platform hold).
    pub paused: bool,
}

#[uniffi::export]
impl PhoneClient {
    /// J1: the channel before joining it, from what the client holds and `Voice::load_channel`; sends nothing.
    pub fn voice_preview(&self, channel_id: String) -> Result<VoicePreviewView, EngineError> {
        self.voice_call()?;
        id(&channel_id)?;
        Err(not_ready())
    }

    /// Joins `channel_id` through `Client::voice().join` and the one call driver; `mic_allowed` false joins listen-only
    /// (`MicView::Off`, `RoomBanner::MicrophoneBlocked`). One call per process: `E_CALL_BUSY`.
    pub fn voice_join(&self, channel_id: String, mic_allowed: bool) -> Result<(), EngineError> {
        self.voice_call()?;
        id(&channel_id)?;
        let _ = mic_allowed;
        Err(not_ready())
    }

    /// Leaves the call (an acknowledged self-Remove, bounded), then its media ends. No call: nothing.
    pub fn voice_leave(&self) -> Result<(), EngineError> {
        self.voice_call()
    }

    /// The person's own mute (CallKit's `CXSetMutedCallAction`, the notification's Mute). A moderator's stays.
    pub fn voice_mute(&self, on: bool) -> Result<(), EngineError> {
        self.voice_call()?;
        let _ = on;
        Err(not_ready())
    }

    /// The person's own deafen (a deafened person is muted too).
    pub fn voice_deafen(&self, on: bool) -> Result<(), EngineError> {
        self.voice_call()?;
        let _ = on;
        Err(not_ready())
    }

    /// The room while a call is joining, in or just ended; `None` with no call.
    pub fn voice_room(&self) -> Option<RoomView> {
        None
    }

    /// The platform's hold (Telecom inactive/active, CallKit hold, an audio-session interruption, losing the audio
    /// session): muted and deafened at the media, the person's own switches untouched, `OnHoldForPhoneCall`.
    pub fn voice_interrupted(&self, on: bool) -> Result<(), EngineError> {
        self.voice_call()?;
        let _ = on;
        Ok(())
    }

    /// The audio route changed: the microphone and the speaker reopen on the current default.
    pub fn voice_route_changed(&self) -> Result<(), EngineError> {
        self.voice_call()
    }

    /// `person_id`'s volume for this person alone, 0 to 200 percent (the room's person sheet).
    pub fn voice_person_volume(&self, person_id: String, percent: u32) -> Result<(), EngineError> {
        self.voice_call()?;
        id(&person_id)?;
        let _ = percent;
        Err(not_ready())
    }

    /// Mutes `person_id` for this person alone.
    pub fn voice_mute_for_me(&self, person_id: String, on: bool) -> Result<(), EngineError> {
        self.voice_call()?;
        id(&person_id)?;
        let _ = on;
        Err(not_ready())
    }
}

impl PhoneClient {
    /// Every voice call after `stop` answers `E_STOPPED`, as every other call does.
    fn voice_call(&self) -> Result<(), EngineError> {
        if self.is_running() {
            Ok(())
        } else {
            Err(refused("E_STOPPED"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stub_code_is_an_e_code() {
        assert!(VOICE_NOT_READY.starts_with("E_"));
        assert_eq!(not_ready(), refused("E_VOICE_NOT_READY"));
    }
}
