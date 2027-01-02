//! Task 19's behaviour and keyboard tests for the voice settings area (standard procedure S4-S6), on a fake audio host:
//! no sound card, no dillad. The parity tests are at the end of the file.
//!
//! Run with `cargo test -p dilla-desktop --features automation --test voice_settings`.

#![cfg(feature = "automation")]

use std::f64::consts::TAU;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dilla_client::features::voice_prefs::ptt::PttHold;
use dilla_client::features::voice_prefs::{InputMode, NoisePreference, VoiceValues};
use dilla_client::state::voice_prefs::{AudioNotice, Processor, ProcessorNote, ProcessorStatus};
use dilla_desktop::screens::voice_settings::mic_test::{MicTest, OnEvent, TestEvent, TestSettings};
use dilla_desktop::screens::voice_settings::sounds::{Player, SoundKind};
use dilla_desktop::screens::voice_settings::testing::FakeHost;
use dilla_media::MediaError;
use dilla_media::noise::{FRAME_SAMPLES, ModelLoader, embedded_model};

// ---- helpers --------------------------------------------------------------------------------------

/// What the fake microphone hears, 10 ms at a time.
trait Source {
    fn frame(&mut self) -> Vec<i16>;
}

/// A steady 1 kHz tone of amplitude 0.5 (about -9 dBFS rms, the fake microphone of the web's e2e specs). Whether
/// RNNoise takes a pure tone for a voice is not something a test relies on: a test of what voice activity sends speaks
/// ([`Speech`]), and the others use push to talk or look at the level only.
struct Tone(f64);

impl Source for Tone {
    fn frame(&mut self) -> Vec<i16> {
        (0..FRAME_SAMPLES)
            .map(|_| {
                self.0 += 1000.0 / 48_000.0;
                ((self.0 * TAU).sin() * 0.5 * 32767.0) as i16
            })
            .collect()
    }
}

/// A real voice on a loop: dilla-media's tests/data/speech.wav (a person saying "Front Center", 1.43 s, its licence
/// beside it), so voice activity (RNNoise's voice probability, gpui13 Task 7) opens as it does for a person.
struct Speech {
    samples: Vec<i16>,
    at: usize,
}

impl Speech {
    fn new() -> Self {
        let wav = include_bytes!("../../dilla-media/tests/data/speech.wav");
        assert_eq!(&wav[36..40], b"data", "a plain 44-byte WAV header");
        let samples = wav[44..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| i16::from_le_bytes(*b))
            .collect();
        Self { samples, at: 0 }
    }
}

impl Source for Speech {
    fn frame(&mut self) -> Vec<i16> {
        (0..FRAME_SAMPLES)
            .map(|_| {
                let s = self.samples[self.at];
                self.at = (self.at + 1) % self.samples.len();
                s
            })
            .collect()
    }
}

/// What a loopback of [`Speech`] at least plays over one loop of it (the recording's own rms is about 2400; a shut gate
/// plays under 50).
const TAIL_SPOKEN: f64 = 500.0;

/// The last 1.43 s played: one whole loop of [`Speech`], both words whatever the phase.
fn last_loop(played: &[i16]) -> &[i16] {
    &played[played.len().saturating_sub(143 * FRAME_SAMPLES)..]
}

fn rms(x: &[i16]) -> f64 {
    if x.is_empty() {
        return 0.0;
    }
    (x.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
}

fn settings() -> TestSettings {
    TestSettings {
        input: None,
        output: None,
        noise: NoisePreference::Off,
        echo: true,
        agc: true,
        input_volume: 100,
        output_volume: 100,
        sensitivity_auto: false,
        threshold_db: -100,
        mode: InputMode::Vad,
    }
}

/// A model loader that must never be asked, or fails when asked: what the web's route interception does.
fn counting_loader(calls: Arc<AtomicUsize>, fail: bool) -> ModelLoader {
    Arc::new(move || {
        calls.fetch_add(1, Ordering::SeqCst);
        if fail {
            Err(MediaError::Audio("fixture: model unavailable".into()))
        } else {
            embedded_model()
        }
    })
}

#[derive(Clone, Default)]
struct Events(Arc<Mutex<Vec<TestEvent>>>);

impl Events {
    fn sink(&self) -> OnEvent {
        let me = self.0.clone();
        Arc::new(move |e| me.lock().unwrap().push(e))
    }

    fn all(&self) -> Vec<TestEvent> {
        self.0.lock().unwrap().clone()
    }

    fn levels(&self) -> Vec<(f32, f32, bool)> {
        self.all()
            .into_iter()
            .filter_map(|e| match e {
                TestEvent::Level {
                    db,
                    threshold_db,
                    open,
                } => Some((db, threshold_db, open)),
                _ => None,
            })
            .collect()
    }

    fn ended(&self) -> bool {
        self.all().contains(&TestEvent::Ended)
    }

    fn started(&self) -> Option<ProcessorStatus> {
        self.all().into_iter().find_map(|e| match e {
            TestEvent::Started(s) => Some(s),
            _ => None,
        })
    }
}

/// Runs the fake machine for `ms` as a sound card would: a tone into the microphone every 10 ms, the speaker pulled every
/// 10 ms. Returns what the speaker played.
fn run(host: &FakeHost, tone: &mut impl Source, ms: u64) -> Vec<i16> {
    let mut played = Vec::new();
    let end = Instant::now() + Duration::from_millis(ms);
    let mut next = Instant::now();
    while Instant::now() < end {
        host.push(&tone.frame());
        played.extend(host.pull(FRAME_SAMPLES));
        next += Duration::from_millis(10);
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
    }
    played
}

fn wait_until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        if f() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for {what}");
}

fn start(host: &FakeHost, settings: TestSettings, loader: ModelLoader, ev: &Events) -> MicTest {
    MicTest::start(Arc::new(host.clone()), loader, settings, ev.sink())
}

fn no_model() -> (ModelLoader, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    (counting_loader(calls.clone(), true), calls)
}

// ---- behaviour: e2e/voice ----------------------------------------------------------------------

