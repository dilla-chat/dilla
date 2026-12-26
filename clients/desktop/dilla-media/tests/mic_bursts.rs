//! A microphone whose sound server delivers in bursts (a PipeWire "Pro Audio" node at quantum 2048: 42.7 ms at a time).
//!
//! CI runs the tests of the capture chain and the echo canceller, which use no clock and no sound server. The ignored
//! ones are run by hand, and scripts/check-ci-workflow.mjs lists this file so: the loopback of Settings' microphone test
//! runs in real time, and the `server` tests open streams on a sound server whose graph runs in long blocks.
//! scripts/private-pipewire-burst.sh starts that server for one command, apart from the desktop's own:
//! `scripts/private-pipewire-burst.sh 2048 <mic_bursts test binary> --ignored --nocapture --test-threads=1 server::`.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use dilla_media::MediaError;
use dilla_media::apm::{Apm, ApmFlags};
use dilla_media::capture::{CaptureConfig, Mic};
use dilla_media::devices::{
    AudioHost, DeviceId, DeviceList, InputSink, OnLost, OutputSource, Running, TimedInputSink,
};
use dilla_media::gate::{InputConfig, InputStage};
use dilla_media::noise::{FRAME_SAMPLES, NoiseMode};
use dilla_media::playout::Speaker;

const RATE: usize = 48_000;
const QUANTUM: usize = 2048;

/// How the device hands its samples over: `period` captured, the newest `kept` of them delivered in `chunk`s.
#[derive(Clone, Copy, Debug)]
struct Cadence {
    period: usize,
    kept: usize,
    chunk: usize,
}

const STEADY: Cadence = Cadence {
    period: 480,
    kept: 480,
    chunk: 480,
};
const ONE_BLOCK: Cadence = Cadence {
    period: QUANTUM,
    kept: QUANTUM,
    chunk: QUANTUM,
};
const BACK_TO_BACK: Cadence = Cadence {
    period: QUANTUM,
    kept: QUANTUM,
    chunk: 480,
};
/// What pipewire-pulse leaves of each 2048 when the stream's `maxlength` is under it (the control).
const OVERRUN: Cadence = Cadence {
    period: QUANTUM,
    kept: 480,
    chunk: 480,
};

/// A paced fake: the input plays `signal` once in `cadence`; the output pulls `out_period` at a time and records it.
struct Paced {
    signal: Arc<Vec<i16>>,
    cadence: Cadence,
    out_period: usize,
    played: Arc<Mutex<Vec<i16>>>,
}

struct Thread(Arc<AtomicBool>, Option<JoinHandle<()>>);

impl Running for Thread {}

impl Drop for Thread {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
        if let Some(t) = self.1.take() {
            let _ = t.join();
        }
    }
}

fn paced(period: usize, mut tick: impl FnMut(usize) -> bool + Send + 'static) -> Box<dyn Running> {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let t = std::thread::spawn(move || {
        let start = Instant::now();
        let mut n = 0;
        while !flag.load(Ordering::Acquire) {
            n += 1;
            let due = start + Duration::from_secs_f64((n * period) as f64 / RATE as f64);
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
            if !tick(n - 1) {
                break;
            }
        }
    });
    Box::new(Thread(stop, Some(t)))
}

impl AudioHost for Paced {
    fn list(&self) -> DeviceList {
        DeviceList::default()
    }

    fn open_input(
        &self,
        _: Option<&DeviceId>,
        mut sink: InputSink,
        _: OnLost,
    ) -> Result<Box<dyn Running>, MediaError> {
        let (signal, c) = (self.signal.clone(), self.cadence);
        Ok(paced(c.period, move |n| {
            let Some(block) = signal.get(n * c.period..(n + 1) * c.period) else {
                return false;
            };
            block[c.period - c.kept..]
                .chunks(c.chunk)
                .for_each(&mut sink);
            true
        }))
    }

    fn open_output(
        &self,
        _: Option<&DeviceId>,
        mut source: OutputSource,
        _: OnLost,
    ) -> Result<Box<dyn Running>, MediaError> {
        let (played, period) = (self.played.clone(), self.out_period);
        Ok(paced(period, move |_| {
            let mut out = vec![0i16; period];
            out.chunks_mut(480).for_each(&mut source);
            played.lock().unwrap().extend(out);
            true
        }))
    }
}

