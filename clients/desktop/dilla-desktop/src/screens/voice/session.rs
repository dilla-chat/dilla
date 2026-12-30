//! The media side of this device's call (session.ts's media half): while `Client::voice().media()` holds a link, a
//! `dilla_media::Call` is in its LiveKit room with the call group's epoch keys, and what the person set (mute, deafen,
//! push to talk) is applied to it. What the media hears goes back into the voice slice: who is speaking, the device
//! notices, the shares that ended; every remote video stream's newest frame is kept here for the stage's tiles.
//!
//! The frame hook is process-wide, so one session runs per process (`dilla_media::MediaError::Busy` otherwise). It runs
//! on a runtime of its own: the client's runtime is the client's.

use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use dilla_client::Client;
use dilla_client::features::voice::{MediaLink, MicAsk, Voice};
use dilla_client::features::voice_prefs::values::{InputMode, NoisePreference, VoiceValues};
use dilla_client::features::voice_prefs::volume::{GainState, gain_of};
use dilla_client::state::voice::{CameraStart, LocalShare, SfuRemote, ShareSetting, VoiceNotice};
use dilla_client::state::{AppState, DeviceId};
use dilla_media::apm::ApmFlags;
use dilla_media::devices::AudioHost;
use dilla_media::noise::NoiseMode;
use dilla_media::sources::OpenError;
use dilla_media::sources::desktop::{self, DesktopSource};
use dilla_media::stop::{StopTicket, Stoppable, Stops, Stream};
use dilla_media::{
    Call, CallOptions, CaptureSource, EpochFeed, IceServer, LiveKitToken, LocalVideos, MediaEvent,
    Mic, MuteSwitch, RemoteVideos, ShareKind, ShareOptions, Side,
};
use tokio::sync::{mpsc, watch};
use zeroize::Zeroizing;

use super::frames::FrameFeed;

/// session.ts `ownGate`: the microphone sends (not muted, deafened or with push to talk up) and the call is not paused.
pub fn own_gate(s: &AppState, ptt_mode: bool) -> bool {
    mic_open(s, ptt_mode) && !s.voice.call.paused()
}

/// The devices drawn speaking: the remote ones whose ring the call lit (`remote`, hex, [`Call::remote_speaking`]: any
/// of their audio played over the line; this device's own entry, should the SFU ever send one back, is left out) and
/// this device while its own ring is lit and its microphone sends (`own_on`, [`Call::local_speaking`] and
/// [`own_gate`]).
pub fn speaking_set(
    remote: &BTreeSet<String>,
    own: Option<DeviceId>,
    own_on: bool,
) -> BTreeSet<DeviceId> {
    let mut set: BTreeSet<DeviceId> = remote
        .iter()
        .filter_map(|h| unhex(h).map(DeviceId))
        .collect();
    set.retain(|d| Some(*d) != own);
    if let (Some(own), true) = (own, own_on) {
        set.insert(own);
    }
    set
}

