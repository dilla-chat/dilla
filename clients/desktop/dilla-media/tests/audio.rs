//! Device capture and playout on a fake audio host: echo cancellation, enhanced noise on the device
//! microphone, the latency budget, the visible fallback and the hot-unplug. No sound card is
//! needed; the real cpal host is only listed (it may be empty).
//!
//! The thresholds are the web client's (e2e/voice/enhanced-*.spec.ts): 10 dB of noise, 80 ms from
//! capture to the sender, a visible fallback when the model is missing.

use std::f64::consts::TAU;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dilla_media::MediaError;
use dilla_media::apm::{Apm, ApmFlags};
use dilla_media::capture::{CaptureConfig, Mic};
use dilla_media::devices::{
    AudioHost, Device, DeviceId, DeviceList, InputSink, OnLost, OutputSource, Running, SETTLED,
    watch_host,
};
use dilla_media::noise::{FRAME_SAMPLES, ModelLoader, NoiseMode, RATE, embedded_model};
use dilla_media::playout::Speaker;
use dilla_media::voice::{MicFrame, Voice};
use dilla_media::{MediaEvent, Side};
use tokio::sync::mpsc::{Receiver, UnboundedReceiver};

// ---- a fake host ---------------------------------------------------------------------------------

struct InputSlot {
    id: u64,
    device: String,
    sink: Arc<Mutex<InputSink>>,
    lost: Option<OnLost>,
}

struct OutputSlot {
    id: u64,
    device: String,
    source: Arc<Mutex<OutputSource>>,
    lost: Option<OnLost>,
}

struct State {
    inputs: Vec<&'static str>,
    default_input: &'static str,
    /// The speakers.
    outputs: Vec<&'static str>,
    /// What "System default" opens for output (`speakers` unless a test moves it).
    default_output: &'static str,
    /// The host's clock ([`AudioHost::now`]) is `base + skew`: it moves only by [`Fake::advance`] (and a slow open),
    /// never by real time, so a stalled CI runner cannot make a stream "settled".
    base: Instant,
    skew: Duration,
    /// How far the clock moves during each open ([`Fake::slow_opens`]).
    open_takes: Duration,
    /// Opens not yet reported on [`Fake::opens`], with the thread that opened: each is reported on that thread's next
    /// [`AudioHost::now`], which is the worker reading `opened_at` after the open returned. So a test that saw an
    /// open and then moves the clock moves it after the stream's start was read.
    held: Vec<(std::thread::ThreadId, String)>,
    /// An output's own latency, by device, over `out_latency`.
    device_latency: Vec<(&'static str, u32)>,
    input: Option<InputSlot>,
    output: Option<OutputSlot>,
    next: u64,
    in_latency: u32,
    out_latency: u32,
    /// No output can be opened (every speaker is gone).
    no_output: bool,
    /// Microphone access was withdrawn.
    denied: bool,
    /// The open input / output stream was moved because the system default moved (a follow, not a failure).
    followed_in: bool,
    followed_out: bool,
    /// Told `in:<device>` / `out:<device>` on every stream opened ([`Fake::opens`]).
    opens: Option<std::sync::mpsc::Sender<String>>,
    /// Told `in:<device>` / `out:<device>` on every open that failed ([`Fake::refusals`]).
    refusals: Option<std::sync::mpsc::Sender<String>>,
}

#[derive(Clone)]
struct Fake(Arc<Mutex<State>>);

struct Token {
    state: Arc<Mutex<State>>,
    id: u64,
    input: bool,
    device: String,
}

impl Running for Token {
    fn denied(&self) -> bool {
        self.input && self.state.lock().unwrap().denied
    }

    fn followed(&self) -> bool {
        let s = self.state.lock().unwrap();
        if self.input {
            s.followed_in
        } else {
            s.followed_out
        }
    }

    fn latency_ms(&self) -> u32 {
        let s = self.state.lock().unwrap();
        if self.input {
            s.in_latency
        } else {
            s.device_latency
                .iter()
                .find(|(d, _)| *d == self.device)
                .map_or(s.out_latency, |(_, ms)| *ms)
        }
    }

    fn opened(&self) -> Option<&str> {
        Some(&self.device)
    }
}

impl Drop for Token {
    fn drop(&mut self) {
        let mut s = self.state.lock().unwrap();
        if s.input.as_ref().is_some_and(|i| i.id == self.id) {
            s.input = None;
        }
        if s.output.as_ref().is_some_and(|o| o.id == self.id) {
            s.output = None;
        }
    }
}

fn dev(id: &str) -> Device {
    Device {
        id: id.into(),
        name: id.into(),
    }
}

impl Fake {
    fn new() -> Fake {
        Fake(Arc::new(Mutex::new(State {
            inputs: vec!["usb", "builtin"],
            default_input: "builtin",
            outputs: vec!["headset", "speakers"],
            default_output: "speakers",
            base: Instant::now(),
            skew: Duration::ZERO,
            open_takes: Duration::ZERO,
            held: Vec::new(),
            device_latency: Vec::new(),
            input: None,
            output: None,
            next: 1,
            in_latency: 0,
            out_latency: 0,
            no_output: false,
            denied: false,
            followed_in: false,
            followed_out: false,
            opens: None,
            refusals: None,
        })))
    }

    /// From now on, the device of every stream opened, as `in:<device>` or `out:<device>`, in order.
    fn opens(&self) -> std::sync::mpsc::Receiver<String> {
        let (tx, rx) = std::sync::mpsc::channel();
        self.0.lock().unwrap().opens = Some(tx);
        rx
    }

    /// From now on, the device asked for by every open that failed (`in:<id>` / `out:<id>`, `default` for System
    /// default), in order: a retry of a picked device that is gone shows here, not in [`Fake::opens`].
    fn refusals(&self) -> std::sync::mpsc::Receiver<String> {
        let (tx, rx) = std::sync::mpsc::channel();
        self.0.lock().unwrap().refusals = Some(tx);
        rx
    }

    /// The host's clock moves on by `by`: every stream open now has run that much longer.
    fn advance(&self, by: Duration) {
        self.0.lock().unwrap().skew += by;
    }

    /// From now on every open takes `by` of the host's clock (a sound server restarting, a Bluetooth profile switch).
    fn slow_opens(&self, by: Duration) {
        self.0.lock().unwrap().open_takes = by;
    }

    /// "System default" for output is `to` from the next open on (no stream is told: the default changed while
    /// nothing followed it, as across a sound-server restart).
    fn set_default_output(&self, to: &'static str) {
        self.0.lock().unwrap().default_output = to;
    }

    /// `device` reports `ms` of latency from now on.
    fn set_device_latency(&self, device: &'static str, ms: u32) {
        self.0.lock().unwrap().device_latency.push((device, ms));
    }

    /// The sound server restarts: every stream fails (not a follow), and every device is still there afterwards.
    fn restart(&self) {
        let lost: Vec<OnLost> = {
            let mut s = self.0.lock().unwrap();
            let input = s.input.as_mut().and_then(|i| i.lost.take());
            let output = s.output.as_mut().and_then(|o| o.lost.take());
            input.into_iter().chain(output).collect()
        };
        for f in lost {
            f();
        }
    }

    fn playing_on(&self) -> Option<String> {
        self.0
            .lock()
            .unwrap()
            .output
            .as_ref()
            .map(|o| o.device.clone())
    }

    /// Pulls a speaker out: it leaves the list and a stream on it fails.
    fn unplug_speaker(&self, id: &str) {
        let lost = {
            let mut s = self.0.lock().unwrap();
            s.outputs.retain(|d| *d != id);
            match s.output.as_mut() {
                Some(o) if o.device == id => o.lost.take(),
                _ => None,
            }
        };
        if let Some(f) = lost {
            f();
        }
    }

    /// Delivers microphone samples to whoever is capturing.
    fn push(&self, samples: &[i16]) {
        let sink = self
            .0
            .lock()
            .unwrap()
            .input
            .as_ref()
            .map(|i| i.sink.clone());
        if let Some(sink) = sink {
            (sink.lock().unwrap())(samples);
        }
    }

    /// What the speaker plays next.
    fn pull(&self, n: usize) -> Vec<i16> {
        let source = self
            .0
            .lock()
            .unwrap()
            .output
            .as_ref()
            .map(|o| o.source.clone());
        let mut out = vec![0i16; n];
        if let Some(source) = source {
            (source.lock().unwrap())(&mut out);
        }
        out
    }

    fn set_latency(&self, input: u32, output: u32) {
        let mut s = self.0.lock().unwrap();
        s.in_latency = input;
        s.out_latency = output;
    }

    /// The machine has no default microphone any more.
    fn remove_default_input(&self) {
        self.0.lock().unwrap().default_input = "";
    }

    fn capturing_from(&self) -> Option<String> {
        self.0
            .lock()
            .unwrap()
            .input
            .as_ref()
            .map(|i| i.device.clone())
    }

    /// Withdraws microphone access (a privacy toggle): the stream fails as denied.
    fn deny_input(&self) {
        let lost = {
            let mut s = self.0.lock().unwrap();
            s.denied = true;
            s.input.as_mut().and_then(|i| i.lost.take())
        };
        if let Some(f) = lost {
            f();
        }
    }

    /// The system default microphone moves to `to` while a stream on "System default" runs: the host reports it as
    /// followed (as `CpalHost`'s follower does).
    fn move_default_input(&self, to: &'static str) {
        let lost = {
            let mut s = self.0.lock().unwrap();
            s.default_input = to;
            s.followed_in = true;
            s.input.as_mut().and_then(|i| i.lost.take())
        };
        if let Some(f) = lost {
            f();
        }
    }

    /// The default microphone changes with no stream to follow it (the next `open(None)` opens `to`).
    fn set_default_input(&self, to: &'static str) {
        self.0.lock().unwrap().default_input = to;
    }

    /// The system default speaker moves while a stream on it runs.
    fn move_default_output(&self) {
        let lost = {
            let mut s = self.0.lock().unwrap();
            s.followed_out = true;
            s.output.as_mut().and_then(|o| o.lost.take())
        };
        if let Some(f) = lost {
            f();
        }
    }

