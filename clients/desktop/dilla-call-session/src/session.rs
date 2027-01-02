//! The media side of this device's call (session.ts's media half), for every client: while `Client::voice().media()`
//! holds a link, a `dilla_media::Call` is in its LiveKit room with the call group's epoch keys, and what the person set
//! (mute, deafen, push to talk where it applies) and what the platform holds ([`Platform`]) is applied to it. What the
//! media hears goes back into the voice slice: who is speaking, the device notices, the link's ping.
//!
//! Moved out of dilla-desktop's `screens/voice/session.rs` (phone voice plan, S2): the desktop's `CallSession` is a
//! GPUI adapter over [`CallSession`] with both features on, the phones run it with both off.
//! - `share`: the camera and screen shares, their application sound, the remote and own video frames (into the
//!   adapter's `VideoFeed`), the share commands kept for a call the session has not taken up yet.
//! - `sounds`: the soundboard's sounds and the About theme in the call's speaker mix, through the adapter's
//!   `CallSounds`.
//!
//! The frame hook is process-wide, so one session runs per process (`dilla_media::MediaError::Busy` otherwise). It runs
//! on a runtime of its own: the client's runtime is the client's.

use std::collections::BTreeSet;
#[cfg(feature = "share")]
use std::collections::HashMap;
#[cfg(feature = "share")]
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use dilla_client::Client;
use dilla_client::features::voice::{MediaLink, Voice};
use dilla_client::features::voice_prefs::values::{InputMode, NoisePreference, VoiceValues};
use dilla_client::features::voice_prefs::volume::{GainState, gain_of};
#[cfg(feature = "share")]
use dilla_client::state::voice::{CameraStart, LocalShare, ShareSetting};
use dilla_client::state::voice::{SfuRemote, VoiceNotice};
use dilla_client::state::{AppState, DeviceId};
use dilla_media::apm::ApmFlags;
use dilla_media::devices::AudioHost;
use dilla_media::noise::NoiseMode;
#[cfg(feature = "share")]
use dilla_media::sources::OpenError;
#[cfg(feature = "share")]
use dilla_media::sources::desktop::DesktopSource;
#[cfg(feature = "share")]
use dilla_media::stop::{StopTicket, Stoppable, Stops, Stream};
use dilla_media::{Call, CallOptions, MediaEvent, Mic, MuteSwitch, Side};
#[cfg(feature = "share")]
use dilla_media::{CaptureSource, LocalVideos, RemoteVideos, ShareKind, ShareOptions};
use tokio::sync::{mpsc, watch};

use crate::platform::Platform;
use crate::{
    CallOver, MicInputs, feed_epochs, follow_apart, hex, is_current, mic_want, own_gate, same_join,
    session_closed, speaking_set, superseded, token_of, unhex, until_over,
};

/// The call's microphone from Task 19's voice values: the chosen input, its noise choice (Automatic is the enhanced
/// suppressor where it runs, Lightweight libwebrtc's), echo cancellation and gain control as set, and the input stage
/// (the input volume and the sensitivity gate, as the platform's stage makes it). The call plays on the chosen output
/// device.
pub fn call_options(v: VoiceValues, platform: &Platform) -> CallOptions {
    let mic = MicSettings::of(&v, platform);
    CallOptions {
        mic: Mic::Device {
            id: mic.input,
            noise: mic.noise,
        },
        speaker: mic.output,
        apm_flags: mic.apm,
        input: mic.stage,
        ..CallOptions::default()
    }
}

/// What the call's microphone runs, and the output device it plays on, from the voice values: read on every pass of the
/// call's loop, so a change in Settings -> Voice reaches the call at once ([`MicSettings::changes`]), not at the next
/// join.
#[derive(Clone, Debug, PartialEq)]
pub struct MicSettings {
    /// The chosen output device (`None`: the system default): the call's speaker ([`Call::set_speaker`]).
    pub output: Option<String>,
    /// The chosen microphone (`None`: the system default).
    pub input: Option<String>,
    /// What the person chose, and the mode asked of the capture for it.
    pub asked: NoisePreference,
    pub noise: NoiseMode,
    pub apm: ApmFlags,
    pub mode: InputMode,
    /// The input volume and the gate.
    pub stage: dilla_media::gate::InputConfig,
}

/// Which parts of the call's microphone a settings change touches.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MicChanges {
    /// The device or the noise mode: the capture switches ([`Call::set_mic`]).
    pub capture: bool,
    /// Echo cancellation or gain control ([`Call::set_apm_flags`]).
    pub apm: bool,
    /// The input volume, the sensitivity or the mode ([`Call::set_input`]).
    pub stage: bool,
    /// The output device: the call's speaker switches ([`Call::set_speaker`]).
    pub speaker: bool,
}

impl MicChanges {
    pub fn any(self) -> bool {
        self.capture || self.apm || self.stage || self.speaker
    }
}

impl MicSettings {
    /// What the voice values ask of the microphone on `platform`: where push to talk does not apply a push-to-talk mode
    /// is voice activity (the gate stays on, nothing waits for a key).
    pub fn of(v: &VoiceValues, platform: &Platform) -> Self {
        let mode = if platform.ptt_allowed {
            v.mode
        } else {
            InputMode::Vad
        };
        let staged = VoiceValues { mode, ..v.clone() };
        Self {
            output: v.output.clone(),
            input: v.input.clone(),
            asked: v.noise,
            noise: match v.noise {
                NoisePreference::Off => NoiseMode::Off,
                NoisePreference::Automatic => NoiseMode::Enhanced,
                NoisePreference::Lightweight => NoiseMode::Standard,
            },
            apm: ApmFlags {
                echo: v.echo,
                agc: v.agc,
            },
            mode,
            stage: (platform.mic_stage)(&staged),
        }
    }

    /// What changed from `self` (applied) to `now`.
    pub fn changes(&self, now: &MicSettings) -> MicChanges {
        MicChanges {
            capture: (&self.input, self.noise) != (&now.input, now.noise),
            apm: self.apm != now.apm,
            stage: self.stage != now.stage,
            speaker: self.output != now.output,
        }
    }

    /// The info line at join and at each change: mode names and numbers only, never a device or any audio.
    /// `running` is the noise mode the capture runs (`None`: no device microphone).
    pub fn log_line(&self, running: Option<NoiseMode>) -> String {
        format!(
            "voice: mic chain: noise={} (asked {}) echo={} agc={} mode={} gate={} gain={}%",
            running.map_or("none", noise_name),
            self.asked.as_str(),
            self.apm.echo,
            self.apm.agc,
            self.mode.as_str(),
            self.stage.gate_label(),
            self.stage.gain_percent(),
        )
    }
}

fn noise_name(mode: NoiseMode) -> &'static str {
    match mode {
        NoiseMode::Off => "off",
        NoiseMode::Standard => "standard",
        NoiseMode::Enhanced => "enhanced",
    }
}

/// A capture switch as a task of its own.
pub type MicSwitchTask = std::pin::Pin<
    Box<dyn std::future::Future<Output = Result<NoiseMode, dilla_media::MediaError>> + Send>,
>;

/// A speaker switch as a task of its own.
pub type SpeakerSwitchTask = std::pin::Pin<
    Box<dyn std::future::Future<Output = Result<(), dilla_media::MediaError>> + Send>,
>;

/// The microphone controls of a call the loop uses ([`Call`]'s; a fake in tests).
pub trait CallMic {
    fn set_apm_flags(&self, flags: ApmFlags);
    fn set_input(&self, input: dilla_media::gate::InputConfig);
    /// The noise mode the device microphone runs; `None` without one.
    fn mic_mode(&self) -> Option<NoiseMode>;
    /// The switch to `id` in `noise`, to run apart from the loop; `None` without a device microphone. The switch is
    /// queued with the capture when this is called and the task only waits for it, so switches apply in the order the
    /// loop asked for them, whichever task runs first (final fix wave C2).
    fn switch_mic(&self, id: Option<String>, noise: NoiseMode) -> Option<MicSwitchTask>;
    /// The call's speaker to `id` (`None`: the system default), to run apart from the loop, queued as
    /// [`switch_mic`](CallMic::switch_mic) is; `None` for a call that plays nothing.
    fn switch_speaker(&self, id: Option<String>) -> Option<SpeakerSwitchTask>;
}

impl CallMic for Call {
    fn set_apm_flags(&self, flags: ApmFlags) {
        Call::set_apm_flags(self, flags);
    }
    fn set_input(&self, input: dilla_media::gate::InputConfig) {
        Call::set_input(self, input);
    }
    fn mic_mode(&self) -> Option<NoiseMode> {
        Call::mic_mode(self)
    }
    fn switch_mic(&self, id: Option<String>, noise: NoiseMode) -> Option<MicSwitchTask> {
        let switch = self.mic_switch()?;
        Some(Box::pin(switch.switch(id, noise)))
    }
    fn switch_speaker(&self, id: Option<String>) -> Option<SpeakerSwitchTask> {
        match self.speaker_switch(id.as_deref()) {
            Ok(task) => Some(Box::pin(task)),
            // A call that plays nothing has no speaker to move.
            Err(dilla_media::MediaError::Unsupported(_)) => None,
            Err(e) => {
                log::warn!("voice: the speaker could not switch ({})", e.code());
                None
            }
        }
    }
}

/// The voice settings the call's loop applied to the microphone. The mute and the deafen are not the loop's
/// (dilla-call-session's `follow_mute`, run by [`crate::follow_call`]).
pub struct MicApplied {
    settings: MicSettings,
}

impl MicApplied {
    /// The settings the call joined with.
    pub fn new(settings: MicSettings) -> Self {
        Self { settings }
    }

    /// The settings applied last.
    pub fn settings(&self) -> &MicSettings {
        &self.settings
    }

    /// One pass of the loop: whatever changed in `now`. A device or noise switch waits for the device (and the enhanced
    /// model), so it runs as a task of its own and its outcome reaches `switched`: the pass never waits for it, so a
    /// leave never waits behind a device that is slow or hangs.
    pub async fn pass(
        &mut self,
        call: &impl CallMic,
        now: MicSettings,
        switched: &mpsc::UnboundedSender<Result<NoiseMode, dilla_media::MediaError>>,
    ) {
        let changes = self.settings.changes(&now);
        if !changes.any() {
            return;
        }
        if changes.apm {
            call.set_apm_flags(now.apm);
        }
        if changes.stage {
            call.set_input(now.stage);
        }
        // A listen-only call has no device microphone to switch. The line for a switch is logged once it is done.
        let switch = if changes.capture {
            call.switch_mic(now.input.clone(), now.noise)
        } else {
            None
        };
        match switch {
            Some(task) => {
                let switched = switched.clone();
                tokio::spawn(async move {
                    let _ = switched.send(task.await);
                });
            }
            None if changes.capture || changes.apm || changes.stage => {
                log::info!("{}", now.log_line(call.mic_mode()))
            }
            None => {}
        }
        // The output device: the speaker switches apart as the microphone does. One that cannot be opened gives way to
        // System default and the call's events say so; only a call that plays nothing has no speaker to move.
        if changes.speaker
            && let Some(task) = call.switch_speaker(now.output.clone())
        {
            tokio::spawn(async move {
                if let Err(e) = task.await {
                    log::warn!("voice: the speaker could not switch ({})", e.code());
                }
            });
        }
        self.settings = now;
    }

    /// The platform's audio route changed ([`Platform::route`]): the microphone and the speaker reopen on the devices
    /// the applied settings name (the system default for none), each apart from the loop as a switch is, so a device
    /// that hangs holds up nothing.
    pub fn reopen(
        &mut self,
        call: &impl CallMic,
        switched: &mpsc::UnboundedSender<Result<NoiseMode, dilla_media::MediaError>>,
    ) {
        if let Some(task) = call.switch_mic(self.settings.input.clone(), self.settings.noise) {
            let switched = switched.clone();
            tokio::spawn(async move {
                let _ = switched.send(task.await);
            });
        }
        if let Some(task) = call.switch_speaker(self.settings.output.clone()) {
            tokio::spawn(async move {
                if let Err(e) = task.await {
                    log::warn!("voice: the speaker could not reopen ({})", e.code());
                }
            });
        }
    }
}

/// stats.ts `LINK_EVERY_MS`: how often the link's ping is read.
pub const LINK_EVERY: std::time::Duration = std::time::Duration::from_secs(2);
/// A ping read that takes longer says none (session.ts `LINK_STALL_MS` takes the stats away after 5 s; here the read
/// runs inside the call's loop, so it is bounded under one read interval and never holds the loop a tick long).
const LINK_STALL: std::time::Duration = std::time::Duration::from_millis(1_500);

/// What a share asks for.
///
/// The share commands name the call they were made for (the UI's `call_id` while the call is `In`): the session keeps
/// a start that reaches it before it has taken up that call's media link, and runs it once it has; one for another call
/// never carries into this one (`Pending`). A stop is never kept or dropped: it applies at once to whatever share runs,
/// and cancels every kept start of its kind.
///
/// A start carries the ticket it took at its press (`Stops`): the stream stops itself at the press of its stop, so the
/// stop's command only does what is left of it (the slot, the sound's books).
pub enum Command {
    #[cfg(feature = "share")]
    /// A camera share starts or stops, or the screen share stops (a screen share starts with [`Command::ShareScreen`]).
    /// A start names its call; a stop may name none (it applies whatever call runs), and has no ticket.
    Share(
        ShareKind,
        bool,
        ShareOptions,
        Option<[u8; 16]>,
        Option<StopTicket>,
    ),
    #[cfg(feature = "share")]
    /// A screen share starts, together with its sound, in one command (Task 44 fix round 4), so no order of the loop's
    /// arms can see the start without it.
    ShareScreen {
        /// The call the share was started in.
        call: [u8; 16],
        /// The source the person chose in the picker; `None`: the system's own dialog chooses.
        source: Option<DesktopSource>,
        options: ShareOptions,
        /// The UI's token of this start, which the window's sound ([`Command::WindowSound`]) names.
        token: u64,
        /// The sound section's state when the share started: the person's choice, or `Unset` (the window's own
        /// application, once found).
        sound: ShareSound,
        ticket: StopTicket,
        /// The ticket of `sound`, which "No sound" stops without the share.
        sound_ticket: StopTicket,
    },
    #[cfg(feature = "share")]
    /// The application the shared window of the start `u64` plays, once found. It only ever reaches the share that start
    /// brought up, and never one whose sound the person chose.
    WindowSound(u64, Option<AppSound>),
    #[cfg(feature = "share")]
    /// The stream quality changed while sharing in the call `[u8; 16]`: the running screen share goes on at it (the same
    /// source).
    Quality(ShareOptions, [u8; 16]),
    #[cfg(feature = "share")]
    /// The person's own choice in the call it names: the running screen share carries the sound of this application from
    /// now on (`None`: no sound, a stop, which may name no call), and so does a share still opening.
    AppAudio(Option<AppSound>, Option<[u8; 16]>),
    /// The window's call ended (the person left, or was taken out): no start kept from before runs any more, not even in
    /// a rejoin of the same call id.
    Forget,
    /// The connection statistics opened (`true`) or closed: while open, the call's loop reads them once a second
    /// ([`crate::conn::CONN_EVERY`]) beside the dock's 2 s read, into [`CallSession::conn_snapshot`]. Names no call: it
    /// holds across a rejoin until it closes or the window's call ends ([`Command::Forget`]).
    ConnStats(bool),
    #[cfg(feature = "sounds")]
    /// The soundboard's player (soundboard Task 9): runs at once in the call that runs, through its [`SoundArm`].
    /// Never kept: one that reaches the session outside a call is dropped, so a play answered after a leave starts
    /// nothing, in this call or the next.
    Sound(SoundCommand),
}

/// An application's sound for the screen share, and the ticket of the press that asked for it.
#[cfg(feature = "share")]
pub type AppSound = (dilla_media::app_audio::AppSource, StopTicket);

/// What the soundboard's player asks of the call's speaker mix ([`Command::Sound`]). Each sound is a source of the
/// call's own `PlayoutSink`, so it goes out through the output stream the call already has and never reaches the call
/// as media (see [`SoundArm`]).
#[cfg(feature = "sounds")]
#[derive(Clone, Debug)]
pub enum SoundCommand {
    /// Plays `samples` (48 kHz mono) as `source`, replacing what that source plays.
    Play { source: String, samples: Arc<[i16]> },
    /// Stops `source` at once.
    Stop { source: String },
    /// Stops every sound at once.
    StopAll,
    /// The soundboard slider: every sound plays at this gain (0.0 to 1.0).
    Gain(f32),
}

/// How often the call's loop feeds the playing sounds.
#[cfg(feature = "sounds")]
pub const SOUND_TICK: std::time::Duration = std::time::Duration::from_millis(10);

/// The devices whose user plays a sound in this device's call at `now` (spec § 6: the speaking ring is driven from the
/// accepted play for the clip's length, not from a level), and when the first of those sounds ends.
#[cfg(feature = "sounds")]
pub fn sound_ring(s: &AppState, now: Instant) -> (BTreeSet<DeviceId>, Option<Instant>) {
    let mut ring = BTreeSet::new();
    let mut next: Option<Instant> = None;
    let Some(channel) = s.voice.call.channel else {
        return (ring, next);
    };
    let participants = s.voice.participants(channel);
    for (user, playing) in &s.soundboard.playing {
        let end = playing.started + playing.duration;
        if now >= end {
            continue;
        }
        let devices: Vec<DeviceId> = participants
            .iter()
            .filter(|p| p.user_id == *user)
            .map(|p| p.device_id)
            .collect();
        if devices.is_empty() {
            continue;
        }
        ring.extend(devices);
        next = Some(next.map_or(end, |n| n.min(end)));
    }
    (ring, next)
}

/// [`speaking_set`] with the devices whose sound is playing (`sound_ring`) lit as well, this device's own included.
pub fn speaking_with_sounds(
    remote: &BTreeSet<String>,
    own: Option<DeviceId>,
    own_on: bool,
    sounds: &BTreeSet<DeviceId>,
) -> BTreeSet<DeviceId> {
    let mut set = speaking_set(remote, own, own_on);
    set.extend(sounds.iter().copied());
    set
}

/// Which of the kept commands a newer one replaces ([`Pending`]).
#[cfg(feature = "share")]
#[derive(Clone, Copy, PartialEq, Eq)]
enum Slot {
    Screen,
    Camera,
    Quality,
    AppAudio,
    /// The window's sound of the start `u64`.
    WindowSound(u64),
}

#[cfg(feature = "share")]
impl Command {
    /// The call the command was made for; `None` for the window's sound (it names its start by token instead), for a
    /// stop that names no call, and for [`Command::Forget`].
    fn call(&self) -> Option<[u8; 16]> {
        match self {
            Command::Share(_, _, _, call, _) | Command::AppAudio(_, call) => *call,
            Command::ShareScreen { call, .. } | Command::Quality(_, call) => Some(*call),
            Command::WindowSound(..) | Command::Forget | Command::ConnStats(_) => None,
            #[cfg(feature = "sounds")]
            Command::Sound(_) => None,
        }
    }

    /// A share or its sound switched off: never kept, never dropped, run at once in whatever call runs.
    fn is_stop(&self) -> bool {
        matches!(
            self,
            Command::Share(_, false, ..) | Command::AppAudio(None, _)
        )
    }

    /// `None` for [`Command::Forget`], which is never kept.
    fn slot(&self) -> Option<Slot> {
        Some(match self {
            Command::Share(ShareKind::Screen, ..) | Command::ShareScreen { .. } => Slot::Screen,
            Command::Share(ShareKind::Camera, ..) => Slot::Camera,
            Command::Quality(..) => Slot::Quality,
            Command::AppAudio(..) => Slot::AppAudio,
            Command::WindowSound(token, _) => Slot::WindowSound(*token),
            Command::Forget | Command::ConnStats(_) => return None,
            #[cfg(feature = "sounds")]
            Command::Sound(_) => return None,
        })
    }
}

/// When the call loop's share-quality glue runs (wire 10, review M5): on the first pass, and whenever the client's
/// state is a new snapshot or a badge moved (the own share's height or setting among them); never per frame.
#[cfg(feature = "share")]
#[derive(Default)]
struct QualityGlue {
    /// The snapshot and the badge counter the glue last ran at.
    seen: Option<(Arc<AppState>, u64)>,
}

#[cfg(feature = "share")]
impl QualityGlue {
    fn due(&mut self, state: &Arc<AppState>, badges: u64) -> bool {
        if self
            .seen
            .as_ref()
            .is_some_and(|(s, b)| Arc::ptr_eq(s, state) && *b == badges)
        {
            return false;
        }
        self.seen = Some((state.clone(), badges));
        true
    }
}

/// The share commands that reached the session while it was not in their call: before it took up the call's media
/// link (the client reports the call `In` first, and a move's old room may still be closing), or during the call a move
/// left. Only the newest start of each kind is kept (one screen start, one camera, one quality, one sound choice), in
/// the order they came; a window's sound only while the start it names is kept. A stop is never kept: it cancels the
/// kept start of its kind (whatever call that names). A call's media takes those made for it ([`Pending::take_for`]) and
/// the rest are dropped, so a press for one call never carries into another; the window's call ending
/// ([`Command::Forget`]) and a new link ([`Pending::retain_current`]) drop them too.
#[derive(Default)]
struct Pending {
    /// The share commands kept for a call.
    #[cfg(feature = "share")]
    kept: Vec<Command>,
    conn: ConnOpen,
}

/// Whether the connection statistics are open ([`Command::ConnStats`]): kept apart from the share commands, for the
/// session's life, so a call's loop that starts after the opening (the media link came late, or a rejoin) reads them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ConnOpen(bool);

impl Pending {
    /// Keeps `command` (a newer one of its kind replaces the older). A stop only cancels the kept start of its kind,
    /// [`Command::Forget`] cancels everything, and a window's sound whose start is not kept is dropped.
    fn keep(&mut self, command: Command) {
        match command {
            Command::Forget => {
                #[cfg(feature = "share")]
                self.kept.clear();
                self.conn = ConnOpen(false);
            }
            Command::ConnStats(open) => self.conn = ConnOpen(open),
            // A sound outside its call is dropped (it never carries into a later one).
            #[cfg(feature = "sounds")]
            Command::Sound(_) => {}
            #[cfg(feature = "share")]
            Command::WindowSound(token, _) if !self.starts(token) => {}
            #[cfg(feature = "share")]
            command => {
                self.cancel(&command);
                if !command.is_stop() {
                    self.kept.push(command);
                }
            }
        }
    }

    #[cfg(feature = "share")]
    /// Drops the kept command of `command`'s kind; for the screen also the window's sound of the start it replaces
    /// (a newer start keeps its own).
    fn cancel(&mut self, command: &Command) {
        let slot = command.slot();
        self.kept.retain(|c| c.slot() != slot);
        if slot == Some(Slot::Screen) {
            let token = match command {
                Command::ShareScreen { token, .. } => Some(*token),
                _ => None,
            };
            self.kept
                .retain(|c| !matches!(c, Command::WindowSound(t, _) if Some(*t) != token));
        }
    }

    #[cfg(feature = "share")]
    /// The link changed: only the commands for its call stay kept (none while there is no link).
    fn retain_current(&mut self, call: Option<[u8; 16]>) {
        match call {
            Some(call) => self.kept = self.take_for(call),
            None => self.kept.clear(),
        }
    }

    #[cfg(feature = "share")]
    /// Whether the kept screen start is the one `token` names.
    fn starts(&self, token: u64) -> bool {
        self.kept
            .iter()
            .any(|c| matches!(c, Command::ShareScreen { token: t, .. } if *t == token))
    }

    #[cfg(feature = "share")]
    /// Whether the loop of the call `call` leaves `command` for another call: it was made for another call, or it is the
    /// window's sound of a start kept for one.
    fn wants(&self, command: &Command, call: [u8; 16]) -> bool {
        match command {
            Command::WindowSound(token, _) => self.starts(*token),
            c => c.call() != Some(call),
        }
    }

    #[cfg(feature = "share")]
    /// The kept commands made for `call`, in order; every other one is dropped.
    ///
    /// Residual carry-over: a start pressed in a call, the person's leave and a rejoin of the same call id (its room had
    /// not finished) all while this session's task never ran and the window's sync never saw the call end
    /// ([`Command::Forget`]) still runs in the rejoin, since it names that same id.
    fn take_for(&mut self, call: [u8; 16]) -> Vec<Command> {
        let mut kept: Vec<Command> = Vec::new();
        for c in std::mem::take(&mut self.kept) {
            let ours = match &c {
                Command::WindowSound(token, _) => kept
                    .iter()
                    .any(|k| matches!(k, Command::ShareScreen { token: t, .. } if t == token)),
                c => c.call() == Some(call),
            };
            if ours {
                kept.push(c);
            }
        }
        kept
    }

    #[cfg(feature = "share")]
    /// Drops the commands kept for `call` (its media ended: nothing more runs in it).
    fn forget(&mut self, call: [u8; 16]) {
        let starts: Vec<u64> = self
            .kept
            .iter()
            .filter_map(|c| match c {
                Command::ShareScreen { call: c, token, .. } if *c == call => Some(*token),
                _ => None,
            })
            .collect();
        self.kept.retain(|c| match c {
            Command::WindowSound(t, _) => !starts.contains(t),
            c => c.call() != Some(call),
        });
    }
}

/// The link's ping read (session.ts `linkTick`), polled beside the call loop's other arms rather than awaited in one, so
/// a stalled read never holds up a leave, the room's end or a command: one read in flight at a time, answering none
/// once [`LINK_STALL`] has passed.
struct PingRead<'a, T = u32> {
    read: Option<std::pin::Pin<Box<dyn std::future::Future<Output = Option<T>> + Send + 'a>>>,
    /// How long a read may take before it says none: [`LINK_STALL`] for the dock's read.
    stall: std::time::Duration,
}

impl<T> Default for PingRead<'_, T> {
    fn default() -> Self {
        Self::stalling(LINK_STALL)
    }
}

impl<T> PingRead<'_, T> {
    /// A read that says none once `stall` has passed (the statistics' 1 s read: [`crate::conn::CONN_STALL`]).
    fn stalling(stall: std::time::Duration) -> Self {
        Self { read: None, stall }
    }
}

impl<'a, T: Send + 'a> PingRead<'a, T> {
    /// A tick: starts a read unless one is still in flight.
    fn start(&mut self, read: impl std::future::Future<Output = Option<T>> + Send + 'a) {
        if self.read.is_none() {
            let stall = self.stall;
            self.read = Some(Box::pin(async move {
                tokio::time::timeout(stall, read).await.ok().flatten()
            }));
        }
    }

    /// The read's answer; pending while none is in flight. Cancel-safe: a read the loop's `select!` drops this for is
    /// kept and answers later.
    async fn answer(&mut self) -> Option<T> {
        let Some(read) = self.read.as_mut() else {
            return std::future::pending().await;
        };
        let ms = read.await;
        self.read = None;
        ms
    }
}

/// session.ts `RTT_STEP_MS`: a ping is reported to the instance again once it moved this much.
const RTT_STEP_MS: u32 = 5;

/// session.ts `publishRtt` / `reportRtt` (Signal task 8c): what of this device's ping goes to the instance, for the
/// others' per-person ping ([`Voice::report_rtt`]): a sample that moved by [`RTT_STEP_MS`] or more since the last one
/// stored, one report in flight at most; a refused report is not counted as sent, so the next sample tries again.
#[derive(Default)]
struct RttReport {
    sent: Option<u32>,
    busy: bool,
}

impl RttReport {
    /// The report to send for the sample `ms`, if any (clamped to what the instance takes); it is then in flight.
    fn want(&mut self, ms: u32) -> Option<u32> {
        let ms = ms.min(dilla_client::features::voice::RTT_MAX_MS);
        if self.busy
            || self
                .sent
                .is_some_and(|sent| sent.abs_diff(ms) < RTT_STEP_MS)
        {
            return None;
        }
        self.busy = true;
        Some(ms)
    }

    /// The report of `ms` answered: `stored` when the instance took it.
    fn answered(&mut self, ms: u32, stored: bool) {
        self.busy = false;
        if stored {
            self.sent = Some(ms);
        }
    }
}

fn lock_rtt(rtt: &Mutex<RttReport>) -> std::sync::MutexGuard<'_, RttReport> {
    rtt.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The running session (see the module docs). Dropping it leaves the call's media.