/// tests/data/speech.wav over and over, `secs` long.
fn speech(secs: usize) -> Vec<i16> {
    let wav = include_bytes!("data/speech.wav");
    let at = wav
        .windows(4)
        .position(|w| w == b"data")
        .expect("a data chunk")
        + 8;
    let pcm: Vec<i16> = wav[at..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes(*b))
        .collect();
    pcm.iter().copied().cycle().take(secs * RATE).collect()
}

fn sine(secs: usize) -> Vec<i16> {
    let step = std::f64::consts::TAU * 440.0 / RATE as f64;
    (0..secs * RATE)
        .map(|i| ((i as f64 * step).sin() * 6000.0) as i16)
        .collect()
}

/// Hands `signal` over in `cadence` with no clock: the next period follows once the test has taken every whole frame of
/// the ones before it (`taken`, in samples), so no machine is too slow for it and nothing is ever dropped.
struct Lockstep {
    signal: Arc<Vec<i16>>,
    cadence: Cadence,
    taken: Arc<AtomicUsize>,
}

impl AudioHost for Lockstep {
    fn list(&self) -> DeviceList {
        DeviceList::default()
    }

    fn open_input(
        &self,
        _: Option<&DeviceId>,
        mut sink: InputSink,
        _: OnLost,
    ) -> Result<Box<dyn Running>, MediaError> {
        let (signal, c, taken) = (self.signal.clone(), self.cadence, self.taken.clone());
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let t = std::thread::spawn(move || {
            let mut given = 0;
            for block in signal.chunks_exact(c.period) {
                while taken.load(Ordering::Acquire) < given / FRAME_SAMPLES * FRAME_SAMPLES {
                    if flag.load(Ordering::Acquire) {
                        return;
                    }
                    std::thread::sleep(Duration::from_micros(200));
                }
                block.chunks(c.chunk).for_each(&mut sink);
                given += block.len();
            }
        });
        Ok(Box::new(Thread(stop, Some(t))))
    }

    fn open_output(
        &self,
        _: Option<&DeviceId>,
        _: OutputSource,
        _: OnLost,
    ) -> Result<Box<dyn Running>, MediaError> {
        unreachable!("only a microphone is opened")
    }
}

/// What the microphone's chain (echo cancellation, gain control, suppressor) gives of `signal` in `cadence`.
fn captured(
    signal: &Arc<Vec<i16>>,
    cadence: Cadence,
    mode: NoiseMode,
    flags: ApmFlags,
) -> Vec<i16> {
    let taken = Arc::new(AtomicUsize::new(0));
    let host = Arc::new(Lockstep {
        signal: signal.clone(),
        cadence,
        taken: taken.clone(),
    });
    let config = CaptureConfig {
        host,
        flags,
        ..CaptureConfig::default()
    };
    let mut mic = Mic::open_with(config, None, mode).expect("the fake opens");
    let mut frames = mic.take_frames().unwrap();
    let want = signal.len() / cadence.period * cadence.period / FRAME_SAMPLES * FRAME_SAMPLES;
    // The deadline only bounds a failure: a frame that never comes.
    let deadline = Instant::now() + Duration::from_secs(120);
    let mut out = Vec::new();
    while out.len() < want {
        match frames.try_recv() {
            Ok(f) => {
                out.extend(f.samples);
                taken.store(out.len(), Ordering::Release);
            }
            Err(_) => {
                assert!(
                    Instant::now() < deadline,
                    "{cadence:?}: {} of {want} samples came",
                    out.len()
                );
                std::thread::sleep(Duration::from_micros(200));
            }
        }
    }
    out
}

/// Bursts pass the whole chain untouched: the output is sample for sample the steady one's, with every stage on and
/// with none. So no stage, ring or channel breaks on them.
#[test]
fn the_capture_chain_gives_the_same_in_bursts_as_steadily() {
    let signal = Arc::new(speech(4));
    let on = ApmFlags::default();
    let off = ApmFlags {
        echo: false,
        agc: false,
    };
    for (mode, flags) in [(NoiseMode::Standard, on), (NoiseMode::Off, off)] {
        let steady = captured(&signal, STEADY, mode, flags);
        assert_eq!(steady.len(), signal.len(), "{mode:?}: whole frames in");
        let longer = |period, chunk| Cadence {
            period,
            kept: period,
            chunk,
        };
        for (name, cadence) in [
            ("one block", ONE_BLOCK),
            ("back to back", BACK_TO_BACK),
            ("4096 in one block", longer(4096, 4096)),
            ("4096 back to back", longer(4096, 480)),
            ("PipeWire's longest in one block", longer(8192, 8192)),
            ("PipeWire's longest back to back", longer(8192, 480)),
        ] {
            let got = captured(&signal, cadence, mode, flags);
            assert!(
                steady.len() - got.len() < cadence.period + FRAME_SAMPLES,
                "{mode:?}, {name}: samples are missing"
            );
            assert!(
                got[..] == steady[..got.len()],
                "{mode:?}, {name}: the output differs from the steady one's"
            );
        }
    }
}