    /// Pulls the speaker out; with `none_left` there is no default to take over either.
    fn unplug_output(&self, none_left: bool) {
        let lost = {
            let mut s = self.0.lock().unwrap();
            s.no_output = none_left;
            s.output.as_mut().and_then(|o| o.lost.take())
        };
        if let Some(f) = lost {
            f();
        }
    }

    /// No speaker can be opened (`true`) or one is plugged in again (`false`).
    fn set_no_output(&self, none: bool) {
        self.0.lock().unwrap().no_output = none;
    }

    fn output_open(&self) -> bool {
        self.0.lock().unwrap().output.is_some()
    }

    /// Pulls the device out: it leaves the list and a stream on it fails.
    fn unplug(&self, id: &str) {
        let lost = {
            let mut s = self.0.lock().unwrap();
            s.inputs.retain(|d| *d != id);
            match s.input.as_mut() {
                Some(i) if i.device == id => i.lost.take(),
                _ => None,
            }
        };
        if let Some(f) = lost {
            f();
        }
    }
}

impl AudioHost for Fake {
    fn list(&self) -> DeviceList {
        let s = self.0.lock().unwrap();
        DeviceList {
            inputs: s.inputs.iter().map(|d| dev(d)).collect(),
            outputs: s.outputs.iter().map(|d| dev(d)).collect(),
            default_input: Some(dev(s.default_input)),
            default_output: Some(dev(s.default_output)),
            ..DeviceList::default()
        }
    }

    fn open_input(
        &self,
        device: Option<&DeviceId>,
        sink: InputSink,
        on_lost: OnLost,
    ) -> Result<Box<dyn Running>, MediaError> {
        let mut s = self.0.lock().unwrap();
        let name = device.map_or(s.default_input, |d| {
            s.inputs
                .iter()
                .copied()
                .find(|i| *i == d.as_str())
                .unwrap_or("")
        });
        if name.is_empty() {
            if let Some(tx) = &s.refusals {
                let _ = tx.send(format!("in:{}", device.map_or("default", |d| d.as_str())));
            }
            return Err(MediaError::Audio("microphone not found".into()));
        }
        let id = s.next;
        s.next += 1;
        s.followed_in = false;
        s.opened(format!("in:{name}"));
        s.input = Some(InputSlot {
            id,
            device: name.into(),
            sink: Arc::new(Mutex::new(sink)),
            lost: Some(on_lost),
        });
        Ok(Box::new(Token {
            state: self.0.clone(),
            id,
            input: true,
            device: name.into(),
        }))
    }

    fn open_output(
        &self,
        device: Option<&DeviceId>,
        source: OutputSource,
        on_lost: OnLost,
    ) -> Result<Box<dyn Running>, MediaError> {
        let mut s = self.0.lock().unwrap();
        let name = match device {
            Some(d) => s.outputs.iter().copied().find(|o| *o == d.as_str()),
            None => Some(s.default_output),
        };
        let Some(name) = name.filter(|_| !s.no_output) else {
            if let Some(tx) = &s.refusals {
                let _ = tx.send(format!("out:{}", device.map_or("default", |d| d.as_str())));
            }
            return Err(MediaError::Audio("speaker not found".into()));
        };
        let id = s.next;
        s.next += 1;
        s.followed_out = false;
        s.opened(format!("out:{name}"));
        s.output = Some(OutputSlot {
            id,
            device: name.into(),
            source: Arc::new(Mutex::new(source)),
            lost: Some(on_lost),
        });
        Ok(Box::new(Token {
            state: self.0.clone(),
            id,
            input: false,
            device: name.into(),
        }))
    }

    fn now(&self) -> Instant {
        let mut s = self.0.lock().unwrap();
        let me = std::thread::current().id();
        let held = std::mem::take(&mut s.held);
        let (mine, others): (Vec<_>, Vec<_>) = held.into_iter().partition(|(t, _)| *t == me);
        s.held = others;
        if let Some(tx) = &s.opens {
            for (_, open) in mine {
                let _ = tx.send(open);
            }
        }
        s.base + s.skew
    }
}

impl State {
    /// A stream opened: the clock moves by the open's length, and the report waits for this thread's next
    /// [`AudioHost::now`] ([`State::held`]).
    fn opened(&mut self, open: String) {
        self.skew += self.open_takes;
        if self.opens.is_some() {
            self.held.push((std::thread::current().id(), open));
        }
    }
}

// ---- helpers -------------------------------------------------------------------------------------

fn config(host: &Fake, apm: Apm, model: ModelLoader) -> CaptureConfig {
    CaptureConfig {
        host: Arc::new(host.clone()),
        apm,
        model,
        flags: ApmFlags::default(),
    }
}

fn embedded() -> ModelLoader {
    Arc::new(embedded_model)
}

fn rms(x: &[i16]) -> f64 {
    (x.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>() / x.len().max(1) as f64).sqrt()
}

fn dbfs(x: &[i16]) -> f64 {
    20.0 * (rms(x) / 32768.0).max(1e-9).log10()
}

/// Deterministic white noise at `rms_level` (a xorshift: the same samples on every run).
struct Noise(u64);

impl Noise {
    fn frame(&mut self, rms_level: f64) -> Vec<i16> {
        (0..FRAME_SAMPLES)
            .map(|_| {
                self.0 ^= self.0 << 13;
                self.0 ^= self.0 >> 7;
                self.0 ^= self.0 << 17;
                let u = (self.0 >> 11) as f64 / (1u64 << 53) as f64 - 0.5;
                // Uniform on [-0.5, 0.5) has rms 1/sqrt(12).
                (u * 12f64.sqrt() * rms_level) as i16
            })
            .collect()
    }
}

/// Drains every frame the microphone has produced so far.
fn drain(rx: &mut Receiver<MicFrame>) -> Vec<i16> {
    let mut out = Vec::new();
    while let Ok(f) = rx.try_recv() {
        out.extend(f.samples);
    }
    out
}

/// Waits (up to 5 s) until `n` samples have come out; returns them.
fn collect(rx: &mut Receiver<MicFrame>, n: usize) -> Vec<i16> {
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut out = Vec::new();
    while out.len() < n && Instant::now() < deadline {
        match rx.try_recv() {
            Ok(f) => out.extend(f.samples),
            Err(_) => std::thread::sleep(Duration::from_millis(2)),
        }
    }
    out
}

/// Feeds `frames` of noise at the microphone, as fast as the chain takes them, and returns the
/// samples that came out after `skip` (the model's warm-up).
fn run_noise(mode: NoiseMode, frames: usize, skip: usize) -> Vec<i16> {
    let host = Fake::new();
    let mut mic = Mic::open_with(config(&host, Apm::default(), embedded()), None, mode).unwrap();
    let mut rx = mic.take_frames().unwrap();
    let mut noise = Noise(0x9E37_79B9_7F4A_7C15);
    let mut out = Vec::new();
    for _ in 0..frames {
        // Pace at 2x real time so the worker keeps up (its backlog is bounded).
        host.push(&noise.frame(1000.0));
        std::thread::sleep(Duration::from_millis(5));
        out.extend(drain(&mut rx));
    }
    out.extend(collect(&mut rx, 0));
    std::thread::sleep(Duration::from_millis(200));
    out.extend(drain(&mut rx));
    out.split_off(skip.min(out.len()))
}

fn events(rx: &mut UnboundedReceiver<MediaEvent>) -> Vec<MediaEvent> {
    let mut v = Vec::new();
    while let Ok(e) = rx.try_recv() {
        v.push(e);
    }
    v
}

/// The next event, or `None` when none comes within 5 s (a notice that is never sent fails the test, not hangs it).
fn next_event(ev: &mut UnboundedReceiver<MediaEvent>) -> Option<MediaEvent> {
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap()
        .block_on(async {
            tokio::time::timeout(Duration::from_secs(5), ev.recv())
                .await
                .ok()
                .flatten()
        })
}

// ---- tests ---------------------------------------------------------------------------------------

/// The playout echo that reaches the microphone's output after 8 s, in dBFS, with these echo and gain switches.
fn echo_after(flags: ApmFlags) -> (f64, f64) {
    let host = Fake::new();
    let apm = Apm::default();
    let speaker = Speaker::open_with(Arc::new(host.clone()), apm.clone(), None, None).unwrap();
    let mut cfg = config(&host, apm, embedded());
    cfg.flags = flags;
    let mut mic = Mic::open_with(cfg, None, NoiseMode::Off).unwrap();
    let mut rx = mic.take_frames().unwrap();

    // Far-end speech stands in as broadband noise at -15 dBFS (rms 5800): a pure tone defeats
    // libwebrtc's AEC3 by design (its tone detector freezes adaptation and a periodic signal has
    // no unique delay; see the report), so the browser's own canceller would not cancel one
    // either. The "room" returns what the speaker played 40 ms later (four frames) into the
    // microphone.
    let sink = speaker.sink();
    let far_rms = 5800.0;
    let echo_dbfs = 20.0 * (far_rms / 32768.0f64).log10();
    let stop = Arc::new(AtomicBool::new(false));
    let driver = {
        let (host, stop) = (host.clone(), stop.clone());
        std::thread::spawn(move || {
            let mut line: std::collections::VecDeque<Vec<i16>> =
                std::iter::repeat_n(vec![0i16; FRAME_SAMPLES], 4).collect();
            let mut tick = Instant::now();
            let mut far = Noise(99);
            while !stop.load(Ordering::SeqCst) {
                sink.push("far", &far.frame(far_rms));
                line.push_back(host.pull(FRAME_SAMPLES));
                host.push(&line.pop_front().unwrap());
                tick += Duration::from_millis(10);
                std::thread::sleep(tick.saturating_duration_since(Instant::now()));
            }
        })
    };

    // Let the canceller converge, then measure the last second.
    let all = collect(&mut rx, 8 * RATE as usize);
    stop.store(true, Ordering::SeqCst);
    driver.join().unwrap();
    assert!(all.len() >= 8 * RATE as usize, "the microphone stalled");
    let tail = &all[all.len() - RATE as usize..];
    (echo_dbfs, dbfs(tail))
}

#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "real-time pacing: measured on the Linux runner; a shared macOS/Windows CI VM's scheduler is no measure (run it on a real machine)"
)]
fn aec_removes_playout_echo() {
    let (echo_dbfs, after) = echo_after(ApmFlags::default());
    println!("aec: echo {echo_dbfs:.1} dBFS -> {after:.1} dBFS");
    assert!(
        after <= echo_dbfs - 25.0 && after < -30.0,
        "echo {echo_dbfs:.1} dBFS -> {after:.1} dBFS after AEC (need 25 dB lower and below -30)"
    );
}