/// e2e/voice/microphone-test.spec.ts: Let's check plays you back live, shows the level and releases the microphone when it
/// stops (and the ten seconds end it by themselves).
#[test]
fn lets_check_plays_back_shows_level_releases_mic() {
    let host = FakeHost::new();
    let events = Events::default();
    let (loader, _) = no_model();
    // At rest nothing is captured.
    assert_eq!((host.inputs_open(), host.outputs_open()), (0, 0));

    let test = start(&host, settings(), loader.clone(), &events);
    wait_until("the devices to open", || {
        host.inputs_open() == 1 && host.outputs_open() == 1
    });
    let played = run(&host, &mut Speech::new(), 2000);
    // The pill's "heard": the level is the voice's and the gate is open.
    let levels = events.levels();
    assert!(!levels.is_empty(), "the meter follows the level");
    assert!(
        levels.iter().any(|(db, _, open)| *db > -30.0 && *open),
        "{levels:?}"
    );
    // Played back live, through the speaker's sink: the loopback is the voice, not silence.
    let tail = rms(last_loop(&played));
    assert!(tail > TAIL_SPOKEN, "the last loop's rms: {tail}");
    assert_eq!(events.started().map(|s| s.effective), Some(Processor::Off));

    // Stop testing: the microphone and the speaker are released, and the test says it ended.
    test.stop();
    assert!(events.ended());
    assert_eq!((host.inputs_open(), host.outputs_open()), (0, 0));

    // The ten seconds end it by themselves (here shortened): everything is released without a stop.
    let again = Events::default();
    let (loader, _) = no_model();
    let test = MicTest::start_for(
        Arc::new(host.clone()),
        loader,
        settings(),
        again.sink(),
        Duration::from_millis(400),
    );
    wait_until("the test to open", || host.inputs_open() == 1);
    let _ = run(&host, &mut Tone(0.0), 800);
    wait_until("the test to end", || test.is_over());
    assert!(again.ended());
    assert_eq!((host.inputs_open(), host.outputs_open()), (0, 0));
    assert_eq!(host.inputs_opened(), 2, "one microphone stream per test");
}