/// The frames are of now again right after a stall: of 1 s handed over at once only the newest 20 ms go through the
/// chain, and the steady audio after it follows without a gap. Judged by the samples themselves,
/// not by counting frames.
#[test]
fn a_stalls_backlog_is_dropped_to_its_newest_20_ms() {
    // A 1 kHz tone that grows by 5 a millisecond, so its level tells when a sample is from.
    let signal: Vec<i16> = (0..3 * RATE)
        .map(|i| {
            let ms = i as f64 / 48.0;
            ((ms * std::f64::consts::TAU).sin() * (1000.0 + 5.0 * ms)) as i16
        })
        .collect();
    let (give, given) = std::sync::mpsc::channel::<InputSink>();
    struct Hand(Mutex<std::sync::mpsc::Sender<InputSink>>);
    struct Open;
    impl Running for Open {}
    impl AudioHost for Hand {
        fn list(&self) -> DeviceList {
            DeviceList::default()
        }
        fn open_input(
            &self,
            _: Option<&DeviceId>,
            sink: InputSink,
            _: OnLost,
        ) -> Result<Box<dyn Running>, MediaError> {
            self.0.lock().unwrap().send(sink).unwrap();
            Ok(Box::new(Open))
        }
        fn open_output(
            &self,
            _: Option<&DeviceId>,
            _: OutputSource,
            _: OnLost,
        ) -> Result<Box<dyn Running>, MediaError> {
            unreachable!("only a microphone is opened")
        }
    }
    let flags = ApmFlags {
        echo: false,
        agc: false,
    };
    let config = CaptureConfig {
        host: Arc::new(Hand(Mutex::new(give))),
        flags,
        ..CaptureConfig::default()
    };
    let mut mic = Mic::open_with(config, None, NoiseMode::Off).expect("the fake opens");
    let mut frames = mic.take_frames().unwrap();
    let mut sink = given.recv().unwrap();
    let mut next = || {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            match frames.try_recv() {
                Ok(f) => break f,
                Err(_) => assert!(Instant::now() < deadline, "no frame came"),
            }
            std::thread::sleep(Duration::from_micros(200));
        }
    };
    // Half a frame waits as the worker's partial one, then a second comes at once.
    let (partial, burst) = (240, RATE);
    sink(&signal[..partial]);
    sink(&signal[partial..partial + burst]);
    let mut at = partial + burst - 2 * FRAME_SAMPLES;
    for n in 0..100 {
        if n >= 2 {
            sink(&signal[at..at + FRAME_SAMPLES]);
        }
        let f = next();
        assert_eq!(f.skipped, n == 0, "frame {n}");
        // Its loudest sample dates it, some 5 % low (the audio processing's gain): well inside the 200 ms that a queue may
        // hold, while the backlog's oldest is 1 s off. Frame 0 starts from the processing's silence and is not judged.
        let peak = f.samples.iter().max().unwrap();
        let ms = (f64::from(*peak) - 1000.0) / 5.0;
        let now = (at + FRAME_SAMPLES) as f64 / 48.0;
        assert!(
            n == 0 || (ms - now).abs() < 200.0,
            "frame {n} is of {ms:.0} ms, not {now:.0} ms"
        );
        at += FRAME_SAMPLES;
    }
}