/// R19: with echo cancellation switched off the playout echo stays in the microphone, as the web's switch leaves it.
#[test]
fn echo_off_leaves_the_playout_echo_in() {
    let (echo_dbfs, after) = echo_after(ApmFlags {
        echo: false,
        ..ApmFlags::default()
    });
    println!("echo off: echo {echo_dbfs:.1} dBFS -> {after:.1} dBFS");
    assert!(
        after > echo_dbfs - 6.0,
        "echo {echo_dbfs:.1} dBFS -> {after:.1} dBFS with the canceller off (it must stay within 6 dB)"
    );
    assert_eq!(
        ApmFlags::default(),
        ApmFlags {
            echo: true,
            agc: true
        }
    );
}

#[test]
fn enhanced_lowers_noise_10db_on_device_path() {
    // 6 s of noise at -30 dBFS (rms 1000); the first 2 s are the model's and the gain control's
    // warm-up.
    let frames = 600;
    let skip = 200 * FRAME_SAMPLES;
    let off = run_noise(NoiseMode::Off, frames, skip);
    let enhanced = run_noise(NoiseMode::Enhanced, frames, skip);
    assert!(off.len() > 48_000 && enhanced.len() > 48_000);
    let (off_db, enh_db) = (dbfs(&off), dbfs(&enhanced));
    println!("noise: off {off_db:.1} dBFS, enhanced {enh_db:.1} dBFS");
    assert!(
        off_db - enh_db >= 10.0,
        "noise {off_db:.1} dBFS off, {enh_db:.1} dBFS enhanced: only {:.1} dB lower",
        off_db - enh_db
    );
}

/// Pushes `input` frame by frame (faster than real time, but never more than [`MAX_AHEAD`] frames ahead of the capture
/// thread) and returns every output frame.
/// Held by the tests that load a core (a spinning pusher) and by the ones that need CPU time to finish ([`run_frames`]'s
/// noise suppression): side by side on a 4-vCPU runner, the four spinning pushers of the playout timing test that was
/// here starved the suppression thread past its stall bound (PR #176, run 43839509719). That test needs no clock and
/// spins nothing now: `the_playout_callback_never_waits_for_a_pusher` in src/playout.rs.
static CPU_HEAVY: Mutex<()> = Mutex::new(());

/// A tenth of a second of audio: half of what the capture lets wait. More than 200 ms waiting in its device ring is a
/// stall's backlog to it, and all but the newest 20 ms of that is thrown away (`backlog.rs`, right for a live call).
/// At 50 frames a capture thread slower than the pushes fell 200 ms behind and lost frames (PR #313, run 51840860783,
/// `gpui-win-x64`: fewer frames out than in; reproduced under a 25 % CPU quota).
const MAX_AHEAD: usize = 10;

fn run_frames(mode: NoiseMode, input: &[Vec<i16>]) -> Vec<Vec<i16>> {
    let _cpu = CPU_HEAVY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let host = Fake::new();
    let mut mic = Mic::open_with(config(&host, Apm::default(), embedded()), None, mode).unwrap();
    let mut rx = mic.take_frames().unwrap();
    // A reader that never falls behind, as the call's consumer does not: the capture thread drops a frame when its
    // bounded output queue is full (right for a live call), and a reader that only looked between the pushes' 5 ms
    // sleeps let a burst from the catching-up noise model overflow it (PR #176, run 43854164612: fewer frames out
    // than in).
    let out = Arc::new(Mutex::new(Vec::new()));
    let want = input.len();
    let reader = {
        let out = out.clone();
        std::thread::spawn(move || {
            while let Some(o) = rx.blocking_recv() {
                let mut out = out.lock().unwrap();
                out.push(o.samples);
                if out.len() == want {
                    break;
                }
            }
        })
    };
    // Waits until at most `ahead` pushed frames are still unprocessed. A stall bound, not a budget: it gives up only
    // when no frame came out for 30 s. A fixed total was too short on a busy runner (the Windows debug build of the
    // enhanced model needed more than 10 s for 800 frames; the Linux one, beside 17 other tests, more than 60 s).
    let (mut seen, mut last) = (0, Instant::now());
    let mut wait_for = |pushed: usize, ahead: usize| loop {
        let n = out.lock().unwrap().len();
        if n + ahead >= pushed || reader.is_finished() {
            return;
        }
        if n != seen {
            (seen, last) = (n, Instant::now());
        } else if last.elapsed() >= Duration::from_secs(30) {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    for (i, f) in input.iter().enumerate() {
        // The fake device runs at most MAX_AHEAD frames ahead of the capture thread. Pushing at twice real time with
        // no flow control overflowed the capture's 1 s device ring (its callback drops what does not fit, as a live
        // call must) whenever the debug-build noise model ran slower than 2 ms per frame (PR #177, run 43920504317:
        // fewer frames out than in; reproduced under a 25 % CPU quota: 181 frames dropped at the ring).
        wait_for(i, MAX_AHEAD);
        host.push(f);
        std::thread::sleep(Duration::from_millis(5));
    }
    wait_for(want, 0);
    // Closing the microphone ends the reader if it is still waiting.
    drop(mic);
    let _ = reader.join();
    Arc::try_unwrap(out).unwrap().into_inner().unwrap()
}

/// A voiced, speech-like frame: 150 Hz harmonics with a 4 Hz syllable envelope.
fn speech_frame(k: usize, level: f64) -> Vec<i16> {
    (0..FRAME_SAMPLES)
        .map(|i| {
            let t = (k * FRAME_SAMPLES + i) as f64 / f64::from(RATE);
            let voiced: f64 = (1..=12)
                .map(|h| (TAU * 150.0 * f64::from(h) * t).sin() / f64::from(h))
                .sum();
            let envelope = 0.6 + 0.4 * (TAU * 4.0 * t).sin();
            (voiced * envelope * level) as i16
        })
        .collect()
}

#[test]
fn enhanced_keeps_speech_while_noise_drops() {
    // One-second segments alternate noise only / speech plus noise (noise at -30 dBFS rms, speech
    // about -20 dBFS rms). Levels are measured inside each segment, away from its edges and from
    // the first two segments (warm-up of the model and the gain control).
    let mut noise = Noise(0xD1CE_5EED);
    let input: Vec<Vec<i16>> = (0..800)
        .map(|k| {
            let mut f = noise.frame(1000.0);
            if (k / 100) % 2 == 1 {
                for (a, b) in f
                    .iter_mut()
                    .zip(speech_frame(k, 0.12 * f64::from(i16::MAX)))
                {
                    *a = a.saturating_add(b);
                }
            }
            f
        })
        .collect();
    let level = |out: &[Vec<i16>], parity: usize| -> f64 {
        let samples: Vec<i16> = (200..800)
            .filter(|k| (k / 100) % 2 == parity && (k % 100) >= 20 && (k % 100) < 80)
            .flat_map(|k| out[k].iter().copied())
            .collect();
        dbfs(&samples)
    };
    let off = run_frames(NoiseMode::Off, &input);
    let enhanced = run_frames(NoiseMode::Enhanced, &input);
    assert!(off.len() == input.len() && enhanced.len() == input.len());
    let (noise_off, noise_enh) = (level(&off, 0), level(&enhanced, 0));
    let (speech_off, speech_enh) = (level(&off, 1), level(&enhanced, 1));
    println!(
        "speech+noise: noise {noise_off:.1} -> {noise_enh:.1} dBFS, speech {speech_off:.1} -> {speech_enh:.1} dBFS"
    );
    assert!(
        noise_off - noise_enh >= 10.0,
        "noise only {:.1} dB lower",
        noise_off - noise_enh
    );
    // Speech keeps within SPEECH_LOSS_DB of what the chain without suppression gives.
    // Measured 4.1 dB on the reference run (the synthetic voice loses some body to the model); 6 dB
    // leaves margin for another CPU without letting a muted-speech regression through.
    const SPEECH_LOSS_DB: f64 = 6.0;
    assert!(
        speech_off - speech_enh <= SPEECH_LOSS_DB,
        "speech lost {:.1} dB (limit {SPEECH_LOSS_DB})",
        speech_off - speech_enh
    );
}

/// Final fix wave C2: two quick microphone switches, A then B, each run as a task of its own (the call's loop spawns
/// them), apply in the order they were asked for, whichever task the scheduler runs first: the capture ends on B. The
/// switch is queued with the capture worker when it is asked for, not when its task first runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_quick_microphone_switches_end_on_the_second() {
    let host = Fake::new();
    let mut mic = Mic::open_with(
        config(&host, Apm::default(), embedded()),
        None,
        NoiseMode::Off,
    )
    .unwrap();
    let _frames = mic.take_frames().unwrap();
    assert_eq!(host.capturing_from().as_deref(), Some("builtin"));
    let mic = Arc::new(mic); // held to the end: the capture stops with its last handle
    let switch = dilla_media::MicSwitch::of(mic.clone());
    let a = switch.clone().switch(Some("usb".into()), NoiseMode::Off);
    let b = switch.switch(Some("builtin".into()), NoiseMode::Off);
    // The scheduler runs B's task before A's.
    b.await.unwrap();
    a.await.unwrap();
    assert_eq!(
        host.capturing_from().as_deref(),
        Some("builtin"),
        "the capture ends on the switch asked for last"
    );
    drop(mic);
}

/// How long a callback may take to return before a test calls it stuck. A stall bound, not a budget: the test goes on
/// as soon as the callback returns, and only a callback that waits ever gets this far. A callback that returns late
/// (it sleeps, waits a while, or does too much) fails the two `..._stays_within_its_cpu_budget` tests, on Linux, and
/// one that waits a while for room in a full ring fails the test below, on Linux too.
const STUCK: Duration = Duration::from_secs(30);

/// The capture callback only writes into the device ring, and a full ring drops what does not fit: the callback never
/// waits for the worker that empties it. The worker is stalled for certain: the switch to Enhanced waits in the model
/// loader, which says when the worker is in it and keeps it there until the test lets go. 3.5 seconds of audio then go
/// into the callback, more than the ring holds, so it meets a full ring too. A callback that waited for the worker
/// could not return before the test lets the worker go, so the return of every one is the proof, however loaded the
/// machine is.
///
/// A callback that waits for room for a while and then gives up does return. On Linux the pushes are therefore counted
/// as the budget tests count theirs ([`cost_of`]): the ring (65,536 samples) is full from the 137th of the 350 pushes,
/// so more than 200 of the 300 counted ones meet it full, and at most one of the 300 may wait.
///
/// This slept 200 ms for the worker to get stuck and bounded each callback at 5 ms of wall-clock time: the assertion
/// that failed the playout test on a busy macOS runner (PR #304, `the_playout_callback_never_waits_for_a_pusher` in
/// src/playout.rs).
#[test]
fn a_stalled_consumer_never_blocks_the_capture_callback() {
    let host = Fake::new();
    let (entered_tx, entered) = std::sync::mpsc::channel::<()>();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let release_rx = Mutex::new(release_rx);
    let loader: ModelLoader = Arc::new(move || {
        let _ = entered_tx.send(());
        let _ = release_rx.lock().unwrap().recv();
        embedded_model()
    });
    let mut mic =
        Mic::open_with(config(&host, Apm::default(), loader), None, NoiseMode::Off).unwrap();
    let _frames = mic.take_frames().unwrap();
    let mic = Arc::new(mic);
    let switching = {
        let mic = mic.clone();
        std::thread::spawn(move || mic.switch(None, NoiseMode::Enhanced))
    };
    entered
        .recv_timeout(STUCK)
        .expect("the worker never reached the model loader");
    let (returned_tx, returned) = std::sync::mpsc::channel();
    let device = {
        let host = host.clone();
        std::thread::spawn(move || {
            let frame = Noise(5).frame(500.0);
            let push = || host.push(&frame);
            #[cfg(target_os = "linux")]
            let cost = cost_of(push, || {});
            #[cfg(not(target_os = "linux"))]
            (0..350).for_each(|_| push());
            let _ = returned_tx.send(());
            #[cfg(target_os = "linux")]
            within_budget("full-ring capture", cost);
        })
    };
    let returned = returned.recv_timeout(STUCK);
    release_tx.send(()).unwrap();
    assert_eq!(switching.join().unwrap().unwrap(), NoiseMode::Enhanced);
    device.join().unwrap();
    returned.expect("the capture callback waited for the stalled worker");
}

/// PR #230's CI flake: a device that delivers faster than the chain processes (ALSA's null device on the CI runner
/// never paces; a slow machine running behind real time) kept the worker in its drain for good, so it never read the
/// stop and the microphone's drop (a call's leave) waited on it forever. The worker still stops at once.
#[test]
fn a_microphone_faster_than_its_chain_still_stops() {
    let _cpu = CPU_HEAVY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let host = Fake::new();
    let mut mic = Mic::open_with(
        config(&host, Apm::default(), embedded()),
        None,
        NoiseMode::Standard,
    )
    .unwrap();
    let mut frames = mic.take_frames().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let pusher = {
        let (host, stop) = (host.clone(), stop.clone());
        std::thread::spawn(move || {
            let frame = Noise(9).frame(500.0);
            while !stop.load(Ordering::SeqCst) {
                host.push(&frame);
            }
        })
    };
    assert!(
        !collect(&mut frames, 10 * FRAME_SAMPLES).is_empty(),
        "the chain runs"
    );
    let (dropped_tx, dropped) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        drop(mic);
        let _ = dropped_tx.send(());
    });
    let stopped = dropped.recv_timeout(Duration::from_secs(3)).is_ok();
    stop.store(true, Ordering::SeqCst);
    pusher.join().unwrap();
    assert!(
        stopped,
        "the microphone's drop waited on a worker that never left its drain"
    );
}

