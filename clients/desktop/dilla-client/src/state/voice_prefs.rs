//! `voice_prefs`: Task 19's slice of [`super::AppState`]: the voice settings, the devices the host lists, the microphone
//! test and the audio notices the Voice section shows. Nothing here holds key material.

use crate::features::voice_prefs::VoiceValues;

/// The automatic line before any room noise was measured: `dilla_media::gate::AUTO_START_DB` (this crate does not link
/// the media; dilla-media's `the_meter_s_resting_line_is_the_gate_s` keeps the two equal).
pub const AUTO_START_DB: f32 = -48.0;

/// One audio device as the settings list it: `id` is what the choice is stored as, `name` what the select shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioDevice {
    pub id: String,
    pub name: String,
}

/// The microphones and speakers the host lists (the system default is always the first choice of a select and is not
/// listed here).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AudioDevices {
    pub inputs: Vec<AudioDevice>,
    pub outputs: Vec<AudioDevice>,
    /// The list is a stopgap from a host that is not the machine's usual one (the sound server was down for a moment):
    /// no saved choice is judged against it.
    pub fallback: bool,
}

/// What the microphone test (Let's check) shows.
#[derive(Clone, Debug, PartialEq)]
pub struct MicTestState {
    /// The loopback runs: the meter is live and the pill says whether you are heard.
    pub testing: bool,
    /// The test could not start (the microphone could not be opened): `settings.voice.testFailed`.
    pub failed: bool,
    /// The level after the input volume, -100..0 dB (-100 while not testing).
    pub level_db: f32,
    /// The gate is open (its own decision, with its hold).
    pub open: bool,
    /// The automatic threshold measured last, or the resting -48 dB.
    pub auto_db: f32,
    /// The processor line: what runs and why it fell back, if it did.
    pub processor: Option<ProcessorStatus>,
}

impl Default for MicTestState {
    fn default() -> Self {
        Self {
            testing: false,
            failed: false,
            level_db: -100.0,
            open: false,
            auto_db: AUTO_START_DB,
            processor: None,
        }
    }
}

/// Which noise processor runs (`ProcessorStatus.effective`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Processor {
    Off,
    /// libwebrtc's own suppressor.
    Standard,
    /// DeepFilterNet3.
    Enhanced,
}

/// Why the running processor is not the chosen one (`ProcessorStatus.reason`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessorNote {
    /// `Automatic` was chosen but its model did not load: Lightweight runs (`enhanced-failed`).
    EnhancedUnavailable,
}

/// What the processor line says (`settings.voice.processor`, `settings.voice.fallback.<reason>`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcessorStatus {
    pub effective: Processor,
    pub note: Option<ProcessorNote>,
}

/// Something the audio devices did that the Voice section shows (never swallowed): `MediaEvent` of dilla-media.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AudioNotice {
    /// The microphone is gone and there is no default to take over: nothing is captured.
    MicLost,
    /// The speaker is gone and there is no default to take over: nothing is played.
    SpeakerLost,
    /// The enhanced noise processor failed on a frame (that frame was silenced).
    EnhancedFailed,
    /// The saved microphone was chosen under a sound host this build no longer lists: System default is used now.
    InputReset,
    /// The saved speaker was chosen under a sound host this build no longer lists: System default is used now.
    OutputReset,
    /// The microphone went away and System default took over.
    MicSwitched,
    /// The speaker went away and System default took over.
    SpeakerSwitched,
}

/// Task 19's slice.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VoicePrefsState {
    /// The stored settings, as validated; defaults until [`crate::features::voice_prefs::VoicePrefs::load`].
    pub values: VoiceValues,
    pub devices: AudioDevices,
    pub test: MicTestState,
    /// Notices still showing, oldest first, each once.
    pub notices: Vec<AudioNotice>,
    /// The mute and deafen keys account sync brought (Part C wave 2, ruling R20).
    pub synced_keys: SyncedKeys,
}

/// The mute and deafen keys another device of the account set, as account sync applied them here. They are the app's
/// (`<root>/desktop.json`), which the client does not write: the desktop binds each that passes its D6 check.
///
/// Each action has its own slot ([`SyncedKey`]): the value synced last (`None` outside it: nothing synced yet; inside,
/// `None` is the action's default), the revision at which that value came, and the revision at which this device last
/// recorded a key set here. The desktop binds a slot only when its value came after both what it bound last and the
/// newest local set, so a slot another action's change republishes never binds again, and an older synced key never
/// overrides a key set here.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncedKeys {
    /// Moves on every change of either slot.
    pub revision: u64,
    pub mute: SyncedKey,
    pub deafen: SyncedKey,
}

/// One action's slot of [`SyncedKeys`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncedKey {
    /// The chord synced last (`Some(None)`: the default).
    pub value: Option<Option<String>>,
    /// The [`SyncedKeys::revision`] at which `value` came.
    pub synced_at: u64,
    /// The [`SyncedKeys::revision`] at which a key set here was last recorded (published after any synced value that
    /// could have raced it).
    pub set_here_at: u64,
    /// The mark ([`crate::features::sync::Sync::record_key`]'s answer) of the newest key set here whose record was
    /// published: the desktop holds this action's synced keys back until it reaches the mark of a key it set.
    pub set_here_seq: u64,
}