/// A latency that can be none (over 2 s) is logged once per stream, by a fixed code.
#[test]
fn a_latency_out_of_range_is_logged_once_per_stream() {
    static LINES: Mutex<Vec<String>> = Mutex::new(Vec::new());
    struct Lines;
    impl log::Log for Lines {
        fn enabled(&self, _: &log::Metadata) -> bool {
            true
        }
        fn log(&self, record: &log::Record) {
            let line = record.args().to_string();
            if line.contains("capture_latency") {
                LINES.lock().unwrap().push(line);
            }
        }
        fn flush(&self) {}
    }
    struct Late(Mutex<Option<TimedInputSink>>);
    struct Open;
    impl Running for Open {}
    impl AudioHost for Late {
        fn list(&self) -> DeviceList {
            DeviceList::default()
        }
        fn open_input(
            &self,
            _: Option<&DeviceId>,
            _: InputSink,
            _: OnLost,
        ) -> Result<Box<dyn Running>, MediaError> {
            unreachable!("the capture worker asks for the samples' age")
        }
        fn open_input_timed(
            &self,
            _: Option<&DeviceId>,
            sink: TimedInputSink,
            _: OnLost,
        ) -> Result<Box<dyn Running>, MediaError> {
            *self.0.lock().unwrap() = Some(sink);
            Ok(Box::new(Open))
        }
        fn open_output(
            &self,
            _: Option<&DeviceId>,
            _: OutputSource,
            _: OnLost,
        ) -> Result<Box<dyn Running>, MediaError> {
            unreachable!("only a microphone is opened")
        }
    }
    log::set_logger(&Lines).expect("no other test here has a logger");
    log::set_max_level(log::LevelFilter::Trace);
    let host = Arc::new(Late(Mutex::default()));
    let config = CaptureConfig {
        host: host.clone(),
        ..CaptureConfig::default()
    };
    let mut mic = Mic::open_with(config, None, NoiseMode::Off).expect("the fake opens");
    let mut frames = mic.take_frames().unwrap();
    let mut deliver = |ms: u64| {
        for _ in 0..50 {
            let late = Some(Duration::from_millis(ms));
            (host.0.lock().unwrap().as_mut().unwrap())(&[0; FRAME_SAMPLES], late);
            let deadline = Instant::now() + Duration::from_secs(60);
            while frames.try_recv().is_err() {
                assert!(Instant::now() < deadline, "no frame came");
                std::thread::sleep(Duration::from_micros(200));
            }
        }
        LINES.lock().unwrap().clone()
    };
    let line = "dilla-media: capture_latency_out_of_range";
    assert!(deliver(2_000).is_empty(), "2 s can be");
    assert_eq!(deliver(3 * 3_600_000), [line], "50 deliveries");
    mic.switch(None, NoiseMode::Off).unwrap();
    assert_eq!(deliver(3 * 3_600_000), [line; 2], "a second stream");
}

fn energy(x: &[i16]) -> f64 {
    x.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>() / x.len().max(1) as f64
}

/// The echo canceller, with far-end speech playing steadily and the microphone handed over in bursts of 4 or 5 frames:
/// the echo is taken away and the near voice kept about as well as steadily. Without a clock, so it is exact.
#[test]
fn the_echo_canceller_holds_when_the_microphone_comes_in_bursts() {
    let secs = 12;
    let far: Vec<i16> = speech(secs);
    let near: Vec<i16> = speech(secs + 1)[RATE / 2..RATE / 2 + secs * RATE]
        .iter()
        .map(|s| s / 2)
        .collect();
    // The echo: the far end 60 ms later at a quarter.
    let echo = |i: usize| if i < 2880 { 0 } else { far[i - 2880] / 4 };
    // The near voice speaks in the last 4 s only.
    let voice_from = (secs - 4) * RATE;
    let mic: Vec<i16> = (0..far.len())
        .map(|i| echo(i) + if i >= voice_from { near[i] } else { 0 })
        .collect();
    let run = |period: usize| {
        let apm = Apm::default();
        apm.set_capture_latency_ms(10);
        apm.set_render_latency_ms(20);
        let mut out = Vec::new();
        for n in 0..far.len() / 480 {
            apm.process_render(&far[n * 480..(n + 1) * 480]).unwrap();
            // What the device has handed over by now, in whole frames.
            let have = (n + 1) * 480 / period * period / 480 * 480;
            while out.len() < have {
                let mut f = mic[out.len()..out.len() + 480].to_vec();
                apm.process_capture(&mut f).unwrap();
                out.extend(f);
            }
        }
        let settled = voice_from - 3 * RATE..voice_from;
        let erle = 10.0 * (energy(&mic[settled.clone()]) / energy(&out[settled]).max(1e-3)).log10();
        let kept =
            10.0 * (energy(&out[voice_from..]) / energy(&near[voice_from..out.len()])).log10();
        (erle, kept)
    };
    let (steady, bursts) = (run(480), run(QUANTUM));
    println!("echo removed dB / near level dB: steady {steady:.1?}, bursts {bursts:.1?}");
    assert!(
        bursts.0 > steady.0 - 6.0,
        "echo: {bursts:?} against {steady:?}"
    );
    assert!(
        (bursts.1 - steady.1).abs() < 3.0,
        "near voice: {bursts:?} against {steady:?}"
    );
}

