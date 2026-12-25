//! The microphone's way to the call after a stall and over a mute: what is late is dropped, and what was captured while
//! muted is never sent, wherever it waited when the mute ended. A fake host and clock, the real capture worker, feeder
//! and audio source; what is sent is read from the published track's own source.

use super::*;
use crate::capture::Mic as Capture;
use crate::devices::{DeviceList, InputSink, OnLost, OutputSource, Running};

/// What is said while muted, and after it: told apart by their level.
const MUTED: f32 = 12_000.0;
const OPEN: f32 = 3_000.0;
/// Over every sample said after the mute.
const HEARD: i16 = 6_000;
const NO_FLAGS: ApmFlags = ApmFlags {
    echo: false,
    agc: false,
};

/// A microphone whose samples and clock the test gives. While `held` is locked the capture worker waits before it looks
/// at its ring (it reads the stream's latency first).
struct Desk {
    clock: Mutex<Instant>,
    sink: Mutex<Option<InputSink>>,
    held: Arc<Mutex<()>>,
    latency: u32,
}

struct Open(Arc<Mutex<()>>, u32);

impl Running for Open {
    fn latency_ms(&self) -> u32 {
        drop(self.0.lock().unwrap());
        self.1
    }
}

impl AudioHost for Desk {
    fn list(&self) -> DeviceList {
        DeviceList::default()
    }

    fn open_input(
        &self,
        _: Option<&DeviceId>,
        sink: InputSink,
        _: OnLost,
    ) -> Result<Box<dyn Running>, MediaError> {
        *self.sink.lock().unwrap() = Some(sink);
        Ok(Box::new(Open(self.held.clone(), self.latency)))
    }

    fn open_output(
        &self,
        _: Option<&DeviceId>,
        _: OutputSource,
        _: OnLost,
    ) -> Result<Box<dyn Running>, MediaError> {
        unreachable!("only a microphone is opened")
    }

    fn now(&self) -> Instant {
        *self.clock.lock().unwrap()
    }
}

impl Desk {
    fn new(latency: u32) -> Arc<Self> {
        Arc::new(Self {
            clock: Mutex::new(Instant::now()),
            sink: Mutex::default(),
            held: Arc::default(),
            latency,
        })
    }

    fn mic(self: &Arc<Self>) -> (Capture, mpsc::Receiver<MicFrame>) {
        let config = CaptureConfig {
            host: self.clone(),
            flags: NO_FLAGS,
            ..CaptureConfig::default()
        };
        let mut mic = Capture::open_with(config, None, NoiseMode::Off).expect("the fake opens");
        let frames = mic.take_frames().unwrap();
        (mic, frames)
    }

    fn pass(&self, ms: u64) {
        *self.clock.lock().unwrap() += Duration::from_millis(ms);
    }

    /// The server hands `n` samples of a tone at `peak` over, in 10 ms fragments at most.
    fn hand_over(&self, peak: f32, n: usize) {
        let tone: Vec<i16> = (0..n)
            .map(|i| ((i as f32 * std::f32::consts::TAU / 48.0).sin() * peak) as i16)
            .collect();
        let mut sink = self.sink.lock().unwrap();
        tone.chunks(FRAME_SAMPLES).for_each(sink.as_mut().unwrap());
    }

    /// `frames` of 10 ms of the tone as they are captured, at real time's pace.
    fn say(&self, peak: f32, frames: usize) {
        for _ in 0..frames {
            std::thread::sleep(Duration::from_millis(10));
            self.pass(10);
            self.hand_over(peak, FRAME_SAMPLES);
        }
    }
}

/// What a source sent, by when it did.
type Heard = Vec<(Instant, Vec<i16>)>;

/// The call's end of the microphone: the feeder into a source as a call has it, and everything that source sends.
struct Sent {
    rt: tokio::runtime::Runtime,
    feed: JoinHandle<()>,
    heard: Arc<Mutex<Heard>>,
    // Lives as long as its stream.
    _track: LocalAudioTrack,
}