pub struct CallSession {
    /// The session's runtime and its loop ([`run`]); `Drop` hands both to a thread that lets the loop leave the call.
    running: Option<(tokio::runtime::Runtime, tokio::task::JoinHandle<()>)>,
    /// `None` once the session is dropping: the closed channel is what tells [`run`] the session is gone.
    commands: Option<mpsc::UnboundedSender<Command>>,
    /// Dropped with the session: [`in_call`]'s loop is cancelled at once (`Ctx::closed`).
    closing: Option<watch::Sender<()>>,
    /// Whether a call's media is live in the session: what the drop waits on.
    live: Arc<MediaLive>,
    /// The room closes of this session's dropped calls (`CallOptions::room_closes`): its end thread awaits them before
    /// the runtime shuts down.
    room_closes: dilla_media::RoomCloses,
    /// How long the drop waits ([`Platform::quit_wait`]).
    quit_wait: std::time::Duration,
    /// The current call's media is in its room ([`CallSession::media_joined`]).
    joined: Arc<std::sync::atomic::AtomicBool>,
    /// The current call joined without a device microphone ([`CallSession::listen_only`]).
    listening: Arc<std::sync::atomic::AtomicBool>,
    /// The current call's microphone follower is gone while the call runs ([`CallSession::mic_closed_for_good`]).
    mic_dead: Arc<std::sync::atomic::AtomicBool>,
    /// Test hook: the current call's media ([`CallSession::sending_epoch_for_test`]).
    #[cfg(feature = "test-hooks")]
    media_now: Arc<Mutex<Option<Arc<dilla_media::transform::CallMedia>>>>,
    /// Test hook: how many calls' media joined their room ([`CallSession::media_joins_for_test`]).
    #[cfg(feature = "test-hooks")]
    media_joins: Arc<std::sync::atomic::AtomicU64>,
    #[cfg(feature = "share")]
    videos: Arc<Mutex<RemoteVideos>>,
    /// What this device sends, for its own tiles ([`CallSession::local_videos`]).
    #[cfg(feature = "share")]
    local_videos: Arc<Mutex<LocalVideos>>,
    /// The devices (hex) whose screen share carries sound.
    #[cfg(feature = "share")]
    screen_sound: Arc<Mutex<BTreeSet<String>>>,
    /// The application the running screen share publishes the sound of ([`CallSession::app_sound`]).
    #[cfg(feature = "share")]
    app_sound: Arc<Mutex<Option<dilla_media::app_audio::AppSource>>>,
    /// The stops pressed so far: each press stops what was started before it, whatever the call's loop awaits.
    #[cfg(feature = "share")]
    stops: Stops,
    /// Where a stop shows at its press; `None` for a recording session.
    #[cfg(feature = "share")]
    voice: Option<Voice>,
    /// The connection statistics' latest snapshot ([`CallSession::conn_snapshot`]).
    conn: crate::conn::ConnSlot,
    /// Test hook: while it holds, [`run`] waits before it takes up a call's media link ([`CallSession::hold_pickup`]).
    #[cfg(feature = "test-hooks")]
    hold: watch::Sender<bool>,
    /// Tests (the `testing` feature): see [`CallSession::hold_microphone`].
    #[cfg(feature = "testing")]
    hold_mic: watch::Sender<dilla_media::room::PublishHold>,
    /// Test hook: the switch of the current call's microphone, or the last call's ([`CallSession::mic_muted`]).
    mic_switch: Arc<Mutex<Option<MuteSwitch>>>,
    /// Test hook: a recording session's commands, kept instead of run ([`CallSession::recording`]).
    #[cfg(feature = "test-hooks")]
    recorded: Option<Mutex<mpsc::UnboundedReceiver<Command>>>,
    /// Test hook ([`CallSession::panic_follower_for_test`]).
    #[cfg(feature = "test-hooks")]
    panic_follower: Arc<std::sync::atomic::AtomicBool>,
}

/// What a session is made of ([`CallSession::start`]): its platform, the audio host its calls open their devices on, and
/// with the features on, where its shares' sources and frames and its sounds come from.
pub struct Parts {
    pub platform: Platform,
    pub host: Arc<dyn AudioHost>,
    #[cfg(feature = "share")]
    pub share: ShareParts,
    /// The speaker mix's sounds of every call; `None`: none play.
    #[cfg(feature = "sounds")]
    pub sounds: Option<Arc<dyn CallSounds>>,
}

/// Where a session's shares come from and where their frames go.
#[cfg(feature = "share")]
pub struct ShareParts {
    pub sources: SourceFactory,
    /// The stage's frames: made once, on the session's runtime (it builds the images there).
    pub feed: Box<dyn FnOnce(tokio::runtime::Handle) -> Arc<dyn VideoFeed> + Send>,
}

impl Parts {
    /// A session of audio alone on `platform`: no share source ever opens, no frame goes anywhere, no sound plays in the
    /// call's speaker mix (what a build with the features off has anyway).
    pub fn audio(platform: Platform, host: Arc<dyn AudioHost>) -> Parts {
        Parts {
            platform,
            host,
            #[cfg(feature = "share")]
            share: ShareParts {
                sources: Arc::new(|_: &ShareRequest| {
                    Err(OpenError::Unavailable("no share sources here".to_owned()))
                }),
                feed: Box::new(|_| Arc::new(NoFeed)),
            },
            #[cfg(feature = "sounds")]
            sounds: None,
        }
    }
}

/// What a share asks its [`SourceFactory`] for.
#[cfg(feature = "share")]
pub struct ShareRequest {
    pub kind: ShareKind,
    pub options: ShareOptions,
    /// The screen or window the person chose in the picker; `None` for the camera, and for a screen under the system
    /// portal (Wayland), whose own dialog chooses.
    pub source: Option<DesktopSource>,
    /// Set when the selection is withdrawn (the share was switched off, the call or the window went away): an open that
    /// is still waiting gives up.
    pub cancel: Arc<AtomicBool>,
}

#[cfg(feature = "share")]
impl ShareRequest {
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }
}

/// Where share sources come from: called off the call's loop (it may wait for the portal's dialog or a camera), with
/// the request; an error is a selection that gives no source (cancelled or unavailable), which publishes nothing.
#[cfg(feature = "share")]
pub type SourceFactory =
    Arc<dyn Fn(&ShareRequest) -> Result<Box<dyn CaptureSource>, OpenError> + Send + Sync>;

/// The moving test pattern at the asked size, at most 720p (it is drawn on the CPU).
#[cfg(feature = "share")]
pub fn test_pattern(kind: ShareKind, options: ShareOptions) -> Box<dyn CaptureSource> {
    let (w, h) = match kind {
        ShareKind::Camera => (640, 360),
        ShareKind::Screen => options
            .resolution
            .frame()
            .map_or((1280, 720), |(w, h)| (w.min(1280), h.min(720))),
    };
    let fps = if kind == ShareKind::Screen {
        options.fps.min(30)
    } else {
        15
    };
    Box::new(dilla_media::TestPattern::new(kind, w, h, fps))
}

/// What the screen share's sound is, and who chose it (Task 44, D21). It belongs to one share (Jonas 2026-11-25): every
/// share starts `Unset`, so a window brings its own application's sound, and a choice in the live panel holds until that
/// share (or the call) ends. Share flow (2026-12-16): the share dialog's sound pills choose before a share; a window's
/// default is its own (`Unset`, then `Window` once found), anything else is the person's (`Person`): a screen's
/// default No sound, "All apps" (`AppSource::all_but_own`) or an application, and the system-picks form's choice.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg(feature = "share")]
pub enum ShareSound {
    /// Nothing chosen: a shared window brings its application's sound.
    #[default]
    Unset,
    /// The person's choice in the live panel's sound row for this share: an application, or switched off (`None`). The
    /// window's lookup landing late never replaces it.
    Person(Option<dilla_media::app_audio::AppSource>),
    /// What the shared window brings by itself: its application, found by the lookup. It goes when that share ends or
    /// another share starts.
    Window(dilla_media::app_audio::AppSource),
}

#[cfg(feature = "share")]
impl ShareSound {
    /// The application whose sound the share carries, whoever chose it.
    pub fn app(&self) -> Option<&dilla_media::app_audio::AppSource> {
        match self {
            ShareSound::Unset | ShareSound::Person(None) => None,
            ShareSound::Person(Some(app)) | ShareSound::Window(app) => Some(app),
        }
    }

    /// A share starts: from nothing, whatever the last one carried.
    pub fn on_share(self) -> ShareSound {
        ShareSound::Unset
    }

    /// The window's application was looked up for the current share: `Unset` and `Some(a)` become `Window(a)`;
    /// everything else is kept (`None`: no owner, or it is not playing).
    pub fn found(self, app: Option<dilla_media::app_audio::AppSource>) -> ShareSound {
        match (self, app) {
            (ShareSound::Unset, Some(app)) => ShareSound::Window(app),
            (other, _) => other,
        }
    }

    /// The share (or the call) ended: nothing is remembered for the next share.
    pub fn ended(self) -> ShareSound {
        ShareSound::Unset
    }
}

/// A screen share's quality: its frame height and its frame rate (`1080p60`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg(feature = "share")]
pub struct ShareQuality {
    pub height: u16,
    pub fps: u8,
}

#[cfg(feature = "share")]
impl ShareQuality {
    /// The quality `options` chose: its resolution's height ("Source": `source_height`, the sent frame's own height,
    /// `None` while no frame was sent) and its rate.
    pub fn of_options(options: ShareOptions, source_height: Option<u32>) -> Option<Self> {
        let height = match options.resolution.frame() {
            Some((_, h)) => h,
            None => source_height?,
        };
        Some(Self {
            height: u16::try_from(height).unwrap_or(u16::MAX),
            fps: u8::try_from(options.fps).unwrap_or(u8::MAX),
        })
    }
}

/// Where the call's video frames go (the desktop's stage feed, which builds the images its tiles draw): the remote
/// streams' newest frames, this device's own, and the share quality the tiles' badges say.
#[cfg(feature = "share")]
pub trait VideoFeed: Send + Sync {
    /// Every remote video stream's newest frame, as the call reports them.
    fn set_remote(&self, next: &RemoteVideos);
    /// What this device sends now, for its own tiles.
    fn set_local(&self, next: &LocalVideos);
    /// The call ended: no frame of it stays.
    fn clear(&self);
    /// A counter that moves whenever a tile's badge did (the own share's height or setting among them).
    fn badge_seq(&self) -> u64;
    /// The sharers' chosen qualities as the state has them.
    fn follow_settings(
        &self,
        settings: &std::collections::BTreeMap<DeviceId, dilla_client::state::voice::ReceivedShare>,
    );
    /// The quality this device's own screen share is published at, if it shares one.
    fn own_published(&self) -> Option<ShareQuality>;
}

/// A feed that keeps nothing ([`Parts::audio`]).
#[cfg(feature = "share")]
struct NoFeed;

#[cfg(feature = "share")]
impl VideoFeed for NoFeed {
    fn set_remote(&self, _: &RemoteVideos) {}
    fn set_local(&self, _: &LocalVideos) {}
    fn clear(&self) {}
    fn badge_seq(&self) -> u64 {
        0
    }
    fn follow_settings(
        &self,
        _: &std::collections::BTreeMap<DeviceId, dilla_client::state::voice::ReceivedShare>,
    ) {
    }
    fn own_published(&self) -> Option<ShareQuality> {
        None
    }
}

/// What plays in each call's own speaker mix (the desktop's soundboard feeder and its About theme): never a device of
/// its own and never call media, so a sound is never sent.
#[cfg(feature = "sounds")]
pub trait CallSounds: Send + Sync {
    /// The changes of the app's loop (the About theme), watched from before [`CallSounds::feeder`] takes up the one
    /// playing now.
    fn theme(&self) -> Box<dyn ThemeWatch>;
    /// The feeder of one call's speaker mix `sink` (`None`: the call plays nothing), which plays the app's loop from now
    /// on; `None`: no sound plays in this call.
    fn feeder(&self, sink: Option<dilla_media::playout::PlayoutSink>) -> Option<Box<dyn SoundArm>>;
}

/// One call's feeder ([`CallSounds::feeder`]), fed from the call's loop; dropped with the call, every sound stops.
#[cfg(feature = "sounds")]
pub trait SoundArm: Send {
    /// Runs one of the soundboard player's commands at `now`.
    fn apply(&mut self, command: SoundCommand, now: Instant);
    /// Queues what is due of every sound, and of the theme, at `now`.
    fn feed(&mut self, now: Instant);
    /// No sound plays, and no theme plays or waits for a slot: the loop's tick rests.
    fn is_idle(&self) -> bool;
    /// The app's loop changed ([`ThemeWatch`]): the feeder takes up the one playing now.
    fn offer_theme(&mut self);
}

/// The app's loop's changes ([`CallSounds::theme`]).
#[cfg(feature = "sounds")]
pub trait ThemeWatch: Send {
    /// Resolves at the next change (`false`: none can come any more).
    fn changed(&mut self)
    -> std::pin::Pin<Box<dyn std::future::Future<Output = bool> + Send + '_>>;
}

/// Each remote device's playout gains in the call, `(device hex, stream)` to gain: its person's volume (or their
/// stream's) times the output volume of Settings -> Voice (call/volume.ts `gainOf`; deafen is the speaker's own
/// silence). The own devices are not played.
pub fn gains(v: &VoiceValues, s: &AppState) -> std::collections::BTreeMap<(String, bool), f32> {
    let Some(channel) = s.voice.call.channel else {
        return std::collections::BTreeMap::new();
    };
    let state = GainState {
        deafened: false,
        paused: false,
        output: Some(v.output_volume),
    };
    let mut out = std::collections::BTreeMap::new();
    for p in s.voice.participants(channel).iter().filter(|p| !p.own) {
        let user = hex(&p.user_id.0);
        let device = hex(&p.device_id.0);
        out.insert((device.clone(), false), gain_of(&user, &v.volumes, &state));
        out.insert((device, true), gain_of(&user, &v.stream_volumes, &state));
    }
    out
}