/// Runs of 20 or more zeros in a played sine: the speaker ran dry.
fn gaps(played: &[i16]) -> usize {
    played.split(|s| *s != 0).filter(|z| z.len() >= 20).count()
}

/// Settings' microphone test plays each frame as it comes, with no buffer of its own (`mic_test.rs` `run`; this is that
/// loop). In bursts the speaker runs dry at first; what it did not play then stays queued, and from the second second
/// on it no longer does. In real time (22 s), so a loaded machine could fail it: not for CI.
#[test]
#[ignore = "runs in real time, which a loaded machine misses: run it by hand, no sound server needed"]
fn the_microphone_tests_loopback_settles_after_the_first_bursts() {
    for (cadence, out_period) in [
        (STEADY, 480),
        (BACK_TO_BACK, 480),
        (BACK_TO_BACK, QUANTUM),
        (OVERRUN, 480),
    ] {
        let host = Arc::new(Paced {
            signal: Arc::new(sine(5)),
            cadence,
            out_period,
            played: Arc::default(),
        });
        let apm = Apm::default();
        let flags = ApmFlags {
            echo: false,
            agc: false,
        };
        let config = CaptureConfig {
            host: host.clone(),
            apm: apm.clone(),
            flags,
            ..CaptureConfig::default()
        };
        let mut mic = Mic::open_with(config, None, NoiseMode::Off).expect("the fake opens");
        let speaker = Speaker::open_with(host.clone(), apm, None, None).expect("the fake opens");
        let mut frames = mic.take_frames().unwrap();
        let (sink, mut stage) = (speaker.sink(), InputStage::new(InputConfig::OPEN));
        let end = Instant::now() + Duration::from_millis(4500);
        while Instant::now() < end {
            match frames.try_recv() {
                Ok(mut f) => {
                    stage.process_samples(&mut f.samples, f.voice);
                    sink.push("mic-test", &f.samples);
                }
                Err(_) => std::thread::sleep(Duration::from_millis(2)),
            }
        }
        drop(speaker);
        let played = host.played.lock().unwrap();
        let (early, late) = (gaps(&played[..RATE]), gaps(&played[RATE..4 * RATE]));
        println!(
            "{cadence:?} out {out_period}: gaps in the first second {early}, in the next three {late}"
        );
        if cadence.kept == cadence.period {
            // A loaded machine may stall a pacing thread once or twice; a broken path gives 23 a second.
            assert!(late <= 3, "{cadence:?}: {late} gaps");
        } else {
            assert!(late > 60, "the control is as choppy as reported");
        }
    }
}

#[cfg(target_os = "linux")]
mod server {
    use super::*;

    /// The samples that came and their share of the wall time, and the jumps in the sine they carry (440 Hz).
    fn judge(name: &str, got: &[i16], took: Duration) -> (f64, usize) {
        let share = got.len() as f64 / (took.as_secs_f64() * RATE as f64);
        let k = 2.0 * (std::f64::consts::TAU * 440.0 / RATE as f64).cos();
        let peak = got.iter().map(|s| f64::from(*s).abs()).fold(0.0, f64::max);
        let (mut jumps, mut last) = (0, 0);
        for (i, w) in got.windows(3).enumerate() {
            let predicted = k * f64::from(w[1]) - f64::from(w[0]);
            if (f64::from(w[2]) - predicted).abs() > peak * 0.02 && (jumps == 0 || i > last + 4) {
                jumps += 1;
                last = i;
            }
        }
        println!(
            "{name}: {:.1} % of the audio arrived, {jumps} jumps in the sine, peak {peak}",
            share * 100.0
        );
        (share, jumps)
    }

    fn source() -> String {
        std::env::var("DILLA_TEST_BURST_SOURCE").expect("the private server's source name")
    }