/// e2e/voice/sensitivity.spec.ts: a voice under the threshold is not sent (the gate plays silence), lowering the line
/// during the test opens it without a restart, and the threshold persists.
#[test]
fn under_threshold_not_sent_threshold_persists() {
    let host = FakeHost::new();
    let events = Events::default();
    let (loader, _) = no_model();
    let mut manual = settings();
    manual.threshold_db = 0;
    // The gate is under test, not the echo canceller. Once the gate opens, the loopback plays the tone, and the speaker
    // feeds that tone to the canceller as its reference. A steady sine looks like its own delayed echo, so the canceller
    // adapts and cancels it (the microphone level drops from about -4 to -49 dB). How long it takes to re-converge depends
    // on the timing, so under CPU load the measured tail could be silent (main CI after #176).
    manual.echo = false;
    let test = start(&host, manual.clone(), loader, &events);
    wait_until("the microphone", || host.inputs_open() == 1);
    let mut tone = Speech::new();
    let played = run(&host, &mut tone, 1200);
    // The meter sees the voice, the gate stays shut: nothing is heard.
    assert!(events.levels().iter().any(|(db, _, _)| *db > -30.0));
    assert!(
        events
            .levels()
            .iter()
            .all(|(_, thr, open)| *thr == 0.0 && !*open)
    );
    assert!(rms(&played) < 50.0, "under the threshold: {}", rms(&played));

    // Lowering the line (Home on the slider: -100 dB) opens the gate without rejoining.
    let mut open = manual.clone();
    open.threshold_db = -100;
    test.update(open);
    let played = run(&host, &mut tone, 2000);
    let tail = rms(last_loop(&played));
    assert!(tail > TAIL_SPOKEN, "the last loop's rms: {tail}");
    test.stop();

    // The threshold and the levels persist across a restart: -100 dB, 150 %.
    let dir = std::env::temp_dir().join(format!("dilla-voice-settings-{}", std::process::id()));
    let prefs = dilla_client::prefs::Prefs::instance(&dir);
    use dilla_client::features::voice_prefs::Setting;
    VoiceValues::apply(&prefs, &Setting::SensitivityAuto(false)).unwrap();
    VoiceValues::apply(&prefs, &Setting::Sensitivity(-100)).unwrap();
    VoiceValues::apply(&prefs, &Setting::InputVolume(150)).unwrap();
    let reopened = VoiceValues::read(&dilla_client::prefs::Prefs::instance(&dir));
    assert!(!reopened.sensitivity_auto);
    assert_eq!(
        (reopened.sensitivity_db, reopened.input_volume),
        (-100, 150)
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// e2e/voice/noise-beta.spec.ts: Automatic is an opt-in (the default loads no model), it enhances the preview, and a change
/// of processing ends the test, so the person can leave it again (call leave during a call is Task 28's list: it needs
/// Task 17's call).
#[test]
fn enhanced_opt_in_preview_and_call_leave_during_call() {
    // Lightweight is what a person who never chose gets, and it loads no model.
    assert_eq!(VoiceValues::default().noise, NoisePreference::Lightweight);
    let host = FakeHost::new();
    let calls = Arc::new(AtomicUsize::new(0));
    let events = Events::default();
    let mut light = settings();
    light.noise = NoisePreference::Lightweight;
    let test = start(
        &host,
        light.clone(),
        counting_loader(calls.clone(), false),
        &events,
    );
    wait_until("the microphone", || host.inputs_open() == 1);
    let _ = run(&host, &mut Tone(0.0), 300);
    assert_eq!(
        events.started(),
        Some(ProcessorStatus {
            effective: Processor::Standard,
            note: None
        })
    );
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "no model before the opt-in"
    );
    test.stop();

    // The opt-in: Automatic loads the model and the preview is enhanced.
    let events = Events::default();
    let mut auto = light.clone();
    auto.noise = NoisePreference::Automatic;
    assert!(
        !light.same_chain(&auto),
        "a change of processing ends the test"
    );
    let test = start(&host, auto, counting_loader(calls.clone(), false), &events);
    wait_until("the enhanced test", || events.started().is_some());
    let _ = run(&host, &mut Tone(0.0), 300);
    assert_eq!(
        events.started(),
        Some(ProcessorStatus {
            effective: Processor::Enhanced,
            note: None
        })
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    test.stop();

    // Leaving it: back to Lightweight, no fallback note, nothing more loaded.
    let events = Events::default();
    let test = start(&host, light, counting_loader(calls.clone(), false), &events);
    wait_until("the lightweight test", || events.started().is_some());
    assert_eq!(events.started().unwrap().note, None);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    test.stop();
}

/// e2e/voice/enhanced-noise.spec.ts: Automatic enhances the local test, and push to talk is enforced: under push to talk
/// the test's gate is off (the key governs the microphone, not the level), and the key's hold and release delay decide
/// what is sent. The loaded-call measurements of the spec (p99 under 8 ms) are dilla-media's `aec`/`enhanced` tests.
#[test]
fn automatic_enhances_test_and_call_enforces_ptt() {
    let host = FakeHost::new();
    let events = Events::default();
    let mut auto = settings();
    auto.noise = NoisePreference::Automatic;
    let calls = Arc::new(AtomicUsize::new(0));
    let test = start(&host, auto.clone(), counting_loader(calls, false), &events);
    wait_until("the test", || events.started().is_some());
    let _ = run(&host, &mut Tone(0.0), 400);
    assert_eq!(events.started().unwrap().effective, Processor::Enhanced);
    test.stop();

    // Voice activity with the line at 0 dB sends nothing; push to talk has no line (the gate is off): the same tone is
    // sent while the key governs.
    let (loader, _) = no_model();
    let mut shut = settings();
    shut.threshold_db = 0;
    // The gate is under test, not the echo canceller: as in `under_threshold_not_sent_threshold_persists`, the steady
    // tone the loopback plays is the canceller's reference, and it looks like its own echo. Once the key opens the gate
    // the canceller may converge on it and take the tone out (a tail rms of about 130 where the tone is about 20000)
    // when the 10 ms cadence slips on a busy runner (the nightly run of 2027-01-01).
    shut.echo = false;
    let events = Events::default();
    let test = start(&host, shut.clone(), loader.clone(), &events);
    wait_until("the microphone", || host.inputs_open() == 1);
    let mut tone = Tone(0.0);
    let vad = run(&host, &mut tone, 800);
    assert!(rms(&vad) < 50.0);
    let mut ptt = shut;
    ptt.mode = InputMode::Ptt;
    test.update(ptt);
    let held = run(&host, &mut tone, 1000);
    assert!(rms(&held[held.len() / 2..]) > 2000.0);
    test.stop();

    // The key: sent while held, then for the release delay, and never after the window lost focus.
    let mut hold = PttHold::default();
    assert!(!hold.sending(0.0, 200));
    hold.press();
    assert!(hold.sending(50.0, 200));
    hold.let_go(100.0);
    assert!(hold.sending(250.0, 200) && !hold.sending(300.0, 200));
    hold.press();
    hold.release();
    assert!(!hold.sending(310.0, 200));
}

/// e2e/voice/enhanced-fallback.spec.ts: a missing enhanced model falls back visibly (the line says Lightweight and why),
/// and Off loads nothing.
#[test]
fn missing_model_falls_back_visibly_off_loads_nothing() {
    let host = FakeHost::new();
    let calls = Arc::new(AtomicUsize::new(0));
    let events = Events::default();
    let mut auto = settings();
    auto.noise = NoisePreference::Automatic;
    let test = start(&host, auto, counting_loader(calls.clone(), true), &events);
    wait_until("the fallback", || {
        events.all().iter().any(|e| {
            matches!(
                e,
                TestEvent::Processor(ProcessorStatus {
                    effective: Processor::Standard,
                    note: Some(ProcessorNote::EnhancedUnavailable)
                })
            )
        })
    });
    assert!(calls.load(Ordering::SeqCst) >= 1, "the model was asked for");
    test.stop();

    // Off: the processor is off and the model is never asked for.
    let calls = Arc::new(AtomicUsize::new(0));
    let events = Events::default();
    let test = start(
        &host,
        settings(),
        counting_loader(calls.clone(), true),
        &events,
    );
    wait_until("the off test", || events.started().is_some());
    assert_eq!(
        events.started(),
        Some(ProcessorStatus {
            effective: Processor::Off,
            note: None
        })
    );
    test.stop();
    assert_eq!(calls.load(Ordering::SeqCst), 0, "Off loads nothing");
}

/// The ledger follow-up of Task 4: a microphone that is gone with no default to take over is shown, not swallowed.
#[test]
fn a_lost_microphone_ends_the_test_and_says_so() {
    let host = FakeHost::new();
    let events = Events::default();
    let (loader, _) = no_model();
    let test = start(&host, settings(), loader, &events);
    wait_until("the microphone", || host.capturing_from().is_some());
    host.remove_default_input();
    host.unplug_input("builtin-mic");
    wait_until("the notice", || {
        events
            .all()
            .contains(&TestEvent::Notice(AudioNotice::MicLost))
    });
    wait_until("the test to end", || events.ended());
    assert_eq!(host.inputs_open(), 0);
    drop(test);
}

/// Final review I1: a picked microphone or speaker pulled out during the test moves it to System default, and the test
/// says which device went instead of nothing; it goes on.
#[test]
fn a_device_pulled_out_during_the_test_says_which() {
    let host = FakeHost::new();
    let events = Events::default();
    let (loader, _) = no_model();
    let picked = TestSettings {
        input: Some("usb-headset".into()),
        output: Some("usb-headset".into()),
        ..settings()
    };
    let test = start(&host, picked, loader, &events);
    wait_until("the devices", || {
        host.capturing_from().as_deref() == Some("usb-headset")
            && host.playing_on().as_deref() == Some("usb-headset")
    });
    host.unplug_input("usb-headset");
    wait_until("the microphone notice", || {
        events
            .all()
            .contains(&TestEvent::Notice(AudioNotice::MicSwitched))
    });
    assert_eq!(host.capturing_from().as_deref(), Some("builtin-mic"));
    host.unplug_output("usb-headset");
    wait_until("the speaker notice", || {
        events
            .all()
            .contains(&TestEvent::Notice(AudioNotice::SpeakerSwitched))
    });
    assert_eq!(host.playing_on().as_deref(), Some("speakers"));
    assert!(!events.ended(), "the test goes on");
    test.stop();
}

/// The sounds reach the speaker: a join tick rises, a leave tick falls, the ring pings and stops, and nothing plays between.
#[test]
fn sounds_reach_the_speaker() {
    let host = FakeHost::new();
    let player = Player::start(Arc::new(host.clone()), None);
    // Silent until asked.
    assert_eq!(host.outputs_open(), 0);
    player.play(SoundKind::Join);
    wait_until("the speaker", || host.outputs_open() == 1);
    let mut played = Vec::new();
    let end = Instant::now() + Duration::from_millis(600);
    while Instant::now() < end {
        played.extend(host.pull(FRAME_SAMPLES));
        std::thread::sleep(Duration::from_millis(10));
    }
    let loud = played.iter().filter(|s| s.abs() > 1000).count();
    assert!(loud > 2000, "the tick is audible: {loud} loud samples");
    // Ring, then stop: nothing but silence after the stop.
    player.start_ring();
    std::thread::sleep(Duration::from_millis(150));
    let ping: Vec<i16> = (0..30).flat_map(|_| host.pull(FRAME_SAMPLES)).collect();
    assert!(rms(&ping) > 500.0, "the ring pings at once");
    player.stop_ring();
    std::thread::sleep(Duration::from_millis(100));
    let after: Vec<i16> = (0..20).flat_map(|_| host.pull(FRAME_SAMPLES)).collect();
    assert!(rms(&after) < 100.0, "the ring stopped: {}", rms(&after));
}

// ---- keyboard: the section in a real (test) window ---------------------------------------------

mod window {
    use super::*;
    use dilla_desktop::screens::voice_settings::section::VoiceSection;
    use dilla_desktop::screens::voice_settings::{section_view, set_audio_host};
    use dilla_desktop::screens::{FocusNext, FocusPrevious};
    use dilla_desktop::slots::SlotCx;
    use gpui::{
        Context, Entity, FocusHandle, InteractiveElement, IntoElement, ParentElement, Render,
        Styled, TestAppContext, VisualTestContext, Window, div,
    };

    /// The section in a window with the shared focus keys, on a fake audio host.
    pub struct Host {
        pub root: FocusHandle,
        pub view: Option<Entity<VoiceSection>>,
        /// False: the section is not drawn (the person left it).
        pub show: bool,
        ctx: SlotCx,
    }

    impl Render for Host {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            if !self.show {
                self.view = None;
                return div().id("host").track_focus(&self.root).size_full();
            }
            let view = section_view(&self.ctx, window, cx);
            self.view = Some(view.clone());
            div()
                .id("host")
                .track_focus(&self.root)
                .size_full()
                .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
                .on_action(|_: &FocusPrevious, window, cx| window.focus_prev(cx))
                .child(view)
        }
    }

    /// The audio host is one per process, so the window tests take turns.
    pub static SERIAL: Mutex<()> = Mutex::new(());

    pub fn open(cx: &mut TestAppContext) -> (Entity<Host>, &mut VisualTestContext, FakeHost) {
        open_on(cx, FakeHost::new())
    }

    /// [`open`] on a machine of the test's own making.
    pub fn open_on(
        cx: &mut TestAppContext,
        fake: FakeHost,
    ) -> (Entity<Host>, &mut VisualTestContext, FakeHost) {
        cx.update(dilla_desktop::install);
        set_audio_host(Arc::new(fake.clone()));
        let (host, cx) = cx.add_window_view(|_, cx| Host {
            root: cx.focus_handle(),
            view: None,
            show: true,
            ctx: SlotCx::default(),
        });
        cx.run_until_parked();
        (host, cx, fake)
    }

    /// The notices the app state holds for the section when it is next built (what a reset raised before it opened).
    pub fn hold_notices(
        host: &Entity<Host>,
        cx: &mut VisualTestContext,
        notices: Vec<dilla_client::state::voice_prefs::AudioNotice>,
    ) {
        host.update(cx, |h, _| {
            let mut state = (*h.ctx.state).clone();
            state.voice_prefs.notices = notices;
            h.ctx.state = Arc::new(state);
        });
    }

    /// The section is left and opened again: built anew from the app state.
    pub fn reopen(host: &Entity<Host>, cx: &mut VisualTestContext) {
        for show in [false, true] {
            host.update(cx, |h, cx| {
                h.show = show;
                cx.notify();
            });
            cx.run_until_parked();
        }
    }

    pub fn section(host: &Entity<Host>, cx: &mut VisualTestContext) -> Entity<VoiceSection> {
        host.read_with(cx, |h, _| h.view.clone().expect("the section is drawn"))
    }

    /// What the accessibility tree holds of one role, drawn now: `(name, value, width)` of each node.
    pub fn nodes(
        cx: &mut VisualTestContext,
        role: gpui::accesskit::Role,
    ) -> Vec<(String, Option<String>, f64)> {
        cx.update(|window, cx| {
            window.activate_a11y_for_test();
            window.refresh();
            window.draw(cx).clear(cx);
            window.refresh();
            window.draw(cx).clear(cx);
            window
                .a11y_tree_update()
                .expect("a frame with accessibility on")
                .nodes
                .iter()
                .filter(|(_, n)| n.role() == role)
                .map(|(_, n)| {
                    (
                        n.label().unwrap_or_default().to_owned(),
                        n.value().map(str::to_owned),
                        n.bounds().map_or(0.0, |b| b.x1 - b.x0),
                    )
                })
                .collect()
        })
    }

    /// The name of the node that holds the keyboard focus, if the tree marks one.
    pub fn focused_name(cx: &mut VisualTestContext) -> Option<String> {
        cx.update(|window, cx| {
            window.activate_a11y_for_test();
            window.refresh();
            window.draw(cx).clear(cx);
            let update = window
                .a11y_tree_update()
                .expect("a frame with accessibility on");
            update
                .nodes
                .iter()
                .find(|(id, _)| *id == update.focus)
                .and_then(|(_, n)| n.label().map(str::to_owned))
        })
    }

    /// Waits until the section lists `n` microphones: the device thread reports, and the section drains its report on its
    /// own timer, advanced as the machine runs.
    pub fn wait_for_inputs(section: &Entity<VoiceSection>, cx: &mut VisualTestContext, n: usize) {
        super::wait_until("the microphones", || {
            cx.executor().advance_clock(Duration::from_millis(100));
            cx.run_until_parked();
            section.read_with(cx, |s, _| s.local.devices.inputs.len()) == n
        });
    }

    /// A key as a keyboard sends it: down, then up.
    pub fn press(cx: &mut VisualTestContext, key: &'static str) {
        cx.simulate_keystrokes(key);
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse(key).expect("a key"),
        });
        cx.run_until_parked();
    }
}