/// The call's microphone from Task 19's voice values: the chosen input, its noise choice (Automatic is the enhanced
/// suppressor where it runs, Lightweight libwebrtc's), echo cancellation and gain control as set, and the input stage
/// (the input volume and the sensitivity gate, which push to talk turns off). The call plays on the chosen output device.
pub fn call_options(v: VoiceValues) -> CallOptions {
    let mic = MicSettings::of(&v);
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
    pub fn of(v: &VoiceValues) -> Self {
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
            mode: v.mode,
            stage: crate::screens::voice_settings::mic_test::input_config(
                v.input_volume,
                v.mode,
                v.sensitivity_auto,
                v.sensitivity_db,
            ),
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
/// ([`follow_mute`]).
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
}

/// The person's own switches as the published state has them.
fn published(s: &AppState) -> MicAsk {
    MicAsk {
        muted: s.voice.self_mute,
        deafened: s.voice.self_deaf,
        ptt_held: s.voice.ptt_held,
    }
}

/// The person's own switches as they count now, for the microphone and for what is drawn alike: each is closed when the
/// published state or what was last asked closes it, and open only when both are open. So a press that closes counts at
/// once, and one that opens counts when the state says so too. A deafened device is muted. A moderator's mute is not in it.
pub fn own_switches(s: &AppState, ask: MicAsk) -> MicAsk {
    let state = published(s);
    let deafened = state.deafened || ask.deafened;
    MicAsk {
        muted: state.muted || ask.muted || deafened,
        deafened,
        ptt_held: state.ptt_held && ask.ptt_held,
    }
}

/// What the call's microphone should be now, `(muted, deafened)`, from the state and the ask ([`own_switches`]) and the
/// settings as they are now (review I2: the mode is read on every change of the state, so a switch to push to talk
/// mid-call applies at once, as session.ts `setMode` does). A moderator's mute closes it whatever is asked.
pub fn mic_want(prefs: &dilla_client::prefs::Prefs, s: &AppState, ask: MicAsk) -> (bool, bool) {
    let ptt = VoiceValues::read(prefs).mode == InputMode::Ptt;
    let (_, server_deaf) = dilla_client::features::voice_moderation::own_locked(s);
    let own = own_switches(s, ask);
    (!opens(s, own, ptt), own.deafened || server_deaf)
}

/// Applies `(muted, deafened)` ([`mic_want`]) as it is now and on every change of the state or the ask, and awaits nothing
/// else: nothing the call's loop or the client's publisher waits for can hold a mute back. Once no state can come any more
/// it applies `(true, true)` and returns; ended from outside (the call is over) or by a panic it applies the same as it
/// goes, also when it never ran. Nothing starts it again: a microphone whose follower is gone stays closed for the rest of its call. The ask's
/// sender says nothing of an end: it may outlive the client, and once it is gone the last ask stands.
fn follow_mute<F: FnMut((bool, bool))>(
    mut states: watch::Receiver<Arc<AppState>>,
    mut asks: watch::Receiver<MicAsk>,
    prefs: dilla_client::prefs::Prefs,
    apply: F,
) -> impl std::future::Future<Output = ()> + use<F> {
    let mut apply = EndsClosed(apply);
    async move {
        let mut applied = None;
        let mut asking = true;
        loop {
            // The ask last: it is the newer of the two.
            let s = states.borrow_and_update().clone();
            let ask = *asks.borrow_and_update();
            let want = mic_want(&prefs, &s, ask);
            if applied != Some(want) {
                (apply.0)(want);
                applied = Some(want);
            }
            tokio::select! {
                r = states.changed() => if r.is_err() { return },
                r = asks.changed(), if asking => asking = r.is_ok(),
            }
        }
    }
}

/// [`follow_mute`]'s end, whichever way it comes: the last thing applied is `(true, true)`.
struct EndsClosed<F: FnMut((bool, bool))>(F);

impl<F: FnMut((bool, bool))> Drop for EndsClosed<F> {
    fn drop(&mut self) {
        // Also when a panic ended it. A second panic, here, may not leave this drop: it would end the process.
        let close = std::panic::AssertUnwindSafe(|| (self.0)((true, true)));
        let _ = std::panic::catch_unwind(close);
    }
}

/// [`follow_mute`] for one call's `switch`, until `link`'s join is over ([`superseded`]): a leave or a move closes the
/// switch at once, also while the call still joins. The call's loop ends on the same condition ([`until_over`]), so a rejoin
/// of the same call gets a switch and a follower of its own.
fn follow_call(
    states: watch::Receiver<Arc<AppState>>,
    asks: watch::Receiver<MicAsk>,
    prefs: dilla_client::prefs::Prefs,
    links: watch::Receiver<Option<Arc<MediaLink>>>,
    link: Arc<MediaLink>,
    switch: MuteSwitch,
) -> impl std::future::Future<Output = ()> {
    let mute = follow_mute(
        states,
        asks,
        prefs,
        drive(switch, links.clone(), link.clone()),
    );
    async move {
        tokio::select! {
            biased;
            () = superseded(links, &link) => {}
            () = mute => {}
        }
    }
}

/// Runs a call's `follower` as a task of its own, ended when the set is dropped. It has run once when this returns: a task
/// that was only spawned waits until the caller does, and a join opens its devices first.
async fn follow_apart(
    follower: impl std::future::Future<Output = ()> + Send + 'static,
) -> tokio::task::JoinSet<()> {
    let mut set = tokio::task::JoinSet::new();
    set.spawn(follower);
    tokio::task::yield_now().await;
    set
}

/// What [`follow_call`] applies to: the call's own switch. The check here is for a leave or a move that lands after
/// [`follow_call`] looked at the link and before [`follow_mute`] reads the state, in one poll: that state has lost the call,
/// and with it a moderator's mute, and may not open the switch. (The client takes the link away before it publishes it.)
fn drive(
    switch: MuteSwitch,
    links: watch::Receiver<Option<Arc<MediaLink>>>,
    link: Arc<MediaLink>,
) -> impl FnMut((bool, bool)) {
    move |(muted, deafened)| {
        let over = !is_current(&links, &link);
        // The mute first: it is the one that may not wait.
        switch.set_muted(muted || over);
        switch.set_deafened(deafened || over);
    }
}

/// The microphone is open: not muted or deafened by this person or by a moderator (the call's community), and in
/// push-to-talk mode only while the key is held.
pub fn mic_open(s: &AppState, ptt_mode: bool) -> bool {
    opens(s, published(s), ptt_mode)
}

/// [`mic_open`] with the person's own switches as `own` has them.
fn opens(s: &AppState, own: MicAsk, ptt_mode: bool) -> bool {
    let (server_mute, _) = dilla_client::features::voice_moderation::own_locked(s);
    !(own.muted || own.deafened || server_mute) && (!ptt_mode || own.ptt_held)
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
/// never carries into this one ([`Pending`]). A stop is never kept or dropped: it applies at once to whatever share runs,
/// and cancels every kept start of its kind.
///
/// A start carries the ticket it took at its press ([`Stops`]): the stream stops itself at the press of its stop, so the
/// stop's command only does what is left of it (the slot, the sound's books).
pub enum Command {
    /// A camera share starts or stops, or the screen share stops (a screen share starts with [`Command::ShareScreen`]).
    /// A start names its call; a stop may name none (it applies whatever call runs), and has no ticket.
    Share(
        ShareKind,
        bool,
        ShareOptions,
        Option<[u8; 16]>,
        Option<StopTicket>,
    ),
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
        sound: crate::screens::voice::ShareSound,
        ticket: StopTicket,
        /// The ticket of `sound`, which "No sound" stops without the share.
        sound_ticket: StopTicket,
    },
    /// The application the shared window of the start `u64` plays, once found. It only ever reaches the share that start
    /// brought up, and never one whose sound the person chose.
    WindowSound(u64, Option<AppSound>),
    /// The stream quality changed while sharing in the call `[u8; 16]`: the running screen share goes on at it (the same
    /// source).
    Quality(ShareOptions, [u8; 16]),
    /// The person's own choice in the call it names: the running screen share carries the sound of this application from
    /// now on (`None`: no sound, a stop, which may name no call), and so does a share still opening.
    AppAudio(Option<AppSound>, Option<[u8; 16]>),
    /// The window's call ended (the person left, or was taken out): no start kept from before runs any more, not even in
    /// a rejoin of the same call id.
    Forget,
    /// The connection statistics opened (`true`) or closed: while open, the call's loop reads them once a second
    /// ([`super::conn::CONN_EVERY`]) beside the dock's 2 s read, into [`MediaSession::conn_snapshot`]. Names no call: it
    /// holds across a rejoin until it closes or the window's call ends ([`Command::Forget`]).
    ConnStats(bool),
    /// The soundboard's player (soundboard Task 9): runs at once in the call that runs, through its [`SoundFeeder`].
    /// Never kept: one that reaches the session outside a call is dropped, so a play answered after a leave starts
    /// nothing, in this call or the next.
    Sound(SoundCommand),
}

/// An application's sound for the screen share, and the ticket of the press that asked for it.
pub type AppSound = (dilla_media::app_audio::AppSource, StopTicket);

/// What the soundboard's player asks of the call's speaker mix ([`Command::Sound`]). Each sound is a source of the
/// call's own `PlayoutSink`, so it goes out through the output stream the call already has and never reaches the call
/// as media (see [`SoundFeeder`]).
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

/// The gain group every sound is in: the soundboard slider is its gain, and no person's volume applies.
pub const SOUND_GROUP: &str = "soundboard";
/// What the feeder pushes at a time: 10 ms at 48 kHz.
pub const SOUND_FRAME: usize = 480;
/// How often the call's loop feeds the playing sounds.
pub const SOUND_TICK: std::time::Duration = std::time::Duration::from_millis(10);
/// How far ahead of the speaker each sound is queued: 100 ms at 48 kHz, so a loop held up for less loses nothing, and
/// half the sink's 200 ms cap, so the cap never cuts a sound short.
pub const SOUND_LEAD: usize = 4_800;

/// How long a replacing sound waits for the slot its predecessor is giving back (the device callback empties it within
/// one callback, about 10 ms); past it the sound is skipped.
pub const SOUND_SLOT_WAIT: std::time::Duration = std::time::Duration::from_millis(100);

/// The source the About theme plays as in the call's speaker mix ([`SoundFeeder::offer_theme`]). It is in no gain
/// group: its gain is the loop's own (the About level times the output volume, lowered in a call).
pub const THEME_SOURCE: &str = "about-theme";

/// The About theme while this call's feeder plays it: the loop it claimed and what it queued of it.
struct ThemeFeed {
    tune: crate::screens::voice_settings::sounds::SharedLoop,
    /// Samples pushed to the call's mix: the silence that waits for the player's stream (`pad`), then the theme.
    pushed: usize,
    pad: usize,
    /// Where each take of the theme starts in what was pushed, and the loop's state before it: what a release goes
    /// back to. Only the takes the speaker has not finished are kept.
    marks: std::collections::VecDeque<(usize, crate::screens::voice_settings::sounds::LoopMark)>,
}

/// One playing sound: its samples and how far they are queued.
struct SoundFeed {
    samples: Arc<[i16]>,
    sent: usize,
    /// When it started to play; `None` while it waits for a slot (a replace in a full sink).
    started: Option<Instant>,
    /// When it was asked for.
    asked: Instant,
}

/// The call's soundboard sounds (plan R10): each is fed to the call's `PlayoutSink` in [`SOUND_FRAME`]s, kept
/// [`SOUND_LEAD`] ahead of the speaker by the wall clock, so the sink's 200 ms queue cap never truncates a 10 s clip.
/// One per call: made from [`dilla_media::Call::playout`] when the call joins and ended with it ([`SoundFeeder::end`]).
///
/// The sink is the call's own speaker mix: the one output stream of this process, which share audio never captures
/// (`dilla_media::app_audio`'s own-process exclusion) and which the echo canceller takes as its render reference. The
/// feeder opens no device and touches no capture, so a sound is never sent as call media.
///
/// It also plays the About theme while the call runs (A4, 2026-12-20): the call's loop watches the app's loop
/// (`sounds::current_loop`) and offers it here ([`SoundFeeder::offer_theme`]). The feeder claims it from the sounds
/// player at its next sample and keeps it [`SOUND_LEAD`] ahead as [`THEME_SOURCE`], so the theme is in the echo
/// canceller's render reference and a microphone on speakers does not send it to the call. When the feeder goes it
/// gives the loop back to the sounds player at the first sample the speaker has not played ([`SoundFeeder::release_theme`]).
/// The theme's slot is outside the soundboard's share ([`sound_slot_free`]): it takes any free slot, and the sounds
/// still have their whole share while it plays.
pub struct SoundFeeder {
    sink: dilla_media::playout::PlayoutSink,
    sounds: HashMap<String, SoundFeed>,
    /// This feeder as a loop's claimant (`SharedLoop::claim`).
    id: u64,
    /// The app's loop as last offered, while it is not over.
    offered: Option<crate::screens::voice_settings::sounds::SharedLoop>,
    /// The theme while this feeder plays it.
    theme: Option<ThemeFeed>,
    /// The offered theme is held silent for want of a slot, and that stall was logged.
    stalled: bool,
}

impl SoundFeeder {
    pub fn new(sink: dilla_media::playout::PlayoutSink) -> Self {
        Self {
            sink,
            sounds: HashMap::new(),
            id: crate::screens::voice_settings::sounds::next_feeder_id(),
            offered: None,
            theme: None,
            stalled: false,
        }
    }

    /// The app's loop is now `tune` (`None`: none): the feeder plays it from its next sample on, in place of the
    /// sounds player. A different loop than the one it plays lets that one go first (a replaced loop is already over).
    pub fn offer_theme(
        &mut self,
        tune: Option<crate::screens::voice_settings::sounds::SharedLoop>,
    ) {
        let same = match (&self.offered, &tune) {
            (Some(a), Some(b)) => a.same(b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.release_theme();
            self.offered = tune.filter(|t| !t.is_over());
        }
        self.feed_theme();
    }

    /// Gives the theme back to the sounds player: it goes on from the first sample the call's speaker has not played,
    /// by what the mix has actually consumed (`PlayoutSink::queued`), with its gain, ramp and fade as they were at that
    /// sample. What is still queued here is dropped with the source, so it neither repeats nor skips.
    pub fn release_theme(&mut self) {
        if let Some(feed) = self.theme.take() {
            let queued = self.sink.queued(THEME_SOURCE).unwrap_or(0);
            let first = feed.pushed.saturating_sub(queued);
            let from = if first < feed.pad {
                feed.marks.front().map(|(_, mark)| (*mark, 0))
            } else {
                feed.marks
                    .iter()
                    .rev()
                    .find(|(at, _)| *at <= first)
                    .map(|(at, mark)| (*mark, first - at))
            };
            feed.tune.release(self.id, from);
            self.sink.remove(THEME_SOURCE);
        }
        if let Some(tune) = self.offered.take() {
            tune.unhold(self.id);
        }
        self.stalled = false;
    }

    /// Claims the offered theme when it can (a free slot), and keeps [`SOUND_LEAD`] of it queued ahead of the call's
    /// speaker, by what the speaker has consumed; once it is over (its fade ended, or it was replaced) its source goes
    /// when the speaker has played the last of it.
    fn feed_theme(&mut self) {
        if self.theme.is_none() {
            let Some(tune) = &self.offered else { return };
            if tune.is_over() {
                self.offered = None;
                return;
            }
            // The theme is outside the soundboard's share: any free slot will do (review minor 4). With none, it never
            // plays outside the call's mix: the player holds it silent, moving on, until a slot frees.
            if !self.sink.has_free_slot() {
                if tune.hold_silent(self.id) && !self.stalled {
                    self.stalled = true;
                    log::info!("about theme: call mix full, held silent");
                }
                return;
            }
            let Some(pad) = tune.claim(self.id) else {
                return;
            };
            self.stalled = false;
            // The call starts where the player's stream ends: first the silence of what that stream still plays.
            let silence = [0i16; SOUND_FRAME];
            let mut left = pad;
            while left > 0 {
                let n = left.min(SOUND_FRAME);
                self.sink.push(THEME_SOURCE, &silence[..n]);
                left -= n;
            }
            self.theme = Some(ThemeFeed {
                tune: tune.clone(),
                pushed: pad,
                pad,
                marks: std::collections::VecDeque::new(),
            });
        }
        let Some(feed) = self.theme.as_mut() else {
            return;
        };
        let mut queued = self.sink.queued(THEME_SOURCE).unwrap_or(0);
        if feed.tune.is_over() {
            if queued == 0 {
                // The speaker has played the last of it: the player's slot lets it go.
                feed.tune.release(self.id, None);
                self.sink.remove(THEME_SOURCE);
                self.theme = None;
                self.offered = None;
            }
            return;
        }
        let mut frame = [0i16; SOUND_FRAME];
        while queued < SOUND_LEAD {
            let want = (SOUND_LEAD - queued).min(SOUND_FRAME);
            let (got, mark) = feed.tune.take(self.id, &mut frame[..want]);
            if got == 0 {
                break;
            }
            feed.marks.push_back((feed.pushed, mark));
            self.sink.push(THEME_SOURCE, &frame[..got]);
            feed.pushed += got;
            queued += got;
            if got < want {
                break;
            }
        }
        // Only the take the first unplayed sample is in, and those after it, are still needed.
        let first = feed.pushed.saturating_sub(queued);
        while feed.marks.len() >= 2 && feed.marks[1].0 <= first {
            feed.marks.pop_front();
        }
    }

    /// Whether this feeder plays the theme now.
    pub fn plays_theme(&self) -> bool {
        self.theme.is_some()
    }

    /// Whether the theme holds a slot of the sink now.
    fn theme_in_sink(&self) -> bool {
        self.theme.is_some() && self.sink.queued(THEME_SOURCE).is_some()
    }

    /// Runs one of the player's commands at `now`.
    pub fn apply(&mut self, command: SoundCommand, now: Instant) {
        match command {
            SoundCommand::Play { source, samples } => {
                let replacing = self.stop(&source);
                if samples.is_empty() {
                    return;
                }
                // Sounds take free slots and never evict a voice, and leave the last `VOICE_RESERVE` slots to voices
                // (final review M3): with none for them the play is skipped. A replace waits for the slot its
                // predecessor gives back (the speaker empties it within a callback), and then starts from its first
                // sample.
                if !replacing && !sound_slot_free(&self.sink, self.theme_in_sink()) {
                    log::info!("soundboard: a sound was skipped: no free playout slot");
                    return;
                }
                self.sounds.insert(
                    source,
                    SoundFeed {
                        samples,
                        sent: 0,
                        started: None,
                        asked: now,
                    },
                );
                self.feed(now);
            }
            SoundCommand::Stop { source } => {
                self.stop(&source);
            }
            SoundCommand::StopAll => self.stop_all(),
            SoundCommand::Gain(gain) => self.sink.set_gain(SOUND_GROUP, gain),
        }
    }

    /// Stops `source`; whether it was playing.
    fn stop(&mut self, source: &str) -> bool {
        let playing = self.sounds.remove(source).is_some();
        if playing {
            self.sink.remove(source);
        }
        playing
    }

    fn stop_all(&mut self) {
        for source in self.sounds.keys() {
            self.sink.remove(source);
        }
        self.sounds.clear();
    }

    /// Queues what is due of every sound, and of the theme, at `now`; a sound that has played out gives its slot back.
    pub fn feed(&mut self, now: Instant) {
        self.feed_theme();
        let theme = self.theme_in_sink();
        let sink = &self.sink;
        self.sounds.retain(|source, feed| {
            let started = match feed.started {
                Some(started) => started,
                None if sound_slot_free(sink, theme) => {
                    sink.group(source, SOUND_GROUP);
                    *feed.started.insert(now)
                }
                None => {
                    let gave_up = now.saturating_duration_since(feed.asked) > SOUND_SLOT_WAIT;
                    if gave_up {
                        log::info!("soundboard: a sound was skipped: no free playout slot");
                    }
                    return !gave_up;
                }
            };
            let played = (now.saturating_duration_since(started).as_secs_f64()
                * f64::from(dilla_media::noise::RATE)) as usize;
            let len = feed.samples.len();
            let due = played.saturating_add(SOUND_LEAD).min(len);
            while feed.sent < due {
                let end = (feed.sent + SOUND_FRAME).min(due);
                sink.push(source, &feed.samples[feed.sent..end]);
                feed.sent = end;
            }
            // Removed only once the speaker has had the last frame (a remove empties what is still queued).
            let done = feed.sent >= len && played >= len + SOUND_LEAD;
            if done {
                sink.remove(source);
            }
            !done
        });
    }

    /// No sound is playing, and no theme plays or waits for a slot.
    pub fn is_idle(&self) -> bool {
        self.sounds.is_empty() && self.theme.is_none() && self.offered.is_none()
    }

    /// The sources playing now.
    pub fn playing(&self) -> BTreeSet<String> {
        self.sounds.keys().cloned().collect()
    }

    /// The call ends: every sound stops at once ([`SoundCommand::StopAll`]) and the feeder goes with it.
    pub fn end(self) {
        drop(self);
    }
}

/// However the feeder goes (the call's end, a move, the session's drop cancelling the call's loop), its sounds stop
/// with it: none outlives its call.
impl Drop for SoundFeeder {
    fn drop(&mut self) {
        self.release_theme();
        self.stop_all();
    }
}

/// Whether a soundboard sound may take a slot now: as `PlayoutSink::has_free_sound_slot`, with the theme's slot (when
/// `theme` holds one) outside the count, so the theme never takes from the soundboard's share (review minor 4). The
/// theme takes its slot from the voices' reserve instead: one of `VOICE_RESERVE` while About plays in a call.
fn sound_slot_free(sink: &dilla_media::playout::PlayoutSink, theme: bool) -> bool {
    use dilla_media::playout::{SLOTS, VOICE_RESERVE};
    sink.has_free_slot()
        && sink.sources().saturating_sub(usize::from(theme)) < SLOTS - VOICE_RESERVE
}

/// The devices whose user plays a sound in this device's call at `now` (spec § 6: the speaking ring is driven from the
/// accepted play for the clip's length, not from a level), and when the first of those sounds ends.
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

/// [`speaking_set`] with the devices whose sound is playing ([`sound_ring`]) lit as well, this device's own included.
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
#[derive(Clone, Copy, PartialEq, Eq)]
enum Slot {
    Screen,
    Camera,
    Quality,
    AppAudio,
    /// The window's sound of the start `u64`.
    WindowSound(u64),
}

impl Command {
    /// The call the command was made for; `None` for the window's sound (it names its start by token instead), for a
    /// stop that names no call, and for [`Command::Forget`].
    fn call(&self) -> Option<[u8; 16]> {
        match self {
            Command::Share(_, _, _, call, _) | Command::AppAudio(_, call) => *call,
            Command::ShareScreen { call, .. } | Command::Quality(_, call) => Some(*call),
            Command::WindowSound(..)
            | Command::Forget
            | Command::Sound(_)
            | Command::ConnStats(_) => None,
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
            Command::Forget | Command::Sound(_) | Command::ConnStats(_) => return None,
        })
    }
}

/// When the call loop's share-quality glue runs (wire 10, review M5): on the first pass, and whenever the client's
/// state is a new snapshot or a badge moved (the own share's height or setting among them); never per frame.
#[derive(Default)]
struct QualityGlue {
    /// The snapshot and the badge counter the glue last ran at.
    seen: Option<(Arc<AppState>, u64)>,
}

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
struct Pending(Vec<Command>, ConnOpen);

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
                self.0.clear();
                self.1 = ConnOpen(false);
                return;
            }
            Command::ConnStats(open) => {
                self.1 = ConnOpen(open);
                return;
            }
            Command::WindowSound(token, _) if !self.starts(token) => return,
            // A sound outside its call is dropped (it never carries into a later one).
            Command::Sound(_) => return,
            _ => {}
        }
        self.cancel(&command);
        if !command.is_stop() {
            self.0.push(command);
        }
    }

    /// Drops the kept command of `command`'s kind; for the screen also the window's sound of the start it replaces
    /// (a newer start keeps its own).
    fn cancel(&mut self, command: &Command) {
        let slot = command.slot();
        self.0.retain(|c| c.slot() != slot);
        if slot == Some(Slot::Screen) {
            let token = match command {
                Command::ShareScreen { token, .. } => Some(*token),
                _ => None,
            };
            self.0
                .retain(|c| !matches!(c, Command::WindowSound(t, _) if Some(*t) != token));
        }
    }

    /// The link changed: only the commands for its call stay kept (none while there is no link).
    fn retain_current(&mut self, call: Option<[u8; 16]>) {
        match call {
            Some(call) => self.0 = self.take_for(call),
            None => self.0.clear(),
        }
    }

    /// Whether the kept screen start is the one `token` names.
    fn starts(&self, token: u64) -> bool {
        self.0
            .iter()
            .any(|c| matches!(c, Command::ShareScreen { token: t, .. } if *t == token))
    }

    /// Whether the loop of the call `call` leaves `command` for another call: it was made for another call, or it is the
    /// window's sound of a start kept for one.
    fn wants(&self, command: &Command, call: [u8; 16]) -> bool {
        match command {
            Command::WindowSound(token, _) => self.starts(*token),
            c => c.call() != Some(call),
        }
    }

    /// The kept commands made for `call`, in order; every other one is dropped.
    ///
    /// Residual carry-over: a start pressed in a call, the person's leave and a rejoin of the same call id (its room had
    /// not finished) all while this session's task never ran and the window's sync never saw the call end
    /// ([`Command::Forget`]) still runs in the rejoin, since it names that same id.
    fn take_for(&mut self, call: [u8; 16]) -> Vec<Command> {
        let mut kept: Vec<Command> = Vec::new();
        for c in std::mem::take(&mut self.0) {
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

    /// Drops the commands kept for `call` (its media ended: nothing more runs in it).
    fn forget(&mut self, call: [u8; 16]) {
        let starts: Vec<u64> = self
            .0
            .iter()
            .filter_map(|c| match c {
                Command::ShareScreen { call: c, token, .. } if *c == call => Some(*token),
                _ => None,
            })
            .collect();
        self.0.retain(|c| match c {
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
    /// A read that says none once `stall` has passed (the statistics' 1 s read: [`super::conn::CONN_STALL`]).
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
pub struct MediaSession {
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
    videos: Arc<Mutex<RemoteVideos>>,
    /// What this device sends, for its own tiles ([`MediaSession::local_videos`]).
    local_videos: Arc<Mutex<LocalVideos>>,
    /// Every stream's newest frame as the image its tile draws, built on the call's runtime; it wakes the window's
    /// repaint loop when a frame lands (smooth video Task 2).
    feed: Arc<FrameFeed>,
    /// The devices (hex) whose screen share carries sound.
    screen_sound: Arc<Mutex<BTreeSet<String>>>,
    /// The application the running screen share publishes the sound of ([`MediaSession::app_sound`]).
    app_sound: Arc<Mutex<Option<dilla_media::app_audio::AppSource>>>,
    /// The stops pressed so far: each press stops what was started before it, whatever the call's loop awaits.
    stops: Stops,
    /// Where a stop shows at its press; `None` for a recording session.
    voice: Option<Voice>,
    /// The connection statistics' latest snapshot ([`MediaSession::conn_snapshot`]).
    conn: super::conn::ConnSlot,
    /// Test hook: while it holds, [`run`] waits before it takes up a call's media link ([`MediaSession::hold_pickup`]).
    #[cfg(feature = "test-hooks")]
    hold: watch::Sender<bool>,
    /// Tests (the `testing` feature): see [`MediaSession::hold_microphone`].
    #[cfg(feature = "testing")]
    hold_mic: watch::Sender<dilla_media::room::PublishHold>,
    /// Test hook: the switch of the current call's microphone, or the last call's ([`MediaSession::mic_muted`]).
    #[cfg(feature = "test-hooks")]
    mic_switch: Arc<Mutex<Option<MuteSwitch>>>,
    /// Test hook: a recording session's commands, kept instead of run ([`MediaSession::recording`]).
    #[cfg(feature = "test-hooks")]
    recorded: Option<Mutex<mpsc::UnboundedReceiver<Command>>>,
}

/// What a share asks its [`SourceFactory`] for.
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

impl ShareRequest {
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }
}

/// Where share sources come from: called off the call's loop (it may wait for the portal's dialog or a camera), with
/// the request; an error is a selection that gives no source (cancelled or unavailable), which publishes nothing.
pub type SourceFactory =
    Arc<dyn Fn(&ShareRequest) -> Result<Box<dyn CaptureSource>, OpenError> + Send + Sync>;

/// The automation build (and a debug build with `DILLA_TEST_PATTERN=1`) shares the moving test pattern; everything else
/// the real sources (`dilla_media::sources`).
pub fn default_sources() -> SourceFactory {
    let test = cfg!(feature = "automation")
        || (cfg!(debug_assertions) && std::env::var("DILLA_TEST_PATTERN").is_ok_and(|v| v == "1"));
    if test {
        return Arc::new(|r: &ShareRequest| Ok(test_pattern(r.kind, r.options)));
    }
    Arc::new(real_source)
}

/// The moving test pattern at the asked size, at most 720p (it is drawn on the CPU).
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

/// The real sources: the camera, the chosen screen or window, or the portal's choice.
fn real_source(r: &ShareRequest) -> Result<Box<dyn CaptureSource>, OpenError> {
    let cancel = || r.cancelled();
    match r.kind {
        ShareKind::Camera => camera(&cancel),
        // The picker's choice, or (Linux on Wayland, no choice) the system portal's own dialog. Never a source nobody
        // chose: off the portal a request without a choice opens nothing.
        ShareKind::Screen => match &r.source {
            Some(s) => desktop::open(Some(s), r.options.fps, desktop::START_WAIT, &cancel),
            None if desktop::portal() => {
                desktop::open(None, r.options.fps, desktop::PORTAL_WAIT, &cancel)
            }
            None => Err(OpenError::Unavailable("no source was chosen".to_owned())),
        }
        .map(|c| Box::new(c) as Box<dyn CaptureSource>),
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn camera(cancel: &dyn Fn() -> bool) -> Result<Box<dyn CaptureSource>, OpenError> {
    dilla_media::sources::camera::open(None, desktop::START_WAIT, cancel)
        .map(|c| Box::new(c) as Box<dyn CaptureSource>)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn camera(_cancel: &dyn Fn() -> bool) -> Result<Box<dyn CaptureSource>, OpenError> {
    Err(OpenError::Unavailable(
        "no camera source on this system yet".to_owned(),
    ))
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

fn hex(b: &[u8; 16]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

impl MediaSession {
    pub fn start(client: &Client, sources: SourceFactory) -> std::io::Result<MediaSession> {
        Self::start_on(client, sources, dilla_media::devices::system())
    }

    /// As [`start`](MediaSession::start) on another audio host (a fake one in tests).
    pub fn start_on(
        client: &Client,
        sources: SourceFactory,
        host: Arc<dyn AudioHost>,
    ) -> std::io::Result<MediaSession> {
        Self::start_inner(
            client,
            sources,
            host,
            #[cfg(feature = "testing")]
            None,
        )
    }

    /// Tests (the `testing` feature): as [`start_on`](MediaSession::start_on), with every call's soundboard sounds
    /// played into `sink` (a recording one, `PlayoutSink::recording`) instead of the call's speaker.
    #[cfg(feature = "testing")]
    pub fn start_with_sink(
        client: &Client,
        sources: SourceFactory,
        host: Arc<dyn AudioHost>,
        sink: dilla_media::playout::PlayoutSink,
    ) -> std::io::Result<MediaSession> {
        Self::start_inner(client, sources, host, Some(sink))
    }

    fn start_inner(
        client: &Client,
        sources: SourceFactory,
        host: Arc<dyn AudioHost>,
        #[cfg(feature = "testing")] sound_sink: Option<dilla_media::playout::PlayoutSink>,
    ) -> std::io::Result<MediaSession> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("dilla-call")
            .enable_all()
            .build()?;
        let (commands, rx) = mpsc::unbounded_channel();
        let live = Arc::new(MediaLive::default());
        let room_closes = dilla_media::RoomCloses::default();
        let (closing, closed) = watch::channel(());
        let videos = Arc::new(Mutex::new(RemoteVideos::new()));
        let local_videos = Arc::new(Mutex::new(LocalVideos::new()));
        let feed = FrameFeed::on(runtime.handle().clone());
        let screen_sound = Arc::new(Mutex::new(BTreeSet::new()));
        let app_sound = Arc::new(Mutex::new(None));
        let health = Arc::new(Mutex::new(super::conn::LinkHealth::default()));
        let conn = super::conn::ConnSlot::default();
        #[cfg(feature = "test-hooks")]
        let (hold, held) = watch::channel(false);
        #[cfg(feature = "testing")]
        let hold_mic = watch::Sender::new(dilla_media::room::PublishHold::Off);
        #[cfg(feature = "test-hooks")]
        let mic_switch = Arc::new(Mutex::new(None));
        let ctx = Ctx {
            voice: client.voice(),
            states: client.state(),
            prefs: client.prefs(),
            videos: videos.clone(),
            local_videos: local_videos.clone(),
            feed: feed.clone(),
            screen_sound: screen_sound.clone(),
            app_sound: app_sound.clone(),
            starts: Mutex::default(),
            health,
            conn: conn.clone(),
            sources,
            host,
            live: live.clone(),
            room_closes: room_closes.clone(),
            closed,
            speaking_sent: Mutex::new(None),
            #[cfg(feature = "test-hooks")]
            held,
            #[cfg(feature = "testing")]
            hold_mic: hold_mic.clone(),
            #[cfg(feature = "test-hooks")]
            mic_switch: mic_switch.clone(),
            #[cfg(feature = "testing")]
            sound_sink,
        };
        let task = runtime.spawn(run(ctx, rx));
        Ok(MediaSession {
            running: Some((runtime, task)),
            commands: Some(commands),
            closing: Some(closing),
            live,
            room_closes,
            videos,
            local_videos,
            feed,
            screen_sound,
            app_sound,
            stops: Stops::default(),
            voice: Some(client.voice()),
            conn,
            #[cfg(feature = "test-hooks")]
            hold,
            #[cfg(feature = "testing")]
            hold_mic,
            #[cfg(feature = "test-hooks")]
            mic_switch,
            #[cfg(feature = "test-hooks")]
            recorded: None,
        })
    }

    /// Test hook: a session with no runtime and no call that keeps every command it is sent, so a test sees what the UI
    /// asked of its media ([`MediaSession::screen_starts`]) without a server.
    #[cfg(feature = "test-hooks")]
    pub fn recording() -> MediaSession {
        let (commands, rx) = mpsc::unbounded_channel();
        let (hold, _) = watch::channel(false);
        MediaSession {
            running: None,
            commands: Some(commands),
            closing: None,
            live: Arc::new(MediaLive::default()),
            room_closes: dilla_media::RoomCloses::default(),
            videos: Arc::new(Mutex::new(RemoteVideos::new())),
            local_videos: Arc::new(Mutex::new(LocalVideos::new())),
            feed: FrameFeed::inline(),
            screen_sound: Arc::new(Mutex::new(BTreeSet::new())),
            app_sound: Arc::new(Mutex::new(None)),
            stops: Stops::default(),
            voice: None,
            conn: super::conn::ConnSlot::default(),
            hold,
            #[cfg(feature = "testing")]
            hold_mic: watch::Sender::new(dilla_media::room::PublishHold::Off),
            mic_switch: Arc::new(Mutex::new(None)),
            recorded: Some(Mutex::new(rx)),
        }
    }

    /// Test hook: the screen share starts a recording session was sent since the last call, in order: whether each names
    /// a source (`false`: the system's dialog chooses) and the sound it starts with.
    #[cfg(feature = "test-hooks")]
    pub fn screen_starts(&self) -> Vec<(bool, crate::screens::voice::ShareSound)> {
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

    /// Test hook: every command a recording session was sent since the last look (or [`MediaSession::screen_starts`]),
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

    /// Tests (the `testing` feature): whether a join waits at [`MediaSession::hold_microphone`].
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

    /// Test hook: the switch [`mic_muted`](MediaSession::mic_muted) reads, for a test that watches it past its call.
    #[cfg(feature = "test-hooks")]
    pub fn mic_switch(&self) -> Option<MuteSwitch> {
        self.mic_switch
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// Test hook: as [`mic_muted`](MediaSession::mic_muted), whether the call's speaker is deafened.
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

    /// Starts or stops the camera, or stops the screen share ([`MediaSession::share_screen`] starts one). A start runs in
    /// the call `call` (one the session has not taken up yet runs once it has; a start with no call never runs). A stop
    /// takes effect here and now, on what runs and on what is still starting, and shows as off.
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
    fn stop_app_sound(&self) {
        self.stops.press(Stream::AppSound);
        *self.app_sound.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }

    /// Starts a screen share of `source` (`None`: the system's own dialog chooses) with the sound section's state
    /// `sound`, in the call `call`. `token` names this start for [`MediaSession::window_sound`].
    pub fn share_screen(
        &self,
        source: Option<DesktopSource>,
        options: ShareOptions,
        token: u64,
        sound: crate::screens::voice::ShareSound,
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
    pub fn window_sound(&self, token: u64, app: Option<dilla_media::app_audio::AppSource>) {
        let app = app.map(|app| (app, self.stops.ticket(Stream::AppSound)));
        self.send(Command::WindowSound(token, app));
    }

    /// The application whose sound the running screen share publishes now (what the share menu's sound row shows).
    pub fn app_sound(&self) -> Option<dilla_media::app_audio::AppSource> {
        self.app_sound
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// The person's choice: shares the sound of `source` with the running screen share (`None`: no sound), and with a
    /// screen share still opening once it is up. The sound there was stops here and now.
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
    pub fn quality(&self, options: ShareOptions, call: [u8; 16]) {
        self.send(Command::Quality(options, call));
    }

    /// The devices (hex) whose screen share carries sound: a remote screen without it shows the "no sound" mark.
    pub fn screen_sound(&self) -> BTreeSet<String> {
        self.screen_sound
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// Whether this session's call media is live: from the start of a join (the process's media router may be this
    /// session's from then on) until the call's media ended or its join was dropped (the router is free again). A join
    /// in another window waits for it to clear ([`super::after_leaving_other_calls`]): the router takes one call per
    /// process, so a join whose media starts before it clears fails with `E_CALL_BUSY`.
    pub fn media_live(&self) -> bool {
        self.live.is_live()
    }

    /// Whether this session's call media is live, or its left call's room is still closing (for [`ROOM_CLOSE_WAIT`] at
    /// most). This window's own next join waits for it to clear ([`super::rooms_open_for_join`]), so a rejoin never
    /// starts while its own old room is still connected.
    pub fn room_open(&self) -> bool {
        self.live.room_open()
    }

    /// The images the stage draws, and the wake for its repaint loop.
    pub fn feed(&self) -> &Arc<FrameFeed> {
        &self.feed
    }

    /// Every remote video stream's newest frame.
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
    pub fn conn_snapshot(&self) -> Option<super::conn::ConnSnapshot> {
        self.conn.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// The latest snapshot only when it is not `held` (`None`: unchanged), so a popover redrawing many times a second copies
    /// each read out once.
    pub fn conn_snapshot_unless(
        &self,
        held: Option<&super::conn::ConnSnapshot>,
    ) -> Option<Option<super::conn::ConnSnapshot>> {
        let slot = self.conn.lock().unwrap_or_else(|p| p.into_inner());
        (slot.as_ref() != held).then(|| slot.clone())
    }

    /// Test hook: sets the snapshot [`MediaSession::conn_snapshot`] gives, as a read would.
    #[cfg(feature = "test-hooks")]
    pub fn set_conn_snapshot(&self, snapshot: Option<super::conn::ConnSnapshot>) {
        *self.conn.lock().unwrap_or_else(|p| p.into_inner()) = snapshot;
    }

    /// What this device sends now, for its own tiles' self-view (session.ts `localCamera` / `localScreen`): each running
    /// share's newest sent frame ([`dilla_media::Call::local_videos`]), empty while nothing is sent.
    pub fn local_videos(&self) -> LocalVideos {
        self.local_videos
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
}

/// The soundboard player's way into the session: cheap to clone, `Send`, usable from any thread.
#[derive(Clone)]
pub struct SoundSender(mpsc::UnboundedSender<Command>);

impl SoundSender {
    pub fn send(&self, command: SoundCommand) {
        let _ = self.0.send(Command::Sound(command));
    }
}

impl Drop for MediaSession {
    /// Leaves the call the way a leave does, not by tearing its runtime down under it. Dropping the runtime cancelled the
    /// call's task: the `Call` was dropped on a runtime that was shutting down, so its room was never closed and its
    /// PeerConnection (with its sockets, threads and frame transformers) lived until the process exited. Here the
    /// session's end is signalled first (`closing` and the commands channel close), which cancels a join in flight or
    /// the call's loop and ends [`run`] (a call in progress leaves first: `Call::leave` closes its room); the runtime is
    /// dropped after that, on a thread of its own so the window never waits on the network. That wait is bounded
    /// ([`end_wait`]); past it the runtime is shut down with whatever is still running.
    ///
    /// The call's media itself ends before this returns, as it did when the runtime was dropped here: the shares stop
    /// (their sources are let go) and the media router is free for the next call at once; only the room's close runs
    /// on after. The window waits for that only while a call's media is live ([`MediaLive`]), and
    /// [`super::QUIT_WAIT`] at most; a call that already ended (a leave, its room closing) is not waited for.
    fn drop(&mut self) {
        let Some((runtime, task)) = self.running.take() else {
            return;
        };
        // Closing these ends the session's loop (see `run` and `in_call`): a join or a call's loop is cancelled at once.
        self.closing.take();
        self.commands.take();
        if !self.live.wait_ended(super::QUIT_WAIT) {
            log::warn!(
                "voice: the call's media did not end within {:?} of its window",
                super::QUIT_WAIT
            );
        }
        let wait = end_wait();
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
                runtime.shutdown_timeout(super::QUIT_WAIT);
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
/// `key_timeout` (the desktop joins with `CallOptions::default()`'s) and then leaves; the leave gets [`super::QUIT_WAIT`],
/// what quitting the app gives a call's leave.
fn end_wait() -> std::time::Duration {
    CallOptions::default().key_timeout + super::QUIT_WAIT
}

struct Ctx {
    voice: Voice,
    app_sound: Arc<Mutex<Option<dilla_media::app_audio::AppSource>>>,
    states: watch::Receiver<Arc<AppState>>,
    prefs: dilla_client::prefs::Prefs,
    videos: Arc<Mutex<RemoteVideos>>,
    local_videos: Arc<Mutex<LocalVideos>>,
    feed: Arc<FrameFeed>,
    screen_sound: Arc<Mutex<BTreeSet<String>>>,
    /// The ticket of each kind's newest start that opened: what shows as off already ([`set_share`]).
    starts: Mutex<HashMap<ShareKind, StopTicket>>,
    /// The call's reconnects, fed by [`in_call`] (connection statistics, Decision 5).
    health: Arc<Mutex<super::conn::LinkHealth>>,
    /// The connection statistics' latest snapshot while they are open ([`MediaSession::conn_snapshot`]).
    conn: super::conn::ConnSlot,
    sources: SourceFactory,
    host: Arc<dyn AudioHost>,
    /// Set while a call's media is live ([`in_call`]); [`MediaSession`]'s drop waits for it to clear.
    live: Arc<MediaLive>,
    /// This session's room closes, given to every call it joins.
    room_closes: dilla_media::RoomCloses,
    /// Changes (closes) when the session is dropped.
    closed: watch::Receiver<()>,
    /// The speaking set this session last published ([`publish_speaking`]): the state it reads lags behind it.
    speaking_sent: Mutex<Option<BTreeSet<DeviceId>>>,
    /// Test hook ([`MediaSession::hold_pickup`]).
    #[cfg(feature = "test-hooks")]
    held: watch::Receiver<bool>,
    /// Tests ([`MediaSession::hold_microphone`]).
    #[cfg(feature = "testing")]
    hold_mic: watch::Sender<dilla_media::room::PublishHold>,
    /// Test hook ([`MediaSession::mic_muted`], [`MediaSession::speaker_deafened`]).
    #[cfg(feature = "test-hooks")]
    mic_switch: Arc<Mutex<Option<MuteSwitch>>>,
    /// Tests (the `testing` feature): the sink every call's sounds go to instead of the call's own speaker
    /// ([`MediaSession::start_with_sink`]).
    #[cfg(feature = "testing")]
    sound_sink: Option<dilla_media::playout::PlayoutSink>,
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

/// How long a left call's room close holds this window's next join and this session's next call ([`close_room`]):
/// less than the join's own bound ([`super::HANDOVER_WAIT`]), so a close that hangs delays the join and the next call's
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

/// Resolves once the session is dropped (`Ctx::closed`'s sender is gone).
async fn session_closed(mut closed: watch::Receiver<()>) {
    while closed.changed().await.is_ok() {}
}

impl Ctx {
    /// Task 19's validated voice settings (`voice.*` in the instance's prefs): what Settings -> Voice wrote.
    fn values(&self) -> VoiceValues {
        VoiceValues::read(&self.prefs)
    }

    fn ptt_mode(&self) -> bool {
        self.values().mode == InputMode::Ptt
    }

    /// The call's microphone from Settings -> Voice (integration 3: Task 19's values, so its echo and gain control and
    /// its noise choice reach the call mic): Automatic is the enhanced suppressor where it runs, Lightweight libwebrtc's.
    fn options(&self) -> CallOptions {
        CallOptions {
            room_closes: self.room_closes.clone(),
            #[cfg(feature = "testing")]
            publish_hold: Some(self.hold_mic.clone()),
            ..call_options(self.values())
        }
    }

    /// [`Ctx::options`] for the call `link` joins: with the instance's share cap.
    fn options_for(&self, link: &MediaLink) -> CallOptions {
        with_share_cap(self.options(), link)
    }

    /// Where `call`'s sounds play: its own speaker mix (or, in tests, the session's override).
    fn sound_sink(&self, call: &Call) -> Option<dilla_media::playout::PlayoutSink> {
        #[cfg(feature = "testing")]
        if let Some(sink) = &self.sound_sink {
            return Some(sink.clone());
        }
        call.playout()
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
    health: &Mutex<super::conn::LinkHealth>,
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
    health: &Mutex<super::conn::LinkHealth>,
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
    health: &Mutex<super::conn::LinkHealth>,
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
                pending.retain_current(links.borrow().as_ref().map(|l| l.call_id));
                return true;
            }
        }
    }
}

/// Test hook: waits while [`MediaSession::hold_pickup`] holds; `false` once the session is dropped.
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
fn with_share_cap(options: CallOptions, link: &MediaLink) -> CallOptions {
    CallOptions {
        share_cap_bps: link.max_share_bitrate_bps,
        ..options
    }
}

fn token_of(link: &MediaLink) -> LiveKitToken {
    LiveKitToken {
        url: link.url.clone(),
        token: link.token.clone(),
        ice_servers: link
            .ice_servers
            .iter()
            .map(|(urls, username, credential)| IceServer {
                urls: urls.clone(),
                username: username.clone(),
                // livekit's `IceServer` takes a plain `String`: this copy is not zeroized (the TURN credential is a
                // short-lived per-call secret the SFU minted, not a key).
                password: credential.to_string(),
            })
            .collect(),
    }
}

/// Where the epoch feeder drops the keys once the call's media exists.
type MediaSlot = Arc<std::sync::OnceLock<Arc<dilla_media::transform::CallMedia>>>;

/// Hands each epoch the call group reaches to the media, in order; an epoch the core's gate refused (the link's epochs
/// turn `None`) drops every media key (WB security I1) until the next one.
fn feed_epochs(link: &MediaLink) -> (Arc<EpochFeed>, MediaSlot, tokio::task::JoinHandle<()>) {
    let feed = EpochFeed::new();
    let slot: MediaSlot = Arc::default();
    let mut epochs = link.epochs.clone();
    let out = feed.clone();
    let media = slot.clone();
    let task = tokio::spawn(async move {
        let mut suspended = false;
        loop {
            let e = epochs.borrow_and_update().clone();
            apply_epoch(
                e.as_deref(),
                &mut suspended,
                &out,
                media.get().map(|m| &**m),
            );
            if epochs.changed().await.is_err() {
                return;
            }
        }
    });
    (feed, slot, task)
}

/// One step of the epoch feeder: `None` (the gate refused the newest epoch) suspends the call's keys; an epoch goes to
/// the feed, and (ruling R24) the epoch a refusal suspended, passing again, is installed into the call's media directly
/// (the feed already has it), so its suspended sender resumes with its counter.
pub fn apply_epoch(
    e: Option<&dilla_client::calls::MediaEpoch>,
    suspended: &mut bool,
    out: &EpochFeed,
    media: Option<&dilla_media::transform::CallMedia>,
) {
    let Some(e) = e else {
        if let Some(m) = media {
            m.drop_keys();
            *suspended = true;
        }
        return;
    };
    let roster: Vec<(u16, [u8; 16])> = e.roster.iter().map(|(l, d, _)| (*l, *d)).collect();
    if *suspended
        && out.current() == Some(e.epoch)
        && let Some(m) = media
        && let Err(err) = m.install_epoch(e.epoch, &e.base_key, &roster, e.own_leaf)
    {
        log::warn!("voice: the epoch did not resume ({})", err.code());
    }
    *suspended = false;
    out.publish(dilla_media::MediaEpoch {
        epoch: e.epoch,
        base_key: Zeroizing::new(*e.base_key),
        roster,
        own_leaf: e.own_leaf,
    });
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
    let kept = pending.take_for(link.call_id);
    let (feed, slot, feeder) = feed_epochs(link);
    // A muted or push-to-talk join: the microphone is muted before it is published. A microphone the OS denies the app
    // would only send silence (macOS, Windows): the call joins listen-only and says so (Package 7, beta.5's
    // `voice.micDenied` after a native Deny).
    // A server-muted member joins with the microphone withheld: the instance's token has no microphone grant.
    let withheld = dilla_client::features::voice_moderation::own_locked(&ctx.states.borrow()).0;
    let denied = crate::native::permissions::microphone_denied();
    if denied {
        ctx.voice.set_notice(Some(VoiceNotice::MicDenied));
    }
    // The call's one mute and deafen: every join of this call below is given it, one after the other.
    let asks = ctx.voice.mic_ask();
    let now = ctx.states.borrow().clone();
    let ask = *asks.borrow();
    let (muted, deafened) = mic_want(&ctx.prefs, &now, ask);
    let switch = MuteSwitch::new(muted, deafened);
    #[cfg(feature = "test-hooks")]
    {
        *ctx.mic_switch.lock().unwrap_or_else(|p| p.into_inner()) = Some(switch.clone());
    }
    // From before the join until this call's end, and beside everything it awaits below. A task of this runtime: the
    // SDK spawns one for a track's mute. Dropping the set ends the follower, on every way out of here.
    let follower = follow_apart(follow_call(
        ctx.states.clone(),
        asks,
        ctx.prefs.clone(),
        links.clone(),
        link.clone(),
        switch.clone(),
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
    let mut mic_applied = MicApplied::new(MicSettings::of(&ctx.values()));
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
    let _ = slot.set(call.media());
    log::info!("{}", mic_applied.settings().log_line(call.mic_mode()));
    // An epoch refused before the call existed: its keys go now.
    if link.epochs.borrow().is_none() {
        call.drop_keys();
    }
    let mut states = ctx.states.clone();
    let mut levels = call.remote_audio_levels();
    let mut videos = call.remote_videos();
    let mut remotes = call.remote_participants();
    let mut events = call.events();
    // The call's media started: a rejoin of the same channel counts as a reconnect, another channel starts over.
    ctx.health
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .joined(link.channel);
    let mut ended = call.shares_ended();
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
    let mut reported = super::stats_report::Reported::default();
    let mut link_read = tokio::time::interval(LINK_EVERY);
    let mut ping: PingRead<'_, dilla_media::LinkRead> = PingRead::default();
    // The connection statistics' own 1 s read while they are open (Decision 2), apart from the dock's 2 s one above.
    let mut conn_ticks = super::conn::ConnTicks::default();
    conn_ticks.set_open(pending.1.0);
    let mut conn_read: PingRead<'_, dilla_media::ConnRead> =
        PingRead::stalling(super::conn::CONN_STALL);
    let mut sampler = super::conn::ConnSampler::default();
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
    let mut opens = Opens::default();
    // The application sound asked for before the screen share is up: it starts with the share.
    let mut sound = AppSoundSlot::default();
    let (opened_tx, mut opened) = mpsc::unbounded_channel::<Opened>();
    let mut gained = std::collections::BTreeMap::new();
    // The own screen share's quality the call was last told of (wire 10), and when the glue last ran.
    let mut published: Option<super::frames::ShareQuality> = None;
    let mut quality_glue = QualityGlue::default();
    // The soundboard's sounds play into the call's own speaker mix, fed from this loop (plan R10); none without playout.
    let mut sounds = ctx.sound_sink(&call).map(SoundFeeder::new);
    // The About theme moves into this call's speaker mix while it plays (A4, 2026-12-20), and back when the call ends.
    let mut theme = crate::screens::voice_settings::sounds::current_loop();
    if let Some(feeder) = sounds.as_mut() {
        // The clone is taken first: the watch's read guard is let go before the loop's lock and the sink's are taken
        // (review minor 1), so `Player::start_loop` never waits on them.
        let current = theme.borrow_and_update().clone();
        feeder.offer_theme(current);
    }
    let mut sound_tick = tokio::time::interval(SOUND_TICK);
    sound_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    // The devices whose sound plays (their ring lights for the clip's length), and when the first of those ends.
    let mut sound_lit: BTreeSet<DeviceId> = BTreeSet::new();
    let mut sound_ends: Option<Instant> = None;
    // The loop is cancelled outright once the call is over ([`until_over`]) or the session is dropped: whatever an arm was
    // awaiting (a share being published, an answer from the client) is let go, and the call's media ends at once below.
    let session = async {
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
                .pass(&call, MicSettings::of(&ctx.values()), &switched_tx)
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
            own_sending = own_gate(&s, ctx.ptt_mode());
            let (lit, ends) = sound_ring(&s, Instant::now());
            sound_ends = ends;
            let lit_changed = lit != sound_lit;
            sound_lit = lit;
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
                r = videos.changed() => {
                    if r.is_ok() {
                        let next = videos.borrow_and_update().clone();
                        let due = on_videos(&mut peers, &next, own, &ctx.states.borrow().voice, &ctx.feed);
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
                // `None`: the session was dropped (`Drop for MediaSession`), and the call is left below.
                // A command for another call (the one a move goes to, pressed there while this call's loop still ran) is
                // kept for it.
                // A stop applies at once to whatever share runs, and cancels any kept start of its kind.
                // A sound's play went out or ended: the next pass reads the ring again and lights or darkens it.
                () = async {
                    match sound_ends {
                        Some(end) => tokio::time::sleep_until(tokio::time::Instant::from_std(end)).await,
                        None => std::future::pending().await,
                    }
                } => {}
                // The app's loop changed (About opened, closed or reopened).
                changed = theme.changed(), if sounds.is_some() => {
                    if changed.is_ok()
                        && let Some(feeder) = sounds.as_mut()
                    {
                        let current = theme.borrow_and_update().clone();
                        feeder.offer_theme(current);
                    }
                }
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
                        let open = pending.1.0;
                        let opening = open && !conn_ticks.is_open();
                        conn_ticks.set_open(open);
                        if opening {
                            let health = ctx.health.lock().unwrap_or_else(|p| p.into_inner());
                            sampler.seed(health.history(), Instant::now());
                        }
                        if !open {
                            sampler.reset();
                            conn_read = PingRead::stalling(super::conn::CONN_STALL);
                            *ctx.conn.lock().unwrap_or_else(|p| p.into_inner()) = None;
                        }
                    }
                    // The player's sounds run at once in this call (never kept for another).
                    Some(Command::Sound(c)) => {
                        if let Some(feeder) = sounds.as_mut() {
                            feeder.apply(c, Instant::now());
                        }
                    }
                    Some(c) if c.is_stop() => {
                        pending.cancel(&c);
                        handle_command(ctx, &call, &mut opens, &opened_tx, &mut sound, c).await;
                    }
                    Some(c) if pending.wants(&c, link.call_id) => pending.keep(c),
                    Some(c) => handle_command(ctx, &call, &mut opens, &opened_tx, &mut sound, c).await,
                },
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
                        let totals = super::stats_report::Totals {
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
    if let Some(feeder) = sounds.take() {
        feeder.end();
    }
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
    ctx.voice.set_speaking(BTreeSet::new());
    // The loop may have said that a camera is on its way after the leave took that back: the next call starts without.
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
                let none = crate::screens::voice::ShareSound::Person(None);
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
        Command::Forget | Command::Sound(_) | Command::ConnStats(_) => {}
        Command::Quality(options, _) => {
            if ctx.voice.share().screen
                && let Err(e) = call.configure_video(ShareKind::Screen, options).await
            {
                log::warn!("voice: the new stream quality did not apply ({})", e.code());
            }
        }
    }
}

/// Whether two links are of one join. The call's id does not say: a rejoin within the seconds a call outlives its last
/// member is the same call. The epochs do: each join hands on a channel of its own, and a link renewed within a join (a
/// new token) could only go on with that one.
fn same_join(a: &MediaLink, b: &MediaLink) -> bool {
    a.call_id == b.call_id && a.epochs.same_channel(&b.epochs)
}

/// Whether `link`'s join is still what this device's media should be in.
fn is_current(links: &watch::Receiver<Option<Arc<MediaLink>>>, link: &MediaLink) -> bool {
    links.borrow().as_ref().is_some_and(|l| same_join(l, link))
}

/// Resolves once `link`'s join is no longer the current one (left, or replaced by another call's or a rejoin's).
async fn superseded(mut links: watch::Receiver<Option<Arc<MediaLink>>>, link: &MediaLink) {
    loop {
        if !is_current(&links, link) {
            return;
        }
        if links.changed().await.is_err() {
            return;
        }
    }
}

/// Why a call's loop ended.
#[derive(Debug, PartialEq, Eq)]
enum CallOver {
    /// The session was dropped.
    SessionClosed,
    /// The person left, moved, or left and came back: the client has done all of that call's end.
    Superseded,
    /// The room ended on its own (`None`: its events stopped with no reason).
    Room(Option<dilla_media::RoomEnd>),
    /// The loop itself: nothing can reach it any more.
    Loop,
}

/// Runs `session`, the loop of `link`'s join, until the call is over, and drops it then with whatever it awaits: no answer
/// it waits for holds an end back. Of ends that come together the first in [`CallOver`]'s order counts.
async fn until_over(
    closed: watch::Receiver<()>,
    links: watch::Receiver<Option<Arc<MediaLink>>>,
    link: &MediaLink,
    mut room_end: watch::Receiver<Option<dilla_media::RoomEnd>>,
    session: impl std::future::Future<Output = ()>,
) -> CallOver {
    tokio::select! {
        biased;
        () = session_closed(closed) => CallOver::SessionClosed,
        () = superseded(links, link) => CallOver::Superseded,
        end = async { room_end.wait_for(Option::is_some).await.map_or(None, |end| *end) } => CallOver::Room(end),
        () = session => CallOver::Loop,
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

/// Tells the state which remote devices are in the call's SFU room, which of them are verified (an authenticated audio or
/// video stream) and which send a screen: the stage's tiles (`voice::tiles`).
/// Publishes the speaking set when it changes what the state says (re-review 3: every level, about 100 ms per remote
/// device, published the same set, and each publish redrew the shell's panels).
fn publish_speaking(ctx: &Ctx, devices: BTreeSet<DeviceId>) {
    let mut sent = ctx.speaking_sent.lock().unwrap_or_else(|p| p.into_inner());
    if speaking_due(&ctx.states.borrow().voice, sent.as_ref(), &devices) {
        *sent = Some(devices.clone());
        ctx.voice.set_speaking(devices);
    }
}

/// Whether publishing `devices` changes the speaking set: what was last sent (`sent`, as the state it is read from may
/// not have caught up with it yet: a quick on and off publishes both) or the state's (nobody speaks while the call is
/// paused).
fn speaking_due(
    voice: &dilla_client::state::voice::VoiceState,
    sent: Option<&BTreeSet<DeviceId>>,
    devices: &BTreeSet<DeviceId>,
) -> bool {
    if voice.call.paused() {
        !voice.speaking.is_empty()
    } else {
        sent.is_some_and(|s| s != devices) || voice.speaking != *devices
    }
}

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
/// [`FrameFeed`]), and the peers are published only when a stream came or went.
fn on_videos(
    peers: &mut PeerSets,
    next: &RemoteVideos,
    own: Option<DeviceId>,
    voice: &dilla_client::state::voice::VoiceState,
    feed: &Arc<FrameFeed>,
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
fn share_end_is_current(live: Option<u64>) -> bool {
    live.is_none()
}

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
struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

/// The selections in flight, one per kind at most: a newer one, or switching the share off, withdraws the older one, and
/// whatever it opens late is dropped (its capture stops) without being published.
#[derive(Default)]
struct Opens {
    next: u64,
    pending: HashMap<ShareKind, (u64, Arc<AtomicBool>)>,
}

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
enum Act {
    Nothing,
    Publish(AppSound),
    Unpublish,
}

/// The token of a start the UI did not name (a camera, or a screen start without a picker's source): no window's sound
/// names it, because the UI's tokens start at 1.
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
struct AppSoundSlot {
    /// The start being opened (the newest; an older one was withdrawn with it).
    opening: Option<StartSound>,
    /// The start whose share is up.
    live: Option<StartSound>,
}

/// One start's sound.
#[derive(Clone)]
struct StartSound {
    token: u64,
    sound: Option<AppSound>,
    /// The person chose `sound`: a window's application no longer applies.
    person: bool,
}

impl AppSoundSlot {
    /// A screen share starts (`token`: the UI's; `chosen`: the sound section's state then, `ticket` its own). The running
    /// share keeps its sound until this one is up.
    fn started(
        &mut self,
        token: u64,
        chosen: &crate::screens::voice::ShareSound,
        ticket: StopTicket,
    ) {
        use crate::screens::voice::ShareSound;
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
/// the press ([`MediaSession::share`]), and stays so.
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
fn refused_notice(code: &str) -> VoiceNotice {
    if code == "E_CALL_SHARERS_FULL" {
        VoiceNotice::ShareSlotsFull
    } else {
        VoiceNotice::ShareCancelled
    }
}

/// Whether a press of the camera button starts the camera: only when it is off and not on its way up. A press while it
/// opens (or shows its preview) stops it, so an impatient second press never opens the camera again.
pub fn camera_press_starts(share: &LocalShare, start: CameraStart) -> bool {
    !share.camera && start == CameraStart::Idle
}

/// The camera button's look: on (toggled) while the camera is up or on its way up, and opening (dimmed) from the press
/// until the camera's first frame.
pub fn camera_button(share: &LocalShare, start: CameraStart) -> (bool, bool) {
    (
        share.camera || start != CameraStart::Idle,
        start == CameraStart::Opening,
    )
}

/// The steps of a share's way up once its source opened ([`publish_share`]): the call's and the client's ([`LiveSteps`]);
/// the tests record them.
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
struct LiveSteps<'a> {
    ctx: &'a Ctx,
    call: &'a Call,
    kind: ShareKind,
    ticket: StopTicket,
}

/// A source on its way up: the camera on the own tile, the screen nowhere yet.
enum Held {
    Camera(dilla_media::Preview),
    Screen(Stoppable),
}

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
async fn release_slot<S: ShareSteps>(steps: &S) {
    let mut off = steps.share();
    set_kind(&mut off, steps.kind(), false);
    let _ = steps.slot(off).await;
    steps.start(CameraStart::Idle);
}

/// What a source that did not open says: nothing for a cancelled choice (the person's own), `ShareCancelled` for any other
/// failure, which is logged with its code only.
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
fn open_code(e: &OpenError) -> &'static str {
    match e {
        OpenError::Cancelled => "cancelled",
        OpenError::Unavailable(_) => "unavailable",
        OpenError::Timeout => "timeout",
    }
}

/// What [`publish_share`] did.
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

fn unhex(h: &str) -> Option<[u8; 16]> {
    if h.len() != 32 {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(h.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let base = call_options(VoiceValues::default());
        assert_eq!(
            with_share_cap(base, &link(Some(2_500_000))).share_cap_bps,
            Some(2_500_000)
        );
        let base = call_options(VoiceValues::default());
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
        let feed = FrameFeed::inline();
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
        assert_eq!(feed.built(), 0, "no stage drew: no image built");
        // A stage draws: the newest frame is built, once.
        feed.set_wanted(true);
        assert_eq!(feed.built(), 1);
        assert_eq!(feed.images().remote[&key].frames, 30);
    }

    /// Connection statistics, review I1: the client drops a call's link before it publishes the call's `Idle`, so the
    /// call's end lands while the session waits with no media. It resets the reconnects there: a later join of the same
    /// channel is a new call at 0, not the old call's count carried on.
    #[tokio::test]
    async fn a_leave_published_after_the_link_drops_resets_the_reconnects() {
        use super::super::conn::LinkHealth;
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
        use super::super::conn::LinkHealth;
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
            sound: crate::screens::voice::ShareSound::Unset,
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
        assert!(p.0.iter().all(|c| !c.is_stop()), "no stop kept");
        p.keep(camera(false, None));
        assert_eq!(shape(&p.0), [("start", 1)], "the camera start went");
        p.keep(Command::Share(
            ShareKind::Screen,
            false,
            OPTIONS,
            Some(CALL_A),
            None,
        ));
        assert!(
            p.0.is_empty(),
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
        assert!(p.0.is_empty(), "no start of its own");
        p.keep(start(1, CALL_A));
        p.keep(Command::WindowSound(1, None));
        assert_eq!(shape(&p.0), [("start", 1), ("window", 1)]);
        assert!(p.wants(&Command::WindowSound(1, None), CALL_B));
        p.keep(start(2, CALL_A));
        assert_eq!(
            shape(&p.0),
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
        assert!(p.0.is_empty(), "a stop takes the start and its sound");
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
        assert_eq!(shape(&p.0), [("camera", 2)]);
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
        assert_eq!(shape(&p.0), [("camera", 2)], "only the new link's call");
        p.retain_current(None);
        assert!(p.0.is_empty(), "no link, nothing kept");
        p.keep(start(2, CALL_A));
        p.keep(Command::Forget);
        assert!(p.0.is_empty(), "the call's end drops the kept start");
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
        fn start(&mut self, token: u64, sound: &crate::screens::voice::ShareSound) {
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

    use crate::screens::voice::ShareSound;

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
    /// [`ROOM_CLOSE_WAIT`] only, which is less than the join's own bound ([`super::super::HANDOVER_WAIT`]). Then
    /// `close_room` returns, so the session's loop takes the next call's link and its media starts; the close runs on
    /// on the runtime, never cancelled, registered with the session's room closes (its drop waits for it).
    #[tokio::test(start_paused = true)]
    async fn a_room_close_that_hangs_does_not_hold_the_next_call() {
        assert!(ROOM_CLOSE_WAIT < super::super::HANDOVER_WAIT);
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

    fn epoch(n: u64, key: u8) -> dilla_client::calls::MediaEpoch {
        dilla_client::calls::MediaEpoch {
            epoch: n,
            base_key: Zeroizing::new([key; 16]),
            own_leaf: 0,
            roster: vec![(0, [1; 16], [2; 16]), (1, [3; 16], [4; 16])],
            code: String::new(),
        }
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
        use super::super::conn::ConnTicks;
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
        use super::super::conn::ConnTicks;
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
            pending.1,
            ConnOpen(true),
            "a link change keeps the statistics open"
        );
        assert!(pending.0.is_empty(), "and keeps no command for it");
        pending.keep(Command::Forget);
        assert_eq!(pending.1, ConnOpen(false), "the call's end closes them");
        let mut next_call = ConnTicks::default();
        next_call.set_open(pending.1.0);
        assert!(!next_call.is_open(), "the next call's loop reads nothing");
    }

    /// The statistics' read says none after [`super::super::conn::CONN_STALL`], as the dock's does after [`LINK_STALL`].
    #[tokio::test(start_paused = true)]
    async fn a_stalled_conn_read_says_none_after_900ms() {
        use super::super::conn::CONN_STALL;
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
        let session = MediaSession::recording();
        session.conn_stats(true);
        session.conn_stats(false);
        let sent = session.sent();
        assert!(matches!(
            sent.as_slice(),
            [.., Command::ConnStats(true), Command::ConnStats(false)]
        ));
        assert_eq!(session.conn_snapshot(), None);
    }

    /// The production feeder (ruling R24): a refusal suspends the call's keys, the same epoch passing again resumes
    /// them (through the direct install: the feed refuses an epoch it has), and a newer epoch installs normally.
    #[test]
    fn the_feeder_suspends_and_resumes_the_same_epoch_and_installs_a_newer_one() {
        use dilla_media::EpochKeys as _;
        let media = dilla_media::transform::CallMedia::new();
        let feed = EpochFeed::new();
        let target = Arc::downgrade(&media);
        feed.on_epoch_while(Box::new(move |e, k, r, l| {
            target
                .upgrade()
                .is_some_and(|m| m.install_epoch(e, k, &r, l).is_ok())
        }));
        let mut suspended = false;
        apply_epoch(Some(&epoch(4, 7)), &mut suspended, &feed, Some(&media));
        assert_eq!(media.sending_epoch(), Some(4));
        apply_epoch(None, &mut suspended, &feed, Some(&media));
        assert_eq!(media.sending_epoch(), None, "suspended: nothing seals");
        assert!(suspended);
        apply_epoch(Some(&epoch(4, 7)), &mut suspended, &feed, Some(&media));
        assert_eq!(media.sending_epoch(), Some(4), "the same epoch resumes");
        assert!(!suspended);
        apply_epoch(None, &mut suspended, &feed, Some(&media));
        apply_epoch(Some(&epoch(5, 9)), &mut suspended, &feed, Some(&media));
        assert_eq!(media.sending_epoch(), Some(5), "a newer epoch installs");
        // A refusal then an older epoch never seals again.
        apply_epoch(None, &mut suspended, &feed, Some(&media));
        apply_epoch(Some(&epoch(4, 7)), &mut suspended, &feed, Some(&media));
        assert_eq!(media.sending_epoch(), None);
    }

    const OWN: DeviceId = DeviceId([7; 16]);

    /// Task 5: this device is drawn speaking while its own ring is lit, beside the remote devices whose ring the call
    /// lit; the remotes' own entry for this device never does.
    #[test]
    fn own_device_speaks_from_its_own_ring() {
        let remote = BTreeSet::from([hex(&[2; 16]), hex(&OWN.0)]);
        assert_eq!(
            speaking_set(&remote, Some(OWN), false),
            BTreeSet::from([DeviceId([2; 16])]),
            "the own device is never taken from the remote rings"
        );
        assert_eq!(
            speaking_set(&remote, Some(OWN), true),
            BTreeSet::from([DeviceId([2; 16]), OWN])
        );
    }

    /// The own device counts only while the mic sends (session.ts `ownGate`): never muted, deafened, paused, or with
    /// push to talk up. The session draws the own ring as `own ring && own_gate`.
    #[test]
    fn own_device_never_speaks_while_muted_deafened_paused_or_ptt_up() {
        let open = AppState::default();
        assert!(own_gate(&open, false));
        let mut muted = AppState::default();
        muted.voice.self_mute = true;
        let mut deafened = AppState::default();
        deafened.voice.self_deaf = true;
        let mut paused = AppState::default();
        paused.voice.call.phase = dilla_client::calls::CallPhase::In;
        paused.voice.call.error = Some("E_EPOCH_REFUSED".into());
        assert!(paused.voice.call.paused());
        let ptt_up = AppState::default();
        let mut ptt_held = AppState::default();
        ptt_held.voice.ptt_held = true;
        assert!(own_gate(&ptt_held, true));
        for (what, s, ptt) in [
            ("muted", &muted, false),
            ("deafened", &deafened, false),
            ("paused", &paused, false),
            ("push to talk up", &ptt_up, true),
        ] {
            assert!(!own_gate(s, ptt), "{what}");
        }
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
        let o = call_options(v);
        match o.mic {
            Mic::Device { id, noise } => {
                assert_eq!(id.as_deref(), Some("usb-mic"));
                assert_eq!(noise, NoiseMode::Enhanced);
            }
            _ => panic!("a device microphone"),
        }
        assert!(!o.apm_flags.echo && !o.apm_flags.agc);
        let d = call_options(VoiceValues::default());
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
        let d = call_options(VoiceValues::default());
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
        let o = call_options(v.clone());
        assert_eq!(o.input.gain, 1.5);
        assert!(o.input.gate.enabled && !o.input.gate.auto);
        assert_eq!(o.input.gate.threshold_db, -40.0);
        let ptt = call_options(VoiceValues {
            mode: InputMode::Ptt,
            ..v
        });
        assert!(!ptt.input.gate.enabled, "push to talk: no gate");
        assert_eq!(ptt.input.gain, 1.5);
    }

    /// Task 7 (findings/mic-noise.md H4): a change in Settings -> Voice during a call reaches it on the loop's next pass,
    /// each to its own place: the device and the noise mode to the capture, echo and gain control to the processing,
    /// the input volume, the sensitivity and the mode to the input stage. The log line names modes and numbers only.
    #[test]
    fn changing_noise_or_sensitivity_in_a_call_applies_now() {
        let joined = MicSettings::of(&VoiceValues::default());
        assert!(!joined.changes(&joined.clone()).any(), "nothing to apply");
        let noise = MicSettings::of(&VoiceValues {
            noise: NoisePreference::Automatic,
            ..VoiceValues::default()
        });
        assert_eq!(
            joined.changes(&noise),
            MicChanges {
                capture: true,
                ..MicChanges::default()
            }
        );
        assert_eq!(noise.noise, NoiseMode::Enhanced);
        let line = MicSettings::of(&VoiceValues {
            sensitivity_auto: false,
            sensitivity_db: -35,
            ..VoiceValues::default()
        });
        assert_eq!(
            joined.changes(&line),
            MicChanges {
                stage: true,
                ..MicChanges::default()
            }
        );
        let echo = MicSettings::of(&VoiceValues {
            echo: false,
            ..VoiceValues::default()
        });
        assert_eq!(
            joined.changes(&echo),
            MicChanges {
                apm: true,
                ..MicChanges::default()
            }
        );
        let device = MicSettings::of(&VoiceValues {
            input: Some("usb-mic".into()),
            input_volume: 80,
            ..VoiceValues::default()
        });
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
        let mut mic = MicApplied::new(MicSettings::of(&VoiceValues::default()));
        let enhanced = MicSettings::of(&VoiceValues {
            noise: NoisePreference::Automatic,
            ..VoiceValues::default()
        });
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
        let mut mic = MicApplied::new(MicSettings::of(&VoiceValues::default()));
        let on = |device: &str| {
            MicSettings::of(&VoiceValues {
                input: Some(device.to_owned()),
                ..VoiceValues::default()
            })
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
            call_options(on(Some("headset"))).speaker.as_deref(),
            Some("headset")
        );
        assert_eq!(call_options(on(None)).speaker, None);

        let call = OrderedMic::default();
        let (switched_tx, _switched) = mpsc::unbounded_channel();
        let mut mic = MicApplied::new(MicSettings::of(&VoiceValues::default()));
        for device in [Some("headset"), Some("speakers"), Some("speakers"), None] {
            mic.pass(&call, MicSettings::of(&on(device)), &switched_tx)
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

    /// Review I2 (session.ts `setMode` applies live): what the call's mic does is read from the settings on every change
    /// of the state, so switching to push to talk mid-call mutes it at once (the switch publishes the voice values,
    /// which wakes the follower).
    #[test]
    fn a_mode_switch_mid_call_is_applied() {
        let dir = std::env::temp_dir().join(format!("dilla-i2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let prefs = dilla_client::prefs::Prefs::instance(&dir);
        let s = AppState::default();
        let ask = MicAsk::default();
        assert_eq!(
            mic_want(&prefs, &s, ask),
            (false, false),
            "voice activity: open"
        );
        prefs.set("voice.mode", &"ptt").unwrap();
        assert_eq!(
            mic_want(&prefs, &s, ask),
            (true, false),
            "push to talk, key up: muted"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// [`follow_mute`] polled by hand, once after each change, so a test sees what every single change applied.
    struct Followed {
        states: watch::Sender<Arc<AppState>>,
        asks: watch::Sender<MicAsk>,
        prefs: dilla_client::prefs::Prefs,
        follower: std::pin::Pin<Box<dyn std::future::Future<Output = ()>>>,
        applied: std::sync::mpsc::Receiver<(bool, bool)>,
        dir: std::path::PathBuf,
    }

    impl Followed {
        /// In push-to-talk mode, the key held in the state and in the ask.
        fn start(tag: &str) -> Self {
            Self::applying(tag, |_| {})
        }

        /// As [`start`](Followed::start), where `apply` gets each value once it is recorded.
        fn applying(tag: &str, mut apply: impl FnMut((bool, bool)) + 'static) -> Self {
            let dir =
                std::env::temp_dir().join(format!("dilla-follow-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let prefs = dilla_client::prefs::Prefs::instance(&dir);
            prefs.set("voice.mode", &"ptt").unwrap();
            let mut s = AppState::default();
            s.voice.ptt_held = true;
            s.voice.call.community = Some(COMMUNITY);
            s.account.user_id = Some(ME);
            let (states, rx) = watch::channel(Arc::new(s));
            let (asks, asked) = watch::channel(HELD);
            let (tx, applied) = std::sync::mpsc::channel();
            let follower = Box::pin(follow_mute(rx, asked, prefs.clone(), move |want| {
                let _ = tx.send(want);
                apply(want);
            }));
            Self {
                states,
                asks,
                prefs,
                follower,
                applied,
                dir,
            }
        }

        /// Runs the follower until it waits again; whether it returned.
        fn poll(&mut self) -> bool {
            let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
            self.follower.as_mut().poll(&mut cx).is_ready()
        }

        /// One change of the state, and what the follower applied for it.
        fn change(&mut self, change: impl FnOnce(&mut AppState)) -> Vec<(bool, bool)> {
            self.states.send_modify(|s| change(Arc::make_mut(s)));
            assert!(!self.poll(), "it follows on");
            self.applied.try_iter().collect()
        }

        /// As [`change`](Followed::change), of the ask alone.
        fn ask(&mut self, ask: MicAsk) -> Vec<(bool, bool)> {
            self.asks.send_replace(ask);
            assert!(!self.poll(), "it follows on");
            self.applied.try_iter().collect()
        }
    }

    impl Drop for Followed {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// Nothing asked closed, the push-to-talk key held.
    const HELD: MicAsk = MicAsk {
        muted: false,
        deafened: false,
        ptt_held: true,
    };
    const COMMUNITY: dilla_client::state::CommunityId = dilla_client::state::CommunityId([9; 16]);
    const ME: dilla_client::state::UserId = dilla_client::state::UserId([5; 16]);

    fn moderate(s: &mut AppState, bits: u8) {
        s.voice
            .moderation
            .insert(COMMUNITY, [(ME, bits)].into_iter().collect());
    }

    /// Every way a microphone closes reaches the call's switch with the change that made it, and so does the opening
    /// again.
    #[test]
    fn the_follower_applies_every_mute() {
        const OPEN: (bool, bool) = (false, false);
        let mut f = Followed::start("every");
        assert_eq!(f.change(|_| {}), vec![OPEN], "as it is at the start");
        assert_eq!(f.change(|s| s.voice.self_mute = true), vec![(true, false)]);
        assert_eq!(f.change(|s| s.voice.self_mute = false), vec![OPEN]);
        assert_eq!(f.change(|s| s.voice.self_deaf = true), vec![(true, true)]);
        assert_eq!(f.change(|s| s.voice.self_deaf = false), vec![OPEN]);
        assert_eq!(
            f.change(|s| s.voice.ptt_held = false),
            vec![(true, false)],
            "the key is let go"
        );
        assert_eq!(f.change(|s| s.voice.ptt_held = true), vec![OPEN]);
        assert_eq!(
            f.change(|s| moderate(s, 1)),
            vec![(true, false)],
            "muted by a moderator"
        );
        assert_eq!(
            f.change(|s| moderate(s, 2)),
            vec![(true, true)],
            "deafened by one"
        );
        assert_eq!(f.change(|s| moderate(s, 0)), vec![OPEN]);
        // The mode is read with each change (the switch in Settings publishes the voice values).
        f.prefs.set("voice.mode", &"vad").unwrap();
        assert_eq!(
            f.change(|s| s.voice.ptt_held = false),
            vec![],
            "no key needed"
        );
        f.prefs.set("voice.mode", &"ptt").unwrap();
        assert_eq!(
            f.change(|_| {}),
            vec![(true, false)],
            "back to push to talk"
        );
    }

    /// Review Focus 2: the person's own unmute never opens the microphone under a moderator's mute.
    #[test]
    fn a_local_unmute_does_not_open_a_moderators_mute() {
        let mut f = Followed::start("moderator");
        let mut applied = f.change(|s| {
            s.voice.self_mute = true;
            moderate(s, 1);
        });
        applied.extend(f.change(|s| s.voice.self_mute = false));
        applied.extend(f.change(|s| s.voice.self_deaf = true));
        assert_eq!(applied.last(), Some(&(true, true)), "the deafen is applied");
        assert!(applied.iter().all(|(muted, _)| *muted), "{applied:?}");
    }

    /// The published state is behind (the client's publisher is busy): each press that closes reaches the switch by the ask
    /// alone.
    #[test]
    fn an_ask_closes_the_microphone_before_the_state_says_so() {
        for (ask, want) in [
            (
                MicAsk {
                    muted: true,
                    ..HELD
                },
                (true, false),
            ),
            (
                MicAsk {
                    deafened: true,
                    ..HELD
                },
                (true, true),
            ),
            (
                MicAsk {
                    ptt_held: false,
                    ..HELD
                },
                (true, false),
            ),
        ] {
            let mut f = Followed::start("asked");
            assert_eq!(f.change(|_| {}), vec![(false, false)], "open");
            assert_eq!(f.ask(ask), vec![want], "{ask:?}");
        }
    }

    /// The ask only closes: an unmute opens nothing until the state says it too.
    #[test]
    fn an_unmute_waits_for_the_state() {
        let mut f = Followed::start("unmuted");
        f.ask(MicAsk {
            muted: true,
            ..HELD
        });
        f.change(|s| s.voice.self_mute = true);
        assert_eq!(f.ask(HELD), vec![], "the state is still muted");
        assert_eq!(
            f.change(|s| s.voice.self_mute = false),
            vec![(false, false)],
            "it opens with the state"
        );
        // A second press before the first is published: the state that opens comes while a mute is asked.
        f.change(|s| s.voice.self_mute = true);
        f.applied.try_iter().for_each(drop);
        assert_eq!(
            f.ask(MicAsk {
                muted: true,
                ..HELD
            }),
            vec![]
        );
        assert_eq!(f.change(|s| s.voice.self_mute = false), vec![]);
    }

    /// Review Focus 2, with the ask: whatever the person asks, a moderator's mute stays closed.
    #[test]
    fn an_ask_never_opens_a_moderators_mute() {
        let mut f = Followed::start("ask-moderator");
        let mut applied = f.change(|s| moderate(s, 1));
        applied.extend(f.ask(MicAsk {
            deafened: true,
            ..HELD
        }));
        applied.extend(f.ask(HELD));
        assert_eq!(applied.last(), Some(&(true, false)), "the ask is all open");
        assert!(applied.iter().all(|(muted, _)| *muted), "{applied:?}");
    }

    /// The ask's sender is kept apart from the client's end: gone, it ends nothing and the state is followed on; alive, it
    /// keeps nothing up once the states end.
    #[test]
    fn the_follower_ends_with_the_states_not_with_the_ask() {
        let mut f = Followed::start("ask-gone");
        f.change(|_| {});
        f.asks = watch::channel(HELD).0;
        assert!(!f.poll(), "the ask's sender is gone, the states are not");
        assert_eq!(f.change(|s| s.voice.self_mute = true), vec![(true, false)]);

        let mut f = Followed::start("ask-kept");
        f.change(|_| {});
        f.states = watch::channel(Arc::new(AppState::default())).0;
        assert!(f.poll(), "the states are gone, the ask's sender is not");
        assert_eq!(f.applied.try_iter().last(), Some((true, true)));
    }

    /// No state can come any more, so no mute can either: the microphone closes.
    #[test]
    fn the_follower_ends_closed() {
        let mut f = Followed::start("ends");
        assert_eq!(f.change(|_| {}), vec![(false, false)]);
        f.states = watch::channel(Arc::new(AppState::default())).0;
        assert!(f.poll(), "it returns once the states' sender is gone");
        assert_eq!(f.applied.try_iter().last(), Some((true, true)));
    }

    /// The call ends while the follower waits (its task is aborted): the microphone closes as well.
    #[test]
    fn a_follower_ended_with_its_call_ends_closed() {
        let mut f = Followed::start("aborted");
        assert_eq!(f.change(|_| {}), vec![(false, false)]);
        f.follower = Box::pin(std::future::pending());
        assert_eq!(f.applied.try_iter().last(), Some((true, true)));
    }

    /// A panic ends the follower and nothing starts it again: the microphone it had opened is closed, and stays closed.
    /// Also when closing it panics too.
    #[test]
    fn a_follower_that_panics_closes_the_microphone() {
        for again in [false, true] {
            let switch = MuteSwitch::new(true, true);
            let driven = switch.clone();
            let mut f = Followed::applying("panics", move |(muted, deafened)| {
                driven.set_muted(muted);
                driven.set_deafened(deafened);
                assert!(muted && !again, "a panic of the test's own");
            });
            // As a runtime runs a task: the panic is caught and the future dropped.
            let polled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f.poll()));
            assert!(polled.is_err(), "it panicked");
            f.follower = Box::pin(std::future::pending());
            assert_eq!(
                f.applied.try_iter().collect::<Vec<_>>(),
                vec![(false, false), (true, true)],
                "opened, then closed; again: {again}"
            );
            assert!(switch.is_muted() && switch.is_deafened());
        }
    }

    /// The call `call_id` as the client hands it to the media layer.
    fn media_link(call_id: [u8; 16]) -> Arc<MediaLink> {
        Arc::new(MediaLink {
            channel: dilla_client::state::ChannelId([1; 16]),
            call_id,
            group_id: [3; 16],
            url: String::new(),
            token: Zeroizing::new(String::new()),
            ice_servers: Vec::new(),
            max_share_bitrate_bps: None,
            epochs: watch::channel(None).1,
        })
    }

    /// `link` again with a new token, within the same join.
    fn renewed(link: &MediaLink) -> Arc<MediaLink> {
        Arc::new(MediaLink {
            channel: link.channel,
            call_id: link.call_id,
            group_id: link.group_id,
            url: link.url.clone(),
            token: Zeroizing::new("renewed".to_owned()),
            ice_servers: Vec::new(),
            max_share_bitrate_bps: None,
            epochs: link.epochs.clone(),
        })
    }

    /// Both halves of what the follower applies reach the call's switch.
    #[test]
    fn a_mute_and_a_deafen_both_reach_the_calls_switch() {
        let link = media_link([2; 16]);
        let (_links, rx) = watch::channel(Some(link.clone()));
        let switch = MuteSwitch::new(false, false);
        let mut f = Followed::applying("both", drive(switch.clone(), rx, link));
        let now = || (switch.is_muted(), switch.is_deafened());
        f.change(|s| s.voice.self_mute = true);
        assert_eq!(now(), (true, false));
        f.change(|s| s.voice.self_deaf = true);
        assert_eq!(now(), (true, true));
        f.change(|s| {
            s.voice.self_mute = false;
            s.voice.self_deaf = false;
        });
        assert_eq!(now(), (false, false));
    }

    /// Only a moderator muted this member. A leave or a move takes the call, and so that mute, out of the state while the
    /// old call still ends: the old call's switch never opens.
    #[test]
    fn a_call_that_was_left_never_opens_a_moderators_mute() {
        for next in [None, Some([4; 16])] {
            let link = media_link([2; 16]);
            let (links, rx) = watch::channel(Some(link.clone()));
            let switch = MuteSwitch::new(true, false);
            let mut f = Followed::applying("left", drive(switch.clone(), rx, link));
            f.change(|s| moderate(s, 1));
            assert!(switch.is_muted(), "muted by a moderator");
            // As the client does both: the link first, then the state.
            links.send_replace(next.map(media_link));
            let applied = f.change(|s| s.voice.call = Default::default());
            assert_eq!(applied, vec![(false, false)], "the state says open");
            assert!(switch.is_muted(), "left for {next:?}");
        }
    }

    /// A leave, a move, and a leave with a rejoin of the same call seen as one change: each closes the microphone of an
    /// unmuted person with no change of the state at all, and the follower is done: nothing opens that switch again.
    #[test]
    fn a_call_that_is_left_closes_an_open_microphone() {
        for next in [None, Some([4; 16]), Some([2; 16])] {
            let link = media_link([2; 16]);
            let (links, rx) = watch::channel(Some(link.clone()));
            let switch = MuteSwitch::new(false, false);
            let mut f = Followed::start("over");
            f.follower = Box::pin(follow_call(
                f.states.subscribe(),
                f.asks.subscribe(),
                f.prefs.clone(),
                rx,
                link,
                switch.clone(),
            ));
            assert!(!f.poll() && !switch.is_muted(), "open in the call");
            links.send_replace(next.map(media_link));
            assert!(f.poll(), "it ends with its call, left for {next:?}");
            assert!(switch.is_muted() && switch.is_deafened());
        }
    }

    /// Left before its follower ever ran, on a busy machine or while the join opens its devices: the switch closes all the
    /// same, whether the follower still gets a turn or is dropped with the join.
    #[test]
    fn a_call_left_before_its_follower_began_is_closed_too() {
        for runs in [true, false] {
            let link = media_link([2; 16]);
            let (links, rx) = watch::channel(Some(link.clone()));
            let switch = MuteSwitch::new(false, false);
            let mut f = Followed::start("unbegun");
            f.follower = Box::pin(follow_call(
                f.states.subscribe(),
                f.asks.subscribe(),
                f.prefs.clone(),
                rx,
                link,
                switch.clone(),
            ));
            links.send_replace(None);
            if runs {
                assert!(f.poll(), "it ends with its call");
            }
            f.follower = Box::pin(std::future::pending());
            assert!(switch.is_muted() && switch.is_deafened(), "ran: {runs}");
        }
    }

    /// The same call's link comes again (a new token): the microphone stays open, and is followed on.
    #[test]
    fn a_link_renewed_for_the_same_call_keeps_the_microphone_open() {
        let link = media_link([2; 16]);
        let (links, rx) = watch::channel(Some(link.clone()));
        let switch = MuteSwitch::new(false, false);
        let mut f = Followed::start("renewed");
        f.follower = Box::pin(follow_call(
            f.states.subscribe(),
            f.asks.subscribe(),
            f.prefs.clone(),
            rx,
            link.clone(),
            switch.clone(),
        ));
        assert!(!f.poll() && !switch.is_muted(), "open in the call");
        links.send_replace(Some(renewed(&link)));
        assert!(!f.poll() && !switch.is_muted(), "still open");
        f.change(|s| s.voice.self_mute = true);
        assert!(switch.is_muted(), "a mute still reaches it");
    }

    /// A mute pressed as the call starts, while the join opens its devices: it holds its worker without a wait, and what was
    /// only queued on that worker would not run before the join first waits.
    #[test]
    fn a_mute_pressed_as_the_call_starts_is_heard_before_the_joins_first_wait() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let link = media_link([2; 16]);
        let (_links, rx) = watch::channel(Some(link.clone()));
        let switch = MuteSwitch::new(false, false);
        let f = Followed::start("starts");
        let follower = follow_call(
            f.states.subscribe(),
            f.asks.subscribe(),
            f.prefs.clone(),
            rx,
            link,
            switch.clone(),
        );
        let (opening, opens) = std::sync::mpsc::channel();
        let (heard, hears) = std::sync::mpsc::channel::<()>();
        let join = rt.spawn(async move {
            let _follower = follow_apart(follower).await;
            let _ = opening.send(());
            // The devices open: no wait of the runtime's.
            let _ = hears.recv();
        });
        opens.recv().unwrap();
        // From the interface's thread.
        f.asks.send_replace(MicAsk {
            muted: true,
            ..HELD
        });
        let end = Instant::now() + std::time::Duration::from_secs(5);
        while !switch.is_muted() && Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let muted = switch.is_muted();
        drop(heard);
        rt.block_on(join).unwrap();
        assert!(muted, "heard while the devices open");
    }

    /// Told when it is dropped: what the call's loop awaited was let go.
    struct LetGo(Arc<AtomicBool>);

    impl Drop for LetGo {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    /// Something the call's loop awaits that never answers, and whether it was let go.
    fn held() -> (impl std::future::Future<Output = ()>, Arc<AtomicBool>) {
        let gone = Arc::new(AtomicBool::new(false));
        let guard = LetGo(gone.clone());
        let session = async move {
            let _guard = guard;
            std::future::pending().await
        };
        (session, gone)
    }

    /// Whatever the call's loop awaits, a leave, a move, a rejoin of the same call, the room's own end and the session's end
    /// each end it at once and let that go.
    #[test]
    fn a_leave_a_move_and_a_room_end_cancel_what_the_loop_awaits() {
        let removed = dilla_media::RoomEnd::Removed;
        type Change = Box<dyn FnOnce(&mut Ends)>;
        struct Ends {
            links: watch::Sender<Option<Arc<MediaLink>>>,
            room: Option<watch::Sender<Option<dilla_media::RoomEnd>>>,
            closed: Option<watch::Sender<()>>,
        }
        let to = |next: Option<[u8; 16]>| -> Change {
            Box::new(move |e: &mut Ends| drop(e.links.send_replace(next.map(media_link))))
        };
        let cases: [(&str, Change, CallOver); 6] = [
            ("a leave", to(None), CallOver::Superseded),
            ("a move", to(Some([4; 16])), CallOver::Superseded),
            ("a rejoin", to(Some([2; 16])), CallOver::Superseded),
            (
                "the room's end",
                Box::new(move |e: &mut Ends| {
                    e.room.as_ref().unwrap().send_replace(Some(removed));
                }),
                CallOver::Room(Some(removed)),
            ),
            (
                "the room's events stop",
                Box::new(|e: &mut Ends| e.room = None),
                CallOver::Room(None),
            ),
            (
                "the session's end",
                Box::new(|e: &mut Ends| e.closed = None),
                CallOver::SessionClosed,
            ),
        ];
        for (what, change, over) in cases {
            let link = media_link([2; 16]);
            let (links, links_rx) = watch::channel(Some(link.clone()));
            let (room, room_rx) = watch::channel(None);
            let (closed, closed_rx) = watch::channel(());
            let mut ends = Ends {
                links,
                room: Some(room),
                closed: Some(closed),
            };
            let (session, gone) = held();
            let mut until = Box::pin(until_over(closed_rx, links_rx, &link, room_rx, session));
            let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
            assert!(until.as_mut().poll(&mut cx).is_pending(), "{what}");
            ends.links.send_replace(Some(renewed(&link)));
            assert!(until.as_mut().poll(&mut cx).is_pending(), "renewed: {what}");
            assert!(!gone.load(Ordering::SeqCst), "{what}");
            change(&mut ends);
            assert_eq!(until.as_mut().poll(&mut cx), std::task::Poll::Ready(over));
            drop(until);
            assert!(gone.load(Ordering::SeqCst), "let go: {what}");
        }
    }

    /// The person is back in the same call, and the left join's room says it ended, both seen at once: the old room's end
    /// is no end of the new join.
    #[test]
    fn a_rejoin_counts_before_the_old_rooms_end() {
        let link = media_link([2; 16]);
        let (_links, links) = watch::channel(Some(media_link(link.call_id)));
        let (_room, room) = watch::channel(Some(dilla_media::RoomEnd::Removed));
        let (_closed, closed) = watch::channel(());
        let mut until = Box::pin(until_over(
            closed,
            links,
            &link,
            room,
            std::future::ready(()),
        ));
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        assert_eq!(
            until.as_mut().poll(&mut cx),
            std::task::Poll::Ready(CallOver::Superseded)
        );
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
        let read = || MicSettings::of(&VoiceValues::read(&prefs));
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
        let joined = call_options(VoiceValues::read(&prefs)).input;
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

    #[test]
    fn the_mic_is_open_only_unmuted_undeafened_and_while_ptt_is_held_in_ptt_mode() {
        let mut s = AppState::default();
        assert!(mic_open(&s, false));
        assert!(!mic_open(&s, true));
        s.voice.ptt_held = true;
        assert!(mic_open(&s, true));
        s.voice.self_deaf = true;
        assert!(!mic_open(&s, true));
        s.voice.self_deaf = false;
        s.voice.self_mute = true;
        assert!(!mic_open(&s, false));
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
        let session = MediaSession::recording();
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
        let session = MediaSession::recording();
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
}

/// The soundboard's feeder and ring (Task 9), named so the `soundboard` test filter runs them (pre-flight F15).
#[cfg(all(test, feature = "testing"))]
mod soundboard_feed {
    use super::*;
    use dilla_client::features::soundboard::{AssetId, PlayId};
    use dilla_client::state::soundboard::Playing;
    use dilla_client::state::voice::VoiceParticipant;
    use dilla_client::state::{ChannelId, UserId};
    use dilla_media::playout::{PlayoutSink, SinkCall};
    use std::time::Duration;

    fn clip(len: usize) -> Arc<[i16]> {
        Arc::from(vec![500i16; len])
    }

    fn play(source: &str, len: usize) -> SoundCommand {
        SoundCommand::Play {
            source: source.into(),
            samples: clip(len),
        }
    }

    /// Fix round 1 (I1): a replace in a full sink. The user's own slot is being emptied by the speaker, so no slot is
    /// free at the press: the new sound waits for the slot rather than losing its first frames, and starts from its
    /// first sample once the speaker has emptied it. (Since final review M3 the sink is full of voices and of slots
    /// still being emptied, as the sound share stops at `SLOTS - VOICE_RESERVE` sources.)
    #[test]
    fn a_replace_in_a_full_sink_starts_the_new_sound_from_its_first_sample() {
        use dilla_media::playout::{SLOTS, VOICE_RESERVE};
        let (sink, _) = PlayoutSink::recording();
        let share = SLOTS - VOICE_RESERVE;
        // Voices and five sounds fill the sound share; four of the sounds stop (their slots still being emptied) and
        // four more voices take the free slots.
        for i in 0..share - 5 {
            sink.push(&format!("voice{i}"), &[0; 10]);
        }
        let mut feeder = SoundFeeder::new(sink.clone());
        let t0 = Instant::now();
        for s in ["a", "b", "c", "d", "e"] {
            feeder.apply(play(&format!("sound:{s}"), 48_000), t0);
        }
        assert_eq!(sink.sources(), share);
        for s in ["b", "c", "d", "e"] {
            feeder.apply(
                SoundCommand::Stop {
                    source: format!("sound:{s}"),
                },
                t0,
            );
        }
        for i in 0..VOICE_RESERVE {
            sink.push(&format!("late{i}"), &[0; 10]);
        }
        assert_eq!(sink.sources(), share);
        assert!(!sink.has_free_slot(), "every slot is held or being emptied");
        let ramp: Arc<[i16]> = (0..48_000).map(|i| (i % 30_000) as i16).collect();
        feeder.apply(
            SoundCommand::Play {
                source: "sound:a".into(),
                samples: ramp,
            },
            t0 + Duration::from_millis(5),
        );
        assert!(
            !feeder.is_idle(),
            "the replace waits for its slot, it is not skipped"
        );
        // The speaker empties the old sound's slot; the next tick starts the new sound.
        let mut out = [0i16; 16];
        sink.mix(&mut out);
        feeder.feed(t0 + Duration::from_millis(10));
        let mut out = [0i16; 10];
        sink.mix(&mut out);
        assert_eq!(out, [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
    }

    /// Fix round 1 (m4): the feeder ends its sounds when it goes, however the call's loop ends (a leave, a move, the
    /// session's drop cancelling it): `in_call` holds it as a local, so its end cannot be skipped by any return.
    #[test]
    fn dropping_the_feeder_stops_every_sound() {
        let (sink, recorder) = PlayoutSink::recording();
        let mut feeder = SoundFeeder::new(sink.clone());
        feeder.apply(play("sound:a", 480_000), Instant::now());
        feeder.apply(play("sound:b", 480_000), Instant::now());
        drop(feeder);
        let removed = recorder
            .calls()
            .into_iter()
            .filter(|c| matches!(c, SinkCall::Remove(_)))
            .count();
        assert_eq!(removed, 2);
        assert_eq!(sink.sources(), 0);
    }

    /// Fix round 1 (m2): a sound in a call plays through the call's one speaker stream. On a fake sound card: playing
    /// it opens no second output and no input, and its samples come out of the speaker.
    #[test]
    fn a_sound_plays_through_the_one_speaker_stream_and_opens_nothing_else() {
        let host = crate::screens::voice_settings::testing::FakeHost::new();
        let speaker = dilla_media::playout::Speaker::open_waiting(
            Arc::new(host.clone()),
            dilla_media::apm::Apm::default(),
            None,
            None,
        )
        .expect("the call's speaker");
        assert_eq!((host.outputs_opened(), host.inputs_opened()), (1, 0));
        let mut feeder = SoundFeeder::new(speaker.sink());
        feeder.apply(play("sound:a", 48_000), Instant::now());
        let out = host.pull(480);
        assert!(
            out.iter().all(|s| *s == 500),
            "the clip comes out of the speaker"
        );
        assert_eq!(
            (
                host.outputs_opened(),
                host.inputs_opened(),
                host.inputs_open()
            ),
            (1, 0, 0),
            "no second output stream and no capture"
        );
        drop(feeder);
        assert!(
            host.pull(480).iter().all(|s| *s == 0),
            "stopped with its feeder"
        );
    }

    fn pushed(calls: &[SinkCall], source: &str) -> usize {
        calls
            .iter()
            .filter_map(|c| match c {
                SinkCall::Push { source: s, samples } if s == source => Some(*samples),
                _ => None,
            })
            .sum()
    }

    #[test]
    fn a_ten_second_sound_is_fed_in_frames_ahead_of_the_speaker_and_never_cut() {
        let (sink, recorder) = PlayoutSink::recording();
        let mut feeder = SoundFeeder::new(sink.clone());
        let t0 = Instant::now();
        feeder.apply(play("sound:a", 480_000), t0);
        // At once: the lead, in 10 ms frames.
        let calls = recorder.calls();
        assert_eq!(pushed(&calls, "sound:a"), SOUND_LEAD);
        assert!(calls.iter().all(|c| match c {
            SinkCall::Push { samples, .. } => *samples == SOUND_FRAME,
            _ => true,
        }));
        // Fed by the clock: never more than the lead ahead of what has played, so the sink's 200 ms cap never drops any.
        let mut ms = 0u64;
        while !feeder.is_idle() {
            ms += 10;
            let now = t0 + Duration::from_millis(ms);
            feeder.feed(now);
            let played = (ms as usize * 48).min(480_000);
            let sent = pushed(&recorder.calls(), "sound:a");
            assert!(sent <= (played + SOUND_LEAD).min(480_000), "{ms} ms");
            // Never behind either: at least the lead less one frame is queued (review m5).
            assert!(
                sent >= (played + SOUND_LEAD)
                    .saturating_sub(SOUND_FRAME)
                    .min(480_000),
                "{ms} ms: {sent} queued for {played} played"
            );
            assert!(ms < 11_000, "the feeder never finished");
        }
        assert_eq!(pushed(&recorder.calls(), "sound:a"), 480_000);
        // Played out, its slot is given back.
        assert_eq!(
            recorder.calls().last(),
            Some(&SinkCall::Remove("sound:a".into()))
        );
        assert_eq!(sink.sources(), 0);
    }

    /// Final review M3: sounds fill only their share; a voice that arrives after them still plays, and a further sound
    /// is skipped rather than take a voice's slot.
    #[test]
    fn a_voice_after_sounds_filled_their_share_still_plays() {
        use dilla_media::playout::{SLOTS, VOICE_RESERVE};
        let (sink, recorder) = PlayoutSink::recording();
        let mut feeder = SoundFeeder::new(sink.clone());
        let now = Instant::now();
        for i in 0..SLOTS {
            feeder.apply(play(&format!("sound:{i}"), 48_000), now);
        }
        assert_eq!(
            sink.sources(),
            SLOTS - VOICE_RESERVE,
            "sounds stop at their share"
        );
        for i in 0..VOICE_RESERVE {
            sink.push(&format!("voice{i}"), &[700; 10]);
        }
        assert_eq!(sink.sources(), SLOTS, "every late voice got a slot");
        // A sound pressed now is skipped: it never reaches the sink.
        let before = recorder.calls().len();
        feeder.apply(play("sound:late", 48_000), now);
        assert_eq!(recorder.calls().len(), before);
    }

    #[test]
    fn no_free_slot_skips() {
        let (sink, recorder) = PlayoutSink::recording();
        for i in 0..dilla_media::playout::SLOTS {
            sink.push(&format!("voice{i}"), &[0; 10]);
        }
        let mut feeder = SoundFeeder::new(sink.clone());
        let before = recorder.calls().len();
        feeder.apply(play("sound:a", 4_800), Instant::now());
        assert_eq!(recorder.calls().len(), before, "nothing reaches the sink");
        assert!(feeder.is_idle());
        // A voice is never evicted for it.
        assert_eq!(sink.sources(), dilla_media::playout::SLOTS);
        // One slot free is not enough: the last `VOICE_RESERVE` stay for voices (final review M3).
        sink.remove("voice0");
        sink.mix(&mut [0; 16]);
        feeder.apply(play("sound:a", 4_800), Instant::now());
        assert!(feeder.is_idle());
        // Below the sound share again (the speaker emptied the slots), the next play plays.
        for i in 1..=dilla_media::playout::VOICE_RESERVE {
            sink.remove(&format!("voice{i}"));
        }
        sink.mix(&mut [0; 16]);
        feeder.apply(play("sound:a", 4_800), Instant::now());
        assert!(!feeder.is_idle());
        assert!(recorder.calls().contains(&SinkCall::Group {
            source: "sound:a".into(),
            group: SOUND_GROUP.into()
        }));
    }

    #[test]
    fn leaving_the_call_stops_every_sound_and_its_feeder() {
        let (sink, recorder) = PlayoutSink::recording();
        let mut feeder = SoundFeeder::new(sink.clone());
        let now = Instant::now();
        feeder.apply(play("sound:a", 480_000), now);
        feeder.apply(play("sound:b", 480_000), now);
        feeder.apply(play("sound:preview", 480_000), now);
        assert_eq!(sink.sources(), 3);
        // The call's end: every sound stops at once and the feeder goes (`end` takes it).
        feeder.end();
        let mut removed: Vec<String> = recorder
            .calls()
            .into_iter()
            .filter_map(|c| match c {
                SinkCall::Remove(s) => Some(s),
                _ => None,
            })
            .collect();
        removed.sort();
        assert_eq!(removed, vec!["sound:a", "sound:b", "sound:preview"]);
        assert_eq!(sink.sources(), 0);
        let after = recorder.calls().len();
        // A play answered after the leave reaches the session outside any call: it is never kept, so it starts nothing
        // now and nothing in the next call.
        let mut pending = Pending::default();
        pending.keep(Command::Sound(play("sound:a", 4_800)));
        pending.keep(Command::Sound(SoundCommand::StopAll));
        assert!(pending.take_for([1; 16]).is_empty());
        assert!(pending.0.is_empty());
        assert_eq!(
            recorder.calls().len(),
            after,
            "the old call's sink hears nothing more"
        );
        // The next call's feeder starts empty, on its own sink.
        let (next_sink, next) = PlayoutSink::recording();
        let next_feeder = SoundFeeder::new(next_sink);
        assert!(next_feeder.is_idle());
        assert!(next.calls().is_empty());
        // A sound command is not a share command: it names no call and is never a stop the loop keeps.
        let c = Command::Sound(SoundCommand::StopAll);
        assert!(c.call().is_none() && !c.is_stop() && c.slot().is_none());
    }

    #[test]
    fn playing_sound_lights_the_senders_ring_for_its_length() {
        let alice = UserId([0xa1; 16]);
        let bob = UserId([0xb0; 16]);
        let me = UserId([0xee; 16]);
        let (alice_dev, bob_dev, own_dev) =
            (DeviceId([1; 16]), DeviceId([2; 16]), DeviceId([3; 16]));
        let channel = ChannelId([9; 16]);
        let mut s = AppState::default();
        s.voice.call.channel = Some(channel);
        s.voice.place(
            channel,
            Some([9; 16]),
            vec![
                VoiceParticipant {
                    user_id: alice,
                    device_id: alice_dev,
                    flags: 0,
                    own: false,
                },
                VoiceParticipant {
                    user_id: bob,
                    device_id: bob_dev,
                    flags: 0,
                    own: false,
                },
                VoiceParticipant {
                    user_id: me,
                    device_id: own_dev,
                    flags: 0,
                    own: true,
                },
            ],
        );
        let t0 = Instant::now();
        let playing = |ms: u64| Playing {
            play_id: PlayId([1; 16]),
            asset: AssetId([2; 16]),
            started: t0,
            duration: Duration::from_millis(ms),
        };
        s.soundboard.playing.insert(alice, playing(2_000));
        s.soundboard.playing.insert(me, playing(500));
        // Both rings light, until the first sound's end.
        let (ring, next) = sound_ring(&s, t0 + Duration::from_millis(100));
        assert_eq!(ring, BTreeSet::from([alice_dev, own_dev]));
        assert_eq!(next, Some(t0 + Duration::from_millis(500)));
        // Merged into the speaking set: the own device lights for its sound though its microphone is quiet.
        let remote = BTreeSet::from([bob_dev
            .0
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()]);
        assert_eq!(
            speaking_with_sounds(&remote, Some(own_dev), false, &ring),
            BTreeSet::from([alice_dev, bob_dev, own_dev])
        );
        // Past the own sound's length only the sender still playing lights.
        let (ring, next) = sound_ring(&s, t0 + Duration::from_millis(600));
        assert_eq!(ring, BTreeSet::from([alice_dev]));
        assert_eq!(next, Some(t0 + Duration::from_millis(2_000)));
        // Past every length: dark, and nothing more to wait for.
        assert_eq!(
            sound_ring(&s, t0 + Duration::from_millis(2_000)),
            (BTreeSet::new(), None)
        );
        // A stop takes the entry away: dark at once.
        s.soundboard.playing.remove(&alice);
        assert!(sound_ring(&s, t0).0.contains(&own_dev));
        assert!(!sound_ring(&s, t0).0.contains(&alice_dev));
        // Outside a call nothing lights.
        s.voice.call.channel = None;
        assert_eq!(sound_ring(&s, t0), (BTreeSet::new(), None));
    }

    /// Re-review 3: the remote levels arm runs about every 100 ms per device; a tick that leaves the speaking set as it is
    /// publishes nothing (each publish redraws the shell's panels). 50 ticks of one set publish it once.
    #[test]
    fn an_unchanged_speaking_set_is_not_published_again() {
        let mut voice = dilla_client::state::voice::VoiceState::default();
        let set: BTreeSet<DeviceId> = [DeviceId([7; 16])].into_iter().collect();
        let mut published = 0;
        let mut sent = None;
        for _ in 0..50 {
            if speaking_due(&voice, sent.as_ref(), &set) {
                published += 1;
                sent = Some(set.clone());
                voice.speaking = set.clone();
            }
        }
        assert_eq!(published, 1, "the set is published once, when it changes");
        assert!(!speaking_due(&voice, sent.as_ref(), &set));
        assert!(
            speaking_due(&voice, sent.as_ref(), &BTreeSet::new()),
            "a change is published"
        );
    }

    /// Re-review of 5f581b912: a quick on and off, before the state caught up with the on, publishes the off too (the
    /// state still reads off: compared with it alone, the off was skipped and the ring stayed lit).
    #[test]
    fn a_quick_on_and_off_publishes_both() {
        let voice = dilla_client::state::voice::VoiceState::default();
        let on: BTreeSet<DeviceId> = [DeviceId([7; 16])].into_iter().collect();
        let off = BTreeSet::new();
        assert!(speaking_due(&voice, None, &on), "on");
        // The state has not caught up: it still says nobody speaks.
        assert!(speaking_due(&voice, Some(&on), &off), "off");
        assert!(
            !speaking_due(&voice, Some(&off), &off),
            "off again: nothing"
        );
    }
}

/// The About theme in the call's speaker mix (A4, 2026-12-20): the sounds player's loop and the call's feeder share one
/// position, so a handover either way neither restarts, repeats nor skips it.
#[cfg(test)]
mod theme_feed {
    use super::*;
    use crate::screens::voice_settings::sounds::{self, LOOP_RAMP_MS, Mixer, SoundKind};
    use dilla_media::noise::FRAME_SAMPLES;
    use dilla_media::playout::PlayoutSink;
    use std::time::Duration;

    const MS10: Duration = Duration::from_millis(10);

    /// A loop whose every sample is its own index, so a test reads the position back from what plays.
    fn ramp(len: usize) -> Arc<[i16]> {
        (0..len).map(|i| i as i16).collect()
    }

    /// What the call's speaker plays next: `n` samples of the mix.
    fn heard(sink: &PlayoutSink, n: usize) -> Vec<i16> {
        let mut out = vec![0i16; n];
        sink.mix(&mut out);
        out
    }

    /// The player's next frame, which its speaker plays at once (nothing stays queued on its stream) unless the test
    /// reports otherwise ([`Mixer::player_output`]).
    fn player_frame(m: &mut Mixer) -> Option<Vec<i16>> {
        let frame = m.next_frame().map(|f| f.to_vec());
        m.player_output(0);
        frame
    }

    /// In a call the theme's samples go to the call's speaker mix (the echo canceller's render reference), and the
    /// sounds player plays none of them.
    #[test]
    fn in_a_call_the_theme_plays_in_the_call_mix_and_not_the_player() {
        let mut m = Mixer::new();
        m.start_loop(ramp(20_000), 1.0);
        let before = player_frame(&mut m).expect("the player plays it");
        assert_eq!(before[..3], [0, 1, 2]);
        let sink = PlayoutSink::default();
        let mut feeder = SoundFeeder::new(sink.clone());
        feeder.offer_theme(m.shared_loop());
        assert!(feeder.plays_theme());
        assert!(m.loop_seen().expect("still in the slot").in_call);
        assert_eq!(player_frame(&mut m), None, "the player plays none of it");
        assert!(!m.idle(), "the player keeps the slot for the way back");
        let call = heard(&sink, FRAME_SAMPLES);
        let want: Vec<i16> = (FRAME_SAMPLES..2 * FRAME_SAMPLES)
            .map(|i| i as i16)
            .collect();
        assert_eq!(call, want, "the call mix goes on at the next sample");
        assert_eq!(sink.sources(), 1);
    }

    /// Join and leave: the call mix goes on where the player stopped, and the player where the speaker stopped (what
    /// the feeder queued ahead and the speaker never played is given back). One unbroken run of samples, no restart.
    #[test]
    fn the_handover_keeps_the_position_on_join_and_on_leave() {
        let mut m = Mixer::new();
        let id = m.start_loop(ramp(30_000), 1.0);
        let mut all = Vec::new();
        for _ in 0..2 {
            all.extend(player_frame(&mut m).expect("before the call"));
        }
        let sink = PlayoutSink::default();
        let mut feeder = SoundFeeder::new(sink.clone());
        let t0 = Instant::now();
        feeder.offer_theme(m.shared_loop());
        // Three 10 ms ticks of the call's speaker.
        for k in 1..=3u32 {
            all.extend(heard(&sink, FRAME_SAMPLES));
            feeder.feed(t0 + MS10 * k);
        }
        feeder.release_theme();
        let seen = m.loop_seen().expect("the same loop");
        assert_eq!(seen.id, id, "not restarted");
        assert!(!seen.in_call);
        assert_eq!(seen.played, 5 * FRAME_SAMPLES as u64, "{seen:?}");
        for _ in 0..2 {
            all.extend(player_frame(&mut m).expect("after the call"));
        }
        let want: Vec<i16> = (0..all.len()).map(|i| i as i16).collect();
        assert_eq!(all, want, "every sample once, in order");
        assert_eq!(sink.sources(), 0, "the call mix let it go");
    }

    /// Never two copies: while a call has it, the player and any other feeder play none of it, and a new start (About
    /// reopened) replaces it in the call mix too.
    #[test]
    fn the_theme_never_plays_twice() {
        let mut m = Mixer::new();
        m.start_loop(Arc::from(vec![1_000i16; 20_000]), 1.0);
        let sink = PlayoutSink::default();
        let mut feeder = SoundFeeder::new(sink.clone());
        feeder.offer_theme(m.shared_loop());
        let other_sink = PlayoutSink::default();
        let mut other = SoundFeeder::new(other_sink.clone());
        other.offer_theme(m.shared_loop());
        assert!(!other.plays_theme(), "one feeder at a time");
        assert_eq!(other_sink.sources(), 0);
        m.play(SoundKind::Join);
        let cue = sounds::cue_samples(SoundKind::Join);
        let frame = player_frame(&mut m).expect("the cue");
        assert_eq!(
            frame[..],
            cue[..FRAME_SAMPLES],
            "the cue alone, no theme under it"
        );

        // About reopens: the new loop replaces the old one, which ends at once wherever it played.
        m.start_loop(ramp(20_000), 1.0);
        feeder.offer_theme(m.shared_loop());
        assert_eq!(sink.sources(), 1);
        // The old source's slot is emptied by this mix; the new one plays from a free slot.
        let out = heard(&sink, FRAME_SAMPLES);
        assert_eq!(out[..3], [0, 1, 2], "the new loop alone, from 0");
        drop(other);
        assert!(m.loop_seen().expect("the new loop").in_call);
    }

    /// "Call sounds" off (the app-wide switch for Dilla's own sounds): About starts no loop, so nothing reaches either
    /// speaker; About closing in a call fades it out in the call mix and frees both.
    #[test]
    fn call_sounds_off_reaches_neither_speaker_and_a_stop_fades_in_the_call() {
        let sink = PlayoutSink::default();
        let mut feeder = SoundFeeder::new(sink.clone());
        let t0 = Instant::now();
        feeder.offer_theme(None);
        feeder.feed(t0 + MS10);
        assert!(!feeder.plays_theme());
        assert!(feeder.is_idle());
        assert_eq!(sink.sources(), 0);

        let mut m = Mixer::new();
        let id = m.start_loop(Arc::from(vec![10_000i16; 48_000]), 1.0);
        feeder.offer_theme(m.shared_loop());
        m.stop_loop(id);
        let mut tail = Vec::new();
        for k in 1..=40u32 {
            feeder.feed(t0 + MS10 * k);
            tail.extend(heard(&sink, FRAME_SAMPLES));
        }
        assert!(tail[0] > 9_000, "full level when stopped: {}", tail[0]);
        assert!(tail.windows(2).all(|w| w[1] <= w[0]), "it only falls");
        assert_eq!(tail[tail.len() - 1], 0, "silent at the end");
        assert!(!feeder.plays_theme(), "the fade ended");
        assert_eq!(sink.sources(), 0);
        assert_eq!(player_frame(&mut m), None);
        assert!(m.idle(), "the player's slot is free");
    }

    /// In a call the gain change (0.4 of the level, `about_theme::IN_CALL_GAIN_FACTOR`) ramps over 300 ms in the call
    /// mix, without restarting.
    #[test]
    fn the_gain_ramps_to_0_4_in_the_call_mix() {
        let mut m = Mixer::new();
        let id = m.start_loop(Arc::from(vec![10_000i16; 100_000]), 1.0);
        let sink = PlayoutSink::default();
        let mut feeder = SoundFeeder::new(sink.clone());
        let t0 = Instant::now();
        feeder.offer_theme(m.shared_loop());
        let factor = crate::screens::user_settings::about_theme::IN_CALL_GAIN_FACTOR;
        assert_eq!(factor, 0.4);
        m.set_loop_gain(id, factor, LOOP_RAMP_MS);
        let mut out = Vec::new();
        for k in 1..=60u32 {
            out.extend(heard(&sink, FRAME_SAMPLES));
            feeder.feed(t0 + MS10 * k);
        }
        // What was queued before the change plays at full level; the ramp follows it.
        let lead = SOUND_LEAD;
        let n = (LOOP_RAMP_MS * sounds::RATE / 1000) as usize;
        assert!(
            out[..lead].iter().all(|s| *s == 10_000),
            "queued before the change"
        );
        let ramp = &out[lead..lead + n];
        assert!(ramp.windows(2).all(|w| w[1] <= w[0]), "it only falls");
        assert!(
            (f32::from(ramp[n / 2]) - 7_000.0).abs() <= 5.0,
            "half way: {}",
            ramp[n / 2]
        );
        assert!(
            out[lead + n..].iter().all(|s| *s == 4_000),
            "settled at 0.4"
        );
        let seen = m.loop_seen().expect("the same loop");
        assert_eq!((seen.id, seen.gain), (id, 0.4));
    }

    /// Review minor 3: the call ends while the fade's tail is still queued in the call's mix (the fade was taken but not
    /// yet played). The player plays the rest of the fade from where the speaker stopped, so it ends without a click:
    /// what plays is exactly what one speaker would have played.
    #[test]
    fn a_leave_during_the_fade_plays_the_rest_of_it_on_the_player() {
        let reference = {
            let mut m = Mixer::new();
            let id = m.start_loop(Arc::from(vec![10_000i16; 48_000]), 1.0);
            // The call's feeder takes 100 ms at full level before the stop reaches it.
            let mut out = Vec::new();
            for _ in 0..SOUND_LEAD / FRAME_SAMPLES {
                out.extend(player_frame(&mut m).expect("full level"));
            }
            m.stop_loop(id);
            while let Some(f) = player_frame(&mut m) {
                out.extend(f);
            }
            out
        };
        let mut m = Mixer::new();
        let id = m.start_loop(Arc::from(vec![10_000i16; 48_000]), 1.0);
        let sink = PlayoutSink::default();
        let mut feeder = SoundFeeder::new(sink.clone());
        let t0 = Instant::now();
        feeder.offer_theme(m.shared_loop());
        m.stop_loop(id);
        let mut all = Vec::new();
        // 250 ms: the whole fade (200 ms after 100 ms queued at full level) has been taken, 50 ms of it not played.
        for k in 1..=25u32 {
            all.extend(heard(&sink, FRAME_SAMPLES));
            feeder.feed(t0 + MS10 * k);
        }
        assert!(feeder.plays_theme(), "its tail still plays in the call");
        feeder.release_theme();
        while let Some(f) = player_frame(&mut m) {
            all.extend(f);
        }
        assert_eq!(all.len(), reference.len());
        assert_eq!(all, reference, "the fade goes on where it was, to silence");
        assert!(m.idle(), "the player's slot is free after it");
    }

    /// Review minor 4: the theme is outside the soundboard's slot budget. With the sound share full it still moves
    /// into the call's mix, and while it plays the soundboard still has its whole share.
    #[test]
    fn the_theme_and_the_soundboard_never_starve_each_other() {
        use dilla_media::playout::{SLOTS, VOICE_RESERVE};
        let share = SLOTS - VOICE_RESERVE;
        let mut m = Mixer::new();
        m.start_loop(Arc::from(vec![1_000i16; 48_000]), 1.0);
        let sink = PlayoutSink::default();
        for i in 0..share {
            sink.push(&format!("voice{i}"), &[0; 10]);
        }
        let mut feeder = SoundFeeder::new(sink.clone());
        let t0 = Instant::now();
        feeder.offer_theme(m.shared_loop());
        assert!(
            feeder.plays_theme(),
            "the full sound share does not keep it out"
        );
        assert_eq!(player_frame(&mut m), None, "not on the player");

        let sink = PlayoutSink::default();
        for i in 0..share - 1 {
            sink.push(&format!("voice{i}"), &[0; 10]);
        }
        let mut feeder = SoundFeeder::new(sink.clone());
        m.start_loop(Arc::from(vec![1_000i16; 48_000]), 1.0);
        feeder.offer_theme(m.shared_loop());
        assert!(feeder.plays_theme());
        feeder.apply(
            SoundCommand::Play {
                source: "sound:a".into(),
                samples: Arc::from(vec![500i16; 4_800]),
            },
            t0,
        );
        assert_eq!(
            feeder.playing(),
            BTreeSet::from(["sound:a".to_owned()]),
            "the theme takes none of the soundboard's share"
        );
    }

    /// Review minor 2: About reopened in a call with every other slot taken. The old theme's slot frees at the
    /// speaker's next mix; the next tick moves the new loop into the call, so it is on the player one tick at most.
    #[test]
    fn a_reopen_in_a_full_call_mix_moves_in_on_the_next_tick() {
        use dilla_media::playout::SLOTS;
        let mut m = Mixer::new();
        m.start_loop(Arc::from(vec![1_000i16; 48_000]), 1.0);
        let sink = PlayoutSink::default();
        for i in 0..SLOTS - 1 {
            sink.push(&format!("voice{i}"), &[0; 10]);
        }
        let mut feeder = SoundFeeder::new(sink.clone());
        let t0 = Instant::now();
        feeder.offer_theme(m.shared_loop());
        assert!(feeder.plays_theme());
        m.start_loop(ramp(20_000), 1.0);
        feeder.offer_theme(m.shared_loop());
        heard(&sink, FRAME_SAMPLES);
        feeder.feed(t0 + MS10 * 2);
        assert!(feeder.plays_theme(), "in the call's mix after one tick");
        assert!(m.loop_seen().expect("the new loop").in_call);
    }

    /// Re-review (Important): every slot of the call's mix is taken. The theme must not play outside the call's mix:
    /// the player plays none of it while its position goes on, and once a slot frees the feeder takes it up at the
    /// exact position it has reached.
    #[test]
    fn a_full_call_mix_holds_the_theme_silent_then_claims_it_at_its_position() {
        use dilla_media::playout::SLOTS;
        let mut m = Mixer::new();
        m.start_loop(ramp(30_000), 1.0);
        let sink = PlayoutSink::default();
        for i in 0..SLOTS {
            sink.push(&format!("voice{i}"), &[0; 10]);
        }
        let mut feeder = SoundFeeder::new(sink.clone());
        let t0 = Instant::now();
        feeder.offer_theme(m.shared_loop());
        assert!(!feeder.plays_theme(), "no slot for it");
        for k in 1..=3u32 {
            assert_eq!(player_frame(&mut m), None, "no theme sample on the player");
            feeder.feed(t0 + MS10 * k);
        }
        let held = m.loop_seen().expect("still in the slot");
        assert_eq!(
            held.played,
            3 * FRAME_SAMPLES as u64,
            "its position goes on"
        );
        assert!(!held.in_call);

        sink.remove("voice0");
        heard(&sink, FRAME_SAMPLES);
        feeder.feed(t0 + MS10 * 4);
        assert!(
            feeder.plays_theme(),
            "a slot freed: the call's mix takes it"
        );
        let call = heard(&sink, FRAME_SAMPLES);
        let want: Vec<i16> = (3 * FRAME_SAMPLES..4 * FRAME_SAMPLES)
            .map(|i| i as i16)
            .collect();
        assert_eq!(call, want, "at the position it reached");
        assert_eq!(player_frame(&mut m), None);
    }

    /// Copilot 1: at a join the player's own stream still has queued what it mixed before the claim. The call's mix
    /// waits for it, so the two speakers never play the theme at once and the call starts at the sample after the
    /// player's last.
    #[test]
    fn the_join_starts_the_call_where_the_players_stream_ends() {
        let mut m = Mixer::new();
        m.start_loop(ramp(30_000), 1.0);
        // The player's stream: three frames queued, the first played by its speaker.
        let player = PlayoutSink::default();
        for _ in 0..3 {
            let f = player_frame(&mut m).expect("a frame");
            player.push("sounds", &f);
            m.player_output(player.queued("sounds").unwrap_or(0));
        }
        let first = heard(&player, FRAME_SAMPLES);
        assert_eq!(first[..3], [0, 1, 2]);
        m.player_output(player.queued("sounds").unwrap_or(0));

        let sink = PlayoutSink::default();
        let mut feeder = SoundFeeder::new(sink.clone());
        let t0 = Instant::now();
        feeder.offer_theme(m.shared_loop());
        let (mut own, mut call) = (Vec::new(), Vec::new());
        for k in 1..=6u32 {
            assert_eq!(player_frame(&mut m), None, "the player mixes no more of it");
            own.extend(heard(&player, FRAME_SAMPLES));
            call.extend(heard(&sink, FRAME_SAMPLES));
            feeder.feed(t0 + MS10 * k);
        }
        for (t, (o, c)) in own.iter().zip(&call).enumerate() {
            assert!(*o == 0 || *c == 0, "both play at {t}: {o} and {c}");
            assert_eq!(o + c, (FRAME_SAMPLES + t) as i16, "one unbroken run at {t}");
        }
        assert!(
            own[2 * FRAME_SAMPLES..].iter().all(|s| *s == 0),
            "the player's stream ended"
        );
        assert_eq!(
            call[2 * FRAME_SAMPLES],
            (3 * FRAME_SAMPLES) as i16,
            "the call starts at the boundary"
        );
    }

    /// Copilot 2: a leave between two speaker callbacks goes on at the sample the call's speaker actually reached
    /// (its consumption, not the wall clock), so nothing repeats or is skipped.
    #[test]
    fn a_leave_between_callbacks_goes_on_at_the_sample_the_speaker_reached() {
        let mut m = Mixer::new();
        m.start_loop(ramp(30_000), 1.0);
        let sink = PlayoutSink::default();
        let mut feeder = SoundFeeder::new(sink.clone());
        let t0 = Instant::now();
        feeder.offer_theme(m.shared_loop());
        let mut all = heard(&sink, 700);
        // The wall clock says half a second; the speaker played 700 samples, then 333 more.
        feeder.feed(t0 + MS10 * 50);
        all.extend(heard(&sink, 333));
        feeder.release_theme();
        while all.len() < 3_000 {
            all.extend(player_frame(&mut m).expect("on the player"));
        }
        let want: Vec<i16> = (0..all.len()).map(|i| i as i16).collect();
        assert_eq!(all, want, "every sample once, in order");
    }

    /// Copilot 3: a leave in the middle of a gain ramp goes on at the level the call's speaker reached (the queued lead
    /// had ramped further), and the ramp still ends on time.
    #[test]
    fn a_leave_mid_ramp_goes_on_at_the_level_the_speaker_reached() {
        let mut m = Mixer::new();
        let id = m.start_loop(Arc::from(vec![10_000i16; 100_000]), 1.0);
        let sink = PlayoutSink::default();
        let mut feeder = SoundFeeder::new(sink.clone());
        let t0 = Instant::now();
        feeder.offer_theme(m.shared_loop());
        m.set_loop_gain(id, 0.4, LOOP_RAMP_MS);
        let mut call = Vec::new();
        // 150 ms: the lead at full level, then 50 ms of the ramp; the lead queued holds 100 ms more of it.
        for k in 1..=15u32 {
            call.extend(heard(&sink, FRAME_SAMPLES));
            feeder.feed(t0 + MS10 * k);
        }
        feeder.release_theme();
        let mut after = Vec::new();
        for _ in 0..30 {
            after.extend(player_frame(&mut m).expect("on the player"));
        }
        let last = i32::from(*call.last().expect("samples"));
        assert!((8_900..9_100).contains(&last), "mid-ramp: {last}");
        let next = i32::from(after[0]);
        assert!((last - next).abs() <= 2, "no jump: {last} then {next}");
        let n = (LOOP_RAMP_MS * sounds::RATE / 1000) as usize;
        let rest = n - (call.len() - SOUND_LEAD);
        assert!(
            after[..rest].windows(2).all(|w| w[1] <= w[0]),
            "it only falls"
        );
        assert!(
            after[rest..].iter().all(|s| *s == 4_000),
            "settled at 0.4 on time"
        );
    }
}