    /// The app's own stream. A graph cycle longer than 40 ms was over the `maxlength` that pipewire-pulse granted cpal's
    /// request (4 fragments of 10 ms), and all but its newest 10 ms were skipped: 23.4 % arrived at quantum 2048. The
    /// vendored cpal leaves the maximum to the server (core/vendor/README.md, "cpal 0.18.2"). Measured at 256, 1024, 2048 and 4096.
    #[test]
    #[ignore = "needs a private PipeWire with a forced quantum: run it by hand with scripts/private-pipewire-burst.sh"]
    fn a_quantum_over_40_ms_loses_no_audio() {
        let host = dilla_media::devices::system();
        let got: Arc<Mutex<(Vec<i16>, Vec<usize>)>> = Arc::default();
        let into = got.clone();
        let stream = host
            .open_input(
                Some(&DeviceId(format!("pulseaudio:{}", source()))),
                Box::new(move |s| {
                    let mut g = into.lock().unwrap();
                    g.0.extend_from_slice(s);
                    g.1.push(s.len());
                }),
                Box::new(|| {}),
            )
            .expect("the source opens");
        std::thread::sleep(Duration::from_secs(1));
        *got.lock().unwrap() = Default::default();
        let start = Instant::now();
        let mut latency = Vec::new();
        while start.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(5));
            latency.push(stream.latency_ms());
        }
        let (samples, sizes) = std::mem::take(&mut *got.lock().unwrap());
        let took = start.elapsed();
        drop(stream);
        latency.sort_unstable();
        println!(
            "latency ms: least {}, median {}, most {}",
            latency[0],
            latency[latency.len() / 2],
            latency[latency.len() - 1]
        );
        println!(
            "{} callbacks of {:?} to {:?} samples",
            sizes.len(),
            sizes.iter().min(),
            sizes.iter().max()
        );
        let (share, jumps) = judge("the app's stream", &samples, took);
        assert!(share > 0.97, "{share}");
        assert!(jumps <= 1, "{jumps}");
        assert!(
            sizes.iter().all(|n| *n == FRAME_SAMPLES),
            "10 ms at a time: {sizes:?}"
        );
    }

    /// Why the vendored cpal leaves `max_length` open: against published cpal's request, on the same server and with the
    /// same client crate, only `max_length` differs, and only the capped one loses audio.
    #[test]
    #[ignore = "needs a private PipeWire at quantum 2048: run it by hand with scripts/private-pipewire-burst.sh"]
    fn an_open_maxlength_keeps_the_10_ms_fragments_and_loses_nothing() {
        use pulseaudio::protocol;
        let client = pulseaudio::Client::from_env(c"mic-bursts").expect("the private server");
        let run = |name: &str, max_length: u32, fragment_size: u32| {
            let got: Arc<Mutex<(Vec<i16>, Vec<usize>)>> = Arc::default();
            let into = got.clone();
            let params = protocol::RecordStreamParams {
                sample_spec: protocol::SampleSpec {
                    format: protocol::SampleFormat::S16Le,
                    channels: 1,
                    sample_rate: RATE as u32,
                },
                channel_map: protocol::ChannelMap::mono(),
                source_name: Some(std::ffi::CString::new(source()).unwrap()),
                buffer_attr: protocol::stream::BufferAttr {
                    max_length,
                    fragment_size,
                    ..Default::default()
                },
                flags: protocol::stream::StreamFlags {
                    adjust_latency: true,
                    ..Default::default()
                },
                ..Default::default()
            };
            let stream = futures::executor::block_on(client.create_record_stream(
                params,
                move |b: &[u8]| {
                    let mut g = into.lock().unwrap();
                    g.0.extend(b.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)));
                    g.1.push(b.len() / 2);
                },
            ))
            .expect("the source opens");
            let attr = stream.buffer_attr();
            println!(
                "{name}: granted maxlength {} fragsize {}",
                attr.max_length, attr.fragment_size
            );
            std::thread::sleep(Duration::from_secs(1));
            *got.lock().unwrap() = Default::default();
            let start = Instant::now();
            std::thread::sleep(Duration::from_secs(4));
            let (samples, sizes) = std::mem::take(&mut *got.lock().unwrap());
            let took = start.elapsed();
            futures::executor::block_on(stream.delete()).ok();
            println!(
                "{name}: {} callbacks of at most {:?} samples",
                sizes.len(),
                sizes.iter().max()
            );
            judge(name, &samples, took)
        };
        let capped = run("maxlength 10 ms", 960, 960);
        let open = run("maxlength open", u32::MAX, 960);
        assert!(
            capped.0 < 0.3,
            "the server does not lose audio here: is its quantum 2048?"
        );
        assert!(open.0 > 0.97 && open.1 <= 1, "{open:?}");
    }
}