use dilla_client::features::voice_prefs::Setting;

/// Which of the section's own focus handles holds the focus, else `-` (a shared component: a select, a segmented group or
/// a switch, each Task 6's own tab stop).
fn focus_name(host: &gpui::Entity<window::Host>, cx: &mut gpui::VisualTestContext) -> &'static str {
    let view = window::section(host, cx);
    let h = view.read_with(cx, |v, _| v.handles.clone());
    cx.update(|w, _| {
        for (name, handle) in [
            ("input-volume", &h.input_volume),
            ("output-volume", &h.output_volume),
            ("app-sounds-volume", &h.app_sounds_volume),
            ("check", &h.check),
            ("threshold", &h.threshold),
            ("release", &h.release),
            ("capture", &h.capture),
        ] {
            if handle.is_focused(w) {
                return name;
            }
        }
        "-"
    })
}

/// Tabs from the window's root through `stops` stops of the section and lists them.
fn tab_order(
    host: &gpui::Entity<window::Host>,
    cx: &mut gpui::VisualTestContext,
    stops: usize,
) -> Vec<&'static str> {
    let root = host.read_with(cx, |h, _| h.root.clone());
    cx.update(|w, cx| root.focus(w, cx));
    (0..stops)
        .map(|_| {
            window::press(cx, "tab");
            focus_name(host, cx)
        })
        .collect()
}

/// Focus order, voice activity: the input select (-), its volume, the output select (-), its volume, Let's check, the
/// automatic switch (-), the mode group (-), the noise group (-), echo (-), gain (-). With automatic sensitivity the line
/// is fixed and not a tab stop (the web's range is disabled).
#[gpui::test]
fn keyboard_voice_settings_focus_order(cx: &mut gpui::TestAppContext) {
    let _turn = window::SERIAL.lock().unwrap_or_else(|p| p.into_inner());
    let (host, cx, _fake) = window::open(cx);
    let order = tab_order(&host, cx, 11);
    let expect = [
        "-",
        "input-volume",
        "-",
        "output-volume",
        "app-sounds-volume",
        "check",
        "-",
        "-",
        "-",
        "-",
        "-",
    ];
    assert_eq!(order, expect, "{order:?}");

    // A manual threshold puts the line in the order, after Let's check; push to talk adds its key button and its release
    // delay after the mode group.
    let section = window::section(&host, cx);
    section.update(cx, |s, cx| {
        s.set(Setting::SensitivityAuto(false), cx);
        s.set(Setting::Mode(InputMode::Ptt), cx);
    });
    cx.run_until_parked();
    let order = tab_order(&host, cx, 14);
    let expect = [
        "-",
        "input-volume",
        "-",
        "output-volume",
        "app-sounds-volume",
        "check",
        "threshold",
        "-",
        "-",
        "capture",
        "release",
        "-",
        "-",
        "-",
    ];
    assert_eq!(order, expect, "{order:?}");
}