impl CallSession {
    /// Starts the session of `client`'s calls from `parts`: on a runtime of its own, it follows the client's media link
    /// from now on (`run`).
    pub fn start(client: &Client, parts: Parts) -> std::io::Result<CallSession> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("dilla-call")
            .enable_all()
            .build()?;
        let (commands, rx) = mpsc::unbounded_channel();
        let live = Arc::new(MediaLive::default());
        let room_closes = dilla_media::RoomCloses::default();
        let (closing, closed) = watch::channel(());
        #[cfg(feature = "share")]
        let videos = Arc::new(Mutex::new(RemoteVideos::new()));
        #[cfg(feature = "share")]
        let local_videos = Arc::new(Mutex::new(LocalVideos::new()));
        #[cfg(feature = "share")]
        let feed = (parts.share.feed)(runtime.handle().clone());
        #[cfg(feature = "share")]
        let screen_sound = Arc::new(Mutex::new(BTreeSet::new()));
        #[cfg(feature = "share")]
        let app_sound = Arc::new(Mutex::new(None));
        let health = Arc::new(Mutex::new(crate::conn::LinkHealth::default()));
        let conn = crate::conn::ConnSlot::default();
        #[cfg(feature = "test-hooks")]
        let (hold, held) = watch::channel(false);
        #[cfg(feature = "testing")]
        let hold_mic = watch::Sender::new(dilla_media::room::PublishHold::Off);
        let mic_switch = Arc::new(Mutex::new(None));
        #[cfg(feature = "test-hooks")]
        let panic_follower = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let quit_wait = parts.platform.quit_wait;
        let joined = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let listening = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mic_dead = Arc::new(std::sync::atomic::AtomicBool::new(false));
        #[cfg(feature = "test-hooks")]
        let media_now = Arc::new(Mutex::new(None));
        #[cfg(feature = "test-hooks")]
        let media_joins = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let ctx = Ctx {
            joined: joined.clone(),
            listening: listening.clone(),
            mic_dead: mic_dead.clone(),
            #[cfg(feature = "test-hooks")]
            media_now: media_now.clone(),
            #[cfg(feature = "test-hooks")]
            media_joins: media_joins.clone(),
            voice: client.voice(),
            states: client.state(),
            prefs: client.prefs(),
            platform: parts.platform,
            health,
            conn: conn.clone(),
            host: parts.host,
            live: live.clone(),
            room_closes: room_closes.clone(),
            closed,
            speaking_sent: Mutex::new(None),
            #[cfg(feature = "share")]
            videos: videos.clone(),
            #[cfg(feature = "share")]
            local_videos: local_videos.clone(),
            #[cfg(feature = "share")]
            feed,
            #[cfg(feature = "share")]
            screen_sound: screen_sound.clone(),
            #[cfg(feature = "share")]
            app_sound: app_sound.clone(),
            #[cfg(feature = "share")]
            starts: Mutex::default(),
            #[cfg(feature = "share")]
            sources: parts.share.sources,
            #[cfg(feature = "sounds")]
            sounds: parts.sounds,
            #[cfg(feature = "test-hooks")]
            held,
            #[cfg(feature = "testing")]
            hold_mic: hold_mic.clone(),
            mic_switch: mic_switch.clone(),
            #[cfg(feature = "test-hooks")]
            panic_follower: panic_follower.clone(),
        };
        let task = runtime.spawn(run(ctx, rx));
        Ok(CallSession {
            running: Some((runtime, task)),
            commands: Some(commands),
            closing: Some(closing),
            live,
            room_closes,
            quit_wait,
            joined,
            listening,
            mic_dead,
            #[cfg(feature = "test-hooks")]
            media_now,
            #[cfg(feature = "test-hooks")]
            media_joins,
            #[cfg(feature = "share")]
            videos,
            #[cfg(feature = "share")]
            local_videos,
            #[cfg(feature = "share")]
            screen_sound,
            #[cfg(feature = "share")]
            app_sound,
            #[cfg(feature = "share")]
            stops: Stops::default(),
            #[cfg(feature = "share")]
            voice: Some(client.voice()),
            conn,
            #[cfg(feature = "test-hooks")]
            hold,
            #[cfg(feature = "testing")]
            hold_mic,
            mic_switch,
            #[cfg(feature = "test-hooks")]
            recorded: None,
            #[cfg(feature = "test-hooks")]
            panic_follower,
        })
    }

    /// Test hook: a session with no runtime and no call that keeps every command it is sent, so a test sees what the UI
    /// asked of its media ([`CallSession::sent`]) without a server.
    #[cfg(feature = "test-hooks")]
    pub fn recording() -> CallSession {
        let (commands, rx) = mpsc::unbounded_channel();
        let (hold, _) = watch::channel(false);
        CallSession {
            running: None,
            commands: Some(commands),
            closing: None,
            live: Arc::new(MediaLive::default()),
            room_closes: dilla_media::RoomCloses::default(),
            quit_wait: std::time::Duration::ZERO,
            joined: Arc::default(),
            listening: Arc::default(),
            mic_dead: Arc::default(),
            media_now: Arc::default(),
            media_joins: Arc::default(),
            #[cfg(feature = "share")]
            videos: Arc::new(Mutex::new(RemoteVideos::new())),
            #[cfg(feature = "share")]
            local_videos: Arc::new(Mutex::new(LocalVideos::new())),
            #[cfg(feature = "share")]
            screen_sound: Arc::new(Mutex::new(BTreeSet::new())),
            #[cfg(feature = "share")]
            app_sound: Arc::new(Mutex::new(None)),
            #[cfg(feature = "share")]
            stops: Stops::default(),
            #[cfg(feature = "share")]
            voice: None,
            conn: crate::conn::ConnSlot::default(),
            hold,
            #[cfg(feature = "testing")]
            hold_mic: watch::Sender::new(dilla_media::room::PublishHold::Off),
            mic_switch: Arc::new(Mutex::new(None)),
            recorded: Some(Mutex::new(rx)),
            panic_follower: Arc::default(),
        }
    }

    /// Test hook: the screen share starts a recording session was sent since the last call, in order: whether each names
    /// a source (`false`: the system's dialog chooses) and the sound it starts with.
    #[cfg(all(feature = "test-hooks", feature = "share"))]
    pub fn screen_starts(&self) -> Vec<(bool, ShareSound)> {
        let Some(rx) = &self.recorded else {
            return Vec::new();
        };
        let mut rx = rx.lock().unwrap_or_else(|p| p.into_inner());
        let mut starts = Vec::new();
        while let Ok(command) = rx.try_recv() {
            if let Command::ShareScreen { source, sound, .. } = command {
                starts.push((source.is_some(), sound));
            }
        }
        starts
    }

    /// Test hook: every command a recording session was sent since the last look (or [`CallSession::screen_starts`]),
    /// in order.
    #[cfg(feature = "test-hooks")]
    pub fn sent(&self) -> Vec<Command> {
        let Some(rx) = &self.recorded else {
            return Vec::new();
        };
        let mut rx = rx.lock().unwrap_or_else(|p| p.into_inner());
        std::iter::from_fn(|| rx.try_recv().ok()).collect()
    }

    /// The window's call ended: no share start kept from before runs any more ([`Command::Forget`]).
    pub fn forget_kept(&self) {
        self.send(Command::Forget);
    }

    /// Test hook: while `hold` is set, the session waits before it takes up a call's media link, as a busy or starved
    /// session does (the client already reports the call `In` meanwhile).
    #[cfg(feature = "test-hooks")]
    pub fn hold_pickup(&self, hold: bool) {
        self.hold.send_replace(hold);
    }

    /// Tests (the `testing` feature): while `hold` is set, a join waits in the call's room before it publishes the
    /// microphone: the others see this device there, and its media has not started.
    #[cfg(feature = "testing")]
    pub fn hold_microphone(&self, hold: bool) {
        use dilla_media::room::PublishHold;
        self.hold_mic.send_replace(if hold {
            PublishHold::On
        } else {
            PublishHold::Off
        });
    }

    /// Tests (the `testing` feature): whether a join waits at [`CallSession::hold_microphone`].
    #[cfg(feature = "testing")]
    pub fn microphone_waits(&self) -> bool {
        *self.hold_mic.borrow() == dilla_media::room::PublishHold::Reached
    }

    /// Test hook: whether the call's microphone is muted at the audio path (what its feeder obeys), not what the state
    /// says. After a call it is that call's; `None` before the first.
    #[cfg(feature = "test-hooks")]
    pub fn mic_muted(&self) -> Option<bool> {
        self.mic_switch().map(|s| s.is_muted())
    }

    /// Test hook: the switch [`mic_muted`](CallSession::mic_muted) reads, for a test that watches it past its call.
    #[cfg(feature = "test-hooks")]
    pub fn mic_switch(&self) -> Option<MuteSwitch> {
        self.mic_switch
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// Test hook: the current call's microphone follower panics at its next change (the phones' gate G7): what it
    /// applies as it ends closes the microphone, and nothing opens it again in that call.
    #[cfg(feature = "test-hooks")]
    pub fn panic_follower_for_test(&self) {
        self.panic_follower.store(true, Ordering::Release);
    }

    /// Test hook: as [`mic_muted`](CallSession::mic_muted), whether the call's speaker is deafened.
    #[cfg(feature = "test-hooks")]
    pub fn speaker_deafened(&self) -> Option<bool> {
        self.mic_switch().map(|s| s.is_deafened())
    }

    fn send(&self, command: Command) {
        if let Some(commands) = &self.commands {
            let _ = commands.send(command);
        }
    }

    /// Where the soundboard's player sends its [`SoundCommand`]s ([`SoundSender`]); `None` once the session is dropping.
    #[cfg(feature = "sounds")]
    pub fn sound_sender(&self) -> Option<SoundSender> {
        self.commands.clone().map(SoundSender)
    }

    /// Runs `task` on the session's runtime (the soundboard's player follows the client's sound events there); `None`
    /// for a session without one (a recording session in tests). The task ends with the runtime at the latest.
    pub fn spawn(
        &self,
        task: impl std::future::Future<Output = ()> + Send + 'static,
    ) -> Option<tokio::task::JoinHandle<()>> {
        self.running
            .as_ref()
            .map(|(runtime, _)| runtime.spawn(task))
    }

    /// Starts or stops the camera, or stops the screen share ([`CallSession::share_screen`] starts one). A start runs in
    /// the call `call` (one the session has not taken up yet runs once it has; a start with no call never runs). A stop
    /// takes effect here and now, on what runs and on what is still starting, and shows as off.
    #[cfg(feature = "share")]
    pub fn share(&self, kind: ShareKind, on: bool, options: ShareOptions, call: Option<[u8; 16]>) {
        let stream = match kind {
            ShareKind::Camera => Stream::Camera,
            ShareKind::Screen => Stream::Screen,
        };
        if !on {
            self.stops.press(stream);
            if kind == ShareKind::Screen {
                self.stop_app_sound();
            }
            if let Some(voice) = &self.voice {
                voice.share_stopped(kind == ShareKind::Screen);
            }
        }
        let ticket = on.then(|| self.stops.ticket(stream));
        self.send(Command::Share(kind, on, options, call, ticket));
    }

    /// The application's sound started before now stops, and the sound row says so.
    #[cfg(feature = "share")]
    fn stop_app_sound(&self) {
        self.stops.press(Stream::AppSound);
        *self.app_sound.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }

    /// Starts a screen share of `source` (`None`: the system's own dialog chooses) with the sound section's state
    /// `sound`, in the call `call`. `token` names this start for [`CallSession::window_sound`].
    #[cfg(feature = "share")]
    pub fn share_screen(
        &self,
        source: Option<DesktopSource>,
        options: ShareOptions,
        token: u64,
        sound: ShareSound,
        call: [u8; 16],
    ) {
        self.send(Command::ShareScreen {
            call,
            source,
            options,
            token,
            sound,
            ticket: self.stops.ticket(Stream::Screen),
            sound_ticket: self.stops.ticket(Stream::AppSound),
        });
    }

    /// The application the shared window of the start `token` plays. While that start is opening it waits for it; once
    /// the start is up it plays at once; a start that failed or was replaced drops it, and so does the person's own
    /// choice.
    #[cfg(feature = "share")]
    pub fn window_sound(&self, token: u64, app: Option<dilla_media::app_audio::AppSource>) {
        let app = app.map(|app| (app, self.stops.ticket(Stream::AppSound)));
        self.send(Command::WindowSound(token, app));
    }

    /// The application whose sound the running screen share publishes now (what the share menu's sound row shows).
    #[cfg(feature = "share")]
    pub fn app_sound(&self) -> Option<dilla_media::app_audio::AppSource> {
        self.app_sound
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// The person's choice: shares the sound of `source` with the running screen share (`None`: no sound), and with a
    /// screen share still opening once it is up. The sound there was stops here and now.
    #[cfg(feature = "share")]
    pub fn app_audio(
        &self,
        source: Option<dilla_media::app_audio::AppSource>,
        call: Option<[u8; 16]>,
    ) {
        self.stop_app_sound();
        let source = source.map(|app| (app, self.stops.ticket(Stream::AppSound)));
        self.send(Command::AppAudio(source, call));
    }

    /// Applies a new stream quality to the running screen share of the call `call`.
    #[cfg(feature = "share")]
    pub fn quality(&self, options: ShareOptions, call: [u8; 16]) {
        self.send(Command::Quality(options, call));
    }

    /// The devices (hex) whose screen share carries sound: a remote screen without it shows the "no sound" mark.
    #[cfg(feature = "share")]
    pub fn screen_sound(&self) -> BTreeSet<String> {
        self.screen_sound
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// Whether this session's call media is live: from the start of a join (the process's media router may be this
    /// session's from then on) until the call's media ended or its join was dropped (the router is free again). A join
    /// in another window waits for it to clear (the desktop's `after_leaving_other_calls`): the router takes one call per
    /// process, so a join whose media starts before it clears fails with `E_CALL_BUSY`.
    pub fn media_live(&self) -> bool {
        self.live.is_live()
    }

    /// Whether the current call's media has joined its room: from the join's answer until its end (a phone's
    /// `voiceJoin` answers then).
    pub fn media_joined(&self) -> bool {
        self.joined.load(Ordering::Acquire)
    }

    /// Whether the current call's microphone follower is gone while the call runs (a panic): its microphone and speaker
    /// stay closed for the rest of the call, and the others are told so.
    pub fn mic_closed_for_good(&self) -> bool {
        self.mic_dead.load(Ordering::Acquire)
    }

    /// The flag behind [`CallSession::mic_closed_for_good`], to read without the session: set and cleared under the
    /// platform's telling lock ([`Platform::telling`]).
    pub fn mic_dead_flag(&self) -> Arc<std::sync::atomic::AtomicBool> {
        self.mic_dead.clone()
    }

    /// Test hook: how many calls' media have joined their room in this session.
    #[cfg(feature = "test-hooks")]
    pub fn media_joins_for_test(&self) -> u64 {
        self.media_joins.load(Ordering::Acquire)
    }

    /// Test hook: the epoch the current call's media seals under (`None`: it holds no sending key, or no call).
    #[cfg(feature = "test-hooks")]
    pub fn sending_epoch_for_test(&self) -> Option<u64> {
        self.media_now
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .and_then(|m| m.sending_epoch())
    }

    /// Whether the current call's media is in its room with no device microphone (listen-only: not allowed, denied by
    /// the OS, or none could open): no input stream is open for it. What a phone draws as its microphone off.
    pub fn listen_only(&self) -> bool {
        self.joined.load(Ordering::Acquire) && self.listening.load(Ordering::Acquire)
    }

    /// Whether this session's call media is live, or its left call's room is still closing (for [`ROOM_CLOSE_WAIT`] at
    /// most). This window's own next join waits for it to clear (the desktop's `rooms_open_for_join`), so a rejoin never
    /// starts while its own old room is still connected.
    pub fn room_open(&self) -> bool {
        self.live.room_open()
    }

    /// Every remote video stream's newest frame.
    #[cfg(feature = "share")]
    pub fn videos(&self) -> RemoteVideos {
        self.videos
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// The connection statistics opened or closed ([`Command::ConnStats`]): a second read once a second while open.
    pub fn conn_stats(&self, open: bool) {
        self.send(Command::ConnStats(open));
    }

    /// The connection statistics' latest snapshot: `None` while they are closed, or before the first read.
    pub fn conn_snapshot(&self) -> Option<crate::conn::ConnSnapshot> {
        self.conn.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// The latest snapshot only when it is not `held` (`None`: unchanged), so a popover redrawing many times a second copies
    /// each read out once.
    pub fn conn_snapshot_unless(
        &self,
        held: Option<&crate::conn::ConnSnapshot>,
    ) -> Option<Option<crate::conn::ConnSnapshot>> {
        let slot = self.conn.lock().unwrap_or_else(|p| p.into_inner());
        (slot.as_ref() != held).then(|| slot.clone())
    }

    /// Test hook: sets the snapshot [`CallSession::conn_snapshot`] gives, as a read would.
    #[cfg(feature = "test-hooks")]
    pub fn set_conn_snapshot(&self, snapshot: Option<crate::conn::ConnSnapshot>) {
        *self.conn.lock().unwrap_or_else(|p| p.into_inner()) = snapshot;
    }

    /// What this device sends now, for its own tiles' self-view (session.ts `localCamera` / `localScreen`): each running
    /// share's newest sent frame ([`dilla_media::Call::local_videos`]), empty while nothing is sent.
    #[cfg(feature = "share")]
    pub fn local_videos(&self) -> LocalVideos {
        self.local_videos
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
}

/// The soundboard player's way into the session: cheap to clone, `Send`, usable from any thread.
#[cfg(feature = "sounds")]
#[derive(Clone)]
pub struct SoundSender(mpsc::UnboundedSender<Command>);

#[cfg(feature = "sounds")]
impl SoundSender {
    pub fn send(&self, command: SoundCommand) {
        let _ = self.0.send(Command::Sound(command));
    }
}

impl Drop for CallSession {
    /// Leaves the call the way a leave does, not by tearing its runtime down under it. Dropping the runtime cancelled the
    /// call's task: the `Call` was dropped on a runtime that was shutting down, so its room was never closed and its
    /// PeerConnection (with its sockets, threads and frame transformers) lived until the process exited. Here the
    /// session's end is signalled first (`closing` and the commands channel close), which cancels a join in flight or
    /// the call's loop and ends `run` (a call in progress leaves first: `Call::leave` closes its room); the runtime is
    /// dropped after that, on a thread of its own so the window never waits on the network. That wait is bounded
    /// (`end_wait`); past it the runtime is shut down with whatever is still running.
    ///
    /// The call's media itself ends before this returns, as it did when the runtime was dropped here: the shares stop
    /// (their sources are let go) and the media router is free for the next call at once; only the room's close runs
    /// on after. The window waits for that only while a call's media is live (`MediaLive`), and
    /// [`Platform::quit_wait`] at most; a call that already ended (a leave, its room closing) is not waited for.
    fn drop(&mut self) {
        let Some((runtime, task)) = self.running.take() else {
            return;
        };
        // Closing these ends the session's loop (see `run` and `in_call`): a join or a call's loop is cancelled at once.
        // Fail closed: the current call's microphone and speaker close here and now, before anything is waited for.
        if let Some(switch) = self
            .mic_switch
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
        {
            switch.close();
        }
        self.closing.take();
        self.commands.take();
        let quit_wait = self.quit_wait;
        if !self.live.wait_ended(quit_wait) {
            log::warn!("voice: the call's media did not end within {quit_wait:?} of its window");
        }
        let wait = end_wait(quit_wait);
        let room_closes = self.room_closes.clone();
        let ended = std::thread::Builder::new()
            .name("dilla-call-end".into())
            .spawn(move || {
                // The session's loop first, then every room one of this session's dropped calls is still closing on
                // this runtime (a join cancelled after its room connected drops its call): the shutdown below would
                // cancel them. Only this session's: another window's slow close holds nothing up here.
                if runtime
                    .block_on(async {
                        tokio::time::timeout(wait, async {
                            let _ = task.await;
                            room_closes.closed().await;
                        })
                        .await
                    })
                    .is_err()
                {
                    log::warn!(
                        "voice: the call did not end within {wait:?}: its runtime is shut down"
                    );
                }
                runtime.shutdown_timeout(quit_wait);
            });
        if let Err(e) = ended {
            // The runtime came back with the error and is dropped here: the call's room is not closed.
            log::warn!(
                "voice: the call's end could not run on a thread of its own ({:?})",
                e.kind()
            );
        }
    }
}

/// How long a dropped session's call may take to end. A join in flight waits for its first key at most the call's
/// `key_timeout` (the sessions join with `CallOptions::default()`'s) and then leaves; the leave gets `quit_wait`
/// ([`Platform::quit_wait`]), what quitting the app gives a call's leave.
fn end_wait(quit_wait: std::time::Duration) -> std::time::Duration {
    CallOptions::default().key_timeout + quit_wait
}

struct Ctx {
    /// Set while the current call's media is in its room ([`CallSession::media_joined`]).
    joined: Arc<std::sync::atomic::AtomicBool>,
    /// Set while the current call runs with no device microphone ([`CallSession::listen_only`]).
    listening: Arc<std::sync::atomic::AtomicBool>,
    /// Set once the current call's microphone follower is gone while the call runs ([`CallSession::mic_closed_for_good`]).
    mic_dead: Arc<std::sync::atomic::AtomicBool>,
    /// Test hook ([`CallSession::sending_epoch_for_test`]).
    #[cfg(feature = "test-hooks")]
    media_now: Arc<Mutex<Option<Arc<dilla_media::transform::CallMedia>>>>,
    /// Test hook ([`CallSession::media_joins_for_test`]).
    #[cfg(feature = "test-hooks")]
    media_joins: Arc<std::sync::atomic::AtomicU64>,
    voice: Voice,
    states: watch::Receiver<Arc<AppState>>,
    prefs: dilla_client::prefs::Prefs,
    platform: Platform,
    /// The call's reconnects, fed by [`in_call`] (connection statistics, Decision 5).
    health: Arc<Mutex<crate::conn::LinkHealth>>,
    /// The connection statistics' latest snapshot while they are open ([`CallSession::conn_snapshot`]).
    conn: crate::conn::ConnSlot,
    host: Arc<dyn AudioHost>,
    /// Set while a call's media is live ([`in_call`]); [`CallSession`]'s drop waits for it to clear.
    live: Arc<MediaLive>,
    /// This session's room closes, given to every call it joins.
    room_closes: dilla_media::RoomCloses,
    /// Changes (closes) when the session is dropped.
    closed: watch::Receiver<()>,
    /// The speaking set this session last published ([`publish_speaking`]): the state it reads lags behind it.
    speaking_sent: Mutex<Option<BTreeSet<DeviceId>>>,
    #[cfg(feature = "share")]
    app_sound: Arc<Mutex<Option<dilla_media::app_audio::AppSource>>>,
    #[cfg(feature = "share")]
    videos: Arc<Mutex<RemoteVideos>>,
    #[cfg(feature = "share")]
    local_videos: Arc<Mutex<LocalVideos>>,
    #[cfg(feature = "share")]
    feed: Arc<dyn VideoFeed>,
    #[cfg(feature = "share")]
    screen_sound: Arc<Mutex<BTreeSet<String>>>,
    /// The ticket of each kind's newest start that opened: what shows as off already ([`set_share`]).
    #[cfg(feature = "share")]
    starts: Mutex<HashMap<ShareKind, StopTicket>>,
    #[cfg(feature = "share")]
    sources: SourceFactory,
    /// What plays in each call's speaker mix ([`CallSounds`]).
    #[cfg(feature = "sounds")]
    sounds: Option<Arc<dyn CallSounds>>,
    /// Test hook ([`CallSession::hold_pickup`]).
    #[cfg(feature = "test-hooks")]
    held: watch::Receiver<bool>,
    /// Tests ([`CallSession::hold_microphone`]).
    #[cfg(feature = "testing")]
    hold_mic: watch::Sender<dilla_media::room::PublishHold>,
    /// Test hook ([`CallSession::mic_muted`], [`CallSession::speaker_deafened`]).
    mic_switch: Arc<Mutex<Option<MuteSwitch>>>,
    /// Test hook ([`CallSession::panic_follower_for_test`]).
    #[cfg(feature = "test-hooks")]
    panic_follower: Arc<std::sync::atomic::AtomicBool>,
}

/// Whether a call's media is live in the session: from the start of a join until the call's media ended (or the join
/// or the call's task went). A dropped session waits for it to clear, and only while it is set: a call that already ended (and is
/// only closing its room) holds nothing up.
///
/// Call fix round B1: after the media ends, the call's room may still be closing ([`RoomClosing`]). This window's next
/// join waits for that too ([`MediaLive::room_open`]), so a rejoin never starts beside its own old room; the dropped
/// session's wait does not.
#[derive(Default)]
struct MediaLive {
    live: Mutex<bool>,
    cleared: std::sync::Condvar,
    /// How many left calls' rooms are closing ([`close_room`]): a count, so one close that ends never clears another.
    closing: std::sync::atomic::AtomicU32,
}

/// A live call's media; clears [`MediaLive`] when dropped, however the call's task ends.
struct LiveGuard(Arc<MediaLive>);

/// A left call's room that is still closing; counts in [`MediaLive::room_open`] until dropped.
struct RoomClosing(Arc<MediaLive>);

impl LiveGuard {
    /// The media ended and the room's close begins: the room stays open (never a moment closed in between) while the
    /// media is no longer live.
    fn closing(self) -> RoomClosing {
        self.0.closing.fetch_add(1, Ordering::SeqCst);
        RoomClosing(self.0.clone())
    }
}

impl Drop for RoomClosing {
    fn drop(&mut self) {
        self.0.closing.fetch_sub(1, Ordering::SeqCst);
    }
}

/// How long a left call's room close holds this window's next join and this session's next call (`close_room`):
/// less than a join's own bound (the desktop's `HANDOVER_WAIT`), so a close that hangs delays the join and the next call's
/// media by this much at most, and fails neither.
pub const ROOM_CLOSE_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// Closes a left call's room (`leave`: `Call::leave`) while `closing` holds it open for this window's next join, for
/// [`ROOM_CLOSE_WAIT`] at most. Past it this returns, so the session's loop takes the next call's link and its media
/// starts; the rest of the close is handed to the runtime (as `Drop for Call` hands a dropped call's close), registered
/// in `closes` so the session's drop waits for it, and never cancelled: a room whose close is dropped stays connected.
async fn close_room(
    closing: RoomClosing,
    closes: dilla_media::RoomCloses,
    leave: impl std::future::Future<Output = ()> + Send + 'static,
) {
    let mut leave = Box::pin(leave);
    if tokio::time::timeout(ROOM_CLOSE_WAIT, leave.as_mut())
        .await
        .is_err()
    {
        log::warn!(
            "voice: the left call's room did not close within {ROOM_CLOSE_WAIT:?}; it closes on in the background"
        );
        drop(closing);
        closes.add(tokio::spawn(leave));
    }
}

impl MediaLive {
    fn begin(self: &Arc<Self>) -> LiveGuard {
        *self.live.lock().unwrap_or_else(|p| p.into_inner()) = true;
        LiveGuard(self.clone())
    }

    fn is_live(&self) -> bool {
        *self.live.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Whether a call's media is live or its left room is still closing (bounded: [`close_room`]).
    fn room_open(&self) -> bool {
        self.closing.load(Ordering::SeqCst) > 0 || self.is_live()
    }

    /// Waits until no call's media is live, at most `bound`; true when none is.
    fn wait_ended(&self, bound: std::time::Duration) -> bool {
        let live = self.live.lock().unwrap_or_else(|p| p.into_inner());
        let (live, _) = self
            .cleared
            .wait_timeout_while(live, bound, |live| *live)
            .unwrap_or_else(|p| p.into_inner());
        !*live
    }
}

impl Drop for LiveGuard {
    fn drop(&mut self) {
        *self.0.live.lock().unwrap_or_else(|p| p.into_inner()) = false;
        self.0.cleared.notify_all();
    }
}

impl Ctx {
    /// Task 19's validated voice settings (`voice.*` in the instance's prefs): what Settings -> Voice wrote.
    fn values(&self) -> VoiceValues {
        VoiceValues::read(&self.prefs)
    }

    /// Push to talk, where it applies ([`Platform::ptt_allowed`]).
    fn ptt_mode(&self) -> bool {
        self.platform.ptt_allowed && self.values().mode == InputMode::Ptt
    }

    /// What the call's microphone runs now ([`MicSettings::of`], on this platform).
    fn mic_settings(&self) -> MicSettings {
        MicSettings::of(&self.values(), &self.platform)
    }

    /// What a call's microphone follows ([`crate::follow_call`]).
    fn mic_inputs(
        &self,
        asks: watch::Receiver<dilla_client::features::voice::MicAsk>,
    ) -> MicInputs {
        MicInputs {
            states: self.states.clone(),
            asks,
            prefs: self.prefs.clone(),
            hold: self.platform.hold.clone(),
            mic_off: self.platform.mic_off.clone(),
            ptt_allowed: self.platform.ptt_allowed,
        }
    }

    /// The call's microphone from Settings -> Voice (integration 3: Task 19's values, so its echo and gain control and
    /// its noise choice reach the call mic): Automatic is the enhanced suppressor where it runs, Lightweight libwebrtc's.
    fn options(&self) -> CallOptions {
        CallOptions {
            room_closes: self.room_closes.clone(),
            #[cfg(feature = "testing")]
            publish_hold: Some(self.hold_mic.clone()),
            ..call_options(self.values(), &self.platform)
        }
    }

    /// [`Ctx::options`] for the call `link` joins: with the instance's share cap.
    fn options_for(&self, link: &MediaLink) -> CallOptions {
        #[cfg(feature = "share")]
        return with_share_cap(self.options(), link);
        #[cfg(not(feature = "share"))]
        {
            let _ = link;
            self.options()
        }
    }
}

async fn run(ctx: Ctx, mut commands: mpsc::UnboundedReceiver<Command>) {
    let mut links = ctx.voice.media();
    let mut states = ctx.states.clone();
    let mut pending = Pending::default();
    loop {
        #[cfg(feature = "test-hooks")]
        if links.borrow().is_some() && !pickup_released(&ctx).await {
            return;
        }
        let link = links.borrow_and_update().clone();
        if let Some(link) = link {
            in_call(&ctx, &link, &links, &mut commands, &mut pending).await;
            // A state published while the call ran (a leave's Idle) counts now: the `continue` below skips the idle
            // wait when the next link is already here, and a rejoin of the same channel is then a new call.
            catch_up_call_state(&mut states, &ctx.health);
            // The call's media ended: a command for it still queued (a press as it ended, which the loop's last pass did
            // not take) never runs, not even in a rejoin of the same call.
            while let Ok(c) = commands.try_recv() {
                pending.keep(c);
            }
            #[cfg(feature = "share")]
            pending.forget(link.call_id);
            // A move replaces the link while the old call runs, which ends it: the new call's link is already here, so it
            // is joined now, not after some later change.
            // A dropped session (its commands channel closed) joins nothing more, a move's next call included.
            if commands.is_closed() {
                return;
            }
            // So is a rejoin's of the same call, a link of its own.
            if links
                .borrow()
                .as_ref()
                .is_some_and(|l| !same_join(l, &link))
            {
                continue;
            }
        }
        if !idle_until_link(
            &mut commands,
            &mut links,
            &mut states,
            &ctx.health,
            &mut pending,
        )
        .await
        {
            return;
        }
    }
}

/// The client's latest call state, applied to the link health and marked seen.
fn apply_call_state(
    states: &mut watch::Receiver<Arc<AppState>>,
    health: &Mutex<crate::conn::LinkHealth>,
) {
    let state = states.borrow_and_update();
    health
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .call_state(state.voice.call.phase, state.voice.call.next);
}

/// [`apply_call_state`] if the client published a state not yet seen (a closed channel has none).
fn catch_up_call_state(
    states: &mut watch::Receiver<Arc<AppState>>,
    health: &Mutex<crate::conn::LinkHealth>,
) {
    if states.has_changed().unwrap_or(false) {
        apply_call_state(states, health);
    }
}

/// [`run`] with no call's media: waits for the next link (`true`) or the session's end (`false`). Biased, the session's
/// end first: a dropped session whose link changed at the same moment joins nothing. A command meanwhile is kept for the
/// call it names, which the next link may be (the client reports a call `In` before this loop has seen its link).
///
/// Every state the client publishes meanwhile reaches the link health (connection statistics), before a link change: the
/// client drops a call's link before it publishes the call's `Idle`, so a call's end is seen here, and only here. `states`
/// lives as long as the session, so a state published while a call's media ran is seen as soon as this wait begins.
async fn idle_until_link(
    commands: &mut mpsc::UnboundedReceiver<Command>,
    links: &mut watch::Receiver<Option<Arc<MediaLink>>>,
    states: &mut watch::Receiver<Arc<AppState>>,
    health: &Mutex<crate::conn::LinkHealth>,
    pending: &mut Pending,
) -> bool {
    let mut states_open = true;
    loop {
        tokio::select! {
            biased;
            cmd = commands.recv() => match cmd {
                None => return false,
                Some(c) => pending.keep(c),
            },
            r = states.changed(), if states_open => {
                if r.is_err() {
                    states_open = false;
                    continue;
                }
                apply_call_state(states, health);
            }
            r = links.changed() => {
                if r.is_err() {
                    return false;
                }
                // A start kept for a call that is not the new link's never runs.
                #[cfg(feature = "share")]
                pending.retain_current(links.borrow().as_ref().map(|l| l.call_id));
                return true;
            }
        }
    }
}

/// Test hook: waits while [`CallSession::hold_pickup`] holds; `false` once the session is dropped.
#[cfg(feature = "test-hooks")]
async fn pickup_released(ctx: &Ctx) -> bool {
    let mut held = ctx.held.clone();
    tokio::select! {
        biased;
        () = session_closed(ctx.closed.clone()) => false,
        r = held.wait_for(|h| !*h) => r.is_ok(),
    }
}

/// `options` with the share cap the instance answered for `link`'s call (`CallStarted::max_share_bitrate_bps`): no
/// camera or screen share of the call is published above it.
#[cfg(feature = "share")]
fn with_share_cap(options: CallOptions, link: &MediaLink) -> CallOptions {
    CallOptions {
        share_cap_bps: link.max_share_bitrate_bps,
        ..options
    }
}

async fn in_call(
    ctx: &Ctx,
    link: &Arc<MediaLink>,
    links: &watch::Receiver<Option<Arc<MediaLink>>>,
    commands: &mut mpsc::UnboundedReceiver<Command>,
    pending: &mut Pending,
) {
    // The share commands made for this call before its media took it up run once it has joined; one made for another
    // call (a window's press as its last call ended) never carries into this one.
    while let Ok(c) = commands.try_recv() {
        pending.keep(c);
    }
    #[cfg(feature = "share")]
    let kept = pending.take_for(link.call_id);
    let (feed, slot, feeder) = feed_epochs(link);
    // A muted or push-to-talk join: the microphone is muted before it is published. A microphone the OS denies the app
    // would only send silence (macOS, Windows): the call joins listen-only and says so (Package 7, beta.5's
    // `voice.micDenied` after a native Deny).
    // A server-muted member joins with the microphone withheld: the instance's token has no microphone grant.
    let withheld = dilla_client::features::voice_moderation::own_locked(&ctx.states.borrow()).0;
    let denied = ctx.platform.microphone_denied();
    if denied {
        ctx.voice.set_notice(Some(VoiceNotice::MicDenied));
    }
    // The call's one mute and deafen: every join of this call below is given it, one after the other.
    let asks = ctx.voice.mic_ask();
    let now = ctx.states.borrow().clone();
    let ask = *asks.borrow();
    // Held by the platform (another call has the audio): the join starts closed, as the follower would close it.
    let (muted, deafened) = if ctx.platform.held() {
        (true, true)
    } else {
        mic_want(&ctx.prefs, &now, ask, ctx.platform.ptt_allowed)
    };
    let switch = MuteSwitch::new(muted, deafened);
    // The session's drop closes this switch first, whatever its wait for the media's end then answers.
    *ctx.mic_switch.lock().unwrap_or_else(|p| p.into_inner()) = Some(switch.clone());
    // From before the join until this call's end, and beside everything it awaits below. A task of this runtime: the
    // SDK spawns one for a track's mute. Dropping the set ends the follower, on every way out of here.
    // Test hook: the follower panics at its next change ([`CallSession::panic_follower_for_test`]).
    #[cfg(feature = "test-hooks")]
    let before = {
        let panics = ctx.panic_follower.clone();
        move |_: (bool, bool)| {
            if panics.swap(false, Ordering::AcqRel) {
                panic!("test hook: the microphone's follower panics");
            }
        }
    };
    #[cfg(not(feature = "test-hooks"))]
    let before = |_: (bool, bool)| {};
    // A new call starts with the microphone's follower alive: the others are told only what the platform holds.
    {
        let _one = ctx.platform.telling();
        ctx.mic_dead.store(false, Ordering::Release);
        ctx.voice.set_platform_hold(ctx.platform.held());
    }
    let mut follower = follow_apart(crate::mic::follow_call_then(
        ctx.mic_inputs(asks),
        links.clone(),
        link.clone(),
        switch.clone(),
        before,
    ))
    .await;
    let options = |withheld: bool| {
        if denied {
            CallOptions {
                mic: Mic::None,
                switch: switch.clone(),
                ..ctx.options_for(link)
            }
        } else {
            CallOptions {
                switch: switch.clone(),
                mic_withheld: withheld,
                ..ctx.options_for(link)
            }
        }
    };
    // M3: a mute that landed after `withheld` was read refuses the microphone's publish; the list is read again then.
    let muted_now = || async {
        let community = ctx.states.borrow().voice.call.community;
        match community {
            Some(c) => matches!(ctx.voice.server_muted_now(c).await, Ok(Ok(true))),
            None => false,
        }
    };
    // The join runs while the person may already have moved on (Move to, another join, a leave): a join whose link is
    // no longer the current one is dropped at once (its guard ends its media), and it never fails or leaves the call
    // that replaced it.
    // From the join until `end_media` below (or a return before it) the call's media is live: a dropped session waits
    // for it to end. A dropped session cancels the join outright, as it cancels the call's loop: the join's guard ends
    // its media (the router is free) before this guard, declared first, goes.
    let live = ctx.live.begin();
    // A cut that lands before the media stands: LiveKit's join would try again on its own and undo it, so the join is
    // dropped at once (its guard ends its media and closes the microphone).
    let cuts = ctx.voice.watch_cuts(link.channel);
    let cut_out = || dilla_media::MediaError::Room("cut from the call".into());
    // The microphone settings as they were before the join read them: one changed meanwhile is applied on the call
    // loop's first pass (applying one again is harmless).
    let mut mic_applied = MicApplied::new(ctx.mic_settings());
    let joined = tokio::select! {
        biased;
        () = session_closed(ctx.closed.clone()) => {
            feeder.abort();
            return;
        }
        // Before the join: one that was left already opens no microphone.
        () = superseded(links.clone(), link) => {
            feeder.abort();
            return;
        }
        () = cuts.cut() => return failed(ctx, links, link, feeder, &cuts, &cut_out()),
        r = join_withholding(
            withheld,
            !denied,
            |w| Call::join_on(token_of(link), feed.clone(), options(w), ctx.host.clone()),
            muted_now,
        ) => r,
    };
    let (joined, withheld) = joined;
    let call = match joined {
        Ok(call) => call,
        Err(dilla_media::MediaError::Audio(_)) => {
            // No microphone: the call goes on listen-only, and the person is told (voice.micMissing, as beta.5). No
            // output device is no failure: the call plays nowhere until one appears, and says nothing (beta.5).
            log::warn!("voice: the microphone did not open (E_AUDIO): listening only");
            ctx.voice.set_notice(Some(VoiceNotice::MicLost));
            let listen = CallOptions {
                mic: Mic::None,
                switch: switch.clone(),
                ..ctx.options_for(link)
            };
            let joined = tokio::select! {
                biased;
                () = session_closed(ctx.closed.clone()) => {
                    feeder.abort();
                    return;
                }
                () = cuts.cut() => return failed(ctx, links, link, feeder, &cuts, &cut_out()),
                r = Call::join_on(token_of(link), feed, listen, ctx.host.clone()) => r,
                () = superseded(links.clone(), link) => {
                    feeder.abort();
                    return;
                }
            };
            match joined {
                Ok(call) => call,
                Err(e) => return failed(ctx, links, link, feeder, &cuts, &e),
            }
        }
        Err(e) => return failed(ctx, links, link, feeder, &cuts, &e),
    };
    cuts.joined();
    ctx.listening
        .store(call.mic_mode().is_none(), Ordering::Release);
    ctx.joined.store(true, Ordering::Release);
    #[cfg(feature = "test-hooks")]
    ctx.media_joins.fetch_add(1, Ordering::AcqRel);
    let _ = slot.set(call.media());
    #[cfg(feature = "test-hooks")]
    {
        *ctx.media_now.lock().unwrap_or_else(|p| p.into_inner()) = Some(call.media());
    }
    log::info!("{}", mic_applied.settings().log_line(call.mic_mode()));
    // An epoch refused before the call existed: its keys go now.
    if link.epochs.borrow().is_none() {
        call.drop_keys();
    }
    let mut states = ctx.states.clone();
    let mut levels = call.remote_audio_levels();
    #[cfg(feature = "share")]
    let mut videos = call.remote_videos();
    let mut remotes = call.remote_participants();
    let mut events = call.events();
    // The call's media started: a rejoin of the same channel counts as a reconnect, another channel starts over.
    ctx.health
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .joined(link.channel);
    #[cfg(feature = "share")]
    let mut ended = call.shares_ended();
    #[cfg(feature = "share")]
    let mut app_ended = call.app_audio_ended();
    // The remote devices (hex) whose ring the call lit: it follows the audio the speaker plays (dilla-media
    // `speaking`). This device's own ring follows what its microphone sends, drawn only while the microphone sends.
    let mut rings = call.remote_speaking();
    let mut remote_speaking: BTreeSet<String> = BTreeSet::new();
    let mut local_ring = call.local_speaking();
    // From the ring as it stands: the mic feeder starts as the mic is published, before the join answers, so the ring
    // may already be lit, and a subscription marks the value it starts on seen (no change would wake the loop for it).
    let mut own_ring = *local_ring.borrow();
    let mut own_on = false;
    let mut own_sending = false;
    // The remote devices with a verified audio track, and those with a video stream: the media peers the stage's tiles are.
    let mut peers = PeerSets::default();
    // What this call's reports have said so far: the call's counters start at zero, and so does this.
    let mut reported = crate::stats_report::Reported::default();
    let mut link_read = tokio::time::interval(LINK_EVERY);
    let mut ping: PingRead<'_, dilla_media::LinkRead> = PingRead::default();
    // The connection statistics' own 1 s read while they are open (Decision 2), apart from the dock's 2 s one above.
    let mut conn_ticks = crate::conn::ConnTicks::default();
    conn_ticks.set_open(pending.conn.0);
    let mut conn_read: PingRead<'_, dilla_media::ConnRead> =
        PingRead::stalling(crate::conn::CONN_STALL);
    let mut sampler = crate::conn::ConnSampler::default();
    if conn_ticks.is_open() {
        // Open as this call's media starts (a same-channel rejoin): filled from the pings the rejoin kept.
        let health = ctx.health.lock().unwrap_or_else(|p| p.into_inner());
        sampler.seed(health.history(), Instant::now());
    }
    // The previous link read and when it answered: the rate is what moved since (stats.ts `linkSample`).
    let mut last_link: Option<(Instant, dilla_media::LinkRead)> = None;
    let rtt = Arc::new(Mutex::new(RttReport::default()));
    let own = ctx.states.borrow().account.device_id;
    // The outcome of a microphone switch, which runs apart from this loop ([`MicApplied::pass`]).
    let (switched_tx, mut switched) = mpsc::unbounded_channel();
    let mut regrant = Regrant::new(withheld);
    #[cfg(feature = "share")]
    let mut opens = Opens::default();
    // The application sound asked for before the screen share is up: it starts with the share.
    #[cfg(feature = "share")]
    let mut sound = AppSoundSlot::default();
    #[cfg(feature = "share")]
    let (opened_tx, mut opened) = mpsc::unbounded_channel::<Opened>();
    let mut gained = std::collections::BTreeMap::new();
    // The own screen share's quality the call was last told of (wire 10), and when the glue last ran.
    #[cfg(feature = "share")]
    let mut published: Option<ShareQuality> = None;
    #[cfg(feature = "share")]
    let mut quality_glue = QualityGlue::default();
    // The About theme moves into this call's speaker mix while it plays (A4, 2026-12-20), and back when the call ends:
    // its changes are watched from before the feeder takes up the one playing now.
    #[cfg(feature = "sounds")]
    let mut theme = ctx.sounds.as_ref().map(|s| s.theme());
    // The soundboard's sounds play into the call's own speaker mix, fed from this loop (plan R10); none without playout.
    #[cfg(feature = "sounds")]
    let mut sounds = ctx.sounds.as_ref().and_then(|s| s.feeder(call.playout()));
    #[cfg(feature = "sounds")]
    let mut sound_tick = tokio::time::interval(SOUND_TICK);
    #[cfg(feature = "sounds")]
    sound_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    // The devices whose sound plays (their ring lights for the clip's length), and when the first of those ends.
    #[cfg_attr(not(feature = "sounds"), allow(unused_mut))]
    let mut sound_lit: BTreeSet<DeviceId> = BTreeSet::new();
    #[cfg(feature = "sounds")]
    let mut sound_ends: Option<Instant> = None;
    // The platform's hold and audio route: a hold set or released wakes this loop (its next pass reads the own ring's
    // gate again), a route change reopens the microphone and the speaker on the devices the settings name.
    let mut platform = PlatformWatch::new(&ctx.platform);
    // The loop is cancelled outright once the call is over ([`until_over`]) or the session is dropped: whatever an arm was
    // awaiting (a share being published, an answer from the client) is let go, and the call's media ends at once below.
    let session = async {
        #[cfg(feature = "share")]
        for c in kept {
            handle_command(ctx, &call, &mut opens, &opened_tx, &mut sound, c).await;
        }
        loop {
            let s = states.borrow_and_update().clone();
            // The settings are read on every pass: a mode switch publishes the voice values, which wakes this loop.
            // Settings -> Voice changed during the call (the device, noise suppression, echo and gain control, the
            // input volume, the sensitivity, the mode): it applies now, not at the next join; a device switch runs
            // apart, so this loop goes on. The mute and the deafen are not applied here: `follow_mute` does.
            mic_applied
                .pass(&call, ctx.mic_settings(), &switched_tx)
                .await;
            // A moderator's mute was lifted: the SFU unpublished the microphone with the grant, so it is published
            // again (the new track follows the call's switch, so it is as the person left it, or leaves it meanwhile).
            // A republish that fails stays owed for the next pass; the last failure tells the person (T12).
            let server_muted = dilla_client::features::voice_moderation::own_locked(&s).0;
            if regrant.due(server_muted) {
                let result = call.republish_microphone().await;
                if let Err(e) = &result {
                    log::warn!(
                        "voice: the microphone could not be published again ({})",
                        e.code()
                    );
                }
                if regrant.landed(result.is_ok()) {
                    ctx.voice.set_notice(Some(VoiceNotice::MicNotRepublished));
                }
            }
            // Task 5: this device speaks only while its microphone sends; a mute, deafen, pause or released key takes
            // its speaking away on this pass, not at the next level. The microphone itself closed before
            // (`follow_mute`): while this loop awaits something, a ring that was lit stays lit, and the AFK clock goes on
            // counting it as speech.
            // A call the platform holds sends nothing either.
            own_sending = own_sends(&s, ctx.ptt_mode(), ctx.platform.held());
            #[cfg(feature = "sounds")]
            let lit_changed = {
                let (lit, ends) = sound_ring(&s, Instant::now());
                sound_ends = ends;
                let changed = lit != sound_lit;
                sound_lit = lit;
                changed
            };
            #[cfg(not(feature = "sounds"))]
            let lit_changed = false;
            let on = own_ring && own_sending;
            if on != own_on {
                own_on = on;
                publish_speaking(
                    ctx,
                    speaking_with_sounds(&remote_speaking, own, own_on, &sound_lit),
                );
            } else if lit_changed {
                publish_speaking(
                    ctx,
                    speaking_with_sounds(&remote_speaking, own, own_on, &sound_lit),
                );
            }
            // The per-person volumes (the stage's person menu writes them, which wakes this loop as a mode switch does).
            let now = gains(&ctx.values(), &s);
            if now != gained {
                for ((device, stream), gain) in &now {
                    if gained.get(&(device.clone(), *stream)) != Some(gain) {
                        call.set_gain(device, *stream, *gain);
                    }
                }
                gained = now;
            }
            // Wire 10 (share quality badge Task 1b): each sharer's quality the call said reaches its tile; this device's
            // own published quality (the chosen one, capped at the height sent) is told to the call when it changes.
            // It runs when the client's state or a badge moved (review M5), not on every wake (a frame, a level).
            #[cfg(feature = "share")]
            if quality_glue.due(&s, ctx.feed.badge_seq()) {
                ctx.feed.follow_settings(&s.voice.share_settings);
                let own_quality = ctx.feed.own_published();
                if own_quality != published {
                    published = own_quality;
                    ctx.voice.set_share_quality(published.map(|q| ShareSetting {
                        height: q.height,
                        fps: q.fps,
                    }));
                }
            }
            tokio::select! {
                r = states.changed() => if r.is_err() { break },
                // The microphone's follower ended while this call runs (a panic: its end closed the microphone and the
                // speaker, and nothing opens them again): the others are told this device is muted and deafened, and
                // the session says so.
                done = follower.join_next(), if !ctx.mic_dead.load(Ordering::Acquire) && is_current(links, link) => {
                    if done.is_some() {
                        let _one = ctx.platform.telling();
                        ctx.mic_dead.store(true, Ordering::Release);
                        ctx.voice.set_platform_hold(true);
                    }
                }
                // A microphone switch finished: the chain that runs now, or why the old one stays.
                Some(done) = switched.recv() => match done {
                    Ok(_) => log::info!("{}", mic_applied.settings().log_line(call.mic_mode())),
                    Err(e) => log::warn!("voice: the microphone could not switch ({})", e.code()),
                },
                r = levels.changed() => {
                    if r.is_ok() {
                        let heard = levels.borrow_and_update().clone();
                        peers.audio = heard.keys().filter_map(|h| unhex(h).map(DeviceId)).collect();
                        peers.audio.retain(|d| Some(*d) != own);
                        publish_peers(ctx, peers.due(&ctx.states.borrow().voice));
                    }
                }
                // The remote rings, on their edges only: a ring lit by one 10 ms frame holds 300 ms, so no edge is
                // lost however late this loop reads it.
                r = rings.changed() => {
                    if r.is_ok() {
                        remote_speaking = rings.borrow_and_update().clone();
                        publish_speaking(ctx, speaking_with_sounds(&remote_speaking, own, own_on, &sound_lit));
                    }
                }
                // Task 5, 8: this device's own ring, on its edges (no tick), drawn while the microphone sends.
                r = local_ring.changed() => {
                    if r.is_ok() {
                        own_ring = *local_ring.borrow_and_update();
                        let on = own_ring && own_sending;
                        if on != own_on {
                            own_on = on;
                            publish_speaking(ctx, speaking_with_sounds(&remote_speaking, own, own_on, &sound_lit));
                        }
                    }
                }
                r = remotes.changed() => {
                    if r.is_ok() {
                        // Every remote of the room, in its order: an identity that is not a device id is a stranger's
                        // stream, which the stage shows as unverified.
                        peers.sfu = remotes
                            .borrow_and_update()
                            .iter()
                            .map(|h| match unhex(h) {
                                Some(d) => SfuRemote::Device(DeviceId(d)),
                                None => SfuRemote::Other(h.clone()),
                            })
                            .filter(|r| !matches!(r, SfuRemote::Device(d) if Some(*d) == own))
                            .collect();
                        publish_peers(ctx, peers.due(&ctx.states.borrow().voice));
                    }
                }
                #[cfg(feature = "share")]
                r = videos.changed() => {
                    if r.is_ok() {
                        let next = videos.borrow_and_update().clone();
                        let due = on_videos(&mut peers, &next, own, &ctx.states.borrow().voice, &*ctx.feed);
                        publish_peers(ctx, due);
                        *ctx.screen_sound.lock().unwrap_or_else(|p| p.into_inner()) = call.remote_screen_sound();
                        *ctx.videos.lock().unwrap_or_else(|p| p.into_inner()) = next;
                    }
                }
                Some(e) = async { match events.as_mut() { Some(rx) => rx.recv().await, None => std::future::pending().await } } => {
                    ctx.health.lock().unwrap_or_else(|p| p.into_inner()).event(&e);
                    if let Some(notice) = notice_of(e) {
                        ctx.voice.set_notice(Some(notice));
                    }
                }
                #[cfg(feature = "share")]
                Some(kind) = async { match ended.as_mut() { Some(rx) => rx.recv().await, None => std::future::pending().await } } => {
                    // Client review M1: a replaced share's end can land after its replacement went live (its feeder
                    // took it out of the call, then awaited the unpublish while the new one was published here). The
                    // replacement is the call's share of the kind now: that end is stale, and the new share keeps its
                    // UI and its sound.
                    if !share_end_is_current(call.share_frames(kind)) {
                        continue;
                    }
                    if kind == ShareKind::Screen {
                        // The share's sound ends with it (the media ends only its video), and no lookup or choice
                        // reaches the ended share.
                        perform(ctx, &call, sound.ended()).await;
                    }
                    let mut share = ctx.voice.share();
                    set_kind(&mut share, kind, false);
                    let _ = set_share(ctx, share).await;
                }
                #[cfg(feature = "share")]
                Some(()) = async { match app_ended.as_mut() { Some(rx) => rx.recv().await, None => std::future::pending().await } } => {
                    // Another sound plays by now, or the person stopped this one: its end is no news.
                    let ended = ctx.app_sound.lock().unwrap_or_else(|p| p.into_inner()).take_if(|_| !call.app_audio_live());
                    if ended.is_none() {
                        continue;
                    }
                    // The application went away: the share goes on without sound, and says so.
                    let mut share = ctx.voice.share();
                    share.screen_audio = false;
                    let _ = set_share(ctx, share).await;
                    ctx.voice.set_notice(Some(VoiceNotice::ShareWithoutSound));
                }
                // `None`: the session was dropped (`Drop for CallSession`), and the call is left below.
                // A command for another call (the one a move goes to, pressed there while this call's loop still ran) is
                // kept for it.
                // A stop applies at once to whatever share runs, and cancels any kept start of its kind.
                // A sound's play went out or ended: the next pass reads the ring again and lights or darkens it.
                #[cfg(feature = "sounds")]
                () = async {
                    match sound_ends {
                        Some(end) => tokio::time::sleep_until(tokio::time::Instant::from_std(end)).await,
                        None => std::future::pending().await,
                    }
                } => {}
                // The app's loop changed (About opened, closed or reopened).
                #[cfg(feature = "sounds")]
                changed = async { match theme.as_mut() { Some(t) => t.changed().await, None => std::future::pending().await } }, if sounds.is_some() => {
                    if changed
                        && let Some(feeder) = sounds.as_mut()
                    {
                        feeder.offer_theme();
                    }
                }
                #[cfg(feature = "sounds")]
                _ = sound_tick.tick(), if sounds.as_ref().is_some_and(|f| !f.is_idle()) => {
                    if let Some(feeder) = sounds.as_mut() {
                        feeder.feed(Instant::now());
                    }
                }
                cmd = commands.recv() => match cmd {
                    None => break,
                    Some(c @ (Command::Forget | Command::ConnStats(_))) => {
                        pending.keep(c);
                        // Closed (or the window's call ended, which closes them): no tick, no sample, an empty slot,
                        // and no read in flight that a quick reopening would sample.
                        let open = pending.conn.0;
                        let opening = open && !conn_ticks.is_open();
                        conn_ticks.set_open(open);
                        if opening {
                            let health = ctx.health.lock().unwrap_or_else(|p| p.into_inner());
                            sampler.seed(health.history(), Instant::now());
                        }
                        if !open {
                            sampler.reset();
                            conn_read = PingRead::stalling(crate::conn::CONN_STALL);
                            *ctx.conn.lock().unwrap_or_else(|p| p.into_inner()) = None;
                        }
                    }
                    // The player's sounds run at once in this call (never kept for another).
                    #[cfg(feature = "sounds")]
                    Some(Command::Sound(c)) => {
                        if let Some(feeder) = sounds.as_mut() {
                            feeder.apply(c, Instant::now());
                        }
                    }
                    #[cfg(feature = "share")]
                    Some(c) if c.is_stop() => {
                        pending.cancel(&c);
                        handle_command(ctx, &call, &mut opens, &opened_tx, &mut sound, c).await;
                    }
                    #[cfg(feature = "share")]
                    Some(c) if pending.wants(&c, link.call_id) => pending.keep(c),
                    #[cfg(feature = "share")]
                    Some(c) => handle_command(ctx, &call, &mut opens, &opened_tx, &mut sound, c).await,
                },
                // The platform held or released the call: the next pass says whether this device speaks. Its audio route
                // changed: the microphone and the speaker reopen where the settings point.
                change = platform.changed() => {
                    if change == PlatformChange::Route {
                        mic_applied.reopen(&call, &switched_tx);
                    }
                }
                #[cfg(feature = "share")]
                Some(done) = opened.recv() => {
                    if let Some(result) = opens.finish(done.kind, done.generation, done.result) {
                        ctx.starts
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .insert(done.kind, done.ticket.clone());
                        let steps = LiveSteps { ctx, call: &call, kind: done.kind, ticket: done.ticket };
                        let outcome = publish_share(&steps, result, done.options).await;
                        if done.kind == ShareKind::Screen {
                            let act = match outcome {
                                Published::Up => sound.opened(done.token),
                                Published::Kept => sound.not_opened(done.token),
                                Published::Down => sound.down(done.token),
                            };
                            perform(ctx, &call, act).await;
                        }
                    }
                }
                // session.ts `linkTick`: the link's ping, for the dock and the call bar; a read that does not settle within
                // [`LINK_STALL`] says none. The read runs beside the other arms (w2-fix2 re-review), never blocking them.
                _ = link_read.tick() => ping.start(call.link()),
                read = ping.answer() => {
                    let ms = read.as_ref().and_then(|r| r.rtt_ms);
                    ctx.voice.set_ping(link.call_id, ms);
                    // The statistics' graph opens filled from these (memory only; no read of its own while closed).
                    ctx.health
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .heard(Instant::now(), ms);
                    // A read that failed is no data: the next one spans the gap from the last that answered.
                    if let Some(read) = read {
                        let now = Instant::now();
                        if let Some((at, before)) = &last_link {
                            let ms = now.duration_since(*at).as_secs_f64() * 1000.0;
                            ctx.voice.set_rate(link.call_id, read.rate_since(before, ms));
                            ctx.voice
                                .set_loss(link.call_id, Some(read.loss_since(before)));
                        }
                        let st = call.stats();
                        let totals = crate::stats_report::Totals {
                            encrypted: st.encrypted.values().sum(),
                            undecrypted: st.undecrypted,
                        };
                        // Offered with every read; the client's throttle lets one through about every 10 s.
                        reported.offer(totals, &read, |r| ctx.voice.send_stats(link.call_id, r));
                        last_link = Some((now, read));
                    }
                    // session.ts `publishRtt`: the others see this device's ping through the instance.
                    let send = ms.and_then(|ms| lock_rtt(&rtt).want(ms));
                    if let Some(send) = send {
                        let (answer, rtt) = (ctx.voice.report_rtt(Some(send)), rtt.clone());
                        tokio::spawn(async move {
                            let stored = matches!(answer.await, Ok(Ok(true)));
                            lock_rtt(&rtt).answered(send, stored);
                        });
                    }
                }
                // The statistics' 1 s read while they are open: no log line, and nothing of it goes to the server.
                _ = conn_ticks.tick() => conn_read.start(call.conn_read()),
                read = conn_read.answer() => {
                    // A read in flight when the statistics closed fills nothing.
                    if conn_ticks.is_open() {
                        let undecrypted = call.undecrypted();
                        let health = ctx.health.lock().unwrap_or_else(|p| p.into_inner());
                        let snap = sampler.sample(read, Instant::now(), peers.audio.len(), &health, undecrypted);
                        drop(health);
                        *ctx.conn.lock().unwrap_or_else(|p| p.into_inner()) = Some(snap);
                    }
                }
            }
        }
    };
    #[cfg(feature = "share")]
    let session = async {
        tokio::select! {
            () = session => {}
            () = follow_own_tiles(ctx, call.local_videos()) => {}
        }
    };
    let over = until_over(
        ctx.closed.clone(),
        links.clone(),
        link,
        call.ended(),
        session,
    )
    .await;
    // The microphone first. The follower goes with it, and what it applies as it ends opens nothing.
    switch.close();
    ctx.joined.store(false, Ordering::Release);
    ctx.listening.store(false, Ordering::Release);
    #[cfg(feature = "test-hooks")]
    {
        *ctx.media_now.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }
    drop(follower);
    if let CallOver::Room(end) = over {
        // session.ts `onRoomEnd` → `leave('lost')`: a newer device took voice over, the room closed, the connection gave
        // up. The call ends, saying why, and the takeover notice shows.
        let code = end.map_or("E_DISCONNECTED", dilla_media::RoomEnd::code);
        log::warn!("voice: the call's room ended on its own ({code})");
        // The call may have been left just now, perhaps for a rejoin under the same id, which goes on.
        if is_current(links, link) {
            drop(ctx.voice.lost(link.call_id, code));
        }
    }
    // Every sound stops with the call, and its feeder goes: none outlives the call or reaches the next one.
    #[cfg(feature = "sounds")]
    drop(sounds.take());
    #[cfg(feature = "share")]
    {
        // Shares still opening let their sources go now, not after the room's close.
        drop(opened);
        drop(opens);
        ctx.videos.lock().unwrap_or_else(|p| p.into_inner()).clear();
        ctx.local_videos
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
        ctx.feed.clear();
        // No share of this call goes on: the call is told nothing more of it.
        ctx.voice.set_share_quality(None);
        // The call's end stops every share and the application sound with them (`Call::end_media`): none is published.
        *ctx.app_sound.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }
    ctx.voice.set_speaking(BTreeSet::new());
    // The loop may have said that a camera is on its way after the leave took that back: the next call starts without.
    #[cfg(feature = "share")]
    ctx.voice.set_camera_start(CameraStart::Idle, || true);
    feeder.abort();
    drop(ping);
    // The call ended: its statistics go with it (a rejoin's loop reads afresh while they stay open).
    drop(conn_read);
    *ctx.conn.lock().unwrap_or_else(|p| p.into_inner()) = None;
    // The media ends at once (shares, keys, the router), then the room is left. The live guard becomes the room's
    // closing one: a dropped session does not wait for the close, this window's next join and this session's next call
    // do (bounded; a close that hangs goes on in the background).
    call.end_media();
    close_room(live.closing(), ctx.room_closes.clone(), call.leave()).await;
}

/// Runs one share command in the call's loop (or one kept for this call from before its media took it up).
#[cfg(feature = "share")]
async fn handle_command(
    ctx: &Ctx,
    call: &Call,
    opens: &mut Opens,
    opened_tx: &mpsc::UnboundedSender<Opened>,
    sound: &mut AppSoundSlot,
    command: Command,
) {
    match command {
        // Stopped before this took it up: nothing opens, and its stop is behind it in the queue.
        Command::Share(_, _, _, _, Some(ticket)) | Command::ShareScreen { ticket, .. }
            if ticket.stopped() => {}
        Command::Share(kind, _, _, _, None) => {
            if kind == ShareKind::Screen {
                sound.stopped();
            }
            stop_share(ctx, call, opens, kind).await;
        }
        Command::Share(kind, _, options, _, Some(ticket)) => {
            // Not sent for a screen (`share_screen` is); one would start without any sound.
            if kind == ShareKind::Screen {
                let none = ShareSound::Person(None);
                sound.started(NO_TOKEN, &none, ticket.clone());
            }
            if kind == ShareKind::Camera {
                // The button answers the press at once; a second press now stops the camera.
                let ticket = ticket.clone();
                ctx.voice
                    .set_camera_start(CameraStart::Opening, move || !ticket.stopped());
            }
            opens.start(
                &ctx.sources,
                opened_tx,
                (kind, None),
                options,
                NO_TOKEN,
                ticket,
            );
        }
        Command::ShareScreen {
            source,
            options,
            token,
            sound: chosen,
            ticket,
            sound_ticket,
            ..
        } => {
            sound.started(token, &chosen, sound_ticket);
            let chosen = (ShareKind::Screen, source);
            opens.start(&ctx.sources, opened_tx, chosen, options, token, ticket);
        }
        Command::AppAudio(source, _) => perform(ctx, call, sound.asked(source)).await,
        Command::WindowSound(token, app) => {
            perform(ctx, call, sound.window_found(token, app)).await;
        }
        // The kept starts already went (the loop's own `Pending`); a sound is never kept, and the loop runs one itself.
        // The call's loop takes these itself.
        Command::Forget | Command::ConnStats(_) => {}
        #[cfg(feature = "sounds")]
        Command::Sound(_) => {}
        Command::Quality(options, _) => {
            if ctx.voice.share().screen
                && let Err(e) = call.configure_video(ShareKind::Screen, options).await
            {
                log::warn!("voice: the new stream quality did not apply ({})", e.code());
            }
        }
    }
}

/// Whether this device's own ring may light: its microphone sends ([`own_gate`]) and the platform does not hold the
/// call.
fn own_sends(s: &AppState, ptt_mode: bool, held: bool) -> bool {
    own_gate(s, ptt_mode) && !held
}

/// What of the platform changed ([`PlatformWatch::changed`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PlatformChange {
    /// The hold was set or released.
    Hold,
    /// The audio route changed.
    Route,
}

/// The platform's hold and route as a call's loop watches them.
struct PlatformWatch {
    hold: watch::Receiver<bool>,
    holding: bool,
    route: watch::Receiver<u64>,
    routing: bool,
}

impl PlatformWatch {
    fn new(platform: &Platform) -> Self {
        Self {
            hold: platform.hold.clone(),
            holding: true,
            route: platform.route.clone(),
            routing: true,
        }
    }

    /// The next change of the hold or the route. Once neither can change any more (their senders are gone) it never
    /// resolves: the last hold stands.
    async fn changed(&mut self) -> PlatformChange {
        loop {
            tokio::select! {
                r = self.hold.changed(), if self.holding => match r {
                    Ok(()) => return PlatformChange::Hold,
                    Err(_) => self.holding = false,
                },
                r = self.route.changed(), if self.routing => match r {
                    Ok(()) => return PlatformChange::Route,
                    Err(_) => self.routing = false,
                },
                else => std::future::pending::<()>().await,
            }
        }
    }
}

/// The media layer's peers as the voice state lists them ([`Voice::set_media_peers`]).
#[derive(Debug)]
struct MediaPeers {
    remotes: Vec<SfuRemote>,
    verified: BTreeSet<DeviceId>,
    screens: BTreeSet<DeviceId>,
}

impl MediaPeers {
    fn of(
        sfu: &[SfuRemote],
        audio: &BTreeSet<DeviceId>,
        video: &BTreeSet<DeviceId>,
        screens: &BTreeSet<DeviceId>,
    ) -> MediaPeers {
        // A device with an authenticated stream is in the room whatever the participant list said first.
        let verified: BTreeSet<DeviceId> = audio.union(video).copied().collect();
        let mut remotes: Vec<SfuRemote> = sfu.to_vec();
        for d in &verified {
            if !remotes.contains(&SfuRemote::Device(*d)) {
                remotes.push(SfuRemote::Device(*d));
            }
        }
        MediaPeers {
            remotes,
            verified,
            screens: screens.clone(),
        }
    }

    /// Whether the voice state says something else: only then is it published (smooth video Task 2). A frame or a
    /// level that changes no peer publishes nothing, so the app's state is not cloned and the shell not re-rendered for
    /// it.
    fn due(&self, voice: &dilla_client::state::voice::VoiceState) -> bool {
        voice.sfu_remotes != self.remotes
            || voice.verified_peers != self.verified
            || voice.screen_streams != self.screens
    }
}

/// The remote devices with a video stream in `next`, and those of them sharing a screen (this device's own left out).
#[cfg(feature = "share")]
fn video_peers_of(
    next: &RemoteVideos,
    own: Option<DeviceId>,
) -> (BTreeSet<DeviceId>, BTreeSet<DeviceId>) {
    let of = |screen_only: bool| {
        next.keys()
            .filter(|k| !screen_only || k.kind == ShareKind::Screen)
            .filter_map(|k| unhex(&k.device).map(DeviceId))
            .filter(|d| Some(*d) != own)
            .collect()
    };
    (of(false), of(true))
}

/// [`crate::publish_speaking`] with this session's last published set, state and voice.
fn publish_speaking(ctx: &Ctx, devices: BTreeSet<DeviceId>) {
    crate::publish_speaking(&ctx.speaking_sent, &ctx.states, &ctx.voice, devices);
}

/// Tells the state which remote devices are in the call's SFU room, which of them are verified (an authenticated audio or
/// video stream) and which send a screen: the stage's tiles (`voice::tiles`).
fn publish_peers(ctx: &Ctx, peers: Option<MediaPeers>) {
    if let Some(peers) = peers {
        ctx.voice
            .set_media_peers(peers.remotes, peers.verified, peers.screens);
    }
}

/// The call's remote devices as the media layer reports them: in the SFU room, with a verified audio track, with a video
/// stream, and sharing a screen.
#[derive(Default)]
struct PeerSets {
    sfu: Vec<SfuRemote>,
    audio: BTreeSet<DeviceId>,
    video: BTreeSet<DeviceId>,
    screens: BTreeSet<DeviceId>,
}

impl PeerSets {
    /// The peers to publish, when `voice` says something else (smooth video Task 2: a frame or a level that changes no
    /// peer publishes nothing, so the app's state is not cloned and the shell not re-rendered for it).
    fn due(&self, voice: &dilla_client::state::voice::VoiceState) -> Option<MediaPeers> {
        let peers = MediaPeers::of(&self.sfu, &self.audio, &self.video, &self.screens);
        peers.due(voice).then_some(peers)
    }
}

/// The call loop's remote-video arm: the new frames go to the window's feed (built there only while a stage draws them,
/// [`VideoFeed`]), and the peers are published only when a stream came or went.
#[cfg(feature = "share")]
fn on_videos(
    peers: &mut PeerSets,
    next: &RemoteVideos,
    own: Option<DeviceId>,
    voice: &dilla_client::state::voice::VoiceState,
    feed: &dyn VideoFeed,
) -> Option<MediaPeers> {
    (peers.video, peers.screens) = video_peers_of(next, own);
    feed.set_remote(next);
    peers.due(voice)
}

/// The media did not start (the room refused, no key in time, a moderator took this device out of the room): the call
/// ends, so the signalling never stays "in" a call nobody hears, and the client follows a move or says that the join
/// failed.
fn failed(
    ctx: &Ctx,
    links: &watch::Receiver<Option<Arc<MediaLink>>>,
    link: &MediaLink,
    feeder: tokio::task::JoinHandle<()>,
    cuts: &dilla_client::features::voice::CutWatch,
    e: &dilla_media::MediaError,
) {
    log::warn!("voice: the call's media did not start ({})", e.code());
    feeder.abort();
    // A join that failed because the person moved on (the instance dropped this device from the old call) says nothing
    // and leaves nothing: the leave would end the call that replaced it.
    if !is_current(links, link) {
        return;
    }
    drop(ctx.voice.start_failed(link.call_id, e.code(), cuts));
}

/// Whether a share's end (`Call::shares_ended`) is the call's current share of its kind going: `live` is what the call
/// holds of that kind now (`Call::share_frames`). An ended share takes itself out of the call before it is reported,
/// and this loop publishes shares in line, so a share still held when the end is read is a newer one that replaced it.
#[cfg(feature = "share")]
fn share_end_is_current(live: Option<u64>) -> bool {
    live.is_none()
}

#[cfg(feature = "share")]
fn set_kind(share: &mut LocalShare, kind: ShareKind, on: bool) {
    match kind {
        ShareKind::Camera => share.camera = on,
        ShareKind::Screen => {
            share.screen = on;
            if !on {
                share.screen_audio = false;
            }
        }
    }
}

/// A source the factory opened (or did not) for the share of `kind`, as the `generation`-th selection of that kind.
#[cfg(feature = "share")]
struct Opened {
    kind: ShareKind,
    generation: u64,
    /// The UI's token of the start ([`Command::ShareScreen`]); [`NO_TOKEN`] for a camera.
    token: u64,
    options: ShareOptions,
    ticket: StopTicket,
    /// It obeys `ticket`: a source that nothing stops at the press has no way into the call from here.
    result: Result<Stoppable, OpenError>,
}

/// Sets its flag when dropped: a selection whose waiting task goes away (the call's runtime shutting down with its
/// window) withdraws the open it waits for.
#[cfg(feature = "share")]
struct CancelOnDrop(Arc<AtomicBool>);

#[cfg(feature = "share")]
impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

/// The selections in flight, one per kind at most: a newer one, or switching the share off, withdraws the older one, and
/// whatever it opens late is dropped (its capture stops) without being published.
#[derive(Default)]
#[cfg(feature = "share")]
struct Opens {
    next: u64,
    pending: HashMap<ShareKind, (u64, Arc<AtomicBool>)>,
}

#[cfg(feature = "share")]
impl Opens {
    /// Asks the factory for a source off the call's loop; its answer comes back on `done`. A stop's press withdraws it too,
    /// whatever the loop awaits.
    fn start(
        &mut self,
        factory: &SourceFactory,
        done: &mpsc::UnboundedSender<Opened>,
        (kind, source): (ShareKind, Option<DesktopSource>),
        options: ShareOptions,
        token: u64,
        ticket: StopTicket,
    ) {
        self.withdraw(kind);
        self.next += 1;
        let generation = self.next;
        let cancel = Arc::new(AtomicBool::new(false));
        self.pending.insert(kind, (generation, cancel.clone()));
        let request = ShareRequest {
            kind,
            options,
            source,
            cancel: cancel.clone(),
        };
        let (factory, done) = (factory.clone(), done.clone());
        tokio::spawn(async move {
            let withdraw = CancelOnDrop(cancel);
            let mut opening = tokio::task::spawn_blocking(move || factory(&request));
            let opened = tokio::select! {
                opened = &mut opening => opened,
                () = ticket.pressed() => {
                    drop(withdraw);
                    opening.await
                }
            };
            let result = opened
                .unwrap_or_else(|e| Err(OpenError::Unavailable(e.to_string())))
                .map(|source| {
                    Stoppable::new(source, ticket.clone(), &tokio::runtime::Handle::current())
                });
            let _ = done.send(Opened {
                kind,
                generation,
                token,
                options,
                ticket,
                result,
            });
        });
    }

    /// Withdraws the selection of `kind` in flight, if any.
    fn withdraw(&mut self, kind: ShareKind) {
        if let Some((_, cancel)) = self.pending.remove(&kind) {
            cancel.store(true, Ordering::Release);
        }
    }

    /// The answer of a selection: kept when it is still the current one of its kind, dropped otherwise.
    fn finish<T>(&mut self, kind: ShareKind, generation: u64, result: T) -> Option<T> {
        match self.pending.get(&kind) {
            Some((current, _)) if *current == generation => {
                self.pending.remove(&kind);
                Some(result)
            }
            _ => None,
        }
    }
}

#[cfg(feature = "share")]
impl Drop for Opens {
    /// The call is over: a system picker still open closes, and no source that opens late is kept.
    fn drop(&mut self) {
        for (_, cancel) in self.pending.values() {
            cancel.store(true, Ordering::Release);
        }
    }
}

/// What the loop does with the screen share's application sound.
#[derive(Debug)]
#[cfg(feature = "share")]
enum Act {
    Nothing,
    Publish(AppSound),
    Unpublish,
}

/// The token of a start the UI did not name (a camera, or a screen start without a picker's source): no window's sound
/// names it, because the UI's tokens start at 1.
#[cfg(feature = "share")]
const NO_TOKEN: u64 = 0;

/// The screen share's application sound, decided in one place so the published sound is never another application's
/// than the one the live share shows (Task 44 fix rounds 1 to 4). Every answer is an [`Act`] that [`perform`] carries
/// out, and no order in which the loop handles its arms changes the outcome:
/// - A start carries its own sound ([`Command::ShareScreen`]); while it opens the running share (if any) keeps exactly
///   its own sound, and when it comes up its sound replaces the old one entirely (none: the old one goes). A start that
///   fails, is cancelled or is replaced by a newer start takes its sound with it.
/// - The window's application ([`Command::WindowSound`]) names its start by token and only ever reaches the share that
///   start brought up: waiting while it opens, at once once it is up, never after it failed, was replaced or stopped.
/// - The person's own choice ([`Command::AppAudio`]) applies to the running share at once and to the one opening when it
///   comes up, and no window's application replaces it afterwards.
#[derive(Default)]
#[cfg(feature = "share")]
struct AppSoundSlot {
    /// The start being opened (the newest; an older one was withdrawn with it).
    opening: Option<StartSound>,
    /// The start whose share is up.
    live: Option<StartSound>,
}

/// One start's sound.
#[derive(Clone)]
#[cfg(feature = "share")]
struct StartSound {
    token: u64,
    sound: Option<AppSound>,
    /// The person chose `sound`: a window's application no longer applies.
    person: bool,
}

#[cfg(feature = "share")]
impl AppSoundSlot {
    /// A screen share starts (`token`: the UI's; `chosen`: the sound section's state then, `ticket` its own). The running
    /// share keeps its sound until this one is up.
    fn started(&mut self, token: u64, chosen: &ShareSound, ticket: StopTicket) {
        let (sound, person) = match chosen {
            ShareSound::Person(app) => (app.clone().map(|app| (app, ticket)), true),
            // A share starts with no window's application of its own (`ShareSound::on_share`): it is looked up anew.
            ShareSound::Unset | ShareSound::Window(_) => (None, false),
        };
        self.opening = Some(StartSound {
            token,
            sound,
            person,
        });
    }

    /// `Command::AppAudio(source)`: the person's choice (`None`: no sound). Switching off always unpublishes whatever is
    /// published, with or without a share that is up.
    fn asked(&mut self, source: Option<AppSound>) -> Act {
        if let Some(opening) = &mut self.opening {
            opening.sound = source.clone();
            opening.person = true;
        }
        if let Some(live) = &mut self.live {
            live.sound = source.clone();
            live.person = true;
        }
        match source {
            Some(app) if self.live.is_some() => Act::Publish(app),
            Some(_) => Act::Nothing,
            None => Act::Unpublish,
        }
    }

    /// `Command::WindowSound`: the shared window's application, for the start `token`.
    fn window_found(&mut self, token: u64, app: Option<AppSound>) -> Act {
        let Some(app) = app else {
            return Act::Nothing;
        };
        let applies = |start: &Option<StartSound>| {
            start
                .as_ref()
                .is_some_and(|s| s.token == token && !s.person)
        };
        if applies(&self.opening) {
            if let Some(opening) = &mut self.opening {
                opening.sound = Some(app);
            }
            return Act::Nothing;
        }
        if applies(&self.live) {
            if let Some(live) = &mut self.live {
                live.sound = Some(app.clone());
            }
            return Act::Publish(app);
        }
        Act::Nothing
    }

    /// The start `token` opened: its share is up (replacing the old one, if any) with exactly its own sound, or none if
    /// that was stopped meanwhile.
    fn opened(&mut self, token: u64) -> Act {
        let start = match self.opening.take() {
            Some(start) if start.token == token => start,
            // Not the start being opened (`Opens::finish` drops those, so this does not happen): the share that is up
            // gets no sound, and nothing found later applies to it.
            other => {
                self.opening = other;
                StartSound {
                    token,
                    sound: None,
                    person: true,
                }
            }
        };
        let sound = start.sound.clone().filter(|(_, ticket)| !ticket.stopped());
        let act = sound.map_or(Act::Unpublish, Act::Publish);
        self.live = Some(start);
        act
    }

    /// The start `token` did not open or was cancelled: the running share (if any) is untouched, so its sound is too.
    fn not_opened(&mut self, token: u64) -> Act {
        if self.opening.as_ref().is_some_and(|s| s.token == token) {
            self.opening = None;
        }
        Act::Nothing
    }

    /// The start `token` opened but its track did not publish: the share is over, and its sound goes.
    fn down(&mut self, token: u64) -> Act {
        self.not_opened(token);
        self.live = None;
        Act::Unpublish
    }

    /// The screen share's source ended by itself: the share is over, and its sound goes with it. With none up, that share
    /// was stopped before its end was read: the end says nothing of the start that opens now.
    fn ended(&mut self) -> Act {
        if self.live.is_none() {
            return Act::Nothing;
        }
        self.stopped();
        Act::Unpublish
    }

    /// A screen share was stopped: what waited for it goes, and so does every later lookup.
    fn stopped(&mut self) {
        self.opening = None;
        self.live = None;
    }
}

/// Carries out an [`Act`].
#[cfg(feature = "share")]
async fn perform(ctx: &Ctx, call: &Call, act: Act) {
    match act {
        Act::Nothing => {}
        Act::Publish(app) => app_audio(ctx, call, Some(app)).await,
        Act::Unpublish => app_audio(ctx, call, None).await,
    }
}

/// Starts or stops the screen share's application sound (parity plan Package 3). Only with a running screen share; the
/// instance's sharing slot says whether the share carries sound. A capture that cannot start leaves the share silent and
/// says so; one that was stopped is silent too, whatever its publish answered, and says nothing.
#[cfg(feature = "share")]
async fn app_audio(ctx: &Ctx, call: &Call, source: Option<AppSound>) {
    let source = source.filter(|_| ctx.voice.share().screen);
    let mut on = false;
    if let Some((app, ticket)) = source {
        let published = call.publish_app_audio(&app, ticket.clone()).await;
        let mut shown = ctx.app_sound.lock().unwrap_or_else(|p| p.into_inner());
        // Under the lock a press takes to clear it: one that comes now clears it after this.
        if !ticket.stopped() {
            match published {
                Ok(_) => {
                    *shown = Some(app);
                    on = true;
                    ctx.voice.set_notice(None);
                }
                Err(e) => {
                    log::warn!("voice: the application sound did not start ({})", e.code());
                    ctx.voice.set_notice(Some(VoiceNotice::ShareWithoutSound));
                }
            }
        }
    }
    if !on {
        *ctx.app_sound.lock().unwrap_or_else(|p| p.into_inner()) = None;
        call.unpublish_app_audio().await;
    }
    let mut share = ctx.voice.share();
    if share.screen_audio != on {
        share.screen_audio = on;
        let _ = set_share(ctx, share).await;
    }
}

/// Tells the client what this device shares now; a refusal's stable code. What the person stopped meanwhile showed as off at
/// the press ([`CallSession::share`]), and stays so.
#[cfg(feature = "share")]
async fn set_share(ctx: &Ctx, share: LocalShare) -> Result<(), String> {
    let starts = ctx.starts.lock().unwrap_or_else(|p| p.into_inner()).clone();
    let stopped = move |share: &mut LocalShare| {
        for (kind, ticket) in starts {
            if ticket.stopped() {
                set_kind(share, kind, false);
            }
        }
    };
    match ctx.voice.set_share_unless(share, stopped).await {
        Ok(set) => set.map_err(|e| e.code().to_owned()),
        Err(_) => Err("stopped".to_owned()),
    }
}

/// Hands the call's newest own frames ([`dilla_media::Call::local_videos`]) to the window's own tiles, beside the call's
/// loop: a picture comes and goes there while the loop awaits a slot or a publish. Never returns.
#[cfg(feature = "share")]
async fn follow_own_tiles(ctx: &Ctx, mut local: watch::Receiver<LocalVideos>) {
    while local.changed().await.is_ok() {
        let next = local.borrow_and_update().clone();
        ctx.feed.set_local(&next);
        *ctx.local_videos.lock().unwrap_or_else(|p| p.into_inner()) = next;
    }
    std::future::pending().await
}

/// What is left of a stop, whose stream ended at the press: a selection in flight is withdrawn, the track is unpublished
/// and the instance's sharing slot is freed.
#[cfg(feature = "share")]
async fn stop_share(ctx: &Ctx, call: &Call, opens: &mut Opens, kind: ShareKind) {
    opens.withdraw(kind);
    call.unpublish_video(kind).await;
    if kind == ShareKind::Screen {
        // The share's sound goes with it.
        call.unpublish_app_audio().await;
    }
    let mut next = ctx.voice.share();
    set_kind(&mut next, kind, false);
    let _ = set_share(ctx, next).await;
}

/// The notice for a sharing slot the instance refused with `code`: all the call's sharers taken says so, any other
/// refusal says the share did not start.
#[cfg(feature = "share")]
fn refused_notice(code: &str) -> VoiceNotice {
    if code == "E_CALL_SHARERS_FULL" {
        VoiceNotice::ShareSlotsFull
    } else {
        VoiceNotice::ShareCancelled
    }
}

/// Whether a press of the camera button starts the camera: only when it is off and not on its way up. A press while it
/// opens (or shows its preview) stops it, so an impatient second press never opens the camera again.
#[cfg(feature = "share")]
pub fn camera_press_starts(share: &LocalShare, start: CameraStart) -> bool {
    !share.camera && start == CameraStart::Idle
}

/// The camera button's look: on (toggled) while the camera is up or on its way up, and opening (dimmed) from the press
/// until the camera's first frame.
#[cfg(feature = "share")]
pub fn camera_button(share: &LocalShare, start: CameraStart) -> (bool, bool) {
    (
        share.camera || start != CameraStart::Idle,
        start == CameraStart::Opening,
    )
}

/// The steps of a share's way up once its source opened ([`publish_share`]): the call's and the client's ([`LiveSteps`]);
/// the tests record them.
#[cfg(feature = "share")]
trait ShareSteps {
    type Preview;
    fn kind(&self) -> ShareKind;
    /// What this device shares now.
    fn share(&self) -> LocalShare;
    /// Holds the source until it is published; a camera shows on the own tile meanwhile ([`dilla_media::Preview`]).
    /// Dropped, it stops.
    fn preview(&self, source: Stoppable) -> Self::Preview;
    /// Shows `share` as on, once the instance gave a sharing slot for it when none is held; a refusal's stable code.
    async fn slot(&self, share: LocalShare) -> Result<(), String>;
    /// Whether a sharing slot is held already.
    async fn holds_slot(&self) -> bool;
    /// Whether a camera or a screen is being sent.
    fn sharing(&self) -> bool;
    /// Waits, for a bounded time, until the instance took back the slot of the share that stopped.
    async fn slot_withdrawn(&self);
    /// Shows this share as off again.
    fn take_out(&self);
    /// Publishes what is held; a failure's stable code (never the error's text, which may carry an address).
    async fn publish(&self, preview: Self::Preview, options: ShareOptions) -> Result<(), String>;
    /// Unpublishes the share (its track and its source).
    async fn unpublish(&self);
    /// Whether the person stopped this start: what its ticket says.
    fn stopped(&self) -> bool;
    /// The camera button's state; nothing for a screen, and nothing once stopped (the press showed that).
    fn start(&self, start: CameraStart);
    fn notice(&self, notice: VoiceNotice);
}

/// The real [`ShareSteps`].
#[cfg(feature = "share")]
struct LiveSteps<'a> {
    ctx: &'a Ctx,
    call: &'a Call,
    kind: ShareKind,
    ticket: StopTicket,
}

/// A source on its way up: the camera on the own tile, the screen nowhere yet.
#[cfg(feature = "share")]
enum Held {
    Camera(dilla_media::Preview),
    Screen(Stoppable),
}

#[cfg(feature = "share")]
impl ShareSteps for LiveSteps<'_> {
    type Preview = Held;
    fn kind(&self) -> ShareKind {
        self.kind
    }
    fn share(&self) -> LocalShare {
        self.ctx.voice.share()
    }
    fn preview(&self, source: Stoppable) -> Held {
        match self.kind {
            ShareKind::Camera => Held::Camera(self.call.preview_video(Box::new(source))),
            ShareKind::Screen => Held::Screen(source),
        }
    }
    async fn slot(&self, share: LocalShare) -> Result<(), String> {
        set_share(self.ctx, share).await
    }
    async fn holds_slot(&self) -> bool {
        self.ctx.voice.holds_share_slot().await
    }
    fn sharing(&self) -> bool {
        self.call.sharing()
    }
    async fn slot_withdrawn(&self) {
        self.call.share_withdrawn().await;
        self.ctx.voice.share_slot_withdrawn().await;
    }
    fn take_out(&self) {
        self.ctx.voice.share_stopped(self.kind == ShareKind::Screen);
    }
    async fn publish(&self, preview: Held, options: ShareOptions) -> Result<(), String> {
        match preview {
            Held::Camera(preview) => self.call.publish_preview(preview, options).await,
            Held::Screen(source) => {
                self.call
                    .publish_video_with(Box::new(source), options)
                    .await
            }
        }
        .map_err(|e| e.code().to_owned())
    }
    async fn unpublish(&self) {
        self.call.unpublish_video(self.kind).await;
    }
    fn stopped(&self) -> bool {
        self.ticket.stopped()
    }
    fn start(&self, start: CameraStart) {
        if self.kind == ShareKind::Camera {
            let ticket = self.ticket.clone();
            self.ctx
                .voice
                .set_camera_start(start, move || !ticket.stopped());
        }
    }
    fn notice(&self, notice: VoiceNotice) {
        self.ctx.voice.set_notice(Some(notice));
    }
}

/// Takes the sharing slot for `share`, which has this start's kind on. A slot that was held for a share which stopped
/// meanwhile is none: the instance takes it back with that share's track. So that is waited for and the slot asked for
/// again, and until it is given this share is only starting, not on.
#[cfg(feature = "share")]
async fn take_slot<S: ShareSteps>(steps: &S, share: LocalShare) -> Result<(), String> {
    let held = steps.holds_slot().await;
    steps.slot(share).await?;
    if held && !steps.stopped() && !steps.sharing() {
        steps.take_out();
        steps.start(CameraStart::Preview);
        steps.slot_withdrawn().await;
        if !steps.stopped() {
            steps.slot(share).await?;
        }
    }
    Ok(())
}

/// A share's way up once its source opened, or did not: the instance's sharing slot first, then the track. A camera's
/// picture goes on the own tile before both ("camera on takes forever", 2026-12-12): a preview, which never leaves the
/// device. A source that did not open, and a refused slot, publish nothing and say so; a publish that fails frees the slot
/// and says so too.
///
/// A start that was stopped publishes nothing more and says nothing. Its ticket decides that, not what a step answered: a
/// stopped publish may answer anything. Its slot is always freed here, for nobody reports a stopped stream's end.
#[cfg(feature = "share")]
async fn publish_share<S: ShareSteps>(
    steps: &S,
    result: Result<Stoppable, OpenError>,
    options: ShareOptions,
) -> Published {
    let kind = steps.kind();
    // Stopped before its first frame came: nothing is asked for.
    if steps.stopped() {
        steps.start(CameraStart::Idle);
        return Published::Kept;
    }
    let source = match result {
        Ok(source) => source,
        Err(e) => {
            steps.start(CameraStart::Idle);
            // A picker the person dismissed is their own choice: nothing is said.
            if let Some(notice) = open_failure(kind, &e) {
                steps.notice(notice);
            }
            return Published::Kept;
        }
    };
    let audio = source.has_audio();
    let preview = steps.preview(source);
    steps.start(CameraStart::Preview);
    let mut next = steps.share();
    set_kind(&mut next, kind, true);
    if kind == ShareKind::Screen {
        next.screen_audio = audio;
    }
    let asked = Instant::now();
    if let Err(code) = take_slot(steps, next).await {
        // All sharers taken, not in the call's room, ...: nothing is published, the own tile's picture goes.
        log::warn!("voice: the {kind:?} share's slot was refused ({code})");
        drop(preview);
        steps.start(CameraStart::Idle);
        if !steps.stopped() {
            steps.notice(refused_notice(&code));
        }
        return Published::Kept;
    }
    let slot = asked.elapsed();
    // Stopped while the slot was asked for: the request was let finish, so no second share request ran beside it.
    if steps.stopped() {
        drop(preview);
        release_slot(steps).await;
        return Published::Down;
    }
    let publishing = Instant::now();
    let published = steps.publish(preview, options).await;
    if steps.stopped() {
        steps.unpublish().await;
        release_slot(steps).await;
        return Published::Down;
    }
    if let Err(code) = published {
        log::warn!("voice: the {kind:?} share did not start ({code})");
        release_slot(steps).await;
        steps.notice(VoiceNotice::ShareCancelled);
        return Published::Down;
    }
    log::debug!(
        "{kind:?} publish: slot {}ms publish {}ms",
        slot.as_millis(),
        publishing.elapsed().as_millis()
    );
    steps.start(CameraStart::Idle);
    if kind == ShareKind::Screen && !audio {
        steps.notice(VoiceNotice::ShareWithoutSound);
    }
    Published::Up
}

/// The share's slot goes back to the instance (the share is off), and a camera is no longer starting.
#[cfg(feature = "share")]
async fn release_slot<S: ShareSteps>(steps: &S) {
    let mut off = steps.share();
    set_kind(&mut off, steps.kind(), false);
    let _ = steps.slot(off).await;
    steps.start(CameraStart::Idle);
}

/// What a source that did not open says: nothing for a cancelled choice (the person's own), `ShareCancelled` for any other
/// failure, which is logged with its code only.
#[cfg(feature = "share")]
fn open_failure(kind: ShareKind, e: &OpenError) -> Option<VoiceNotice> {
    if *e == OpenError::Cancelled {
        return None;
    }
    match kind {
        ShareKind::Camera => log::warn!("voice: the camera did not open ({})", open_code(e)),
        ShareKind::Screen => {
            log::warn!("voice: the {kind:?} share did not open ({})", open_code(e));
        }
    }
    Some(VoiceNotice::ShareCancelled)
}

/// Why a source did not open, for the log: only a code, never the system's text (it may name the camera or its path).
#[cfg(feature = "share")]
fn open_code(e: &OpenError) -> &'static str {
    match e {
        OpenError::Cancelled => "cancelled",
        OpenError::Unavailable(_) => "unavailable",
        OpenError::Timeout => "timeout",
    }
}

/// What [`publish_share`] did.
#[cfg(feature = "share")]
enum Published {
    /// The source is published: the share is up (or switched to it).
    Up,
    /// Nothing was published (the source did not open, or the instance refused): a running share is untouched.
    Kept,
    /// The track did not publish: the share's slot is freed, the share is over.
    Down,
}

/// The join of a call's media (final review M3, ruling R30). `join(withheld)` joins with the microphone withheld or
/// published. The moderation list the join was made from may be a moment old: a mute that landed meanwhile refuses the
/// microphone's publish (`E_ROOM`) and would fail the join. So a join that published a microphone (`retry`: there is
/// one to withhold) and failed in the room reads the list again (`muted_now`) and, when the member is server-muted now,
/// joins once more with the microphone withheld. Any other failure stands. Answers the join and whether its microphone
/// was withheld.
async fn join_withholding<C, J, JF, M, MF>(
    withheld: bool,
    retry: bool,
    mut join: J,
    muted_now: M,
) -> (Result<C, dilla_media::MediaError>, bool)
where
    J: FnMut(bool) -> JF,
    JF: std::future::Future<Output = Result<C, dilla_media::MediaError>>,
    M: FnOnce() -> MF,
    MF: std::future::Future<Output = bool>,
{
    match join(withheld).await {
        Err(dilla_media::MediaError::Room(e)) if retry && !withheld => {
            if muted_now().await {
                log::warn!(
                    "voice: the join's microphone was refused by a new server mute: joining with it withheld"
                );
                (join(true).await, true)
            } else {
                (Err(dilla_media::MediaError::Room(e)), false)
            }
        }
        r => (r, withheld),
    }
}

/// How many times a lifted moderator mute's microphone republish is tried (each try itself waits up to the media's
/// `REPUBLISH_WAIT` for the grant) before it is given up and the person told.
const REPUBLISH_TRIES: u8 = 3;

/// The microphone a moderator's mute took away, and its republish once the mute is lifted (final wave, T12). The SFU
/// unpublishes the microphone with the grant, so a lifted mute needs a new publish. One that fails stays owed, so the
/// loop's next pass tries again; after [`REPUBLISH_TRIES`] failures it is given up and the person is told, rather than
/// looking unmuted while sending nothing.
struct Regrant {
    /// A mute took the microphone away and it has not been published again.
    owed: bool,
    failures: u8,
}

impl Regrant {
    /// A join withheld its microphone (the member was server-muted): it is owed from the start.
    fn new(withheld: bool) -> Self {
        Self {
            owed: withheld,
            failures: 0,
        }
    }

    /// Whether this pass republishes the microphone: the moderator's mute is lifted and the microphone still owed. A
    /// mute in force owes it (again), with a fresh count of tries.
    fn due(&mut self, server_muted: bool) -> bool {
        if server_muted {
            self.owed = true;
            self.failures = 0;
            return false;
        }
        self.owed
    }

    /// The republish's outcome. Answers whether it failed for the last time: the person is told, and it is not tried
    /// again until another mute is lifted.
    fn landed(&mut self, ok: bool) -> bool {
        if ok {
            self.owed = false;
            self.failures = 0;
            return false;
        }
        self.failures += 1;
        if self.failures >= REPUBLISH_TRIES {
            self.owed = false;
            self.failures = 0;
            return true;
        }
        false
    }
}

/// The notice a media event shows; `None` for a "System default" stream that moved with the system default, which
/// failed nothing (as in Discord, the sound simply follows).
fn notice_of(e: MediaEvent) -> Option<VoiceNotice> {
    Some(match e {
        MediaEvent::EnhancedUnavailable => VoiceNotice::EnhancedUnavailable,
        MediaEvent::DevicesChanged(Side::Input) => VoiceNotice::MicSwitched,
        MediaEvent::DevicesChanged(Side::Output) => VoiceNotice::SpeakerSwitched,
        MediaEvent::SpeakerNotOpened => VoiceNotice::SpeakerNotOpened,
        MediaEvent::DefaultFollowed => return None,
        MediaEvent::MicLost => VoiceNotice::MicLost,
        MediaEvent::SpeakerLost => VoiceNotice::SpeakerLost,
        MediaEvent::EnhancedFailed => VoiceNotice::EnhancedFailed,
        // Connection statistics count reconnects (the pill says "Connecting"); no notice.
        MediaEvent::Reconnecting | MediaEvent::Reconnected => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use zeroize::Zeroizing;

    /// The desktop's platform as far as these tests go: push to talk applies, and it turns the sensitivity gate off (the
    /// desktop's microphone test's stage).
    fn platform() -> Platform {
        Platform::new(
            Arc::new(|| false),
            true,
            stage,
            std::time::Duration::from_secs(3),
        )
        .0
    }

    fn stage(v: &VoiceValues) -> dilla_media::gate::InputConfig {
        dilla_media::gate::InputConfig {
            gain: v.input_volume.min(200) as f32 / 100.0,
            gate: dilla_media::gate::SensitivityConfig {
                enabled: v.mode != InputMode::Ptt,
                auto: v.sensitivity_auto,
                threshold_db: v.sensitivity_db as f32,
            },
        }
    }

    /// A feed that counts the remote frames it was handed and keeps the newest.
    #[derive(Default)]
    struct Frames {
        remote: Mutex<usize>,
        newest: Mutex<Option<RemoteVideos>>,
    }

    impl VideoFeed for Frames {
        fn set_remote(&self, next: &RemoteVideos) {
            *self.remote.lock().unwrap() += 1;
            *self.newest.lock().unwrap() = Some(next.clone());
        }
        fn set_local(&self, _: &LocalVideos) {}
        fn clear(&self) {}
        fn badge_seq(&self) -> u64 {
            0
        }
        fn follow_settings(
            &self,
            _: &std::collections::BTreeMap<DeviceId, dilla_client::state::voice::ReceivedShare>,
        ) {
        }
        fn own_published(&self) -> Option<ShareQuality> {
            None
        }
    }

    /// Review M5: the share-quality glue runs when the client's state moved or a badge did (the own share's height or
    /// setting among them), not on every wake of the loop (a frame, a level).
    #[test]
    fn the_quality_glue_runs_only_on_a_change() {
        let mut glue = QualityGlue::default();
        let a = Arc::new(AppState::default());
        assert!(glue.due(&a, 0), "the first pass");
        assert!(!glue.due(&a, 0), "a wake with nothing new");
        assert!(!glue.due(&a.clone(), 0));
        assert!(glue.due(&a, 1), "a badge moved");
        let b = Arc::new(AppState::default());
        assert!(glue.due(&b, 1), "a new state");
        assert!(!glue.due(&b, 1));
    }

    /// Smooth video Task 3's last hop: the share cap the instance answered (`CallStarted::max_share_bitrate_bps`, on the
    /// call's `MediaLink`) reaches the options the call joins with; a link without one leaves the picked quality's own.
    #[test]
    fn the_share_cap_from_the_call_reaches_its_options() {
        let (_tx, epochs) = watch::channel(None);
        let link = |cap: Option<u64>| MediaLink {
            channel: dilla_client::state::ChannelId([1; 16]),
            call_id: [2; 16],
            group_id: [3; 16],
            url: String::new(),
            token: Zeroizing::new(String::new()),
            ice_servers: Vec::new(),
            max_share_bitrate_bps: cap,
            epochs: epochs.clone(),
        };
        let base = call_options(VoiceValues::default(), &platform());
        assert_eq!(
            with_share_cap(base, &link(Some(2_500_000))).share_cap_bps,
            Some(2_500_000)
        );
        let base = call_options(VoiceValues::default(), &platform());
        assert_eq!(with_share_cap(base, &link(None)).share_cap_bps, None);
    }

    /// Smooth video Task 2 (fix round 1: through the call loop's own arm, [`on_videos`]): remote frames at 30 fps for a
    /// second, sent on a watch as dilla-media sends them, publish the app's state once (the first frame, which brought
    /// the stream), not once per frame. Before: 30 publishes, each a clone of the whole `AppState` and a shell re-render
    /// on the UI thread. With no stage drawing, no image is built either.
    #[tokio::test]
    async fn remote_frames_do_not_rebuild_the_app() {
        let own = DeviceId([1; 16]);
        let bob = DeviceId([2; 16]);
        let key = dilla_media::StreamKey {
            device: bob.hex(),
            kind: ShareKind::Screen,
        };
        let frame = |n: u64| dilla_media::RemoteFrame {
            width: 2,
            height: 1,
            bgra: Arc::new(vec![0; 8]),
            frames: n,
            stream_height: 1,
        };
        let feed = Frames::default();
        let (tx, mut videos) = watch::channel(RemoteVideos::new());
        // The app's voice state as the publishes leave it (`Voice::set_media_peers`).
        let mut voice = dilla_client::state::voice::VoiceState::default();
        let mut peers = PeerSets {
            sfu: vec![SfuRemote::Device(bob)],
            ..PeerSets::default()
        };
        let mut publishes = 0;
        for n in 1..=30 {
            tx.send_modify(|v| {
                v.insert(key.clone(), frame(n));
            });
            videos.changed().await.expect("a frame");
            let next = videos.borrow_and_update().clone();
            if let Some(p) = on_videos(&mut peers, &next, Some(own), &voice, &feed) {
                publishes += 1;
                voice.sfu_remotes = p.remotes;
                voice.verified_peers = p.verified;
                voice.screen_streams = p.screens;
            }
        }
        assert_eq!(publishes, 1, "the stream's first frame only");
        assert_eq!(voice.screen_streams, BTreeSet::from([bob]));
        // Every frame reached the feed (the desktop's builds an image only while a stage draws: frames.rs's tests).
        assert_eq!(*feed.remote.lock().unwrap(), 30);
        assert_eq!(
            feed.newest.lock().unwrap().as_ref().map(|v| v[&key].frames),
            Some(30)
        );
    }

    /// Connection statistics, review I1: the client drops a call's link before it publishes the call's `Idle`, so the
    /// call's end lands while the session waits with no media. It resets the reconnects there: a later join of the same
    /// channel is a new call at 0, not the old call's count carried on.
    #[tokio::test]
    async fn a_leave_published_after_the_link_drops_resets_the_reconnects() {
        use crate::conn::LinkHealth;
        use dilla_client::calls::CallPhase;
        use dilla_client::state::ChannelId;
        let a = ChannelId([7; 16]);
        let state = |phase, channel: Option<ChannelId>| {
            let mut s = AppState::default();
            s.voice.call.phase = phase;
            s.voice.call.channel = channel;
            Arc::new(s)
        };
        let (_commands_tx, mut commands) = mpsc::unbounded_channel();
        let (links_tx, mut links) = watch::channel::<Option<Arc<MediaLink>>>(None);
        // The link already dropped; the state still says In.
        let (states_tx, mut states) = watch::channel(state(CallPhase::In, Some(a)));
        let health = Mutex::new(LinkHealth::default());
        {
            let mut h = health.lock().unwrap();
            h.joined(a);
            for _ in 0..3 {
                h.event(&MediaEvent::Reconnected);
            }
        }
        let mut pending = Pending::default();
        let driver = async {
            tokio::task::yield_now().await;
            states_tx.send_replace(state(CallPhase::Idle, None));
            tokio::task::yield_now().await;
            links_tx.send_replace(None);
        };
        let (rejoin, ()) = tokio::join!(
            idle_until_link(
                &mut commands,
                &mut links,
                &mut states,
                &health,
                &mut pending
            ),
            driver
        );
        assert!(rejoin, "a link change ends the wait");
        let mut h = health.lock().unwrap();
        assert_eq!(*h, LinkHealth::default(), "the call's end reset it");
        h.joined(a);
        assert_eq!(
            h.reconnects, 0,
            "a new call in the same channel starts at 0"
        );
    }

    /// Connection statistics, re-review minor: a leave's Idle published while the call's media ran is applied as soon as
    /// the call's loop returns, so a rejoin of the same channel that is already linked (no idle wait) starts at 0. A state
    /// already seen changes nothing.
    #[test]
    fn a_leave_published_during_the_call_is_caught_up_before_a_rejoin() {
        use crate::conn::LinkHealth;
        use dilla_client::calls::CallPhase;
        use dilla_client::state::ChannelId;
        let a = ChannelId([7; 16]);
        let state = |phase, channel: Option<ChannelId>| {
            let mut s = AppState::default();
            s.voice.call.phase = phase;
            s.voice.call.channel = channel;
            Arc::new(s)
        };
        let (states_tx, mut states) = watch::channel(state(CallPhase::In, Some(a)));
        states.borrow_and_update();
        let health = Mutex::new(LinkHealth::default());
        health.lock().unwrap().joined(a);
        health.lock().unwrap().event(&MediaEvent::Reconnected);
        catch_up_call_state(&mut states, &health);
        assert_eq!(health.lock().unwrap().reconnects, 1, "nothing new: kept");
        states_tx.send_replace(state(CallPhase::Idle, None));
        catch_up_call_state(&mut states, &health);
        let mut h = health.lock().unwrap();
        h.joined(a);
        assert_eq!(
            h.reconnects, 0,
            "the leave was caught up: the rejoin is a new call"
        );
    }

    /// Connection statistics (Decision 5): a reconnect is counted, never shown as a notice.
    #[test]
    fn reconnect_events_show_no_notice() {
        assert_eq!(notice_of(MediaEvent::Reconnecting), None);
        assert_eq!(notice_of(MediaEvent::Reconnected), None);
    }

    /// Linux audio devices, fix round 1: "System default" following a moved default shows no notice (nothing failed);
    /// a picked device that was lost still says so, naming the side that went (final review I1).
    #[test]
    fn a_followed_default_shows_no_notice_and_a_loss_still_does() {
        assert_eq!(notice_of(MediaEvent::DefaultFollowed), None);
        assert_eq!(
            notice_of(MediaEvent::DevicesChanged(Side::Input)),
            Some(VoiceNotice::MicSwitched)
        );
        assert_eq!(
            notice_of(MediaEvent::DevicesChanged(Side::Output)),
            Some(VoiceNotice::SpeakerSwitched)
        );
        assert_eq!(notice_of(MediaEvent::MicLost), Some(VoiceNotice::MicLost));
        // Task 6 review Minor 1: a picked speaker that never opened has a notice of its own.
        assert_eq!(
            notice_of(MediaEvent::SpeakerNotOpened),
            Some(VoiceNotice::SpeakerNotOpened)
        );
    }

    /// Final review M3 (ruling R30): a mute that lands while the join is under way refuses its microphone publish. The
    /// failed join reads the moderation list again and, when the member is server-muted now, joins once more with the
    /// microphone withheld; otherwise (not muted, a withheld join, no microphone to withhold, a device failure) the
    /// first failure stands, and nothing is tried twice.
    #[tokio::test]
    async fn a_join_refused_its_microphone_by_a_new_mute_joins_again_withheld() {
        use dilla_media::MediaError;
        let refused = || MediaError::Room("publish refused".into());
        let tries = std::cell::RefCell::new(Vec::new());
        let join = |w: bool| {
            tries.borrow_mut().push(w);
            let r = if w { Ok(7) } else { Err(refused()) };
            async move { r }
        };
        let (r, withheld) = join_withholding(false, true, join, || async { true }).await;
        assert_eq!((r.ok(), withheld), (Some(7), true));
        assert_eq!(*tries.borrow(), vec![false, true], "tried again, withheld");

        tries.borrow_mut().clear();
        let (r, withheld) = join_withholding(false, true, join, || async { false }).await;
        assert!(
            matches!(r, Err(MediaError::Room(_))) && !withheld,
            "not muted: the failure stands"
        );
        assert_eq!(*tries.borrow(), vec![false]);

        tries.borrow_mut().clear();
        let (r, _) = join_withholding(false, false, join, || async { true }).await;
        assert!(r.is_err(), "no microphone to withhold: no second try");
        assert_eq!(*tries.borrow(), vec![false]);

        tries.borrow_mut().clear();
        let audio = |w: bool| {
            tries.borrow_mut().push(w);
            async move { Err::<u8, _>(MediaError::Audio("no device".into())) }
        };
        let (r, _) = join_withholding(false, true, audio, || async { true }).await;
        assert!(
            matches!(r, Err(MediaError::Audio(_))),
            "a device failure is the listen-only path's"
        );
        assert_eq!(*tries.borrow(), vec![false]);
    }

    /// Final wave (T12): a lifted moderator mute republishes the microphone; a republish that fails stays owed, so the
    /// next pass tries again, and only after [`REPUBLISH_TRIES`] failures is it given up and the person told (the call
    /// would otherwise look unmuted and send nothing). A new mute owes it again; a republish that lands owes nothing.
    #[test]
    fn a_failed_microphone_republish_is_retried_then_told() {
        let mut r = Regrant::new(true);
        assert!(!r.due(true), "still muted: nothing to republish");
        assert!(r.due(false), "the mute was lifted");
        for _ in 1..REPUBLISH_TRIES {
            assert!(!r.landed(false), "a failed try is not yet final");
            assert!(r.due(false), "the next pass tries again");
        }
        assert!(r.landed(false), "the last failure is told");
        assert!(!r.due(false), "and then given up");
        // Muted again, then lifted: owed again, and a landed republish owes nothing more.
        assert!(!r.due(true));
        assert!(r.due(false));
        assert!(!r.landed(true));
        assert!(!r.due(false));
        // A join that was not withheld owes nothing until a mute comes.
        let mut r = Regrant::new(false);
        assert!(!r.due(false));
        assert!(!r.due(true));
        assert!(r.due(false));
    }

    const CALL_A: [u8; 16] = [1; 16];
    const CALL_B: [u8; 16] = [2; 16];
    const OPTIONS: ShareOptions = ShareOptions {
        resolution: dilla_media::ShareResolution::P720,
        fps: 15,
    };

    /// A ticket that nothing stops.
    fn a_ticket() -> StopTicket {
        Stops::default().ticket(Stream::Camera)
    }

    fn start(token: u64, call: [u8; 16]) -> Command {
        Command::ShareScreen {
            call,
            source: None,
            options: OPTIONS,
            token,
            sound: ShareSound::Unset,
            ticket: a_ticket(),
            sound_ticket: a_ticket(),
        }
    }

    /// What a list of kept commands is, for the assertions: (kind, call's first byte or token).
    fn shape(commands: &[Command]) -> Vec<(&'static str, u64)> {
        let byte = |call: &Option<[u8; 16]>| call.map_or(0, |c| u64::from(c[0]));
        commands
            .iter()
            .map(|c| match c {
                Command::ShareScreen { token, .. } => ("start", *token),
                Command::Share(ShareKind::Screen, _, _, call, _) => ("screen", byte(call)),
                Command::Share(ShareKind::Camera, _, _, call, _) => ("camera", byte(call)),
                Command::Quality(_, call) => ("quality", u64::from(call[0])),
                Command::AppAudio(_, call) => ("sound", byte(call)),
                Command::WindowSound(token, _) => ("window", *token),
                Command::Forget => ("forget", 0),
                Command::Sound(_) => ("sound-command", 0),
                Command::ConnStats(_) => ("conn-stats", 0),
            })
            .collect()
    }

    fn camera(on: bool, call: Option<[u8; 16]>) -> Command {
        Command::Share(ShareKind::Camera, on, OPTIONS, call, on.then(a_ticket))
    }

    /// Share-drop flake: a share made for a call before the session took it up runs in that call, the newest of each
    /// kind only; one made for another call is dropped.
    #[test]
    fn kept_commands_run_only_in_their_call_newest_of_each_kind() {
        let mut p = Pending::default();
        p.keep(start(1, CALL_A));
        p.keep(Command::Quality(OPTIONS, CALL_A));
        p.keep(start(2, CALL_A));
        p.keep(Command::Quality(OPTIONS, CALL_B));
        p.keep(camera(true, Some(CALL_A)));
        assert_eq!(
            shape(&p.take_for(CALL_A)),
            [("start", 2), ("camera", 1)],
            "the newest start and camera of call A, not call B's quality"
        );
        assert!(p.take_for(CALL_A).is_empty(), "taken once");
        assert!(p.take_for(CALL_B).is_empty(), "the rest was dropped");
    }

    /// Security review S1: a stop is never kept (nor dropped for naming another call or none): it cancels the kept
    /// start of its kind, whatever call that names, and the loop runs it at once.
    #[test]
    fn a_stop_cancels_the_kept_start_of_its_kind_and_is_never_kept() {
        let mut p = Pending::default();
        p.keep(camera(true, Some(CALL_A)));
        p.keep(start(1, CALL_B));
        p.keep(Command::AppAudio(None, Some(CALL_A)));
        assert!(p.kept.iter().all(|c| !c.is_stop()), "no stop kept");
        p.keep(camera(false, None));
        assert_eq!(shape(&p.kept), [("start", 1)], "the camera start went");
        p.keep(Command::Share(
            ShareKind::Screen,
            false,
            OPTIONS,
            Some(CALL_A),
            None,
        ));
        assert!(
            p.kept.is_empty(),
            "a stop naming call A cancels call B's start too"
        );
        assert!(camera(false, None).is_stop());
        assert!(Command::AppAudio(None, None).is_stop());
        assert!(!camera(true, Some(CALL_A)).is_stop());
    }

    /// A window's sound follows the start it names: kept with it, gone when a newer start or a stop replaces it, and
    /// never kept without one.
    #[test]
    fn a_kept_window_sound_follows_its_start() {
        let mut p = Pending::default();
        p.keep(Command::WindowSound(1, None));
        assert!(p.kept.is_empty(), "no start of its own");
        p.keep(start(1, CALL_A));
        p.keep(Command::WindowSound(1, None));
        assert_eq!(shape(&p.kept), [("start", 1), ("window", 1)]);
        assert!(p.wants(&Command::WindowSound(1, None), CALL_B));
        p.keep(start(2, CALL_A));
        assert_eq!(
            shape(&p.kept),
            [("start", 2)],
            "the replaced start's sound went"
        );
        p.keep(Command::WindowSound(2, None));
        p.keep(Command::Share(
            ShareKind::Screen,
            false,
            OPTIONS,
            None,
            None,
        ));
        assert!(p.kept.is_empty(), "a stop takes the start and its sound");
    }

    /// A call's loop takes its own commands and leaves the others for the call they name; a call whose media ended
    /// forgets what was kept for it.
    #[test]
    fn a_call_leaves_another_call_s_commands_and_forgets_its_own() {
        let mut p = Pending::default();
        assert!(!p.wants(&start(1, CALL_A), CALL_A));
        assert!(p.wants(&start(1, CALL_B), CALL_A));
        assert!(
            !p.wants(&Command::WindowSound(1, None), CALL_A),
            "no start kept"
        );
        p.keep(start(1, CALL_A));
        p.keep(Command::WindowSound(1, None));
        p.keep(camera(true, Some(CALL_B)));
        p.forget(CALL_A);
        assert_eq!(shape(&p.kept), [("camera", 2)]);
        assert_eq!(shape(&p.take_for(CALL_B)), [("camera", 2)]);
    }

    /// Security review S2: a new link keeps only its own call's starts (none without a link), and the window's call
    /// ending ([`Command::Forget`]) drops every kept start, so neither carries into a later call.
    #[test]
    fn a_new_link_or_the_call_s_end_drops_other_kept_starts() {
        let mut p = Pending::default();
        p.keep(start(1, CALL_A));
        p.keep(Command::WindowSound(1, None));
        p.keep(camera(true, Some(CALL_B)));
        p.retain_current(Some(CALL_B));
        assert_eq!(shape(&p.kept), [("camera", 2)], "only the new link's call");
        p.retain_current(None);
        assert!(p.kept.is_empty(), "no link, nothing kept");
        p.keep(start(2, CALL_A));
        p.keep(Command::Forget);
        assert!(p.kept.is_empty(), "the call's end drops the kept start");
        p.keep(start(3, CALL_A));
        assert_eq!(
            shape(&p.take_for(CALL_A)),
            [("start", 3)],
            "a press after the end is kept"
        );
    }

    /// Client review M1: the end of a share that a newer one replaced (the call holds a share of the kind when the end is
    /// read) is stale: the new share's flag, UI and sound stay. With nothing held, the end is the share's going.
    #[test]
    fn a_replaced_share_s_late_end_is_ignored() {
        assert!(!share_end_is_current(Some(0)), "a new share, no frame yet");
        assert!(!share_end_is_current(Some(120)));
        assert!(share_end_is_current(None));
    }

    fn app(pid: u32, label: &str) -> dilla_media::app_audio::AppSource {
        dilla_media::app_audio::AppSource {
            serial: u64::from(pid),
            pid,
            label: label.to_owned(),
        }
    }

    fn music() -> dilla_media::app_audio::AppSource {
        app(2, "Music")
    }

    /// What waits in the loop's command queue behind a start.
    enum Queued {
        Ask(Option<dilla_media::app_audio::AppSource>),
        Found(u64, Option<dilla_media::app_audio::AppSource>),
    }

    /// The slot driven the way the loop drives it, with what the session publishes (`published`: what the sound row
    /// shows). Commands queue in order; an open's end may be handled before what is queued (the loop's `select!` is
    /// not biased), so the tests say when the queue is handled ([`Sim::deliver`]).
    #[derive(Default)]
    struct Sim {
        slot: AppSoundSlot,
        published: Option<dilla_media::app_audio::AppSource>,
        live: bool,
        /// The token of the start being opened.
        opening: Option<u64>,
        queue: std::collections::VecDeque<Queued>,
    }

    impl Sim {
        fn run(&mut self, act: Act) {
            match act {
                Act::Nothing => {}
                Act::Publish((app, _)) => self.published = self.live.then_some(app),
                Act::Unpublish => self.published = None,
            }
        }

        /// The person picks a source: the UI's `share_source` sends one [`Command::ShareScreen`] with the sound
        /// section's state. What was sent before the start is handled before it.
        fn start(&mut self, token: u64, sound: &ShareSound) {
            self.deliver();
            self.slot.started(token, sound, a_ticket());
            self.opening = Some(token);
        }

        /// The person's own choice in the sound section.
        fn ask(&mut self, source: Option<dilla_media::app_audio::AppSource>) {
            self.queue.push_back(Queued::Ask(source));
        }

        /// The window's lookup lands.
        fn found(&mut self, token: u64, app: Option<dilla_media::app_audio::AppSource>) {
            self.queue.push_back(Queued::Found(token, app));
        }

        /// The loop handles what is queued.
        fn deliver(&mut self) {
            while let Some(q) = self.queue.pop_front() {
                let act = match q {
                    Queued::Ask(source) => self.slot.asked(source.map(|a| (a, a_ticket()))),
                    Queued::Found(token, app) => {
                        self.slot.window_found(token, app.map(|a| (a, a_ticket())))
                    }
                };
                self.run(act);
            }
        }

        /// The open ends: `Published::Up`, `Kept` (failed or cancelled) or `Down`.
        fn end(&mut self, outcome: Published) {
            let token = self.opening.take().expect("a start is opening");
            let act = match outcome {
                Published::Up => {
                    self.live = true;
                    self.slot.opened(token)
                }
                Published::Kept => self.slot.not_opened(token),
                Published::Down => {
                    self.live = false;
                    self.slot.down(token)
                }
            };
            self.run(act);
        }

        /// The share's source ends by itself (the loop's `ended` arm).
        fn ended(&mut self) {
            self.deliver();
            self.live = false;
            self.opening = None;
            let act = self.slot.ended();
            self.run(act);
        }

        /// The person stops the share.
        fn stop(&mut self) {
            self.deliver();
            self.slot.stopped();
            self.live = false;
            self.opening = None;
            self.published = None;
        }
    }

    /// A share running window `a`'s sound (start 1, its lookup, its open).
    fn live_with(a: &dilla_media::app_audio::AppSource) -> Sim {
        let mut sim = Sim::default();
        sim.start(1, &ShareSound::Unset);
        sim.found(1, Some(a.clone()));
        sim.deliver();
        sim.end(Published::Up);
        assert_eq!(sim.published.as_ref(), Some(a), "window A shares its sound");
        sim
    }

    /// Task 44 fix round 3: a share running window A's sound, switched to window B: while B opens, A's share keeps
    /// A's sound (B's application, found meanwhile, waits); B failing or being cancelled leaves A's sound published;
    /// B opening replaces it with B's.
    #[test]
    fn a_source_switch_keeps_the_old_sound_until_the_new_source_opens() {
        let (a, b) = (app(10, "A"), app(20, "B"));
        for outcome in [Published::Kept, Published::Up] {
            let mut sim = live_with(&a);
            // The switch to B (the UI's share_sound went Window(a) to Unset): nothing changes while B opens.
            sim.start(2, &ShareSound::Unset);
            sim.deliver();
            assert_eq!(sim.published, Some(a.clone()), "while B opens");
            sim.found(2, Some(b.clone()));
            sim.deliver();
            assert_eq!(sim.published, Some(a.clone()), "B's sound waits for B");
            let up = matches!(outcome, Published::Up);
            sim.end(outcome);
            assert_eq!(sim.published, Some(if up { b.clone() } else { a.clone() }));
            // B's lookup landing after a failed start is dropped.
            if !up {
                sim.found(2, Some(b.clone()));
                sim.deliver();
                assert_eq!(sim.published, Some(a.clone()), "a late B is dropped");
            }
        }
        // A window whose application is silent replaces A's sound with none once it opens.
        let mut sim = live_with(&a);
        sim.start(2, &ShareSound::Unset);
        sim.deliver();
        assert_eq!(sim.published, Some(a));
        sim.end(Published::Up);
        assert_eq!(sim.published, None);
    }

    /// Task 44 fix round 4: the start and its sound are one command, so the order in which a source's open and the
    /// queued commands are handled (the loop's `select!` is not biased) never matters: a switch from A to B, or a first
    /// share, ends with exactly the window's own application whether its lookup lands before or after the open, and
    /// B's share never carries A's sound, not even for one pass of the loop.
    #[test]
    fn a_switch_brings_the_new_window_s_sound_whichever_lands_first() {
        let (a, b) = (app(10, "A"), app(20, "B"));
        for lookup_first in [true, false] {
            let mut sim = live_with(&a);
            sim.start(2, &ShareSound::Unset);
            sim.found(2, Some(b.clone()));
            if lookup_first {
                sim.deliver();
                assert_eq!(
                    sim.published,
                    Some(a.clone()),
                    "A's share keeps A's sound while B opens"
                );
                sim.end(Published::Up);
            } else {
                // B opens before anything queued behind its start is handled.
                sim.end(Published::Up);
                assert_eq!(sim.published, None, "B's share never carries A's sound");
                sim.deliver();
            }
            assert_eq!(
                sim.published,
                Some(b.clone()),
                "lookup first: {lookup_first}"
            );
            // A first share, in either order.
            let mut sim = Sim::default();
            sim.start(1, &ShareSound::Unset);
            sim.found(1, Some(a.clone()));
            if lookup_first {
                sim.deliver();
                sim.end(Published::Up);
            } else {
                sim.end(Published::Up);
                assert_eq!(sim.published, None);
                sim.deliver();
            }
            assert_eq!(
                sim.published,
                Some(a.clone()),
                "first share, lookup first: {lookup_first}"
            );
        }
    }

    /// Task 44 fix round 4: window A's lookup lands while A is still opening, then the person picks B, which opens
    /// before its queued commands are handled: A's application never reaches B's share, and A's late lookup is dropped.
    #[test]
    fn a_superseded_start_s_sound_never_reaches_the_next_share() {
        let (a, b) = (app(10, "A"), app(20, "B"));
        let mut sim = Sim::default();
        sim.start(1, &ShareSound::Unset);
        sim.found(1, Some(a.clone()));
        sim.deliver();
        sim.start(2, &ShareSound::Unset);
        sim.end(Published::Up);
        assert_eq!(sim.published, None, "B's share never carries A's sound");
        sim.deliver();
        sim.found(1, Some(a.clone()));
        sim.deliver();
        assert_eq!(sim.published, None, "a late A is dropped");
        sim.found(2, Some(b.clone()));
        sim.deliver();
        assert_eq!(sim.published, Some(b));
    }

    /// Task 44 fix round 4: the person's own choice in the sound section, made while a source switch is still opening,
    /// applies to the running share at once and stays whatever the switch does: switched off, A's share goes silent
    /// immediately, stays silent when B fails, and B (opening) stays silent even when B's lookup was already on its way;
    /// an application chosen meanwhile plays at once and goes on with B.
    #[test]
    fn the_person_s_sound_choice_applies_at_once_during_a_switch() {
        let (a, b, x) = (app(10, "A"), app(20, "B"), app(30, "X"));
        for up in [false, true] {
            for lookup_before in [true, false] {
                let mut sim = live_with(&a);
                sim.start(2, &ShareSound::Unset);
                sim.deliver();
                if lookup_before {
                    sim.found(2, Some(b.clone()));
                }
                sim.ask(None);
                sim.deliver();
                assert_eq!(sim.published, None, "switched off at once");
                sim.found(2, Some(b.clone()));
                sim.deliver();
                assert_eq!(sim.published, None, "B's lookup never overrides the person");
                sim.end(if up { Published::Up } else { Published::Kept });
                assert_eq!(sim.published, None, "off stays off");
                sim.found(2, Some(b.clone()));
                sim.deliver();
                assert_eq!(sim.published, None, "a late B stays off");
            }
        }
        let mut sim = live_with(&a);
        sim.start(2, &ShareSound::Unset);
        sim.deliver();
        sim.ask(Some(x.clone()));
        sim.deliver();
        assert_eq!(
            sim.published,
            Some(x.clone()),
            "the chosen application at once"
        );
        sim.found(2, Some(b));
        sim.deliver();
        sim.end(Published::Up);
        assert_eq!(sim.published, Some(x), "and with B");
    }

    /// Task 44 fix round 4: two quick switches A to B to C, C opening before the queued commands are handled: C's share
    /// carries neither A's nor B's sound, only C's own once found, and B's lookup is dropped whenever it lands.
    #[test]
    fn two_quick_switches_keep_only_the_last_start_s_sound() {
        let (a, b, c) = (app(10, "A"), app(20, "B"), app(30, "C"));
        let mut sim = live_with(&a);
        sim.start(2, &ShareSound::Unset);
        sim.start(3, &ShareSound::Unset);
        sim.found(2, Some(b.clone()));
        sim.end(Published::Up);
        assert_eq!(
            sim.published, None,
            "C's share carries neither A's nor B's sound"
        );
        sim.deliver();
        assert_eq!(sim.published, None, "B's lookup is dropped");
        sim.found(3, Some(c.clone()));
        sim.deliver();
        assert_eq!(sim.published, Some(c.clone()));
        sim.found(2, Some(b));
        sim.deliver();
        assert_eq!(sim.published, Some(c));
    }

    /// Task 44 fix rounds 2 and 3: a window share whose application is found and whose open then fails leaves no
    /// sound for the next share (a screen, or a window with a silent application), and the person's own choice goes out.
    #[test]
    fn a_failed_window_share_leaves_no_sound_for_the_next_share() {
        let mut sim = Sim::default();
        sim.start(1, &ShareSound::Unset);
        sim.found(1, Some(music()));
        sim.deliver();
        sim.end(Published::Kept);
        sim.start(2, &ShareSound::Unset);
        sim.end(Published::Up);
        sim.deliver();
        assert_eq!(sim.published, None);
        // A person who switched the sound off gets none; one who chose an application gets it.
        let mut sim = Sim::default();
        sim.start(1, &ShareSound::Person(None));
        // The UI looks nothing up for a person who chose (voice/mod.rs `share_source`).
        sim.deliver();
        sim.end(Published::Up);
        assert_eq!(sim.published, None);
        let mut sim = Sim::default();
        sim.start(1, &ShareSound::Person(Some(app(30, "Radio"))));
        sim.deliver();
        sim.end(Published::Up);
        assert_eq!(sim.published, Some(app(30, "Radio")));
    }

    /// Task 44 fix round 3: a screen share whose track did not publish is over and its application sound goes with
    /// it ([`AppSoundSlot::down`] is what the loop performs), and a stop drops what waited and every late lookup.
    #[test]
    fn a_failed_screen_start_unpublishes_its_sound() {
        let mut sim = live_with(&music());
        sim.start(2, &ShareSound::Unset);
        sim.deliver();
        sim.end(Published::Down);
        assert_eq!(sim.published, None);
        let mut sim = live_with(&music());
        sim.stop();
        sim.found(1, Some(music()));
        sim.deliver();
        assert_eq!(sim.published, None, "a lookup after the stop is dropped");
    }

    /// Task 44 fix round 5: a screen share whose source ends by itself takes its application sound with it (what the
    /// session publishes, and so the sound row, is none), and nothing found or chosen later reaches the ended share.
    #[test]
    fn a_share_that_ends_by_itself_takes_its_sound_with_it() {
        let (a, x) = (app(10, "A"), app(30, "X"));
        let mut sim = live_with(&a);
        sim.ended();
        assert_eq!(sim.published, None, "the ended share's sound goes");
        // The row then reads the UI's sound, which the share's end clears too.
        assert_eq!(ShareSound::Window(a.clone()).ended().app(), None);
        sim.found(1, Some(a));
        sim.ask(Some(x));
        sim.deliver();
        assert_eq!(sim.published, None, "nothing reaches the ended share");
    }

    /// Task 44 fix round 5: the person switching the sound off unpublishes whatever is published, with or without a
    /// share that is up (a share still opening, or none at all).
    #[test]
    fn switching_the_sound_off_always_unpublishes() {
        for opening in [false, true] {
            let mut sim = Sim {
                published: Some(app(10, "A")),
                ..Sim::default()
            };
            if opening {
                sim.start(1, &ShareSound::Unset);
            }
            sim.ask(None);
            sim.deliver();
            assert_eq!(sim.published, None, "opening: {opening}");
        }
    }

    /// Share fix review I1: a dropped session waits only while a call's media is live. A call whose media already
    /// ended (and which is only closing its room) holds the drop up not at all; a live one holds it up until its media
    /// ends, however its task ends, and no longer than the bound.
    #[test]
    fn a_dropped_session_waits_only_while_a_call_s_media_is_live() {
        use std::time::{Duration, Instant};
        let live = Arc::new(MediaLive::default());
        // No call, or one that ended: at once, whatever the bound.
        let at = Instant::now();
        assert!(live.wait_ended(Duration::from_secs(3)));
        drop(live.begin());
        assert!(live.wait_ended(Duration::from_secs(3)));
        assert!(
            at.elapsed() < Duration::from_millis(500),
            "{:?}",
            at.elapsed()
        );
        // A live call: the bound passes without its end.
        let guard = live.begin();
        assert!(!live.wait_ended(Duration::from_millis(50)));
        // Its media ends on another thread: the wait ends with it, well before the bound.
        let at = Instant::now();
        let ender = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            drop(guard);
        });
        assert!(live.wait_ended(Duration::from_secs(3)));
        assert!(at.elapsed() < Duration::from_secs(1), "{:?}", at.elapsed());
        ender.join().unwrap();
    }

    /// Call fix round B1: a left call's room is open until its close ends. The window's next join waits for that
    /// ([`MediaLive::room_open`]), while a dropped session's wait stays on the media only (the close runs on after it).
    #[tokio::test(start_paused = true)]
    async fn a_left_call_s_room_stays_open_until_its_close_ends() {
        let live = Arc::new(MediaLive::default());
        assert!(!live.room_open(), "no call");
        let guard = live.begin();
        assert!(live.room_open(), "a live call's room is open");
        let (release, held) = tokio::sync::oneshot::channel::<()>();
        let close = tokio::spawn(close_room(
            guard.closing(),
            dilla_media::RoomCloses::default(),
            async move {
                let _ = held.await;
            },
        ));
        tokio::task::yield_now().await;
        assert!(
            live.wait_ended(std::time::Duration::ZERO),
            "the media ended: a dropped session does not wait for the close"
        );
        tokio::time::sleep(ROOM_CLOSE_WAIT / 2).await;
        assert!(
            live.room_open(),
            "the close is held open: the next join waits"
        );
        release.send(()).unwrap();
        close.await.unwrap();
        assert!(!live.room_open(), "the close ended: the next join goes on");
    }

    /// Call fix round B1 (review focus 3) and review I1: a close that never ends holds the next join for
    /// [`ROOM_CLOSE_WAIT`] only, which is less than a join's own bound (the desktop's `HANDOVER_WAIT`, its test). Then
    /// `close_room` returns, so the session's loop takes the next call's link and its media starts; the close runs on
    /// on the runtime, never cancelled, registered with the session's room closes (its drop waits for it).
    #[tokio::test(start_paused = true)]
    async fn a_room_close_that_hangs_does_not_hold_the_next_call() {
        let live = Arc::new(MediaLive::default());
        let closes = dilla_media::RoomCloses::default();
        let guard = live.begin();
        let ended = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let close_ended = ended.clone();
        let (release, held) = tokio::sync::oneshot::channel::<()>();
        let close = tokio::spawn(close_room(guard.closing(), closes.clone(), async move {
            let _ = held.await;
            close_ended.store(true, Ordering::SeqCst);
        }));
        tokio::time::sleep(ROOM_CLOSE_WAIT - std::time::Duration::from_millis(10)).await;
        assert!(live.room_open());
        assert!(!close.is_finished());
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        assert!(!live.room_open(), "past the bound the next join goes on");
        assert!(
            close.is_finished(),
            "the session's loop is free for the next call's media"
        );
        close.await.unwrap();
        // The next call's media starts while the old close still runs.
        let next = live.begin();
        assert!(live.room_open());
        tokio::time::sleep(std::time::Duration::from_secs(60)).await;
        assert!(!ended.load(Ordering::SeqCst), "the close still runs");
        // Released, the close is not polled before the registry's wait: that wait (the session drop's) covers it.
        release.send(()).unwrap();
        closes.closed().await;
        assert!(
            ended.load(Ordering::SeqCst),
            "the session's room closes waited for the close, which ran to its end"
        );
        drop(next);
    }

    /// Call fix review m2: two rooms closing at once (an old close handed to the runtime, a newer call's close) keep the
    /// room open until both ended; one ending never clears the other.
    #[test]
    fn overlapping_closes_do_not_clear_each_other() {
        let live = Arc::new(MediaLive::default());
        let a = live.begin().closing();
        let b = live.begin().closing();
        assert!(live.room_open());
        drop(a);
        assert!(live.room_open(), "b still closes");
        drop(b);
        assert!(!live.room_open());
    }

    /// session.ts `publishRtt` / `reportRtt`: a sample goes to the instance when it moved by [`RTT_STEP_MS`] or more
    /// since the last stored one (the first always), one report in flight at most; a refused one (429, 404) is not
    /// counted as sent, so the next sample tries again; clamped to 0..=5000.
    #[test]
    fn the_rtt_is_reported_when_it_moved_one_at_a_time() {
        let mut r = RttReport::default();
        assert_eq!(r.want(40), Some(40), "the first sample");
        assert_eq!(r.want(80), None, "one in flight");
        r.answered(40, true);
        assert_eq!(r.want(44), None, "moved less than the step");
        assert_eq!(r.want(45), Some(45));
        r.answered(45, false);
        assert_eq!(r.want(46), Some(46), "a refused report was not sent");
        r.answered(46, true);
        assert_eq!(r.want(9_999), Some(5000), "clamped");
    }

    /// w2-fix2 re-review: the ping read is polled beside the call loop's other arms, never awaited in one: a stalled
    /// read does not hold up a leave (or the room's end), it answers none after [`LINK_STALL`], one read is in flight at a
    /// time, and an answered read clears the slot for the next tick.
    #[tokio::test(start_paused = true)]
    async fn a_stalled_ping_read_never_holds_up_the_loop() {
        let mut ping = PingRead::default();
        ping.start(std::future::pending::<Option<u32>>());
        // A second tick while the first read stalls starts nothing new (it would answer at once).
        ping.start(std::future::ready(Some(5)));
        let started = tokio::time::Instant::now();
        let leave = std::future::ready(());
        let left = tokio::select! {
            biased;
            ms = ping.answer() => Err(ms),
            () = leave => Ok(()),
        };
        assert_eq!(left, Ok(()), "the leave is handled while the read stalls");
        assert_eq!(started.elapsed(), std::time::Duration::ZERO);
        assert_eq!(ping.answer().await, None, "a stalled read says none");
        assert_eq!(started.elapsed(), LINK_STALL);
        ping.start(std::future::ready(Some(42)));
        assert_eq!(ping.answer().await, Some(42), "the next tick reads again");
    }

    /// Connection statistics Task 4: closed, the 1 s clock never fires; opened, it fires at once and then every second.
    #[tokio::test(start_paused = true)]
    async fn conn_ticks_fire_once_a_second_only_while_open() {
        use crate::conn::ConnTicks;
        use std::time::Duration;
        let mut ticks = ConnTicks::default();
        let closed = tokio::time::timeout(Duration::from_secs(5), ticks.tick()).await;
        assert!(closed.is_err(), "closed: no tick within 5 s");
        ticks.set_open(true);
        let start = tokio::time::Instant::now();
        let mut at = Vec::new();
        for _ in 0..3 {
            ticks.tick().await;
            at.push(start.elapsed());
        }
        assert_eq!(
            at,
            [
                Duration::ZERO,
                Duration::from_secs(1),
                Duration::from_secs(2)
            ]
        );
    }

    /// Closing stops the clock; a call's loop starts its clock from the session's open flag, which the window's call
    /// ending ([`Command::Forget`]) clears, and which a link change keeps.
    #[tokio::test(start_paused = true)]
    async fn conn_ticks_stop_on_close_and_on_call_end() {
        use crate::conn::ConnTicks;
        use std::time::Duration;
        let mut ticks = ConnTicks::default();
        ticks.set_open(true);
        ticks.tick().await;
        ticks.set_open(false);
        let after = tokio::time::timeout(Duration::from_secs(5), ticks.tick()).await;
        assert!(after.is_err(), "closed: the ticks stopped");
        let mut pending = Pending::default();
        pending.keep(Command::ConnStats(true));
        pending.retain_current(None);
        assert_eq!(
            pending.conn,
            ConnOpen(true),
            "a link change keeps the statistics open"
        );
        assert!(pending.kept.is_empty(), "and keeps no command for it");
        pending.keep(Command::Forget);
        assert_eq!(pending.conn, ConnOpen(false), "the call's end closes them");
        let mut next_call = ConnTicks::default();
        next_call.set_open(pending.conn.0);
        assert!(!next_call.is_open(), "the next call's loop reads nothing");
    }

    /// The statistics' read says none after [`crate::conn::CONN_STALL`], as the dock's does after [`LINK_STALL`].
    #[tokio::test(start_paused = true)]
    async fn a_stalled_conn_read_says_none_after_900ms() {
        use crate::conn::CONN_STALL;
        let mut read: PingRead<'_, u32> = PingRead::stalling(CONN_STALL);
        read.start(std::future::pending::<Option<u32>>());
        let started = tokio::time::Instant::now();
        assert_eq!(read.answer().await, None);
        assert_eq!(started.elapsed(), CONN_STALL);
        assert_eq!(CONN_STALL, std::time::Duration::from_millis(900));
    }

    /// Decision 2's ruling: the dock's read and the RTT report stay on 2 s, with their 1.5 s stall.
    #[test]
    fn the_dock_read_stays_on_two_seconds() {
        assert_eq!(LINK_EVERY, std::time::Duration::from_secs(2));
        assert_eq!(LINK_STALL, std::time::Duration::from_millis(1_500));
        assert_eq!(PingRead::<'_, u32>::default().stall, LINK_STALL);
    }

    /// The UI's opening and closing reach the session as commands, in order.
    #[cfg(feature = "test-hooks")]
    #[test]
    fn conn_stats_is_recorded() {
        let session = CallSession::recording();
        session.conn_stats(true);
        session.conn_stats(false);
        let sent = session.sent();
        assert!(matches!(
            sent.as_slice(),
            [.., Command::ConnStats(true), Command::ConnStats(false)]
        ));
        assert_eq!(session.conn_snapshot(), None);
    }

    /// The rings come from the call, which measures what is played and sent (dilla-media `speaking`): the session runs
    /// no detector of its own, and reads neither the 100 ms levels nor the meter for a ring.
    #[test]
    fn the_session_reads_every_ring_from_the_call() {
        let source = include_str!("session.rs");
        let code = source.split("#[cfg(test)]").next().expect("the code");
        assert!(code.contains("call.remote_speaking()"));
        assert!(code.contains("call.local_speaking()"));
        assert!(code.contains("own_ring && own_sending"));
        // Copilot round (PR #294): the own ring starts from the call's value, not dark: one lit before the loop
        // subscribed is drawn.
        assert!(code.contains("let mut own_ring = *local_ring.borrow();"));
        assert!(!code.contains("let mut own_ring = false;"));
        assert!(!code.contains("call.local_audio_level()"));
        assert!(!code.contains("SpeakingDetector"));
    }

    /// Integration 3: what Settings -> Voice wrote (Task 19's values) is the call's microphone: its device, its noise
    /// choice, and echo cancellation and gain control switched off reach the call (ApmFlags, one copy in dilla-media).
    #[test]
    fn the_voice_settings_reach_the_call_mic() {
        let v = VoiceValues {
            input: Some("usb-mic".into()),
            noise: NoisePreference::Automatic,
            echo: false,
            agc: false,
            ..VoiceValues::default()
        };
        let o = call_options(v, &platform());
        match o.mic {
            Mic::Device { id, noise } => {
                assert_eq!(id.as_deref(), Some("usb-mic"));
                assert_eq!(noise, NoiseMode::Enhanced);
            }
            _ => panic!("a device microphone"),
        }
        assert!(!o.apm_flags.echo && !o.apm_flags.agc);
        let d = call_options(VoiceValues::default(), &platform());
        assert!(d.apm_flags.echo && d.apm_flags.agc, "on by default");
        assert!(matches!(
            d.mic,
            Mic::Device {
                id: None,
                noise: NoiseMode::Standard
            }
        ));
    }

    /// Task 7 (live bugs): the input volume, the sensitivity (automatic or a manual line) and the mode reach the call's
    /// input stage; push to talk turns the gate off (docs/user/voice.md: the microphone sends while the voice is over the
    /// line).
    #[test]
    fn call_options_carry_sensitivity_gain_and_mode() {
        let d = call_options(VoiceValues::default(), &platform());
        assert_eq!(d.input.gain, 1.0);
        assert!(
            d.input.gate.enabled && d.input.gate.auto,
            "voice activity, automatic line"
        );
        let v = VoiceValues {
            input_volume: 150,
            sensitivity_auto: false,
            sensitivity_db: -40,
            ..VoiceValues::default()
        };
        let o = call_options(v.clone(), &platform());
        assert_eq!(o.input.gain, 1.5);
        assert!(o.input.gate.enabled && !o.input.gate.auto);
        assert_eq!(o.input.gate.threshold_db, -40.0);
        let ptt = call_options(
            VoiceValues {
                mode: InputMode::Ptt,
                ..v
            },
            &platform(),
        );
        assert!(!ptt.input.gate.enabled, "push to talk: no gate");
        assert_eq!(ptt.input.gain, 1.5);
    }

    /// Task 7 (findings/mic-noise.md H4): a change in Settings -> Voice during a call reaches it on the loop's next pass,
    /// each to its own place: the device and the noise mode to the capture, echo and gain control to the processing,
    /// the input volume, the sensitivity and the mode to the input stage. The log line names modes and numbers only.
    #[test]
    fn changing_noise_or_sensitivity_in_a_call_applies_now() {
        let joined = MicSettings::of(&VoiceValues::default(), &platform());
        assert!(!joined.changes(&joined.clone()).any(), "nothing to apply");
        let noise = MicSettings::of(
            &VoiceValues {
                noise: NoisePreference::Automatic,
                ..VoiceValues::default()
            },
            &platform(),
        );
        assert_eq!(
            joined.changes(&noise),
            MicChanges {
                capture: true,
                ..MicChanges::default()
            }
        );
        assert_eq!(noise.noise, NoiseMode::Enhanced);
        let line = MicSettings::of(
            &VoiceValues {
                sensitivity_auto: false,
                sensitivity_db: -35,
                ..VoiceValues::default()
            },
            &platform(),
        );
        assert_eq!(
            joined.changes(&line),
            MicChanges {
                stage: true,
                ..MicChanges::default()
            }
        );
        let echo = MicSettings::of(
            &VoiceValues {
                echo: false,
                ..VoiceValues::default()
            },
            &platform(),
        );
        assert_eq!(
            joined.changes(&echo),
            MicChanges {
                apm: true,
                ..MicChanges::default()
            }
        );
        let device = MicSettings::of(
            &VoiceValues {
                input: Some("usb-mic".into()),
                input_volume: 80,
                ..VoiceValues::default()
            },
            &platform(),
        );
        assert_eq!(
            joined.changes(&device),
            MicChanges {
                capture: true,
                stage: true,
                ..MicChanges::default()
            }
        );
        assert_eq!(
            device.log_line(Some(NoiseMode::Standard)),
            "voice: mic chain: noise=standard (asked lightweight) echo=true agc=true mode=vad gate=auto gain=80%"
        );
        assert_eq!(
            line.log_line(None),
            "voice: mic chain: noise=none (asked lightweight) echo=true agc=true mode=vad gate=manual:-35dB gain=100%"
        );
    }

    /// A call whose device switch never finishes (a device that hangs on open), counting the switches asked of it.
    #[derive(Default)]
    struct HangingMic {
        switches: std::sync::atomic::AtomicU64,
    }

    impl CallMic for HangingMic {
        fn set_apm_flags(&self, _: ApmFlags) {}
        fn set_input(&self, _: dilla_media::gate::InputConfig) {}
        fn mic_mode(&self) -> Option<NoiseMode> {
            Some(NoiseMode::Standard)
        }
        fn switch_mic(&self, _: Option<String>, _: NoiseMode) -> Option<MicSwitchTask> {
            self.switches.fetch_add(1, Ordering::SeqCst);
            Some(Box::pin(std::future::pending()))
        }
        fn switch_speaker(&self, _: Option<String>) -> Option<SpeakerSwitchTask> {
            Some(Box::pin(std::future::pending()))
        }
    }

    /// Task 7 fix round 1 (review I1): a device or noise switch runs apart from the call's loop. While one hangs, the
    /// loop's passes go on, and leaving (the loop's state dropped) waits for nothing. (A mute waits for no pass at all:
    /// `the_follower_applies_every_mute`.)
    #[tokio::test(start_paused = true)]
    async fn a_pending_microphone_switch_never_holds_a_leave() {
        let call = HangingMic::default();
        let (switched_tx, mut switched) = mpsc::unbounded_channel();
        let mut mic = MicApplied::new(MicSettings::of(&VoiceValues::default(), &platform()));
        let enhanced = MicSettings::of(
            &VoiceValues {
                noise: NoisePreference::Automatic,
                ..VoiceValues::default()
            },
            &platform(),
        );
        let bound = std::time::Duration::from_secs(5);
        for _ in 0..2 {
            tokio::time::timeout(bound, mic.pass(&call, enhanced.clone(), &switched_tx))
                .await
                .expect("the pass does not wait for the switch");
        }
        assert_eq!(call.switches.load(Ordering::SeqCst), 1);
        assert!(switched.try_recv().is_err(), "the switch is still pending");
        // The leave: the loop's microphone state goes without waiting for the switch.
        drop(mic);
    }

    /// Records each switch as the loop asks for it; the switch's task never finishes.
    #[derive(Default)]
    struct OrderedMic {
        asked: Mutex<Vec<Option<String>>>,
        speakers: Mutex<Vec<Option<String>>>,
    }

    impl CallMic for OrderedMic {
        fn set_apm_flags(&self, _: ApmFlags) {}
        fn set_input(&self, _: dilla_media::gate::InputConfig) {}
        fn mic_mode(&self) -> Option<NoiseMode> {
            Some(NoiseMode::Standard)
        }
        fn switch_mic(&self, id: Option<String>, _: NoiseMode) -> Option<MicSwitchTask> {
            self.asked.lock().unwrap().push(id);
            Some(Box::pin(std::future::pending()))
        }
        fn switch_speaker(&self, id: Option<String>) -> Option<SpeakerSwitchTask> {
            self.speakers.lock().unwrap().push(id);
            Some(Box::pin(std::future::pending()))
        }
    }

    /// Final fix wave C2: two quick device switches, A then B, are asked of the call in that order within the loop's
    /// passes (the switch is queued there, not in its task: dilla-media `two_quick_microphone_switches_end_on_the_second`),
    /// and the applied settings say B.
    #[tokio::test]
    async fn two_quick_switches_are_asked_in_order_and_the_settings_say_the_last() {
        let call = OrderedMic::default();
        let (switched_tx, _switched) = mpsc::unbounded_channel();
        let mut mic = MicApplied::new(MicSettings::of(&VoiceValues::default(), &platform()));
        let on = |device: &str| {
            MicSettings::of(
                &VoiceValues {
                    input: Some(device.to_owned()),
                    ..VoiceValues::default()
                },
                &platform(),
            )
        };
        mic.pass(&call, on("usb"), &switched_tx).await;
        mic.pass(&call, on("builtin"), &switched_tx).await;
        assert_eq!(
            *call.asked.lock().unwrap(),
            vec![Some("usb".to_owned()), Some("builtin".to_owned())]
        );
        assert_eq!(mic.settings().input.as_deref(), Some("builtin"));
    }

    /// Task 6: the call joins on the saved Output device, and a pick of Output device during the call moves its speaker:
    /// two quick picks are asked of the call in order, a pass with the same output asks nothing, and no microphone
    /// switch comes with them.
    #[tokio::test]
    async fn the_call_plays_on_the_output_device_and_follows_a_pick() {
        let on = |device: Option<&str>| VoiceValues {
            output: device.map(str::to_owned),
            ..VoiceValues::default()
        };
        assert_eq!(
            call_options(on(Some("headset")), &platform())
                .speaker
                .as_deref(),
            Some("headset")
        );
        assert_eq!(call_options(on(None), &platform()).speaker, None);

        let call = OrderedMic::default();
        let (switched_tx, _switched) = mpsc::unbounded_channel();
        let mut mic = MicApplied::new(MicSettings::of(&VoiceValues::default(), &platform()));
        for device in [Some("headset"), Some("speakers"), Some("speakers"), None] {
            mic.pass(
                &call,
                MicSettings::of(&on(device), &platform()),
                &switched_tx,
            )
            .await;
        }
        assert_eq!(
            *call.speakers.lock().unwrap(),
            vec![
                Some("headset".to_owned()),
                Some("speakers".to_owned()),
                None
            ]
        );
        assert!(
            call.asked.lock().unwrap().is_empty(),
            "the microphone stays"
        );
        assert_eq!(mic.settings().output, None);
    }

    /// The call ends while a source still opens (the system's own picker, a camera that takes its time): it is told to give
    /// up.
    #[tokio::test]
    async fn a_dropped_opens_withdraws_every_open() {
        let (told, mut tells) = mpsc::unbounded_channel();
        let factory: SourceFactory = Arc::new(move |r: &ShareRequest| {
            let end = Instant::now() + std::time::Duration::from_secs(5);
            while !r.cancelled() && Instant::now() < end {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let _ = told.send(r.cancelled());
            Err(OpenError::Cancelled)
        });
        let (tx, _rx) = mpsc::unbounded_channel();
        let mut opens = Opens::default();
        for kind in [ShareKind::Camera, ShareKind::Screen] {
            opens.start(&factory, &tx, (kind, None), OPTIONS, NO_TOKEN, a_ticket());
        }
        drop(opens);
        for _ in 0..2 {
            assert_eq!(tells.recv().await, Some(true), "told to give up");
        }
    }

    /// Records what the loop hands the call's input stage.
    #[derive(Default)]
    struct StageMic {
        inputs: Mutex<Vec<dilla_media::gate::InputConfig>>,
    }

    impl CallMic for StageMic {
        fn set_apm_flags(&self, _: ApmFlags) {}
        fn set_input(&self, input: dilla_media::gate::InputConfig) {
            self.inputs.lock().unwrap().push(input);
        }
        fn mic_mode(&self) -> Option<NoiseMode> {
            Some(NoiseMode::Standard)
        }
        fn switch_mic(&self, _: Option<String>, _: NoiseMode) -> Option<MicSwitchTask> {
            None
        }
        fn switch_speaker(&self, _: Option<String>) -> Option<SpeakerSwitchTask> {
            None
        }
    }

    /// Live bug (alpha.41, Jonas: "it works for testing but it feels it doesnt set the threshold"): a manual line of
    /// -22 dB written as Settings -> Voice writes it, during a call and before one, reaches the call's input stage, and
    /// that stage sends a voiced -30 dB frame as silence and a -15 dB one whole.
    #[tokio::test]
    async fn a_manual_threshold_keeps_a_quieter_voice_out_of_the_call() {
        use dilla_client::features::voice_prefs::Setting;
        use dilla_media::gate::{InputConfig, InputStage};
        use dilla_media::voice::Voice;
        let dir = std::env::temp_dir().join(format!("dilla-line-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let prefs = dilla_client::prefs::Prefs::instance(&dir);
        let read = || MicSettings::of(&VoiceValues::read(&prefs), &platform());
        // A sine whose RMS is `db` dBFS, as voiced frames.
        let tone = |db: f32, frames: usize| -> Vec<Vec<i16>> {
            let amp = 10f32.powf(db / 20.0) * 2f32.sqrt();
            (0..frames)
                .map(|n| {
                    (0..dilla_media::noise::FRAME_SAMPLES)
                        .map(|i| {
                            let t = (n * dilla_media::noise::FRAME_SAMPLES + i) as f32 / 48_000.0;
                            ((std::f32::consts::TAU * 220.0 * t).sin() * amp * 32767.0) as i16
                        })
                        .collect()
                })
                .collect()
        };
        let sent = |cfg: InputConfig, db: f32| -> bool {
            let mut stage = InputStage::new(cfg);
            tone(db, 60).into_iter().skip(1).any(|mut f| {
                stage.process_samples(&mut f, Voice::Ahead(1.0));
                f.iter().any(|s| *s != 0)
            })
        };

        // During a call: the person turns automatic off and drags the line to -22 dB.
        let call = StageMic::default();
        let (switched_tx, _switched) = mpsc::unbounded_channel();
        let mut mic = MicApplied::new(read());
        VoiceValues::apply(&prefs, &Setting::SensitivityAuto(false)).unwrap();
        mic.pass(&call, read(), &switched_tx).await;
        VoiceValues::apply(&prefs, &Setting::Sensitivity(-22)).unwrap();
        mic.pass(&call, read(), &switched_tx).await;
        let applied = *call
            .inputs
            .lock()
            .unwrap()
            .last()
            .expect("the stage was set");
        assert!(applied.gate.enabled && !applied.gate.auto, "{applied:?}");
        assert_eq!(applied.gate.threshold_db, -22.0);
        assert!(
            !sent(applied, -30.0),
            "a -30 dB voice under a -22 dB line is not sent"
        );
        assert!(sent(applied, -15.0), "a -15 dB voice over it is");

        // The next call joins with it.
        let joined = call_options(VoiceValues::read(&prefs), &platform()).input;
        assert_eq!(joined, applied);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Package 8b (call/volume.ts `gainOf`): each other device in the call plays at its person's volume times the output
    /// volume, its stream at the person's stream volume; this device's own are not played.
    #[test]
    fn the_person_volumes_become_the_call_s_gains() {
        use dilla_client::state::voice::VoiceParticipant;
        let mut s = AppState::default();
        let channel = dilla_client::state::ChannelId([9; 16]);
        s.voice.call.channel = Some(channel);
        s.voice.place(
            channel,
            Some([9; 16]),
            vec![
                VoiceParticipant {
                    user_id: dilla_client::state::UserId([0xaa; 16]),
                    device_id: DeviceId([1; 16]),
                    flags: 0,
                    own: true,
                },
                VoiceParticipant {
                    user_id: dilla_client::state::UserId([0xbb; 16]),
                    device_id: DeviceId([2; 16]),
                    flags: 0,
                    own: false,
                },
            ],
        );
        let bob = "bb".repeat(16);
        let dev = "02".repeat(16);
        let mut v = VoiceValues::default();
        v.volumes.insert(bob.clone(), 50);
        v.stream_volumes.insert(bob, 0);
        v.output_volume = 200;
        let g = gains(&v, &s);
        assert_eq!(g.len(), 2, "the own device is not played: {g:?}");
        assert_eq!(g[&(dev.clone(), false)], 1.0, "50 % of 200 %");
        assert_eq!(g[&(dev, true)], 0.0, "the stream mute");
        s.voice.call.channel = None;
        assert!(gains(&v, &s).is_empty(), "no call, no gains");
    }

    /// What the camera's way up did, in order ([`Steps`]).
    #[derive(Clone, Debug, PartialEq)]
    enum Ev {
        Preview,
        PreviewStopped,
        Slot(bool),
        TakenOut,
        Withdrawn,
        Published,
        Unpublished,
        Start(CameraStart),
        Notice(VoiceNotice),
    }

    /// Recorded [`ShareSteps`]: the slot is granted unless `refuse`, the publish succeeds unless `fail`.
    struct Steps {
        kind: ShareKind,
        log: std::rc::Rc<std::cell::RefCell<Vec<Ev>>>,
        share: std::cell::Cell<LocalShare>,
        refuse: bool,
        fail: bool,
        /// The slot is held for a share that stopped, and whether it is given again.
        again: Option<bool>,
        /// The person's stop.
        stops: Stops,
        ticket: StopTicket,
        /// When set, the slot, or with `again` its way back to the instance (`.0`), or the publish (`.1`) answers only
        /// once notified: a request in flight.
        hold: (
            Option<std::rc::Rc<tokio::sync::Notify>>,
            Option<std::rc::Rc<tokio::sync::Notify>>,
        ),
        /// Notified when a held request has started.
        asked: std::rc::Rc<tokio::sync::Notify>,
    }

    impl Steps {
        fn of(kind: ShareKind) -> Self {
            let stops = Stops::default();
            Self {
                kind,
                log: Default::default(),
                share: Default::default(),
                refuse: false,
                fail: false,
                again: None,
                ticket: stops.ticket(Stream::Camera),
                stops,
                hold: (None, None),
                asked: Default::default(),
            }
        }

        fn log(&self) -> Vec<Ev> {
            self.log.borrow().clone()
        }

        fn stop(&self) {
            self.stops.press(Stream::Camera);
        }

        /// Whether `share` has this kind on.
        fn on(&self, share: LocalShare) -> bool {
            match self.kind {
                ShareKind::Camera => share.camera,
                ShareKind::Screen => share.screen,
            }
        }
    }

    /// The two kinds go up the same way, and stop the same way.
    const KINDS: [ShareKind; 2] = [ShareKind::Camera, ShareKind::Screen];

    /// The fake preview: dropped unpublished, it stops.
    struct FakePreview {
        log: std::rc::Rc<std::cell::RefCell<Vec<Ev>>>,
        live: bool,
    }

    impl Drop for FakePreview {
        fn drop(&mut self) {
            if self.live {
                self.log.borrow_mut().push(Ev::PreviewStopped);
            }
        }
    }

    impl ShareSteps for Steps {
        type Preview = FakePreview;
        fn kind(&self) -> ShareKind {
            self.kind
        }
        fn share(&self) -> LocalShare {
            self.share.get()
        }
        fn preview(&self, _source: Stoppable) -> FakePreview {
            self.log.borrow_mut().push(Ev::Preview);
            FakePreview {
                log: self.log.clone(),
                live: true,
            }
        }
        async fn slot(&self, share: LocalShare) -> Result<(), String> {
            let on = self.on(share);
            self.log.borrow_mut().push(Ev::Slot(on));
            if let (Some(held), true, None) = (&self.hold.0, on, self.again) {
                self.asked.notify_one();
                held.notified().await;
            }
            let asked_again = self.log.borrow().contains(&Ev::Withdrawn);
            if on && (self.refuse || asked_again && self.again == Some(false)) {
                return Err("E_CALL_SHARERS_FULL".to_owned());
            }
            self.share.set(share);
            Ok(())
        }
        async fn holds_slot(&self) -> bool {
            self.again.is_some()
        }
        fn sharing(&self) -> bool {
            self.again.is_none()
        }
        async fn slot_withdrawn(&self) {
            if let Some(held) = &self.hold.0 {
                self.asked.notify_one();
                held.notified().await;
            }
            self.log.borrow_mut().push(Ev::Withdrawn);
        }
        fn take_out(&self) {
            self.log.borrow_mut().push(Ev::TakenOut);
            let mut off = self.share.get();
            set_kind(&mut off, self.kind, false);
            self.share.set(off);
        }
        async fn publish(&self, mut preview: FakePreview, _: ShareOptions) -> Result<(), String> {
            if let Some(held) = &self.hold.1 {
                self.asked.notify_one();
                held.notified().await;
            }
            if self.fail {
                return Err("no".to_owned());
            }
            preview.live = false;
            self.log.borrow_mut().push(Ev::Published);
            Ok(())
        }
        async fn unpublish(&self) {
            self.log.borrow_mut().push(Ev::Unpublished);
        }
        fn stopped(&self) -> bool {
            self.ticket.stopped()
        }
        fn start(&self, start: CameraStart) {
            self.log.borrow_mut().push(Ev::Start(start));
        }
        fn notice(&self, notice: VoiceNotice) {
            self.log.borrow_mut().push(Ev::Notice(notice));
        }
    }

    fn a_source(kind: ShareKind) -> Result<Stoppable, OpenError> {
        let source = test_pattern(kind, OPTIONS);
        let runtime = tokio::runtime::Handle::current();
        Ok(Stoppable::new(source, a_ticket(), &runtime))
    }

    fn a_camera() -> Result<Stoppable, OpenError> {
        a_source(ShareKind::Camera)
    }

    /// "Camera on takes forever" (2026-12-12): a press while the camera opens is a stop, never a second open. The stop
    /// withdraws the open in flight (its camera gives up waiting), its late answer publishes nothing, and no other open
    /// starts: the camera ends off.
    #[tokio::test]
    async fn a_second_camera_press_while_opening_cancels() {
        let off = LocalShare::default();
        assert!(
            camera_press_starts(&off, CameraStart::Idle),
            "the first press starts"
        );
        assert!(
            !camera_press_starts(&off, CameraStart::Opening),
            "a press while opening stops"
        );
        assert!(
            !camera_press_starts(&off, CameraStart::Preview),
            "and while previewing"
        );
        let up = LocalShare {
            camera: true,
            ..LocalShare::default()
        };
        assert!(
            !camera_press_starts(&up, CameraStart::Idle),
            "a press on a running camera stops"
        );

        let opened = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let counted = opened.clone();
        let factory: SourceFactory = Arc::new(move |r: &ShareRequest| {
            counted.fetch_add(1, Ordering::SeqCst);
            // A camera that takes its time: it opens only once withdrawn.
            while !r.cancelled() {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            Err(OpenError::Cancelled)
        });
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut opens = Opens::default();
        let camera = (ShareKind::Camera, None);
        opens.start(&factory, &tx, camera, OPTIONS, NO_TOKEN, a_ticket());
        // The second press: `stop_share` withdraws it.
        opens.withdraw(ShareKind::Camera);
        let done = tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv())
            .await
            .expect("the withdrawn open gives up")
            .expect("its answer");
        assert!(
            opens
                .finish(done.kind, done.generation, done.result)
                .is_none(),
            "a withdrawn open publishes nothing"
        );
        assert!(opens.pending.is_empty(), "nothing is opening");
        assert_eq!(opened.load(Ordering::SeqCst), 1, "no second open started");
    }

    /// The camera button answers the press at once: on and opening (dimmed) from the press until the first frame, then
    /// on (not opening) while the preview shows and the slot is asked for, then on because the camera is up.
    #[tokio::test]
    async fn the_camera_button_shows_opening_until_the_first_frame() {
        let off = LocalShare::default();
        assert_eq!(
            camera_button(&off, CameraStart::Idle),
            (false, false),
            "off"
        );
        assert_eq!(
            camera_button(&off, CameraStart::Opening),
            (true, true),
            "opening"
        );
        assert_eq!(
            camera_button(&off, CameraStart::Preview),
            (true, false),
            "the first frame came"
        );
        let up = LocalShare {
            camera: true,
            ..LocalShare::default()
        };
        assert_eq!(camera_button(&up, CameraStart::Preview), (true, false));
        assert_eq!(camera_button(&up, CameraStart::Idle), (true, false), "up");
        // The open's answer (its first frame) is what ends "opening": nothing changes the start before it.
        let steps = Steps::of(ShareKind::Camera);
        assert!(matches!(
            publish_share(&steps, a_camera(), OPTIONS).await,
            Published::Up
        ));
        let log = steps.log();
        assert_eq!(log[0], Ev::Preview);
        assert_eq!(log[1], Ev::Start(CameraStart::Preview));
        assert_eq!(log.last(), Some(&Ev::Start(CameraStart::Idle)));
        assert!(steps.share().camera, "the camera is up");
        // An open that fails ends "opening" too, and says so.
        let steps = Steps::of(ShareKind::Camera);
        let failed = publish_share(&steps, Err(OpenError::Timeout), OPTIONS).await;
        assert!(matches!(failed, Published::Kept));
        assert_eq!(
            steps.log(),
            [
                Ev::Start(CameraStart::Idle),
                Ev::Notice(VoiceNotice::ShareCancelled)
            ]
        );
    }

    /// The own tile shows the camera from its first frame: the preview starts before the instance is asked for the slot,
    /// and the track is published (from the same preview) only once the slot is granted.
    #[tokio::test]
    async fn the_self_view_shows_before_the_slot_is_granted() {
        let steps = Steps::of(ShareKind::Camera);
        let up = publish_share(&steps, a_camera(), OPTIONS).await;
        assert!(matches!(up, Published::Up));
        assert_eq!(
            steps.log(),
            [
                Ev::Preview,
                Ev::Start(CameraStart::Preview),
                Ev::Slot(true),
                Ev::Published,
                Ev::Start(CameraStart::Idle),
            ]
        );
    }

    /// A refused slot (all sharers taken): nothing is published, the preview stops (the own tile's picture goes), the
    /// button is off again and the person is told the share did not start.
    #[tokio::test]
    async fn a_refused_slot_stops_the_preview_and_says_sharers_full() {
        let steps = Steps {
            refuse: true,
            ..Steps::of(ShareKind::Camera)
        };
        let kept = publish_share(&steps, a_camera(), OPTIONS).await;
        assert!(matches!(kept, Published::Kept));
        assert_eq!(
            steps.log(),
            [
                Ev::Preview,
                Ev::Start(CameraStart::Preview),
                Ev::Slot(true),
                Ev::PreviewStopped,
                Ev::Start(CameraStart::Idle),
                Ev::Notice(VoiceNotice::ShareSlotsFull),
            ]
        );
        assert!(!steps.share().camera);
        // A publish that fails after the slot frees it again, and says so too.
        let steps = Steps {
            fail: true,
            ..Steps::of(ShareKind::Camera)
        };
        assert!(matches!(
            publish_share(&steps, a_camera(), OPTIONS).await,
            Published::Down
        ));
        let log = steps.log();
        assert!(log.contains(&Ev::PreviewStopped), "{log:?}");
        assert_eq!(
            log[log.len() - 3..],
            [
                Ev::Slot(false),
                Ev::Start(CameraStart::Idle),
                Ev::Notice(VoiceNotice::ShareCancelled),
            ]
        );
        assert!(!steps.share().camera);
    }

    /// The slot was held for a share that stopped meanwhile, so it is asked for once more. The wait for that says only
    /// that the share starts, not that it is on; and an answer of "no" ends it as any refused slot does.
    #[tokio::test]
    async fn a_slot_asked_for_again_is_not_on_until_it_is_given() {
        for (kind, given) in KINDS.into_iter().flat_map(|k| [(k, true), (k, false)]) {
            let held = std::rc::Rc::new(tokio::sync::Notify::new());
            let steps = Steps {
                again: Some(given),
                hold: (Some(held.clone()), None),
                ..Steps::of(kind)
            };
            let during = async {
                steps.asked.notified().await;
                assert!(!steps.on(steps.share()), "{kind:?}: not on while it waits");
                let last = steps.log().pop();
                assert_eq!(last, Some(Ev::Start(CameraStart::Preview)), "{kind:?}");
                held.notify_one();
            };
            let (outcome, ()) =
                tokio::join!(publish_share(&steps, a_source(kind), OPTIONS), during);
            assert_eq!(matches!(outcome, Published::Up), given, "{kind:?}");
            assert_eq!(steps.on(steps.share()), given, "{kind:?}");
            let start = [
                Ev::Preview,
                Ev::Start(CameraStart::Preview),
                Ev::Slot(true),
                Ev::TakenOut,
                Ev::Start(CameraStart::Preview),
                Ev::Withdrawn,
                Ev::Slot(true),
            ];
            let log = steps.log();
            assert_eq!(log[..start.len()], start, "{kind:?}");
            if !given {
                assert_eq!(
                    log[start.len()..],
                    [
                        Ev::PreviewStopped,
                        Ev::Start(CameraStart::Idle),
                        Ev::Notice(VoiceNotice::ShareSlotsFull),
                    ],
                    "{kind:?}"
                );
            }
        }
    }

    /// Stopped while that wait lasts: no slot is asked for again, and nothing is published or said.
    #[tokio::test]
    async fn a_stop_while_the_old_slot_goes_back_asks_for_no_other() {
        for kind in KINDS {
            let held = std::rc::Rc::new(tokio::sync::Notify::new());
            let steps = Steps {
                again: Some(true),
                hold: (Some(held.clone()), None),
                ..Steps::of(kind)
            };
            let outcome = stopped_while_held(&steps, &held, a_source(kind)).await;
            assert!(matches!(outcome, Published::Down), "{kind:?}");
            assert_eq!(
                steps.log()[5..],
                [
                    Ev::Withdrawn,
                    Ev::PreviewStopped,
                    Ev::Slot(false),
                    Ev::Start(CameraStart::Idle),
                ],
                "{kind:?}"
            );
        }
    }

    /// Only a full call is "sharers full"; any other refusal says the share did not start.
    #[test]
    fn refused_notice_names_a_full_call() {
        assert_eq!(
            refused_notice("E_CALL_SHARERS_FULL"),
            VoiceNotice::ShareSlotsFull
        );
        assert_eq!(refused_notice("E_FORBIDDEN"), VoiceNotice::ShareCancelled);
        assert_eq!(refused_notice("stopped"), VoiceNotice::ShareCancelled);
    }

    /// A dismissed picker says nothing for every kind of share; any other open failure says the share did not start.
    #[test]
    fn a_cancelled_open_says_nothing_other_failures_say_share_cancelled() {
        for kind in [ShareKind::Screen, ShareKind::Camera] {
            assert_eq!(open_failure(kind, &OpenError::Cancelled), None, "{kind:?}");
            for e in [
                OpenError::Unavailable("no such window".into()),
                OpenError::Timeout,
            ] {
                assert_eq!(
                    open_failure(kind, &e),
                    Some(VoiceNotice::ShareCancelled),
                    "{kind:?} {e:?}"
                );
            }
        }
    }

    /// A picker the person dismissed says nothing (the preview still ends); a real open failure still says the share
    /// did not start.
    #[tokio::test]
    async fn a_cancelled_picker_says_nothing() {
        let steps = Steps::of(ShareKind::Camera);
        let kept = publish_share(&steps, Err(OpenError::Cancelled), OPTIONS).await;
        assert!(matches!(kept, Published::Kept));
        let log = steps.log();
        assert_eq!(log, [Ev::Start(CameraStart::Idle)], "{log:?}");
        assert!(!log.iter().any(|e| matches!(e, Ev::Notice(_))), "{log:?}");
    }

    /// Presses the stop once the held request of `steps` has started, then lets it answer.
    async fn stopped_while_held(
        steps: &Steps,
        held: &tokio::sync::Notify,
        source: Result<Stoppable, OpenError>,
    ) -> Published {
        let press = async {
            steps.asked.notified().await;
            steps.stop();
            held.notify_one();
        };
        tokio::join!(publish_share(steps, source, OPTIONS), press).0
    }

    /// Fix round 1 (privacy): a share stopped while the instance is still asked for its slot is never published. The slot
    /// request is not dropped mid-way (no second share request runs beside it); once it answers, the preview stops, the
    /// slot is released in line and the share is off.
    #[tokio::test]
    async fn a_stop_while_the_slot_is_asked_publishes_nothing() {
        for kind in KINDS {
            let held = std::rc::Rc::new(tokio::sync::Notify::new());
            let steps = Steps {
                hold: (Some(held.clone()), None),
                ..Steps::of(kind)
            };
            let outcome = stopped_while_held(&steps, &held, a_source(kind)).await;
            assert!(matches!(outcome, Published::Down), "{kind:?}");
            assert_eq!(
                steps.log(),
                [
                    Ev::Preview,
                    Ev::Start(CameraStart::Preview),
                    Ev::Slot(true),
                    Ev::PreviewStopped,
                    Ev::Slot(false),
                    Ev::Start(CameraStart::Idle),
                ],
                "{kind:?}: never published, and the slot is released"
            );
            assert!(!steps.on(steps.share()), "{kind:?} is off");
        }
    }

    /// Final review of the alpha.36 batch, #7: a share stopped while its slot is asked for, and the slot then refused:
    /// nothing is published and it is off, but no "not available here" notice shows, for the person turned it off.
    #[tokio::test]
    async fn a_stop_before_a_refused_slot_shows_no_notice() {
        for kind in KINDS {
            let held = std::rc::Rc::new(tokio::sync::Notify::new());
            let steps = Steps {
                refuse: true,
                hold: (Some(held.clone()), None),
                ..Steps::of(kind)
            };
            let outcome = stopped_while_held(&steps, &held, a_source(kind)).await;
            assert!(matches!(outcome, Published::Kept), "{kind:?}");
            assert_eq!(
                steps.log(),
                [
                    Ev::Preview,
                    Ev::Start(CameraStart::Preview),
                    Ev::Slot(true),
                    Ev::PreviewStopped,
                    Ev::Start(CameraStart::Idle),
                ],
                "{kind:?}: no notice"
            );
            assert!(!steps.on(steps.share()), "{kind:?} is off");
        }
    }

    /// Fix round 1: a share stopped while its publish is in flight is unpublished as soon as the publish returns, whatever
    /// that answers, and its slot is released. Nothing is said of a publish that failed because of the stop.
    #[tokio::test]
    async fn a_stop_while_it_publishes_unpublishes_it_at_once() {
        for (kind, fail) in KINDS.into_iter().flat_map(|k| [(k, false), (k, true)]) {
            let held = std::rc::Rc::new(tokio::sync::Notify::new());
            let steps = Steps {
                fail,
                hold: (None, Some(held.clone())),
                ..Steps::of(kind)
            };
            let outcome = stopped_while_held(&steps, &held, a_source(kind)).await;
            assert!(matches!(outcome, Published::Down), "{kind:?}");
            assert_eq!(
                steps.log()[3..],
                [
                    if fail {
                        Ev::PreviewStopped
                    } else {
                        Ev::Published
                    },
                    Ev::Unpublished,
                    Ev::Slot(false),
                    Ev::Start(CameraStart::Idle),
                ],
                "{kind:?}, fails: {fail}"
            );
            assert!(!steps.on(steps.share()), "{kind:?} is off");
        }
    }

    /// A stop pressed before the first frame came is seen before the slot is even asked for, and an open that fails after it
    /// says nothing.
    #[tokio::test]
    async fn a_start_stopped_before_its_first_frame_asks_for_no_slot() {
        for kind in KINDS {
            for opened in [a_source(kind), Err(OpenError::Timeout)] {
                let steps = Steps::of(kind);
                steps.stop();
                let outcome = publish_share(&steps, opened, OPTIONS).await;
                assert!(matches!(outcome, Published::Kept));
                assert_eq!(steps.log(), [Ev::Start(CameraStart::Idle)], "{kind:?}");
            }
        }
    }

    /// A screen goes up as a camera does, and says when it carries no sound.
    #[tokio::test]
    async fn a_screen_without_sound_says_so_once_it_is_up() {
        let steps = Steps::of(ShareKind::Screen);
        let up = publish_share(&steps, a_source(ShareKind::Screen), OPTIONS).await;
        assert!(matches!(up, Published::Up));
        assert_eq!(
            steps.log().last(),
            Some(&Ev::Notice(VoiceNotice::ShareWithoutSound))
        );
        assert!(steps.share().screen && !steps.share().camera);
    }

    /// A stop pressed before the session's task ever ran: the start it is for is stopped already, a later one is not, and a
    /// stop of the screen stops its sound with it.
    #[cfg(feature = "test-hooks")]
    #[test]
    fn a_stop_sent_before_its_start_was_taken_up_still_stops_it() {
        let session = CallSession::recording();
        let sound = || ShareSound::Person(Some(music()));
        for on in [true, false, true] {
            session.share(ShareKind::Camera, on, OPTIONS, Some(CALL_A));
        }
        session.share_screen(None, OPTIONS, 1, sound(), CALL_A);
        session.window_sound(1, Some(music()));
        session.share(ShareKind::Screen, false, OPTIONS, None);
        session.share_screen(None, OPTIONS, 2, sound(), CALL_A);
        let stopped: Vec<Vec<bool>> = session
            .sent()
            .iter()
            .map(|c| match c {
                Command::Share(_, _, _, _, ticket) => ticket.iter().map(|t| t.stopped()).collect(),
                Command::ShareScreen {
                    ticket,
                    sound_ticket,
                    ..
                } => vec![ticket.stopped(), sound_ticket.stopped()],
                Command::WindowSound(_, app) => app.iter().map(|(_, t)| t.stopped()).collect(),
                _ => panic!("not sent here"),
            })
            .collect();
        let expected: [&[bool]; 7] = [
            &[true],
            &[],
            &[false],
            &[true, true],
            &[true],
            &[],
            &[false, false],
        ];
        assert_eq!(stopped, expected);
    }

    /// "No sound", and another application's: the sound there was stops at the press, the new one is not stopped by it, and
    /// the share goes on.
    #[cfg(feature = "test-hooks")]
    #[test]
    fn a_new_sound_stops_the_one_before_it_and_not_the_share() {
        let session = CallSession::recording();
        *session.app_sound.lock().unwrap() = Some(music());
        session.share_screen(None, OPTIONS, 1, ShareSound::Unset, CALL_A);
        session.app_audio(Some(music()), Some(CALL_A));
        assert_eq!(session.app_sound(), None, "the sound row follows the press");
        let sent = session.sent();
        let [
            Command::ShareScreen {
                ticket,
                sound_ticket,
                ..
            },
            Command::AppAudio(Some((_, chosen)), _),
        ] = &sent[..]
        else {
            panic!("a start and a sound");
        };
        assert!(sound_ticket.stopped() && !chosen.stopped() && !ticket.stopped());
        session.app_audio(None, Some(CALL_A));
        assert!(chosen.stopped() && !ticket.stopped());
    }

    /// The loop awaits something else and never hears the stop's command: the open gives up at the press all the same, and
    /// a source that opens in spite of it is let go without anyone looking at it.
    #[tokio::test]
    async fn a_stop_withdraws_an_open_while_the_loop_is_busy() {
        struct Gone(Box<dyn CaptureSource>, mpsc::UnboundedSender<()>);
        impl Drop for Gone {
            fn drop(&mut self) {
                let _ = self.1.send(());
            }
        }
        impl CaptureSource for Gone {
            fn kind(&self) -> ShareKind {
                self.0.kind()
            }
            fn size(&self) -> (u32, u32) {
                self.0.size()
            }
            fn fps(&self) -> u32 {
                self.0.fps()
            }
            fn pull(&mut self) -> dilla_media::Pull {
                self.0.pull()
            }
        }
        let (gone, mut went) = mpsc::unbounded_channel();
        let factory: SourceFactory = Arc::new(move |r: &ShareRequest| {
            let end = Instant::now() + std::time::Duration::from_secs(20);
            while !r.cancelled() {
                assert!(Instant::now() < end, "told to give up");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            Ok(Box::new(Gone(
                test_pattern(r.kind, r.options),
                gone.clone(),
            )))
        });
        let stops = Stops::default();
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut opens = Opens::default();
        let ticket = stops.ticket(Stream::Screen);
        let screen = (ShareKind::Screen, None);
        opens.start(&factory, &tx, screen, OPTIONS, NO_TOKEN, ticket);
        stops.press(Stream::Screen);
        let done = rx.recv().await.expect("its answer");
        assert!(done.ticket.stopped());
        let source = done.result.expect("it opened in spite of the stop");
        went.recv().await.expect("the capture goes");
        drop(source);
    }

    /// "No sound" pressed while the share it goes with opens: the share comes up without it, though the loop has not read
    /// that press yet.
    #[test]
    fn no_sound_pressed_while_the_share_opens_publishes_none() {
        let stops = Stops::default();
        let mut slot = AppSoundSlot::default();
        let chosen = ShareSound::Person(Some(music()));
        slot.started(1, &chosen, stops.ticket(Stream::AppSound));
        stops.press(Stream::AppSound);
        assert!(matches!(slot.opened(1), Act::Unpublish));
    }

    /// A share ends by itself, the person stops it before that is read, and shares again: the late end leaves the new start's
    /// sound alone.
    #[test]
    fn an_end_read_after_its_stop_leaves_the_next_starts_sound() {
        let mut slot = AppSoundSlot::default();
        slot.started(1, &ShareSound::Unset, a_ticket());
        slot.opened(1);
        slot.stopped();
        let chosen = ShareSound::Person(Some(music()));
        slot.started(2, &chosen, a_ticket());
        assert!(matches!(slot.ended(), Act::Nothing));
        assert!(matches!(slot.opened(2), Act::Publish((app, _)) if app == music()));
    }

    /// Soundboard Task 9 (moved with the call driver): a play answered after the leave reaches the session outside any
    /// call; it is never kept, so it starts nothing now and nothing in the next call. A sound command is no share
    /// command: it names no call and is never a stop the loop keeps.
    #[test]
    fn a_sound_outside_a_call_is_never_kept() {
        let play = SoundCommand::Play {
            source: "sound:a".into(),
            samples: Arc::from(vec![0i16; 4_800]),
        };
        let mut pending = Pending::default();
        pending.keep(Command::Sound(play));
        pending.keep(Command::Sound(SoundCommand::StopAll));
        assert!(pending.take_for([1; 16]).is_empty());
        assert!(pending.kept.is_empty());
        let c = Command::Sound(SoundCommand::StopAll);
        assert!(c.call().is_none() && !c.is_stop() && c.slot().is_none());
    }

    /// Phone voice plan, section 3 (`voiceRouteChanged`): a route change reopens the microphone and the speaker on the
    /// devices the applied settings name (the system default for none), and changes no setting.
    #[tokio::test]
    async fn a_route_change_reopens_the_microphone_and_the_speaker() {
        let call = OrderedMic::default();
        let (switched_tx, _switched) = mpsc::unbounded_channel();
        let headset = VoiceValues {
            input: Some("headset".to_owned()),
            ..VoiceValues::default()
        };
        let mut mic = MicApplied::new(MicSettings::of(&headset, &platform()));
        mic.reopen(&call, &switched_tx);
        assert_eq!(
            *call.asked.lock().unwrap(),
            vec![Some("headset".to_owned())]
        );
        assert_eq!(
            *call.speakers.lock().unwrap(),
            vec![None],
            "the system default output"
        );
        assert_eq!(mic.settings(), &MicSettings::of(&headset, &platform()));
    }

    /// Where push to talk does not apply (a phone), a push-to-talk mode in the settings is voice activity for the
    /// microphone's stage: its sensitivity gate stays on.
    #[test]
    fn a_platform_without_push_to_talk_keeps_the_gate() {
        let ptt = VoiceValues {
            mode: InputMode::Ptt,
            ..VoiceValues::default()
        };
        let desktop = MicSettings::of(&ptt, &platform());
        assert!(
            !desktop.stage.gate.enabled,
            "push to talk turns the gate off"
        );
        let mut phone = platform();
        phone.ptt_allowed = false;
        let on_phone = MicSettings::of(&ptt, &phone);
        assert_eq!(on_phone.mode, InputMode::Vad);
        assert!(on_phone.stage.gate.enabled);
    }

    /// Review M1 of S2: the call's loop wakes when the platform's hold is set or released, with nothing else changing, and
    /// its pass then lights the own ring again; a route change wakes it as a route change. With both senders gone it
    /// waits on nothing.
    #[tokio::test(start_paused = true)]
    async fn a_released_hold_wakes_the_loop_and_gives_the_ring_back() {
        let (platform, controls) = Platform::new(
            Arc::new(|| false),
            true,
            stage,
            std::time::Duration::from_secs(3),
        );
        let mut watch = PlatformWatch::new(&platform);
        let open = AppState::default();
        assert!(own_sends(&open, false, platform.held()));
        controls.hold(true);
        assert_eq!(watch.changed().await, PlatformChange::Hold);
        assert!(
            !own_sends(&open, false, platform.held()),
            "held: the ring stays dark"
        );
        controls.hold(false);
        assert_eq!(
            watch.changed().await,
            PlatformChange::Hold,
            "the release alone wakes it"
        );
        assert!(
            own_sends(&open, false, platform.held()),
            "released: the ring may light again"
        );
        controls.route_changed();
        assert_eq!(watch.changed().await, PlatformChange::Route);
        drop(controls);
        let waited =
            tokio::time::timeout(std::time::Duration::from_secs(60), watch.changed()).await;
        assert!(waited.is_err(), "nothing can change any more");
    }
}