/// Sources push while the device callback mixes, on two threads, until each has done its share beside the other: what
/// the playout timing test that was here did on the side, while it asserted only time. No clock decides anything. The
/// callbacks, the pushes and the samples heard are counted, and the 30 s bound only ends a run in which none of the
/// counts moved (a push and a callback that wait for each other).
///
/// Two sources flood: bursts of one constant every round, so their rings overflow and the mix skips what queued too
/// long. The third is a ramp that counts every sample and is pushed only when it fits, so none of it is ever dropped
/// (it never queues more than 780 samples, far under the 200 ms a source may). The callback then has to play the ramp
/// whole and in order, each sample once, under whichever floods had samples: a sample taken before it was written, or
/// one taken twice, breaks the count. One thread pushes all three: of two that spin on the source map's lock, one
/// starves.
#[test]
fn sources_push_while_the_playout_callback_mixes() {
    /// What a flooding source plays; the ramp stays under it, so a mixed sample splits into the two.
    const FLOOD: i16 = 10_000;
    const FLOODS: i16 = 2;
    /// The ramp counts 1 to this and starts over: never 0, which is a source with nothing queued.
    const RAMP: i16 = 9_973;
    /// The share each side does beside the other: callbacks, rounds of pushes, ramp samples played.
    const CALLBACKS: usize = 2000;
    const PUSHES: usize = 2000;
    const HEARD: usize = 500 * FRAME_SAMPLES;

    let _cpu = CPU_HEAVY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let host = Fake::new();
    let speaker = Speaker::open_with(Arc::new(host.clone()), Apm::default(), None, None).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let pushed = Arc::new(AtomicUsize::new(0));
    let pusher = {
        let (sink, stop, pushed) = (speaker.sink(), stop.clone(), pushed.clone());
        std::thread::spawn(move || {
            let burst = vec![FLOOD; 4800];
            let floods: Vec<String> = (0..FLOODS).map(|n| format!("flood{n}")).collect();
            let (mut next, mut frame) = (1, [0i16; 300]);
            while !stop.load(Ordering::SeqCst) {
                for flood in &floods {
                    sink.push(flood, &burst);
                }
                // Only the device takes samples out, so a frame that fits now still fits when it is pushed.
                if sink.queued("ramp").is_none_or(|q| q <= FRAME_SAMPLES) {
                    for s in &mut frame {
                        *s = next;
                        next = next % RAMP + 1;
                    }
                    sink.push("ramp", &frame);
                }
                pushed.fetch_add(1, Ordering::SeqCst);
            }
        })
    };
    // The device: callbacks until every share is done, or a sample is wrong. `done` is how much of the shares is.
    let done = Arc::new(AtomicUsize::new(0));
    let (finished_tx, finished) = std::sync::mpsc::channel();
    let device = {
        let (host, pushed, done) = (host.clone(), pushed.clone(), done.clone());
        std::thread::spawn(move || {
            let before = pushed.load(Ordering::SeqCst);
            let (mut callbacks, mut heard, mut expected, mut wrong) = (0, 0, 1, None);
            while wrong.is_none() && done.load(Ordering::SeqCst) < CALLBACKS + PUSHES + HEARD {
                let mut dry = false;
                for sample in host.pull(FRAME_SAMPLES) {
                    let (floods, ramp) = (sample / FLOOD, sample % FLOOD);
                    // A source plays the start of a callback's frame and nothing after it ran dry.
                    let in_order = if ramp == 0 {
                        dry = true;
                        true
                    } else if !dry && ramp == expected {
                        expected = expected % RAMP + 1;
                        heard += 1;
                        true
                    } else {
                        false
                    };
                    if !in_order || !(0..=FLOODS).contains(&floods) {
                        wrong.get_or_insert((sample, expected));
                    }
                }
                callbacks += 1;
                let pushes = pushed.load(Ordering::SeqCst) - before;
                done.store(
                    callbacks.min(CALLBACKS) + pushes.min(PUSHES) + heard.min(HEARD),
                    Ordering::SeqCst,
                );
            }
            let _ = finished_tx.send(wrong);
        })
    };
    let mut seen = 0;
    let wrong = loop {
        match finished.recv_timeout(STUCK) {
            Ok(wrong) => break wrong,
            Err(_) => {
                let now = done.load(Ordering::SeqCst);
                if now == seen {
                    // Whoever is stuck stays stuck: nothing is joined, and the speaker's worker is left running.
                    stop.store(true, Ordering::SeqCst);
                    std::mem::forget(speaker);
                    panic!(
                        "a push and the playout callback stopped beside each other at {now} of their shares"
                    );
                }
                seen = now;
            }
        }
    };
    stop.store(true, Ordering::SeqCst);
    device.join().unwrap();
    pusher.join().unwrap();
    assert_eq!(
        wrong, None,
        "a mixed sample (with the ramp value due) that no mix of the sources gives"
    );
}

// ---- what a callback costs its own thread (Linux) ------------------------------------------------
//
// The stall bounds above fail a callback that never returns. These figures fail one that returns late: one that
// sleeps, waits for a lock or for I/O, or just does too much. A wall clock cannot judge that on a shared runner: it
// also counts the time the thread is switched out (PR #304's flake). The thread's own account can: its CPU time stands
// still while it is switched out, and its count of voluntary switches moves only when it gives the CPU up itself.
//
// Linux only: per-thread accounts are `CLOCK_THREAD_CPUTIME_ID` and `getrusage(RUSAGE_THREAD)`, and the second is
// Linux's own. macOS's `getrusage` counts the whole process, whose other threads here sleep by design.

/// The CPU time the calling thread has used so far.
#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
fn thread_cpu() -> Duration {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: clock_gettime writes only the timespec of this stack frame.
    assert_eq!(
        unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut time) },
        0
    );
    Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
}

/// How often the calling thread has given the CPU up of its own accord so far (`ru_nvcsw`): it slept, or waited for a
/// lock or for I/O. Being switched out by the scheduler is not counted.
#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
fn thread_waits() -> i64 {
    // SAFETY: an rusage is plain integers, so all zeros is one, and getrusage writes only this one.
    unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        assert_eq!(libc::getrusage(libc::RUSAGE_THREAD, &mut usage), 0);
        usage.ru_nvcsw
    }
}