/// The app sounds volume row sits right after Output volume, and moving it applies to the sounds at once.
#[gpui::test]
fn the_app_sounds_volume_row_follows_output_volume_and_applies(cx: &mut gpui::TestAppContext) {
    use dilla_desktop::screens::search::settings_index;
    use dilla_desktop::screens::voice_settings::sounds;
    let ids: Vec<&str> = settings_index::anchors()
        .map(|(_, id, _, _)| id)
        .filter(|id| id.starts_with("voice-"))
        .collect();
    let at = ids
        .iter()
        .position(|id| *id == "voice-output-volume")
        .unwrap();
    assert_eq!(ids[at + 1], "voice-app-sounds-volume");
    let _turn = window::SERIAL.lock().unwrap_or_else(|p| p.into_inner());
    let (host, cx, _fake) = window::open(cx);
    let section = window::section(&host, cx);
    section.update(cx, |s, cx| s.set(Setting::AppSoundsVolume(30), cx));
    cx.run_until_parked();
    assert_eq!(sounds::app_gain(), 0.3);
    section.update(cx, |s, cx| s.set(Setting::AppSoundsVolume(100), cx));
    assert_eq!(sounds::app_gain(), 1.0);
}

/// Binding the push-to-talk key captures the next chord, Escape cancels the capture, and a key that types text, or a chord
/// another shortcut uses, is refused with the capture still listening.
#[gpui::test]
fn keyboard_voice_settings_ptt_capture_and_escape(cx: &mut gpui::TestAppContext) {
    let _turn = window::SERIAL.lock().unwrap_or_else(|p| p.into_inner());
    let (host, cx, _fake) = window::open(cx);
    let section = window::section(&host, cx);
    section.update(cx, |s, cx| s.set(Setting::Mode(InputMode::Ptt), cx));
    cx.run_until_parked();
    let chord = |cx: &mut gpui::VisualTestContext| {
        section.read_with(cx, |s, _| s.local.values.ptt_chord.clone())
    };
    let capturing = |cx: &mut gpui::VisualTestContext| section.read_with(cx, |s, _| s.capturing);
    assert_eq!(chord(cx), None, "there is no default key");

    // Enter on the set-key button starts the capture; the button holds the focus.
    let h = section.read_with(cx, |s, _| s.handles.clone());
    cx.update(|w, cx| h.capture.focus(w, cx));
    window::press(cx, "enter");
    assert!(capturing(cx));
    assert!(cx.update(|w, _| h.capture.is_focused(w)));

    // A key that types text is refused and the capture goes on, with Shift too; so is a chord another shortcut uses
    // (Ctrl+K is search's, and mute's chord is mute's: neither opens search nor mutes while the button listens).
    window::press(cx, "a");
    assert!(capturing(cx) && chord(cx).is_none());
    window::press(cx, "shift-a");
    assert!(capturing(cx) && chord(cx).is_none());
    let searches = std::rc::Rc::new(std::cell::Cell::new(0));
    let mutes = std::rc::Rc::new(std::cell::Cell::new(0));
    cx.update(|_, cx| {
        let s = searches.clone();
        cx.on_action(
            move |_: &dilla_desktop::screens::search::keys::OpenSearch, _| s.set(s.get() + 1),
        );
        let m = mutes.clone();
        cx.on_action(
            move |_: &dilla_desktop::screens::voice::keys::ToggleMute, _| m.set(m.get() + 1),
        );
    });
    window::press(cx, "ctrl-k");
    assert!(capturing(cx) && chord(cx).is_none());
    window::press(cx, "ctrl-shift-m");
    assert!(capturing(cx) && chord(cx).is_none());
    window::press(cx, "ctrl-c");
    assert!(capturing(cx) && chord(cx).is_none());
    assert_eq!(
        (searches.get(), mutes.get()),
        (0, 0),
        "a refused chord opens no search and does not mute"
    );

    // The next accepted key is the chord: any non-text key, alone or with modifiers (#162).
    window::press(cx, "ctrl-f14");
    assert!(!capturing(cx));
    assert_eq!(chord(cx).as_deref(), Some("ctrl-f14"));

    // Escape cancels a second capture and keeps the key.
    window::press(cx, "enter");
    assert!(capturing(cx));
    window::press(cx, "escape");
    assert!(!capturing(cx));
    assert_eq!(chord(cx).as_deref(), Some("ctrl-f14"));

    // Insert binds on its own, too.
    window::press(cx, "enter");
    window::press(cx, "insert");
    assert_eq!(chord(cx).as_deref(), Some("insert"));
}

/// Let's check through the window: the button starts the loopback on the fake machine, shows the level, and Stop testing
/// releases both devices; a lost microphone shows its notice and ends the test.
#[gpui::test]
fn lets_check_in_the_window_shows_level_and_notices(cx: &mut gpui::TestAppContext) {
    let _turn = window::SERIAL.lock().unwrap_or_else(|p| p.into_inner());
    let (host, cx, fake) = window::open(cx);
    let section = window::section(&host, cx);
    cx.executor().allow_parking();
    section.update(cx, |s, cx| {
        s.set(Setting::Noise(NoisePreference::Off), cx);
        s.toggle_test(cx);
    });
    let testing =
        |cx: &mut gpui::VisualTestContext| section.read_with(cx, |s, _| s.local.test.testing);
    assert!(testing(cx));
    let mut tone = Tone(0.0);
    let deadline = Instant::now() + Duration::from_secs(10);
    // The section drains the device threads on its own timer: advance it as the machine runs.
    while Instant::now() < deadline && !section.read_with(cx, |s, _| s.local.test.level_db > -30.0)
    {
        let _ = run(&fake, &mut tone, 100);
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
    }
    assert!(
        section.read_with(cx, |s, _| s.local.test.level_db > -30.0),
        "the meter shows the level: {:?}",
        section.read_with(cx, |s, _| s.local.test.clone())
    );
    assert_eq!((fake.inputs_open(), fake.outputs_open()), (1, 1));

    // Stop testing releases the microphone and the speaker.
    section.update(cx, |s, cx| s.toggle_test(cx));
    assert!(!testing(cx));
    assert_eq!((fake.inputs_open(), fake.outputs_open()), (0, 0));

    // A microphone lost mid-test: its notice is shown (never swallowed) and the test is over.
    section.update(cx, |s, cx| s.toggle_test(cx));
    wait_until("the microphone", || fake.capturing_from().is_some());
    fake.remove_default_input();
    fake.unplug_input("builtin-mic");
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline
        && !section.read_with(cx, |s, _| s.local.notices.contains(&AudioNotice::MicLost))
    {
        std::thread::sleep(Duration::from_millis(20));
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
    }
    assert!(section.read_with(cx, |s, _| s.local.notices.contains(&AudioNotice::MicLost)));
    assert!(!testing(cx));
    assert_eq!(fake.inputs_open(), 0);
}