impl Sent {
    fn new(frames: mpsc::Receiver<MicFrame>, mute: Arc<Mute>) -> Self {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let _in = rt.enter();
        let source = native_source();
        let track = LocalAudioTrack::create_audio_track(
            "microphone",
            RtcAudioSource::Native(source.clone()),
        );
        let heard: Arc<Mutex<Heard>> = Arc::default();
        let into = heard.clone();
        let mut stream = NativeAudioStream::new(track.rtc_track(), RATE as i32, 1);
        rt.spawn(async move {
            while let Some(f) = stream.next().await {
                into.lock().unwrap().push((Instant::now(), f.data.to_vec()));
            }
        });
        let (_tx, input) = watch::channel(InputConfig::OPEN);
        let feeder = Feeder::new(
            NoiseProcessor::new(NoiseMode::Off).unwrap(),
            None,
            input,
            Arc::default(),
        );
        let tap = (mute, watch::Sender::new(0.0), watch::Sender::new(false));
        let feed = rt.spawn(feed_pcm(frames, feeder, source, tap));
        drop(_in);
        Self {
            rt,
            feed,
            heard,
            _track: track,
        }
    }

    /// Everything that was sent, once the microphone is gone and the source has played out.
    fn all(self, mic: Capture) -> Vec<i16> {
        drop(mic);
        self.rt.block_on(self.feed).unwrap();
        std::thread::sleep(Duration::from_millis(400));
        let heard = std::mem::take(&mut *self.heard.lock().unwrap());
        heard.into_iter().flat_map(|(_, s)| s).collect()
    }
}

/// Nothing said while muted is in `sent`, and what was said afterwards is.
fn only_the_open_part(place: &str, sent: &[i16]) {
    let peak = sent.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
    let of_muted = sent
        .iter()
        .filter(|s| s.unsigned_abs() > HEARD as u16)
        .count();
    assert_eq!(
        of_muted, 0,
        "{place}: said while muted and sent (peak {peak})"
    );
    assert!(
        peak > 2_000,
        "{place}: nothing said after the mute was sent"
    );
}