/// The CPU time one callback may use: the 5 ms the timing tests allowed it, half of the 10 ms between two callbacks,
/// now counted on the thread's own clock.
///
/// Measured in this (debug) build on a Ryzen 7 7800X3D: a playout callback that mixes all 16 slots uses about 0.2 ms,
/// and the most any of 165,000 used was 0.39 ms; a capture callback uses about 7 µs, and the most any of 54,000 used
/// was 25 µs.
#[cfg(target_os = "linux")]
const CPU_BUDGET: Duration = Duration::from_millis(5);

/// What 300 callbacks cost their thread ([`cost_of`]).
#[cfg(target_os = "linux")]
struct Cost {
    /// The most CPU time one of them used.
    most: Duration,
    /// How many used more than [`CPU_BUDGET`].
    over: usize,
    /// How many gave the CPU up of their own accord.
    waited: usize,
}

/// Calls `callback` 300 times on this thread, with `between` after each call, and answers what the calls cost the
/// thread.
///
/// 50 calls before those are not counted. A thread's first calls fault its stack and the code in, and a page fault can
/// have to wait: the first callback of a process gave the CPU up in 4 of 1000 runs measured for PR #304's flake (49 to
/// 76 µs, 13 to 16 page faults each).
#[cfg(target_os = "linux")]
fn cost_of(mut callback: impl FnMut(), mut between: impl FnMut()) -> Cost {
    for _ in 0..50 {
        callback();
        between();
    }
    let mut cost = Cost {
        most: Duration::ZERO,
        over: 0,
        waited: 0,
    };
    for _ in 0..300 {
        let waits = thread_waits();
        let used = thread_cpu();
        callback();
        let used = thread_cpu() - used;
        cost.most = cost.most.max(used);
        cost.over += usize::from(used > CPU_BUDGET);
        cost.waited += usize::from(thread_waits() > waits);
        between();
    }
    cost
}

/// Prints what 300 callbacks cost ([`cost_of`]; the test harness shows it for a failing test, or with `--show-output`),
/// and fails when more than one of them gave the CPU up or more than one used more than [`CPU_BUDGET`].
///
/// One of each is let pass, for a run of 300 and no more if more are measured, because the kernel can put either on a
/// thread whose code did nothing wrong:
/// - a wait: neither callback makes a system call, but a page fault the kernel cannot serve at once makes the thread
///   wait. After the first 50 calls, 1 playout callback in 1.5 million measured gave the CPU up and none of 240,000
///   capture callbacks: with none allowed, about one run in 5,000 would fail;
/// - CPU time: a kernel that does not account interrupts apart charges them to the thread they interrupt, and a virtual
///   machine that is not told of the time its host took from a CPU charges that too. Not seen in the runs measured,
///   which were not on a shared CI runner.
///
/// Neither hides a fault in the callback, which costs the same again and again: all 300 waited with a 1 ms sleep in it,
/// 265 of 300 with the source map's lock taken in it, and at least 299 of 300 were over the budget with 6 ms of
/// spinning in it.
#[cfg(target_os = "linux")]
fn within_budget(what: &str, cost: Cost) {
    let Cost { most, over, waited } = cost;
    println!(
        "{what} callback: at most {most:?} of CPU time, {over} of 300 over {CPU_BUDGET:?}, {waited} of 300 gave the CPU up"
    );
    assert!(
        waited <= 1,
        "{waited} of 300 {what} callbacks slept or waited"
    );
    assert!(
        over <= 1,
        "{over} of 300 {what} callbacks used more than {CPU_BUDGET:?} of CPU time, the worst {most:?}"
    );
}

/// The playout callback of a full call: every slot has a source, and a second thread pushes a frame of each as fast as
/// it can, so the source map's lock is held most of the time. The callbacks don't sleep or wait, and stay within their
/// CPU budget ([`within_budget`] says what one of them may do).
///
/// A lock shows here only when the callback has to wait for it. That it never takes the source map's lock at all is
/// `the_playout_callback_never_waits_for_a_pusher`'s to prove (src/playout.rs).
#[cfg(target_os = "linux")]
#[test]
fn the_playout_callback_never_blocks_and_stays_within_its_cpu_budget() {
    let _cpu = CPU_HEAVY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let host = Fake::new();
    let speaker = Speaker::open_with(Arc::new(host.clone()), Apm::default(), None, None).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let pusher = {
        let (sink, stop) = (speaker.sink(), stop.clone());
        std::thread::spawn(move || {
            let sources: Vec<String> = (0..dilla_media::playout::SLOTS)
                .map(|n| format!("voice{n}"))
                .collect();
            let frame = Noise(7).frame(500.0);
            while !stop.load(Ordering::SeqCst) {
                for source in &sources {
                    sink.push(source, &frame);
                }
            }
        })
    };
    // The stream's callback itself: none of the fake's locks is around a call but this one, which nothing else takes.
    let callback = host
        .0
        .lock()
        .unwrap()
        .output
        .as_ref()
        .unwrap()
        .source
        .clone();
    let mut callback = callback.lock().unwrap();
    let mut out = [0i16; FRAME_SAMPLES];
    let cost = cost_of(|| callback(&mut out), || {});
    stop.store(true, Ordering::SeqCst);
    pusher.join().unwrap();
    within_budget("playout", cost);
}

/// The capture callback, a 10 ms frame at a time, one a millisecond, so the worker (it wakes every 5 ms) empties the
/// ring and processes beside it: `a_stalled_consumer_never_blocks_the_capture_callback` is the one with a full ring. The
/// callbacks don't sleep or wait, and stay within their CPU budget ([`within_budget`] says what one of them may do).
#[cfg(target_os = "linux")]
#[test]
fn the_capture_callback_never_blocks_and_stays_within_its_cpu_budget() {
    let host = Fake::new();
    let mut mic = Mic::open_with(
        config(&host, Apm::default(), embedded()),
        None,
        NoiseMode::Off,
    )
    .unwrap();
    let mut frames = mic.take_frames().unwrap();
    // The stream's callback itself, as in the playout test.
    let callback = host.0.lock().unwrap().input.as_ref().unwrap().sink.clone();
    let mut callback = callback.lock().unwrap();
    let frame = Noise(5).frame(500.0);
    let cost = cost_of(
        || callback(&frame),
        || {
            std::thread::sleep(Duration::from_millis(1));
            while frames.try_recv().is_ok() {}
        },
    );
    within_budget("capture", cost);
}

#[test]
fn dropping_the_watcher_ends_its_thread() {
    let host = Fake::new();
    let arc: Arc<dyn AudioHost> = Arc::new(host.clone());
    let base = Arc::strong_count(&arc);
    // The list never changes after the first message: only the stop signal can end the poller.
    let watcher = watch_host(arc.clone(), Duration::from_secs(60));
    assert!(watcher.recv_timeout(Duration::from_secs(2)).is_ok());
    assert!(Arc::strong_count(&arc) > base, "the poller holds the host");
    drop(watcher);
    let deadline = Instant::now() + Duration::from_secs(2);
    while Arc::strong_count(&arc) > base && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        Arc::strong_count(&arc),
        base,
        "the poller thread is still running"
    );
}

#[test]
fn a_mic_with_no_default_to_fall_back_to_says_so() {
    let host = Fake::new();
    let mut mic = Mic::open_with(
        config(&host, Apm::default(), embedded()),
        Some(DeviceId("usb".into())),
        NoiseMode::Off,
    )
    .unwrap();
    let mut ev = mic.take_events().unwrap();
    host.remove_default_input();
    host.unplug("usb");
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut seen = Vec::new();
    while seen.is_empty() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
        seen = events(&mut ev);
    }
    assert_eq!(seen, vec![MediaEvent::MicLost]);
}

/// Task 4 ledger (Task 17): a speaker pulled out moves to the default (`DevicesChanged`), and one with no default to
/// take over says `SpeakerLost`.
#[test]
fn a_speaker_unplugged_moves_to_the_default_or_says_it_is_lost() {
    let host = Fake::new();
    let (tx, mut ev) = tokio::sync::mpsc::unbounded_channel();
    let speaker =
        Speaker::open_with(Arc::new(host.clone()), Apm::default(), Some(tx), None).unwrap();
    let wait = |ev: &mut UnboundedReceiver<MediaEvent>| {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut seen = Vec::new();
        while seen.is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
            seen = events(ev);
        }
        seen
    };
    host.unplug_output(false);
    assert_eq!(
        wait(&mut ev),
        vec![MediaEvent::DevicesChanged(Side::Output)]
    );
    // The default took over: what is pushed plays again.
    speaker.sink().push("a", &[1000; 480]);
    assert!(host.pull(480).iter().any(|s| *s != 0));
    host.unplug_output(true);
    assert_eq!(wait(&mut ev), vec![MediaEvent::SpeakerLost]);
}

/// Waits up to 5 s for `f`.
fn eventually(mut f: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    f()
}

/// Package 8a (beta.5 joined a call on a machine with no output device and played nowhere): a call's speaker opens
/// with no device, keeps every source drained meanwhile (nothing queues up to play late), says nothing, and opens the
/// system default once one appears.
#[test]
fn a_call_speaker_with_no_output_device_plays_nowhere_until_one_appears() {
    let host = Fake::new();
    host.set_no_output(true);
    let (tx, mut ev) = tokio::sync::mpsc::unbounded_channel();
    let speaker = Speaker::open_waiting(Arc::new(host.clone()), Apm::default(), Some(tx), None)
        .expect("no device is not a failure");
    assert!(!speaker.is_playing());
    assert!(
        Speaker::open_with(Arc::new(host.clone()), Apm::default(), None, None).is_err(),
        "a plain speaker still fails"
    );
    let sink = speaker.sink();
    for _ in 0..50 {
        sink.push("a", &[3000; 480]);
    }
    // The worker drops what nobody plays (however irregular its ticks: macOS coalesces timers), so nothing is left to
    // play late once a device appears.
    std::thread::sleep(Duration::from_millis(300));
    host.set_no_output(false);
    assert!(eventually(|| speaker.is_playing() && host.output_open()));
    assert!(
        host.pull(4800).iter().all(|s| *s == 0),
        "nothing queued while there was no device"
    );
    sink.push("a", &[3000; 480]);
    assert!(
        host.pull(480).contains(&3000),
        "it plays once a device is there"
    );
    assert!(
        events(&mut ev).is_empty(),
        "a join with no device says nothing"
    );
}