/// A machine the way a sound server lists it: ids of the server, names from their descriptions.
fn server_host() -> FakeHost {
    FakeHost::with_lists(
        &[
            ("pulseaudio:a", "USB Headset Pro"),
            ("pulseaudio:b", "Webcam Digital Stereo (IEC958)"),
        ],
        &[("pulseaudio:s", "Built-in Audio Analog Stereo")],
    )
}

/// Tab reaches the microphone list, Enter opens it, Down Down Enter picks the second device (saved under its server id,
/// shown under its description, the focus still on the list's field); Escape on an open list closes it and changes nothing.
#[gpui::test]
fn keyboard_picks_a_server_device(cx: &mut gpui::TestAppContext) {
    use gpui::accesskit::Role;
    let _turn = window::SERIAL.lock().unwrap_or_else(|p| p.into_inner());
    let (host, cx, _fake) = window::open_on(cx, server_host());
    let section = window::section(&host, cx);
    let saved = |cx: &mut gpui::VisualTestContext| {
        section.read_with(cx, |s, _| s.local.values.input.clone())
    };
    let shown = |cx: &mut gpui::VisualTestContext| {
        window::nodes(cx, Role::ComboBox)
            .into_iter()
            .find(|(name, _, _)| name == "Input device")
            .and_then(|(_, value, _)| value)
    };
    window::wait_for_inputs(&section, cx, 2);
    assert_eq!(saved(cx), None);
    assert_eq!(shown(cx).as_deref(), Some("System default"));

    let root = host.read_with(cx, |h, _| h.root.clone());
    cx.update(|w, cx| root.focus(w, cx));
    window::press(cx, "tab");
    assert_eq!(window::focused_name(cx).as_deref(), Some("Input device"));
    window::press(cx, "enter");
    assert_eq!(window::nodes(cx, Role::ListBox).len(), 1, "the list opens");
    window::press(cx, "down");
    window::press(cx, "down");
    window::press(cx, "enter");
    assert_eq!(saved(cx).as_deref(), Some("pulseaudio:b"));
    assert_eq!(shown(cx).as_deref(), Some("Webcam Digital Stereo (IEC958)"));
    assert!(
        window::nodes(cx, Role::ListBox).is_empty(),
        "the list closes"
    );
    assert_eq!(window::focused_name(cx).as_deref(), Some("Input device"));

    // Escape closes an open list and leaves the choice alone, with the highlight moved off the saved row first (Task 4
    // review M2: Down would stay on the last row, so an Escape that picked the highlight would go unseen).
    window::press(cx, "enter");
    window::press(cx, "up");
    assert_eq!(window::nodes(cx, Role::ListBox).len(), 1);
    window::press(cx, "escape");
    assert!(window::nodes(cx, Role::ListBox).is_empty());
    assert_eq!(saved(cx).as_deref(), Some("pulseaudio:b"));
    assert_eq!(window::focused_name(cx).as_deref(), Some("Input device"));
}