fn waiting(frames: &mpsc::Receiver<MicFrame>, n: usize) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while frames.len() < n {
        assert!(Instant::now() < deadline, "{} of {n} frames", frames.len());
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// What was captured while muted and still waits when the mute ends is not sent, wherever it waits. A push-to-talk key, a
/// deafen and a moderator's mute are this same switch (`Call::set_muted`).
#[test]
fn nothing_captured_while_muted_is_sent_after_the_unmute() {
    // In the frame queue: the feeder has taken none of 100 ms.
    let (desk, mute) = (Desk::new(10), Arc::new(Mute::new(true)));
    let (mic, frames) = desk.mic();
    desk.say(MUTED, 10);
    waiting(&frames, 10);
    mute.set(false, desk.now());
    let sent = Sent::new(frames, mute);
    desk.say(OPEN, 30);
    only_the_open_part("the frame queue", &sent.all(mic));

    // In the worker's partial frame: half a frame, which the first samples after the unmute complete.
    let (desk, mute) = (Desk::new(0), Arc::new(Mute::new(true)));
    let (mic, frames) = desk.mic();
    desk.say(MUTED, 10);
    desk.pass(5);
    desk.hand_over(MUTED, FRAME_SAMPLES / 2);
    waiting(&frames, 10);
    std::thread::sleep(Duration::from_millis(50));
    mute.set(false, desk.now());
    let sent = Sent::new(frames, mute);
    desk.say(OPEN, 30);
    only_the_open_part("the partial frame", &sent.all(mic));

    // In the ring: the worker is held.
    let (desk, mute) = (Desk::new(10), Arc::new(Mute::new(true)));
    let (mic, frames) = desk.mic();
    let sent = Sent::new(frames, mute.clone());
    desk.say(MUTED, 10);
    let held = desk.held.lock().unwrap();
    desk.say(MUTED, 10);
    mute.set(false, desk.now());
    desk.say(OPEN, 5);
    drop(held);
    desk.say(OPEN, 30);
    only_the_open_part("the ring", &sent.all(mic));

    // In the sound server, which hands it over after the unmute: 150 ms (under the backlog's bound), 1 s, 12 s.
    for stall_ms in [150usize, 1_000, 12_000] {
        let (desk, mute) = (Desk::new(10), Arc::new(Mute::new(true)));
        let (mic, frames) = desk.mic();
        let sent = Sent::new(frames, mute.clone());
        desk.say(MUTED, 20);
        desk.pass(stall_ms as u64);
        mute.set(false, desk.now());
        desk.hand_over(MUTED, stall_ms * 48);
        desk.say(OPEN, 40);
        only_the_open_part(&format!("the server, {stall_ms} ms"), &sent.all(mic));
    }
}

/// An unmute costs what the device's own latency hides anyway and the margin, never a syllable: with blocks of 10 ms,
/// 21 ms and 43 ms, every frame whose samples were all captured later than that after it is sent, and speech without a
/// mute loses nothing.
#[test]
fn steady_speech_is_sent_whole_and_soon_after_an_unmute() {
    for (block, latency) in [(480, 13), (1024, 34), (2048, 76)] {
        let desk = Desk::new(latency);
        let (_mic, mut frames) = desk.mic();
        let never = Mute::new(false);
        never.set(false, desk.now());
        let mute = Mute::new(true);
        let mut ended = None;
        let (mut given, mut got, mut dropped) = (0usize, 0usize, 0usize);
        for n in 0..100 {
            if n == 50 {
                mute.set(false, desk.now());
                ended = Some(got);
            }
            // The clock in whole blocks, without drift.
            let before = given * 1_000_000 / 48;
            given += block;
            let after = given * 1_000_000 / 48;
            *desk.clock.lock().unwrap() += Duration::from_nanos((after - before) as u64);
            desk.hand_over(OPEN, block);
            waiting(&frames, given / FRAME_SAMPLES - got);
            while let Ok(f) = frames.try_recv() {
                got += 1;
                assert!(!f.skipped);
                assert!(!never.covers(f.captured), "block {block}: never muted");
                if ended.is_some() && mute.covers(f.captured) {
                    dropped += 1;
                }
            }
        }
        println!("block {block}: {dropped} frames silent after the unmute");
        // The latency (captured before the unmute, whatever the block), the margin, a frame's own length, rounding.
        assert!(dropped <= latency as usize / 10 + 2 + 1 + 1, "{dropped}");
    }
}

fn numbered(n: usize, captured: Option<Instant>) -> MicFrame {
    MicFrame {
        captured,
        ..vec![n as i16; FRAME_SAMPLES].into()
    }
}

/// A feeder that finds more than 200 ms waiting goes on with the newest 20 ms and says so (the source then forgets what
/// it holds); a block of PipeWire's longest quantum is taken whole, and so are a PCM microphone's frames.
#[test]
fn the_feeder_goes_on_with_the_newest_frames_after_a_stall() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    rt.block_on(async {
        let (tx, mut rx) = mpsc::channel(100);
        let mut backlog = Backlog::default();
        let at = Some(Instant::now());
        for n in 0..100 {
            tx.try_send(numbered(n, at)).unwrap();
        }
        let mut took = Vec::new();
        for _ in 0..2 {
            let f = next_frame(&mut rx, &mut backlog).await.unwrap();
            took.push((f.samples[0], f.skipped));
        }
        assert_eq!(took, [(98, true), (99, false)]);
        for n in 0..18 {
            tx.try_send(numbered(n, at)).unwrap();
        }
        for n in 0..18 {
            let f = next_frame(&mut rx, &mut backlog).await.unwrap();
            assert_eq!((f.samples[0], f.skipped), (n, false));
        }
        for n in 0..100 {
            tx.try_send(numbered(n, None)).unwrap();
        }
        for n in 0..100 {
            let f = next_frame(&mut rx, &mut backlog).await.unwrap();
            assert_eq!((f.samples[0], f.skipped), (n, false), "a PCM microphone");
        }
    });
}

/// Where in the private server's sweep (1000 Hz, 50 Hz more each second) `samples` are, in seconds, at their middle.
/// `None`: silence, or a cut in it.
#[cfg(target_os = "linux")]
fn sweep_at(samples: &[i16]) -> Option<f64> {
    let ups: Vec<f64> = samples
        .windows(2)
        .enumerate()
        .filter(|(_, w)| w[0] < 0 && w[1] >= 0)
        .map(|(i, w)| i as f64 + f64::from(-w[0]) / f64::from(w[1] - w[0]))
        .collect();
    let (first, last) = (ups.first()?, ups.last()?);
    let period = (last - first) / (ups.len() - 1) as f64;
    let whole = ups.len() > 20 && ups.windows(2).all(|w| (w[1] - w[0] - period).abs() < 1.0);
    let middle = (first + last) / 2.0 - samples.len() as f64 / 2.0;
    whole.then(|| (f64::from(RATE) / period - 1000.0) / 50.0 - middle / f64::from(RATE))
}