/// Package 8a: a call's speaker whose last device went (`SpeakerLost`) plays again when one comes back, and says so.
#[test]
fn a_call_speaker_that_lost_its_last_device_plays_again_when_one_appears() {
    let host = Fake::new();
    let (tx, mut ev) = tokio::sync::mpsc::unbounded_channel();
    let speaker =
        Speaker::open_waiting(Arc::new(host.clone()), Apm::default(), Some(tx), None).unwrap();
    assert!(speaker.is_playing());
    host.unplug_output(true);
    let mut seen = Vec::new();
    assert!(eventually(|| {
        seen.extend(events(&mut ev));
        !seen.is_empty()
    }));
    assert_eq!(seen, vec![MediaEvent::SpeakerLost]);
    assert!(!speaker.is_playing());
    host.set_no_output(false);
    seen.clear();
    assert!(eventually(|| {
        seen.extend(events(&mut ev));
        !seen.is_empty()
    }));
    assert_eq!(seen, vec![MediaEvent::DevicesChanged(Side::Output)]);
    assert!(speaker.is_playing());
}

/// Package 8b (call/volume.ts `gainOf`, VoiceView.tsx's User volume and Stream volume): each person's voice and each
/// stream's sound play at their own gain, a source that starts later takes its group's gain, and 0 is silence.
#[test]
fn per_participant_gain_scales_playout() {
    let host = Fake::new();
    let speaker = Speaker::open_with(Arc::new(host.clone()), Apm::default(), None, None).unwrap();
    let sink = speaker.sink();
    sink.group("alice:1", "alice:voice");
    sink.push("alice:1", &[1000; 480]);
    assert_eq!(host.pull(480)[100], 1000, "1.0 by default");
    sink.set_gain("alice:voice", 0.5);
    sink.push("alice:1", &[1000; 480]);
    assert_eq!(host.pull(480)[100], 500, "half");
    sink.set_gain("alice:voice", 2.0);
    sink.push("alice:1", &[1000; 480]);
    assert_eq!(host.pull(480)[100], 2000, "double");
    // Bob's stream at 0 (the stream mute) leaves only alice's voice.
    sink.set_gain("bob:stream", 0.0);
    sink.group("bob:2", "bob:stream");
    sink.push("bob:2", &[1000; 480]);
    sink.push("alice:1", &[1000; 480]);
    assert_eq!(host.pull(480)[100], 2000, "bob's stream is silent");
    sink.set_gain("bob:stream", 1.0);
    sink.push("bob:2", &[1000; 480]);
    assert_eq!(host.pull(480)[100], 1000, "back to as received");
    sink.set_gain("alice:voice", f32::NAN);
    sink.push("alice:1", &[1000; 480]);
    assert_eq!(
        host.pull(480)[100],
        1000,
        "a gain that is not a number plays as received"
    );
}

/// Task 4 ledger (Task 17): the 17th source is refused (and warned about once), a removed source's slot is free again
/// once the callback emptied it, and the first samples of the source that takes it are played, not emptied with the
/// old one's.
#[test]
fn slots_are_freed_on_track_end_and_a_new_source_keeps_its_first_samples() {
    let host = Fake::new();
    let speaker = Speaker::open_with(Arc::new(host.clone()), Apm::default(), None, None).unwrap();
    let sink = speaker.sink();
    for i in 0..16 {
        sink.push(&format!("s{i}"), &[0; 480]);
    }
    assert_eq!(sink.sources(), 16);
    for _ in 0..100 {
        sink.push("s16", &[0; 480]);
    }
    assert_eq!(sink.sources(), 16, "a 17th source is not played");
    sink.remove("s0");
    // Before the callback emptied the freed slot it is not handed out.
    sink.push("late", &[7000; 480]);
    assert_eq!(sink.sources(), 15);
    let _ = host.pull(480);
    sink.push("late", &[7000; 480]);
    assert_eq!(sink.sources(), 16);
    let played = host.pull(480);
    assert!(
        played.iter().filter(|s| **s == 7000).count() > 400,
        "the new source's first samples play"
    );
}

/// Deafen plays silence but keeps draining the sources.
#[test]
fn deafen_plays_silence_and_queues_nothing() {
    let host = Fake::new();
    let speaker = Speaker::open_with(Arc::new(host.clone()), Apm::default(), None, None).unwrap();
    let sink = speaker.sink();
    sink.set_deafened(true);
    sink.push("a", &[5000; 480]);
    assert!(host.pull(480).iter().all(|s| *s == 0));
    sink.set_deafened(false);
    assert!(
        host.pull(480).iter().all(|s| *s == 0),
        "nothing queued meanwhile"
    );
    sink.push("a", &[5000; 480]);
    assert!(host.pull(480).contains(&5000));
}

/// Task 17 fix: withdrawn microphone access is `MicLost`, and the default does not take over (it would be refused
/// too, and a silent switch would hide that the person's microphone is off).
#[test]
fn withdrawn_microphone_access_is_mic_lost_without_a_fallback() {
    let host = Fake::new();
    let mut mic = Mic::open_with(
        config(&host, Apm::default(), embedded()),
        Some(DeviceId("usb".into())),
        NoiseMode::Off,
    )
    .unwrap();
    let mut ev = mic.take_events().unwrap();
    host.deny_input();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut seen = Vec::new();
    while seen.is_empty() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
        seen = events(&mut ev);
    }
    assert_eq!(seen, vec![MediaEvent::MicLost]);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(host.capturing_from(), None, "no fallback to the default");
}

#[test]
fn the_device_latencies_set_the_apm_stream_delay() {
    let host = Fake::new();
    host.set_latency(20, 15);
    let apm = Apm::default();
    let _speaker = Speaker::open_with(Arc::new(host.clone()), apm.clone(), None, None).unwrap();
    let _mic =
        Mic::open_with(config(&host, apm.clone(), embedded()), None, NoiseMode::Off).unwrap();
    // The delay is applied with the first captured frame once both workers have read the latencies.
    let deadline = Instant::now() + Duration::from_secs(5);
    while apm.applied_delay_ms() != Some(35) && Instant::now() < deadline {
        host.push(&vec![0i16; FRAME_SAMPLES]);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(apm.applied_delay_ms(), Some(35));
    // A changed latency follows.
    host.set_latency(20, 40);
    let deadline = Instant::now() + Duration::from_secs(5);
    while apm.applied_delay_ms() != Some(60) && Instant::now() < deadline {
        host.push(&vec![0i16; FRAME_SAMPLES]);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(apm.applied_delay_ms(), Some(60));
}

#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "real-time pacing: measured on the Linux runner; a shared macOS/Windows CI VM's scheduler is no measure (run it on a real machine)"
)]
fn enhanced_within_80ms_budget() {
    // A voiced burst (a 150 Hz pulse train through a 3 kHz low-pass: speech-like energy) after a
    // second of silence, at real-time pace. The delay is the time from the burst's first sample
    // entering the device callback to the first output frame in which the burst is audible,
    // measured by the wall clock plus the frame's own offset.
    let host = Fake::new();
    let mut mic = Mic::open_with(
        config(&host, Apm::default(), embedded()),
        None,
        NoiseMode::Enhanced,
    )
    .unwrap();
    let mut rx = mic.take_frames().unwrap();
    let silence = vec![0i16; FRAME_SAMPLES];
    let burst: Vec<Vec<i16>> = (0..30)
        .map(|k| {
            (0..FRAME_SAMPLES)
                .map(|i| {
                    let t = (k * FRAME_SAMPLES + i) as f64 / f64::from(RATE);
                    let voiced: f64 = (1..=12)
                        .map(|h| (TAU * 150.0 * f64::from(h) * t).sin() / f64::from(h))
                        .sum();
                    (voiced * 0.12 * f64::from(i16::MAX)) as i16
                })
                .collect()
        })
        .collect();
    let started = Instant::now();
    let mut tick = started;
    let mut sent_at = None;
    let mut heard_at = None;
    for k in 0..(100 + 30 + 40) {
        let frame = if (100..130).contains(&k) {
            &burst[k - 100]
        } else {
            &silence
        };
        if k == 100 {
            sent_at = Some(Instant::now());
        }
        host.push(frame);
        tick += Duration::from_millis(10);
        std::thread::sleep(tick.saturating_duration_since(Instant::now()));
        while let Ok(f) = rx.try_recv() {
            if heard_at.is_none() && sent_at.is_some() && dbfs(&f.samples) > -50.0 {
                heard_at = Some(Instant::now());
            }
        }
    }
    let delay = heard_at.expect("the burst never came out") - sent_at.unwrap();
    // The burst's first frame is delivered at the start of its 10 ms slot and is audible at the
    // earliest when that slot has been captured; the budget is the added delay beyond that.
    let added = delay.saturating_sub(Duration::from_millis(10));
    println!("latency: {delay:?} from the burst to its first audible frame, {added:?} added");
    assert!(
        added <= Duration::from_millis(80),
        "capture to sender took {added:?} beyond the 10 ms frame (budget 80 ms)"
    );
}

#[test]
fn missing_model_falls_back_visibly() {
    let loads = Arc::new(AtomicUsize::new(0));
    let counting = |ok: bool| -> ModelLoader {
        let loads = loads.clone();
        Arc::new(move || {
            loads.fetch_add(1, Ordering::SeqCst);
            if ok {
                embedded_model()
            } else {
                Err(MediaError::Audio("no weights".into()))
            }
        })
    };

    // Enhanced without weights: Standard runs and the event says so.
    let host = Fake::new();
    let mut mic = Mic::open_with(
        config(&host, Apm::default(), counting(false)),
        None,
        NoiseMode::Enhanced,
    )
    .unwrap();
    assert_eq!(mic.mode(), NoiseMode::Standard);
    let mut ev = mic.take_events().unwrap();
    assert_eq!(events(&mut ev), vec![MediaEvent::EnhancedUnavailable]);
    // It still captures.
    let mut rx = mic.take_frames().unwrap();
    host.push(&Noise(7).frame(500.0));
    assert_eq!(collect(&mut rx, FRAME_SAMPLES).len(), FRAME_SAMPLES);
    drop(mic);

    // Off loads no model; neither does Standard.
    assert_eq!(loads.load(Ordering::SeqCst), 1);
    for mode in [NoiseMode::Off, NoiseMode::Standard] {
        let mic =
            Mic::open_with(config(&host, Apm::default(), counting(true)), None, mode).unwrap();
        assert_eq!(mic.mode(), mode);
    }
    assert_eq!(
        loads.load(Ordering::SeqCst),
        1,
        "Off and Standard load no model"
    );

    // With the weights, Enhanced runs as asked and sends nothing.
    let mut mic = Mic::open_with(
        config(&host, Apm::default(), counting(true)),
        None,
        NoiseMode::Enhanced,
    )
    .unwrap();
    assert_eq!(mic.mode(), NoiseMode::Enhanced);
    assert!(events(&mut mic.take_events().unwrap()).is_empty());
}