/// The overlay switch and corner picked in the section are written to the device's prefs and read back from them.
#[gpui::test]
fn the_overlay_choices_are_kept_in_the_device_prefs(cx: &mut gpui::TestAppContext) {
    use dilla_client::prefs::{OverlayCorner, OverlayPrefs, Prefs};
    let _turn = window::SERIAL.lock().unwrap_or_else(|p| p.into_inner());
    let dir = std::env::temp_dir().join(format!("dilla-overlay-prefs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (host, cx, _fake) = window::open(cx);
    cx.update(|_, cx| dilla_desktop::screens::voice::keys::use_device(Prefs::app(&dir), cx));
    let section = window::section(&host, cx);
    assert!(!OverlayPrefs::on(&Prefs::app(&dir)));
    section.update(cx, |s, cx| s.set_overlay_on(true, cx));
    section.update(cx, |s, cx| {
        s.set_overlay_corner(OverlayCorner::BottomRight, cx)
    });
    cx.run_until_parked();
    let device = Prefs::app(&dir);
    assert!(OverlayPrefs::on(&device));
    assert_eq!(OverlayPrefs::corner(&device), OverlayCorner::BottomRight);
    assert_eq!(section.read_with(cx, |s, _| s.error), None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The threshold slider's value as the accessibility tree holds it, drawn now.
fn threshold_value(cx: &mut gpui::VisualTestContext) -> Option<f64> {
    cx.update(|window, cx| {
        window.activate_a11y_for_test();
        window.refresh();
        window.draw(cx).clear(cx);
        window
            .a11y_tree_update()
            .expect("a frame with accessibility on")
            .nodes
            .iter()
            .find(|(_, n)| n.label() == Some("Sensitivity threshold"))
            .and_then(|(_, n)| n.numeric_value())
    })
}

/// Live bug (alpha.41, Linux): with automatic sensitivity off, dragging the threshold line sets the input sensitivity. A
/// press on the meter, a drag with the button held and the release store the dB under the pointer, and the line is drawn
/// there (the slider's value), as a press and drag on the output volume set it.
#[gpui::test]
fn dragging_the_threshold_line_sets_the_sensitivity(cx: &mut gpui::TestAppContext) {
    use gpui::{Modifiers, MouseButton, point, px};
    let _turn = window::SERIAL.lock().unwrap_or_else(|p| p.into_inner());
    let (host, cx, _fake) = window::open(cx);
    let section = window::section(&host, cx);
    section.update(cx, |s, cx| s.set(Setting::SensitivityAuto(false), cx));
    cx.run_until_parked();
    let stored = |cx: &mut gpui::VisualTestContext| {
        section.read_with(cx, |s, _| s.local.values.sensitivity_db)
    };
    assert_eq!(stored(cx), -50, "the default line");
    let meter = cx.debug_bounds("voice-threshold").expect("the meter");
    // The meter's own box is the tracked box less its scale; its segments are 28px under 6px of padding.
    let y = meter.top() + px(20.0);
    let at = |frac: f32| point(meter.left() + meter.size.width * frac, y);
    cx.simulate_mouse_down(at(0.3), MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    cx.simulate_mouse_move(at(0.5), Some(MouseButton::Left), Modifiers::none());
    cx.run_until_parked();
    cx.simulate_mouse_move(at(0.78), Some(MouseButton::Left), Modifiers::none());
    cx.run_until_parked();
    cx.simulate_mouse_up(at(0.78), MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    let db = stored(cx);
    assert!(
        (-24..=-20).contains(&db),
        "released 78 % along: about -22 dB, stored {db}"
    );
    assert_eq!(
        threshold_value(cx),
        Some(f64::from(db)),
        "the line is drawn at {db}"
    );

    // A second drag, down to the left, moves it again.
    cx.simulate_mouse_down(at(0.78), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(at(0.4), Some(MouseButton::Left), Modifiers::none());
    cx.simulate_mouse_up(at(0.4), MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    let again = stored(cx);
    assert!((-62..=-58).contains(&again), "a second drag: {again}");
}

/// A sound server's description can be long: its row keeps the whole text as its name and is drawn no wider than any
/// other row of the list, the text cut inside. Task 4 review M1: the text's own box is pinned too, with a name longer
/// than the list is wide.
#[gpui::test]
fn a_long_device_name_truncates_and_keeps_its_name(cx: &mut gpui::TestAppContext) {
    use gpui::accesskit::Role;
    let _turn = window::SERIAL.lock().unwrap_or_else(|p| p.into_inner());
    let long = "Razer Seiren Elite Professional Studio Condenser Microphone Digital Stereo (IEC958) Port 1, Pro Audio profile, USB Audio Class 2 (Hardware Monitoring, 24-bit 96 kHz) Front Panel Jack";
    assert_eq!(long.chars().count(), 182);
    let fake = FakeHost::with_lists(
        &[("pulseaudio:long", long), ("pulseaudio:short", "Mic")],
        &[],
    );
    let (host, cx, _fake) = window::open_on(cx, fake);
    window::wait_for_inputs(&window::section(&host, cx), cx, 2);
    let root = host.read_with(cx, |h, _| h.root.clone());
    cx.update(|w, cx| root.focus(w, cx));
    window::press(cx, "tab");
    window::press(cx, "enter");
    let list = window::nodes(cx, Role::ListBox);
    assert_eq!(list.len(), 1);
    let rows = window::nodes(cx, Role::ListBoxOption);
    let width_of = |name: &str| {
        rows.iter()
            .find(|(n, _, _)| n == name)
            .unwrap_or_else(|| panic!("a row named {name}"))
            .2
    };
    let (long_row, short_row) = (width_of(long), width_of("Mic"));
    assert!(long_row > 0.0, "the row is drawn");
    // The text is cut inside its row: the long row is no wider than a short one, and neither passes the list.
    assert_eq!(long_row, short_row, "the long row does not grow");
    assert!(long_row < list[0].2, "the row stays inside the list");
    // And the text itself. The tree's bounds are in device pixels, a line's box in logical ones. The whole name (a mono
    // face: the short name's width per character, 182 times) would not fit its row; its box is cut inside the row.
    let scale = cx.update(|w, _| f64::from(w.scale_factor()));
    let mut text_width = |selector: &'static str| {
        let bounds = cx.debug_bounds(selector).expect("the option's line");
        f64::from(f32::from(bounds.size.width)) * scale
    };
    let whole = text_width("select-option-pulseaudio:short") / 3.0 * 182.0;
    let cut = text_width("select-option-pulseaudio:long");
    assert!(whole > long_row, "the whole name would not fit its row");
    assert!(cut < long_row, "the long name is cut inside its row");
}

// ---- parity: the Voice section against the web client's frame (standard procedure S3 and S4) ---------

mod parity {
    use std::path::{Path, PathBuf};

    use dilla_parity::screen::assert_screen;

    fn fixture(state: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../parity/fixtures/voice-settings")
            .join(format!("{state}.json"))
    }

    /// Compares the screen of `voice-settings/<state>` with the reference shot of the web client, under the unchanged
    /// `tolerance.toml`.
    fn check(state: &str) {
        if let Err(failure) = assert_screen(&fixture(state)) {
            panic!("voice-settings/{state}: {failure}");
        }
    }

    #[test]
    fn parity_voice_settings_section() {
        check("section");
    }

    #[test]
    fn parity_voice_settings_section_b() {
        // Push to talk's field (the fixture's steps turn the mode to push to talk) says which keys bind since desktop
        // polish 1 (#162): a GPUI reference since then (Jonas 2026-11-29), its steps replayed as the web shooter did.
        let path = fixture("section-b");
        let text = std::fs::read_to_string(&path).expect("the fixture");
        let spec = dilla_parity::fixture::ScreenFixture::parse(&text).expect("the fixture parses");
        dilla_parity::screen::assert_native_screen(&path, "voice-settings-section-b", |app| {
            for step in &spec.steps {
                dilla_parity::screen::replay(app, step);
            }
        })
        .unwrap_or_else(|e| {
            panic!("voice-settings/section-b differs from its golden native/voice-settings-section-b: {e}")
        });
    }

    #[test]
    fn parity_voice_settings_input_open() {
        // The picker as the sound server lists it (the fixture's two microphones), the microphone list opened with
        // the keyboard: System default and the two descriptions, no reset notice. A GPUI-only golden.
        let path = fixture("input-open");
        dilla_parity::screen::assert_native_screen_focused(
            &path,
            "voice-settings-input-open",
            |app| {
                app.rest();
                // Tab to the input list (the sidebar's stops come first), then Enter opens it.
                let mut seen = Vec::new();
                loop {
                    assert!(seen.len() < 80, "Tab never reached the input list: {seen:?}");
                    app.press("tab");
                    app.wait_idle();
                    let tree = app.a11y_tree();
                    let name = tree.focused().and_then(|n| n.name()).unwrap_or("-").to_owned();
                    if name == "Input device" {
                        break;
                    }
                    seen.push(name);
                }
                app.press("enter");
                app.wait_idle();
            },
        )
        .unwrap_or_else(|e| {
            panic!("voice-settings/input-open differs from its golden native/voice-settings-input-open: {e}")
        });
    }

    #[test]
    fn parity_voice_settings_mic_test_running() {
        check("mic-test-running");
    }

    /// The Overlay group sits below the section golden's fold: these fixtures use a taller window, and since the settings
    /// redesign (Call sounds and ringing joined the section) the page is scrolled down to the group. A GPUI-only golden.
    fn overlay_shot(state: &str, prepare: impl FnOnce(&mut dilla_parity::Driver)) {
        let path = fixture(&format!("overlay-{state}"));
        dilla_parity::screen::assert_native_screen(
            &path,
            &format!("voice-settings-overlay-{state}"),
            |app| {
                app.wait_for("voice-auto-switch", std::time::Duration::from_secs(60));
                app.scroll("voice-auto-switch", -1400.0);
                app.wait_idle();
                prepare(app);
            },
        )
        .unwrap_or_else(|e| {
            panic!("voice-settings/overlay-{state} differs from its golden native/voice-settings-overlay-{state}: {e}")
        });
    }

    #[test]
    fn parity_voice_settings_overlay_off() {
        overlay_shot("off", |_| {});
    }

    #[test]
    fn parity_voice_settings_overlay_on() {
        overlay_shot("on", |app| {
            app.click("voice-overlay-box");
            app.wait_idle();
        });
    }

    #[test]
    fn parity_voice_settings_overlay_unavailable() {
        overlay_shot("unavailable", |app| {
            let reply = app.request("overlay-support no-layer-shell");
            assert_eq!(reply, "ok", "overlay-support: {reply}");
            app.wait_idle();
        });
    }

    #[test]
    fn parity_voice_settings_mic_test_running_b() {
        check("mic-test-running-b");
    }

    #[test]
    fn parity_voice_settings_enhanced_unavailable() {
        check("enhanced-unavailable");
    }

    #[test]
    fn parity_voice_settings_enhanced_unavailable_b() {
        check("enhanced-unavailable-b");
    }
}

/// R19 fix 1: Let's check does nothing while a call holds the microphone (the call's phase is injected).
#[gpui::test]
fn lets_check_does_nothing_while_in_a_call(cx: &mut gpui::TestAppContext) {
    let _turn = window::SERIAL.lock().unwrap_or_else(|p| p.into_inner());
    let (host, cx, fake) = window::open(cx);
    let section = window::section(&host, cx);
    section.update(cx, |s, cx| {
        s.in_call = |_| true;
        s.toggle_test(cx);
    });
    cx.run_until_parked();
    assert!(!section.read_with(cx, |s, _| s.local.test.testing));
    assert_eq!(
        (fake.inputs_opened(), fake.outputs_opened()),
        (0, 0),
        "no device was opened"
    );
    // Out of the call it starts again.
    section.update(cx, |s, cx| {
        s.in_call = |_| false;
        s.toggle_test(cx);
    });
    assert!(section.read_with(cx, |s, _| s.local.test.testing));
    section.update(cx, |s, _| s.stop_test());
}

/// A call that starts while the microphone test runs takes the microphone: the test stops and releases the devices.
#[gpui::test]
fn a_call_starting_mid_test_stops_the_test(cx: &mut gpui::TestAppContext) {
    let _turn = window::SERIAL.lock().unwrap_or_else(|p| p.into_inner());
    let (host, cx, _fake) = window::open(cx);
    let section = window::section(&host, cx);
    section.update(cx, |s, cx| s.toggle_test(cx));
    assert!(section.read_with(cx, |s, _| s.local.test.testing));
    section.update(cx, |s, cx| {
        s.in_call = |_| true;
        cx.notify();
    });
    cx.run_until_parked();
    assert!(
        !section.read_with(cx, |s, _| s.local.test.testing),
        "the call stopped the test"
    );
}

/// R19 fix 3: leaving the section mid-test releases the microphone and the speaker.
#[gpui::test]
fn leaving_the_section_mid_test_releases_the_devices(cx: &mut gpui::TestAppContext) {
    let _turn = window::SERIAL.lock().unwrap_or_else(|p| p.into_inner());
    let (host, cx, fake) = window::open(cx);
    let section = window::section(&host, cx);
    section.update(cx, |s, cx| s.toggle_test(cx));
    wait_until("the devices to open", || {
        fake.inputs_open() == 1 && fake.outputs_open() == 1
    });
    drop(section);
    host.update(cx, |h, cx| {
        h.show = false;
        cx.notify();
    });
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    wait_until("the devices to be released", || {
        fake.inputs_open() == 0 && fake.outputs_open() == 0
    });
}

/// R19 fix 2: the loopback never plays louder than 100 %, whatever the output volume (the feedback guard).
#[test]
fn the_loopback_is_capped_at_100_percent() {
    // Without gain control and echo cancellation the chain adds no gain of its own (R19's switches), so the levels compare.
    let mut normal = settings();
    normal.agc = false;
    normal.echo = false;
    // The gates are not under test: push to talk turns them off, so every frame of the tone is played.
    normal.mode = InputMode::Ptt;
    normal.output_volume = 100;
    let mut loud = normal.clone();
    loud.output_volume = 200;
    assert_eq!(loud.loopback_gain(), 1.0);
    assert_eq!(normal.loopback_gain(), 1.0);
    let mut half = normal.clone();
    half.output_volume = 50;
    assert_eq!(half.loopback_gain(), 0.5);

    let played = |s: TestSettings| {
        let host = FakeHost::new();
        let events = Events::default();
        let (loader, _) = no_model();
        let test = start(&host, s, loader, &events);
        wait_until("the microphone", || host.inputs_open() == 1);
        let out = run(&host, &mut Tone(0.0), 1500);
        test.stop();
        rms(&out[out.len() / 2..])
    };
    let (at_200, at_100) = (played(loud), played(normal));
    assert!(at_100 > 2000.0, "{at_100}");
    assert!(
        (at_200 - at_100).abs() < at_100 * 0.1,
        "200 % played {at_200}, 100 % played {at_100}"
    );
}

/// R19 fix 4: a device that hangs while opening cannot freeze a stop or a drop, and nothing stays open once it answers.
#[test]
fn a_hung_device_never_freezes_stop() {
    let host = FakeHost::new();
    host.hold_opens();
    let events = Events::default();
    let (loader, _) = no_model();
    let test = start(&host, settings(), loader, &events);
    std::thread::sleep(Duration::from_millis(200));
    let t = Instant::now();
    test.stop();
    assert!(
        t.elapsed() < Duration::from_secs(2),
        "stop waited {:?} for a hung device",
        t.elapsed()
    );
    assert!(events.ended());
    // The device answers late: what it opened is closed again.
    host.release_opens();
    wait_until("the late device to be released", || {
        host.inputs_open() == 0 && host.outputs_open() == 0
    });
}

/// A saved device of the old sound host that was reset shows its notice, in the section opened later too, and picking a
/// device in that list clears it.
#[gpui::test]
fn a_reset_device_shows_its_notice_until_one_is_picked(cx: &mut gpui::TestAppContext) {
    let _turn = window::SERIAL.lock().unwrap_or_else(|p| p.into_inner());
    let (host, cx, _fake) = window::open(cx);
    let section = window::section(&host, cx);
    // The reset happened while the section was open: it shows what the client now holds, and says so.
    section.update(cx, |s, _| {
        s.on_reset(
            VoiceValues::default(),
            vec![AudioNotice::InputReset, AudioNotice::OutputReset],
        );
    });
    let has = |cx: &mut gpui::VisualTestContext, n: AudioNotice| {
        window::section(&host, cx).read_with(cx, |s, _| s.local.notices.contains(&n))
    };
    assert!(has(cx, AudioNotice::InputReset) && has(cx, AudioNotice::OutputReset));
    section.update(cx, |s, cx| {
        s.set(Setting::Input(Some("pulseaudio:builtin-mic".into())), cx);
    });
    assert!(!has(cx, AudioNotice::InputReset));
    assert!(has(cx, AudioNotice::OutputReset));

    // Reset before the section was ever opened: the app state carries the notice into the section built later.
    window::hold_notices(&host, cx, vec![AudioNotice::InputReset]);
    window::reopen(&host, cx);
    assert!(has(cx, AudioNotice::InputReset));
    window::section(&host, cx).update(cx, |s, cx| {
        s.set(Setting::Input(Some("pulseaudio:builtin-mic".into())), cx);
    });
    assert!(!has(cx, AudioNotice::InputReset));
}

/// The start-up check lists the host once on a thread of its own, with no section open, and hands the list (and whether
/// it is a stopgap) to the client's judgement.
#[test]
fn the_startup_check_lists_the_host_and_judges_it_without_a_section() {
    use dilla_desktop::screens::voice_settings::devices::check_saved;
    let fake = FakeHost::new();
    let caller = std::thread::current().id();
    let seen = check_saved(Arc::new(fake), move |devices| {
        (std::thread::current().id() != caller, devices)
    })
    .join()
    .unwrap();
    assert!(seen.0, "the listing is not on the calling thread");
    assert!(!seen.1.inputs.is_empty() && !seen.1.fallback);
}
