//! What the call driver takes from the platform it runs on (phone voice plan, section 2): the desktop and the phones
//! differ only here, never in how a call is joined, keyed or closed.

use std::sync::Arc;
use std::time::Duration;

use dilla_client::features::voice_prefs::values::VoiceValues;
use dilla_media::gate::InputConfig;
use tokio::sync::watch;

/// The platform's side of a call session ([`crate::CallSession`]).
#[derive(Clone)]
pub struct Platform {
    microphone_denied: Arc<dyn Fn() -> bool + Send + Sync>,
    /// Whether push to talk applies here: false on the phones, where a push-to-talk mode synced from a desktop must never
    /// mute the call (there is no key to hold).
    pub ptt_allowed: bool,
    /// The platform's hold: while true (another call took the audio, the audio session was lost, the system put the call
    /// on hold) the call's microphone and speaker are closed at the media, and the person's own switches are left as
    /// they are, so their choice comes back with the release ([`PlatformControls::hold`]).
    pub hold: watch::Receiver<bool>,
    /// Bumped on every audio route change ([`PlatformControls::route_changed`]): the call's microphone and speaker reopen
    /// on the device each now names (the system default when none is chosen).
    pub route: watch::Receiver<u64>,
    /// The person did not allow the microphone ([`PlatformControls::microphone_allowed`]): a join is listen-only, and a
    /// running call's microphone closes at once.
    pub mic_off: watch::Receiver<bool>,
    /// The microphone's input stage (its volume and its sensitivity gate) from the voice values: the desktop's is its
    /// microphone test's (`voice_settings::mic_test::input_config`), where push to talk turns the gate off.
    pub mic_stage: fn(&VoiceValues) -> InputConfig,
    /// How long a dropped session waits for its call's media to end, and then gives the call's leave.
    pub quit_wait: Duration,
    /// Held while the hold is changed and the others are told of it ([`PlatformControls::hold_then`],
    /// [`Platform::telling`]): a session telling the others at a call's start, or after its microphone's follower
    /// ended, never crosses a hold change.
    telling: Arc<std::sync::Mutex<()>>,
}

/// The platform's handles on its sessions' hold and route ([`Platform::new`]): the phones' engine calls these from the
/// system's call and audio-session callbacks.
pub struct PlatformControls {
    hold: watch::Sender<bool>,
    route: watch::Sender<u64>,
    mic_off: watch::Sender<bool>,
    telling: Arc<std::sync::Mutex<()>>,
}

impl Platform {
    /// A platform whose microphone is denied while `microphone_denied` says so (the call then joins listen-only and says
    /// so), with or without push to talk, the input stage `mic_stage` and the drop's bound `quit_wait`; and its controls.
    pub fn new(
        microphone_denied: Arc<dyn Fn() -> bool + Send + Sync>,
        ptt_allowed: bool,
        mic_stage: fn(&VoiceValues) -> InputConfig,
        quit_wait: Duration,
    ) -> (Platform, PlatformControls) {
        let (hold_tx, hold) = watch::channel(false);
        let (route_tx, route) = watch::channel(0);
        let (mic_off_tx, mic_off) = watch::channel(false);
        let telling = Arc::new(std::sync::Mutex::new(()));
        (
            Platform {
                microphone_denied,
                ptt_allowed,
                hold,
                route,
                mic_off,
                mic_stage,
                quit_wait,
                telling: telling.clone(),
            },
            PlatformControls {
                hold: hold_tx,
                route: route_tx,
                mic_off: mic_off_tx,
                telling,
            },
        )
    }

    /// Whether the OS denies the app the microphone now (it would only send silence), or the person did not allow it.
    pub fn microphone_denied(&self) -> bool {
        *self.mic_off.borrow() || (self.microphone_denied)()
    }

    /// Whether the platform holds the call now.
    pub fn held(&self) -> bool {
        *self.hold.borrow()
    }

    /// The lock a hold change and its telling take ([`PlatformControls::hold_then`]): held while a session reads the
    /// hold and tells the others, no hold change lands between the read and the telling.
    pub fn telling(&self) -> std::sync::MutexGuard<'_, ()> {
        self.telling.lock().unwrap_or_else(|p| p.into_inner())
    }
}

impl PlatformControls {
    /// Puts every session of the platform on hold (`true`) or takes it off.
    pub fn hold(&self, on: bool) {
        self.hold.send_replace(on);
    }

    /// [`PlatformControls::hold`], then `tell` (what the others are told), both under the platform's telling lock
    /// ([`Platform::telling`]), so a session's own telling never lands between them.
    pub fn hold_then(&self, on: bool, tell: impl FnOnce()) {
        let _one = self.telling.lock().unwrap_or_else(|p| p.into_inner());
        self.hold.send_replace(on);
        tell();
    }

    /// The person allows the microphone (`true`) or not: not allowed, every session's call is listen-only from now on
    /// and a running call's microphone closes at once.
    pub fn microphone_allowed(&self, on: bool) {
        self.mic_off.send_replace(!on);
    }

    /// The audio route changed (a headset came or went, the speaker was chosen): the microphone and speaker reopen.
    pub fn route_changed(&self) {
        self.route.send_modify(|n| *n = n.wrapping_add(1));
    }
}