#[test]
fn device_hot_unplug_switches_to_default() {
    let host = Fake::new();
    let mut mic = Mic::open_with(
        config(&host, Apm::default(), embedded()),
        Some(DeviceId("usb".into())),
        NoiseMode::Off,
    )
    .unwrap();
    let mut rx = mic.take_frames().unwrap();
    let mut ev = mic.take_events().unwrap();
    assert_eq!(host.capturing_from().as_deref(), Some("usb"));
    host.push(&Noise(1).frame(800.0));
    assert_eq!(collect(&mut rx, FRAME_SAMPLES).len(), FRAME_SAMPLES);

    // Review I1: a microphone in use for a while (it ran `SETTLED`) is pulled out: it is tried again, and the
    // default takes over with one notice. The young case is `a_picked_device_that_dies_young_falls_back_and_says_so`.
    let refusals = host.refusals();
    host.advance(SETTLED);
    host.unplug("usb");
    assert_eq!(
        refusals.recv_timeout(Duration::from_secs(5)).unwrap(),
        "in:usb"
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while host.capturing_from().as_deref() != Some("builtin") && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(host.capturing_from().as_deref(), Some("builtin"));
    // Capture continues on the default.
    host.push(&Noise(2).frame(800.0));
    assert_eq!(collect(&mut rx, FRAME_SAMPLES).len(), FRAME_SAMPLES);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        events(&mut ev),
        vec![MediaEvent::DevicesChanged(Side::Input)]
    );

    // A device that was never there at open: the default, one event as well.
    let host = Fake::new();
    let mut mic = Mic::open_with(
        config(&host, Apm::default(), embedded()),
        Some(DeviceId("gone".into())),
        NoiseMode::Off,
    )
    .unwrap();
    assert_eq!(host.capturing_from().as_deref(), Some("builtin"));
    assert_eq!(
        events(&mut mic.take_events().unwrap()),
        vec![MediaEvent::DevicesChanged(Side::Input)]
    );
}

/// Fix round 1 (Important 1): "System default" following a moved default is silent (no notice: nothing failed), and a
/// real loss still says `DevicesChanged`. Each loss gives exactly one event, so the test waits for it, not for time.
#[test]
fn a_followed_default_is_silent_and_a_real_loss_still_says_so() {
    let host = Fake::new();
    let mut mic = Mic::open_with(
        config(&host, Apm::default(), embedded()),
        None,
        NoiseMode::Off,
    )
    .unwrap();
    let mut ev = mic.take_events().unwrap();
    assert_eq!(host.capturing_from().as_deref(), Some("builtin"));
    host.move_default_input("usb");
    assert_eq!(ev.blocking_recv(), Some(MediaEvent::DefaultFollowed));
    assert_eq!(host.capturing_from().as_deref(), Some("usb"));
    // Now the device itself goes, with the default back on the built-in one: that is a failure the person sees.
    host.set_default_input("builtin");
    host.unplug("usb");
    assert_eq!(
        ev.blocking_recv(),
        Some(MediaEvent::DevicesChanged(Side::Input))
    );
    assert_eq!(host.capturing_from().as_deref(), Some("builtin"));

    let (tx, mut ev) = tokio::sync::mpsc::unbounded_channel();
    let _speaker =
        Speaker::open_with(Arc::new(host.clone()), Apm::default(), Some(tx), None).unwrap();
    host.move_default_output();
    assert_eq!(ev.blocking_recv(), Some(MediaEvent::DefaultFollowed));
    assert!(host.output_open());
    host.unplug_output(false);
    assert_eq!(
        ev.blocking_recv(),
        Some(MediaEvent::DevicesChanged(Side::Output))
    );
}

/// Final review M2 (controller ruling): a sound-server restart fails every stream although no device went. A picked
/// microphone is opened again first, and the call stays on it with no notice; only a real loss, where the picked device
/// cannot be opened again, falls back to System default and says so, naming the microphone (I1). Each step waits for
/// the open it causes, not for time.
#[test]
fn a_restart_reopens_a_picked_microphone_silently_and_an_unplug_still_says_so() {
    let host = Fake::new();
    let opens = host.opens();
    let mut mic = Mic::open_with(
        config(&host, Apm::default(), embedded()),
        Some(DeviceId("usb".into())),
        NoiseMode::Off,
    )
    .unwrap();
    let mut ev = mic.take_events().unwrap();
    assert_eq!(
        opens.recv_timeout(Duration::from_secs(5)).unwrap(),
        "in:usb"
    );
    // The microphone ran long enough for its loss to be a restart (final re-review M-A).
    host.advance(SETTLED);
    host.restart();
    assert_eq!(
        opens.recv_timeout(Duration::from_secs(5)).unwrap(),
        "in:usb",
        "back on the picked microphone"
    );
    // Review I1: the microphone then runs for minutes and is pulled out. The picked one is tried again (it ran
    // `SETTLED`), that fails, and the call falls back to System default and says so.
    let refusals = host.refusals();
    host.advance(SETTLED);
    host.unplug("usb");
    assert_eq!(
        opens.recv_timeout(Duration::from_secs(5)).unwrap(),
        "in:builtin"
    );
    assert_eq!(
        refusals.try_recv().ok().as_deref(),
        Some("in:usb"),
        "the settled microphone was tried again first"
    );
    // The first event is the unplug's: the restart said nothing.
    assert_eq!(
        next_event(&mut ev),
        Some(MediaEvent::DevicesChanged(Side::Input))
    );
}

/// The same for a picked speaker: a restart returns to it silently, an unplug moves to the default and names the
/// speaker.
#[test]
fn a_restart_reopens_a_picked_speaker_silently_and_an_unplug_still_says_so() {
    let host = Fake::new();
    let opens = host.opens();
    let (tx, mut ev) = tokio::sync::mpsc::unbounded_channel();
    let _speaker = Speaker::open_with(
        Arc::new(host.clone()),
        Apm::default(),
        Some(tx),
        Some(DeviceId("headset".into())),
    )
    .unwrap();
    assert_eq!(
        opens.recv_timeout(Duration::from_secs(5)).unwrap(),
        "out:headset"
    );
    host.advance(SETTLED);
    host.restart();
    assert_eq!(
        opens.recv_timeout(Duration::from_secs(5)).unwrap(),
        "out:headset",
        "back on the picked speaker"
    );
    let refusals = host.refusals();
    host.advance(SETTLED);
    host.unplug_speaker("headset");
    assert_eq!(
        opens.recv_timeout(Duration::from_secs(5)).unwrap(),
        "out:speakers"
    );
    assert_eq!(
        refusals.try_recv().ok().as_deref(),
        Some("out:headset"),
        "the settled speaker was tried again first"
    );
    assert_eq!(host.playing_on().as_deref(), Some("speakers"));
    assert_eq!(
        next_event(&mut ev),
        Some(MediaEvent::DevicesChanged(Side::Output))
    );
}

/// Final re-review M-A: a picked device whose stream dies before it ran [`SETTLED`] is not opened again (a device that
/// keeps failing would reopen on every loss): it falls back to System default and says which side, once.
#[test]
fn a_picked_device_that_dies_young_falls_back_and_says_so() {
    let host = Fake::new();
    let opens = host.opens();
    let mut mic = Mic::open_with(
        config(&host, Apm::default(), embedded()),
        Some(DeviceId("usb".into())),
        NoiseMode::Off,
    )
    .unwrap();
    let mut ev = mic.take_events().unwrap();
    assert_eq!(
        opens.recv_timeout(Duration::from_secs(5)).unwrap(),
        "in:usb"
    );
    let refusals = host.refusals();
    host.advance(SETTLED / 2);
    host.restart();
    assert_eq!(
        opens.recv_timeout(Duration::from_secs(5)).unwrap(),
        "in:builtin",
        "a short-lived picked microphone falls back"
    );
    assert!(refusals.try_recv().is_err(), "and is not tried again");
    assert_eq!(
        ev.blocking_recv(),
        Some(MediaEvent::DevicesChanged(Side::Input))
    );
    drop(mic);

    let (tx, mut ev) = tokio::sync::mpsc::unbounded_channel();
    let _speaker = Speaker::open_waiting(
        Arc::new(host.clone()),
        Apm::default(),
        Some(tx),
        Some(DeviceId("headset".into())),
    )
    .unwrap();
    assert_eq!(
        opens.recv_timeout(Duration::from_secs(5)).unwrap(),
        "out:headset"
    );
    host.restart();
    assert_eq!(
        opens.recv_timeout(Duration::from_secs(5)).unwrap(),
        "out:speakers",
        "a short-lived picked speaker falls back"
    );
    assert_eq!(
        ev.blocking_recv(),
        Some(MediaEvent::DevicesChanged(Side::Output))
    );
}

