//! The desktop's call session (phone voice plan, S2): dilla-call-session's [`CallSession`], the one call driver the phones
//! run too, with its `share` and `sounds` features on and the desktop's [`Platform`] (the OS's microphone permission,
//! push to talk, the microphone test's input stage, the quit bound). What is the desktop's own stays here: the stage's
//! frame feed ([`FrameFeed`], which builds the images GPUI draws), the soundboard's feeder ([`SoundFeeder`], with the
//! About theme of the sounds player) and the real share sources ([`default_sources`]).

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Instant;

use dilla_client::Client;
use dilla_client::features::voice_prefs::values::VoiceValues;
use dilla_client::state::DeviceId;
use dilla_media::devices::AudioHost;
use dilla_media::sources::OpenError;
use dilla_media::sources::desktop;
use dilla_media::{CaptureSource, LocalVideos, RemoteVideos, ShareKind};
use tokio::sync::watch;

use super::frames::FrameFeed;
use crate::screens::voice_settings::sounds::{self as player, SharedLoop};

pub use dilla_call_session::session::*;
pub use dilla_call_session::{Platform, own_gate, own_switches};

/// The desktop's platform: the OS may deny the microphone (macOS, Windows), push to talk applies, the input stage is the
/// microphone test's, and a dropped session waits what quitting the app waits.
pub fn platform() -> Platform {
    let (platform, _controls) = Platform::new(
        Arc::new(crate::native::permissions::microphone_denied),
        true,
        stage,
        super::QUIT_WAIT,
    );
    // The desktop has no platform hold and no route callback of its own (the media follows the system default itself):
    // with the controls gone the last value (none) stands.
    platform
}

/// The microphone test's input stage ([`crate::screens::voice_settings::mic_test::input_config`]): push to talk turns the
/// sensitivity gate off.
fn stage(v: &VoiceValues) -> dilla_media::gate::InputConfig {
    crate::screens::voice_settings::mic_test::input_config(
        v.input_volume,
        v.mode,
        v.sensitivity_auto,
        v.sensitivity_db,
    )
}

/// The running session of a window's client (see the module docs), with the stage's frame feed. Dropping it leaves the
/// call's media ([`CallSession`]'s drop).
pub struct MediaSession {
    inner: CallSession,
    /// Every stream's newest frame as the image its tile draws, built on the call's runtime; it wakes the window's
    /// repaint loop when a frame lands (smooth video Task 2).
    feed: Arc<FrameFeed>,
}

impl std::ops::Deref for MediaSession {
    type Target = CallSession;
    fn deref(&self) -> &CallSession {
        &self.inner
    }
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
        Self::start_inner(client, sources, host, None)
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
        sink: Option<dilla_media::playout::PlayoutSink>,
    ) -> std::io::Result<MediaSession> {
        let made: Arc<std::sync::OnceLock<Arc<FrameFeed>>> = Arc::default();
        let slot = made.clone();
        let parts = Parts {
            platform: platform(),
            host,
            share: ShareParts {
                sources,
                feed: Box::new(move |runtime| {
                    let feed = FrameFeed::on(runtime);
                    let _ = slot.set(feed.clone());
                    Arc::new(DesktopFeed(feed)) as Arc<dyn VideoFeed>
                }),
            },
            sounds: Some(Arc::new(DesktopSounds { sink })),
        };
        let inner = CallSession::start(client, parts)?;
        let feed = made.get().cloned().unwrap_or_else(FrameFeed::inline);
        Ok(MediaSession { inner, feed })
    }

    /// Test hook: a session with no runtime and no call that keeps every command it is sent, so a test sees what the UI
    /// asked of its media ([`CallSession::screen_starts`]) without a server.
    #[cfg(feature = "test-hooks")]
    pub fn recording() -> MediaSession {
        MediaSession {
            inner: CallSession::recording(),
            feed: FrameFeed::inline(),
        }
    }

    /// The images the stage draws, and the wake for its repaint loop.
    pub fn feed(&self) -> &Arc<FrameFeed> {
        &self.feed
    }
}