/// How late the call's audio is around a 1 s stop of this whole process, on a private PipeWire: 2 s after it, no later
/// than before it plus one block (the graph's, or a frame's 10 ms when that is longer) and 5 ms for the reading. Prints the figures, and how much earlier than the server's own latency says the
/// frames are taken to be captured (what an unmute costs beyond the latency itself).
#[cfg(target_os = "linux")]
#[test]
#[ignore = "needs a private PipeWire with a forced quantum: run it by hand with scripts/private-pipewire-burst.sh"]
fn a_stall_leaves_no_delay_in_the_call() {
    let source = std::env::var("DILLA_TEST_SWEEP_SOURCE").expect("the private server's sweep");
    let block_ms: f64 = std::env::var("DILLA_TEST_QUANTUM")
        .expect("its quantum")
        .parse::<f64>()
        .unwrap()
        / 48.0;
    let open = || {
        let config = CaptureConfig {
            flags: NO_FLAGS,
            ..CaptureConfig::default()
        };
        let id = DeviceId(format!("pulseaudio:{source}"));
        let mut mic = Capture::open_with(config, Some(id), NoiseMode::Off).expect("it opens");
        let frames = mic.take_frames().unwrap();
        (mic, frames)
    };
    let (mic, frames) = open();
    let sent = Sent::new(frames, Arc::new(Mute::new(false)));
    std::thread::sleep(Duration::from_secs(4));
    let stop = Instant::now();
    let script = format!(
        "kill -STOP {0}; sleep 1; kill -CONT {0}",
        std::process::id()
    );
    let mut stopper = std::process::Command::new("sh")
        .args(["-c", &script])
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_secs(5));
    stopper.wait().unwrap();
    let heard = std::mem::take(&mut *sent.heard.lock().unwrap());
    drop(mic);
    // Per 50 ms sent: when, and how far the sweep had come. Their difference is the delay, up to a constant.
    let late: Vec<(f64, f64)> = heard
        .windows(5)
        .filter_map(|w| {
            let samples: Vec<i16> = w.iter().flat_map(|(_, s)| s.iter().copied()).collect();
            let at = w[4].0.saturating_duration_since(stop).as_secs_f64()
                - stop.saturating_duration_since(w[4].0).as_secs_f64();
            Some((at, (at - sweep_at(&samples)?) * 1000.0))
        })
        .collect();
    let median = |from: f64, to: f64| {
        let mut v: Vec<f64> = late
            .iter()
            .filter(|(at, _)| (from..to).contains(at))
            .map(|(_, ms)| *ms)
            .collect();
        assert!(v.len() > 20, "{} readings from {from} s", v.len());
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let before = median(-2.0, 0.0);
    for (from, to) in [(1.0, 1.5), (1.5, 2.0), (2.0, 3.0), (3.0, 4.0)] {
        println!(
            "{from} to {to} s after the stop began (it lasts 1 s): {:+.1} ms against before it",
            median(from, to) - before
        );
    }
    let after = median(3.0, 4.0) - before;

    let (_mic, mut frames) = open();
    std::thread::sleep(Duration::from_secs(1));
    while frames.try_recv().is_ok() {}
    let mut ages = Vec::new();
    let end = Instant::now() + Duration::from_secs(3);
    while Instant::now() < end {
        match frames.try_recv() {
            Ok(f) => ages.push(f.captured.unwrap().elapsed().as_millis()),
            Err(_) => std::thread::sleep(Duration::from_micros(500)),
        }
    }
    ages.sort_unstable();
    println!(
        "a frame counts as captured {} to {} ms before it comes (median {})",
        ages[0],
        ages[ages.len() - 1],
        ages[ages.len() / 2]
    );
    assert!(
        after <= block_ms.max(10.0) + 5.0,
        "{after} ms later than before the stall"
    );
}