/// Re-review I-A: a stream's life starts when its open returned, not when the open began. A picked device whose open
/// takes longer than [`SETTLED`] (a sound server restarting, a Bluetooth profile switch) and then dies at once is
/// young: it falls back and says so, instead of being reopened silently on every loss.
#[test]
fn a_slow_open_that_dies_at_once_is_young() {
    let host = Fake::new();
    host.slow_opens(SETTLED * 2);
    let opens = host.opens();
    let mut mic = Mic::open_with(
        config(&host, Apm::default(), embedded()),
        Some(DeviceId("usb".into())),
        NoiseMode::Off,
    )
    .unwrap();
    let mut ev = mic.take_events().unwrap();
    assert_eq!(
        opens.recv_timeout(Duration::from_secs(5)).unwrap(),
        "in:usb"
    );
    let refusals = host.refusals();
    host.restart();
    assert_eq!(
        opens.recv_timeout(Duration::from_secs(5)).unwrap(),
        "in:builtin",
        "a slow-opened microphone that dies at once falls back"
    );
    assert!(refusals.try_recv().is_err(), "and is not tried again");
    assert_eq!(
        ev.blocking_recv(),
        Some(MediaEvent::DevicesChanged(Side::Input))
    );
    drop(mic);

    let (tx, mut ev) = tokio::sync::mpsc::unbounded_channel();
    let _speaker = Speaker::open_waiting(
        Arc::new(host.clone()),
        Apm::default(),
        Some(tx),
        Some(DeviceId("headset".into())),
    )
    .unwrap();
    assert_eq!(
        opens.recv_timeout(Duration::from_secs(5)).unwrap(),
        "out:headset"
    );
    host.restart();
    assert_eq!(
        opens.recv_timeout(Duration::from_secs(5)).unwrap(),
        "out:speakers",
        "a slow-opened speaker that dies at once falls back"
    );
    assert!(refusals.try_recv().is_err(), "and is not tried again");
    assert_eq!(
        ev.blocking_recv(),
        Some(MediaEvent::DevicesChanged(Side::Output))
    );
}

/// Final re-review concern 2: on System default, a loss after which the default opens on the device it was on (a
/// restarted sound server) says nothing; one after which the default is another device says so. Each side; the first
/// event each one sends is the second loss's.
#[test]
fn a_restart_on_system_default_is_silent_on_the_same_device_and_says_so_on_another() {
    let host = Fake::new();
    let opens = host.opens();
    let mut mic = Mic::open_with(
        config(&host, Apm::default(), embedded()),
        None,
        NoiseMode::Off,
    )
    .unwrap();
    let mut mic_ev = mic.take_events().unwrap();
    let (tx, mut out_ev) = tokio::sync::mpsc::unbounded_channel();
    let _speaker =
        Speaker::open_waiting(Arc::new(host.clone()), Apm::default(), Some(tx), None).unwrap();
    let next_two = || {
        let mut two = vec![
            opens.recv_timeout(Duration::from_secs(5)).unwrap(),
            opens.recv_timeout(Duration::from_secs(5)).unwrap(),
        ];
        two.sort();
        two
    };
    assert_eq!(next_two(), vec!["in:builtin", "out:speakers"]);

    host.advance(SETTLED);
    host.restart();
    assert_eq!(
        next_two(),
        vec!["in:builtin", "out:speakers"],
        "the same devices"
    );

    // The defaults moved while nothing followed them: the next loss lands elsewhere.
    host.set_default_input("usb");
    host.set_default_output("headset");
    host.advance(SETTLED);
    host.restart();
    assert_eq!(next_two(), vec!["in:usb", "out:headset"]);

    // Every device then goes, which each side says in a way of its own: what came before it is all each said.
    host.remove_default_input();
    host.unplug("usb");
    host.unplug_output(true);
    let until = |ev: &mut UnboundedReceiver<MediaEvent>, last: MediaEvent| {
        let mut seen = Vec::new();
        while seen.last() != Some(&last) {
            seen.push(ev.blocking_recv().unwrap());
        }
        seen
    };
    assert_eq!(
        until(&mut mic_ev, MediaEvent::MicLost),
        vec![MediaEvent::DevicesChanged(Side::Input), MediaEvent::MicLost],
        "the first restart said nothing, the second said so"
    );
    assert_eq!(
        until(&mut out_ev, MediaEvent::SpeakerLost),
        vec![
            MediaEvent::DevicesChanged(Side::Output),
            MediaEvent::SpeakerLost
        ],
        "the first restart said nothing, the second said so"
    );
}

/// Task 6: a call's speaker opens the saved output; one that cannot be opened gives way to System default at once,
/// with one notice for the output, and the speaker plays (no failed join, no wait for the retry).
#[test]
fn a_call_speaker_opens_the_saved_output_or_falls_back_once() {
    let host = Fake::new();
    let opens = host.opens();
    let (tx, mut ev) = tokio::sync::mpsc::unbounded_channel();
    let speaker = Speaker::open_waiting(
        Arc::new(host.clone()),
        Apm::default(),
        Some(tx),
        Some(DeviceId("headset".into())),
    )
    .unwrap();
    assert_eq!(opens.try_recv().unwrap(), "out:headset");
    assert!(speaker.is_playing());
    drop(speaker);
    assert!(
        events(&mut ev).is_empty(),
        "the saved output opened: nothing to say"
    );

    let (tx, mut ev) = tokio::sync::mpsc::unbounded_channel();
    let speaker = Speaker::open_waiting(
        Arc::new(host.clone()),
        Apm::default(),
        Some(tx),
        Some(DeviceId("gone".into())),
    )
    .unwrap();
    assert_eq!(
        opens.try_recv().ok().as_deref(),
        Some("out:speakers"),
        "at once, not on the retry"
    );
    assert!(speaker.is_playing());
    drop(speaker);
    assert_eq!(
        events(&mut ev),
        vec![MediaEvent::SpeakerNotOpened],
        "a speaker that never opened was not disconnected"
    );
}

/// Task 6: a pick during the call moves the call's speaker to it, and the echo canceller's reference follows (the
/// render latency it reads is the new device's). A pick that cannot be opened gives way to System default with one
/// notice; the switch itself does not fail.
#[test]
fn a_call_speaker_switch_moves_playout_and_the_echo_reference() {
    let host = Fake::new();
    host.set_latency(20, 15);
    host.set_device_latency("headset", 40);
    let opens = host.opens();
    let apm = Apm::default();
    let (tx, mut ev) = tokio::sync::mpsc::unbounded_channel();
    let speaker =
        Speaker::open_waiting(Arc::new(host.clone()), apm.clone(), Some(tx), None).unwrap();
    let mut mic =
        Mic::open_with(config(&host, apm.clone(), embedded()), None, NoiseMode::Off).unwrap();
    let mut frames = mic.take_frames().unwrap();
    // The delay the APM applied to one microphone frame, once that frame is out: the speaker gives the APM its
    // device's latency when the device opens, before the open (or the switch) returns, so no wait is needed.
    let mut delay_after_a_frame = || {
        host.push(&vec![0i16; FRAME_SAMPLES]);
        frames.blocking_recv().expect("the frame is processed");
        apm.applied_delay_ms()
    };
    assert_eq!(delay_after_a_frame(), Some(35));
    let mut first = vec![opens.try_recv().unwrap(), opens.try_recv().unwrap()];
    first.sort();
    assert_eq!(first, vec!["in:builtin", "out:speakers"]);

    speaker.switch(Some(DeviceId("headset".into()))).unwrap();
    assert_eq!(opens.try_recv().unwrap(), "out:headset");
    assert_eq!(host.playing_on().as_deref(), Some("headset"));
    speaker.sink().push("a", &[3000; 480]);
    assert!(host.pull(480).contains(&3000), "the call plays on the pick");
    assert_eq!(
        delay_after_a_frame(),
        Some(60),
        "the reference is the pick's"
    );

    speaker
        .switch(Some(DeviceId("gone".into())))
        .expect("a pick that cannot open gives way to the default");
    assert_eq!(opens.try_recv().unwrap(), "out:speakers");
    assert!(speaker.is_playing());
    assert_eq!(delay_after_a_frame(), Some(35));
    assert_eq!(events(&mut ev), vec![MediaEvent::SpeakerNotOpened]);
}

#[test]
fn watch_reports_the_list_and_its_changes() {
    let host = Fake::new();
    let rx = watch_host(Arc::new(host.clone()), Duration::from_millis(20));
    let first = rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(first.inputs.len(), 2);
    assert_eq!(first.default_input.unwrap().id, "builtin");
    host.unplug("usb");
    let next = rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(next.inputs.len(), 1);
}

#[test]
fn the_system_host_lists_without_opening() {
    // A headless runner has no devices; the listing must still answer.
    let _ = dilla_media::devices::inputs().unwrap();
    let _ = dilla_media::devices::outputs().unwrap();
    let _ = dilla_media::devices::default_input();
    let _ = dilla_media::devices::default_output();
}

/// Settings' meter rests on the gate's own automatic line before any room was measured (dilla-client keeps a copy of the
/// constant: it does not link the media).
#[test]
fn the_meter_s_resting_line_is_the_gate_s() {
    assert_eq!(
        dilla_client::state::voice_prefs::AUTO_START_DB,
        dilla_media::gate::AUTO_START_DB
    );
}

/// gpui13 Task 7: every frame of a device microphone carries RNNoise's voice probability, taken where its noise mode
/// needs it: of the processed frame for Off and Standard (rnnoise-worklet.ts), of the frame ahead of DeepFilterNet3 for
/// Enhanced (deepfilter-worker.ts, lookahead-gate.ts). Silence is not a voice.
#[test]
fn device_frames_carry_their_voice_probability() {
    let _cpu = CPU_HEAVY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let host = Fake::new();
    for mode in [NoiseMode::Off, NoiseMode::Standard, NoiseMode::Enhanced] {
        let mut mic =
            Mic::open_with(config(&host, Apm::default(), embedded()), None, mode).unwrap();
        assert_eq!(mic.mode(), mode);
        let mut rx = mic.take_frames().unwrap();
        host.push(&[0; FRAME_SAMPLES]);
        let deadline = Instant::now() + Duration::from_secs(30);
        let frame = loop {
            match rx.try_recv() {
                Ok(f) => break f,
                Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(2)),
                Err(e) => panic!("no frame from {mode:?}: {e}"),
            }
        };
        assert_eq!(frame.samples.len(), FRAME_SAMPLES);
        // And its level for the level gate, taken ahead of the suppressor and gain control: silence reads as silence.
        assert!(
            frame.level_db.is_some_and(|db| db <= -90.0),
            "{mode:?}: the level of silence is {:?}",
            frame.level_db
        );
        match (mode, frame.voice) {
            (NoiseMode::Enhanced, Voice::Ahead(p))
            | (NoiseMode::Off | NoiseMode::Standard, Voice::Frame(p)) => {
                assert!(p < 0.3, "{mode:?}: silence heard as a voice ({p})");
            }
            (mode, voice) => panic!("{mode:?} gave {voice:?}"),
        }
    }
}