/// The stage's feed as the call's loop hands it frames.
struct DesktopFeed(Arc<FrameFeed>);

impl VideoFeed for DesktopFeed {
    fn set_remote(&self, next: &RemoteVideos) {
        self.0.set_remote(next);
    }
    fn set_local(&self, next: &LocalVideos) {
        self.0.set_local(next);
    }
    fn clear(&self) {
        self.0.clear();
    }
    fn badge_seq(&self) -> u64 {
        self.0.badge_seq()
    }
    fn follow_settings(
        &self,
        settings: &std::collections::BTreeMap<DeviceId, dilla_client::state::voice::ReceivedShare>,
    ) {
        self.0.follow_settings(settings);
    }
    fn own_published(&self) -> Option<ShareQuality> {
        self.0.own_published()
    }
}

/// The soundboard's sounds and the About theme in each call's speaker mix ([`SoundFeeder`]); in tests, into `sink`
/// instead of the call's own.
struct DesktopSounds {
    sink: Option<dilla_media::playout::PlayoutSink>,
}

impl CallSounds for DesktopSounds {
    fn theme(&self) -> Box<dyn ThemeWatch> {
        Box::new(Theme(player::current_loop()))
    }

    fn feeder(&self, sink: Option<dilla_media::playout::PlayoutSink>) -> Option<Box<dyn SoundArm>> {
        let mut feeder = SoundFeeder::new(self.sink.clone().or(sink)?);
        SoundArm::offer_theme(&mut feeder);
        Some(Box::new(feeder))
    }
}

/// The app's loop (`sounds::current_loop`), watched for a call's feeder.
struct Theme(watch::Receiver<Option<SharedLoop>>);

impl ThemeWatch for Theme {
    fn changed(
        &mut self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = bool> + Send + '_>> {
        Box::pin(async { self.0.changed().await.is_ok() })
    }
}

impl SoundArm for SoundFeeder {
    fn apply(&mut self, command: SoundCommand, now: Instant) {
        SoundFeeder::apply(self, command, now);
    }
    fn feed(&mut self, now: Instant) {
        SoundFeeder::feed(self, now);
    }
    fn is_idle(&self) -> bool {
        SoundFeeder::is_idle(self)
    }
    fn offer_theme(&mut self) {
        // The clone is taken first: the watch's read guard is let go before the loop's lock and the sink's are taken
        // (review minor 1), so `Player::start_loop` never waits on them.
        let current = player::current_loop().borrow().clone();
        SoundFeeder::offer_theme(self, current);
    }
}

/// The gain group every sound is in: the soundboard slider is its gain, and no person's volume applies.
pub const SOUND_GROUP: &str = "soundboard";
/// What the feeder pushes at a time: 10 ms at 48 kHz.
pub const SOUND_FRAME: usize = 480;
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Call fix round B1 (review focus 3): a left call's room close holds this window's next join for
    /// [`ROOM_CLOSE_WAIT`] at most, less than the join's own bound ([`super::super::HANDOVER_WAIT`]).
    #[test]
    fn a_closing_room_holds_a_join_less_than_its_handover() {
        assert!(ROOM_CLOSE_WAIT < super::super::HANDOVER_WAIT);
    }
}

/// The soundboard's feeder and ring (Task 9), named so the `soundboard` test filter runs them (pre-flight F15).
#[cfg(all(test, feature = "testing"))]
mod soundboard_feed {
    use super::*;
    use dilla_client::features::soundboard::{AssetId, PlayId};
    use dilla_client::state::AppState;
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
        // A play answered after the leave is never kept for the next call (dilla-call-session's
        // `a_sound_outside_a_call_is_never_kept`). The next call's feeder starts empty, on its own sink.
        let (next_sink, next) = PlayoutSink::recording();
        let next_feeder = SoundFeeder::new(next_sink);
        assert!(next_feeder.is_idle());
        assert!(next.calls().is_empty());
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
