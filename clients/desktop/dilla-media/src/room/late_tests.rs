//! The microphone's way to the call after a stall and over a mute: what is late is dropped, and what was captured while
//! muted is never sent, wherever it waited when the mute ended. A fake host and clock, the real capture worker, feeder
//! and audio source; what is sent is read from the published track's own source.

use std::sync::RwLock;
use std::sync::atomic::AtomicU32;

use super::*;
use crate::capture::Mic as Capture;
use crate::devices::{DeviceList, InputSink, OnLost, OutputSource, Running, TimedInputSink};

/// What is said while muted, and after it: told apart by their level.
const MUTED: f32 = 12_000.0;
const OPEN: f32 = 3_000.0;
/// Over every sample said after the mute.
const HEARD: i16 = 6_000;
/// What the capture worker takes off a frame's time beyond all it knows (`CAPTURED_MARGIN`).
const MARGIN: Duration = Duration::from_millis(10);
const NO_FLAGS: ApmFlags = ApmFlags {
    echo: false,
    agc: false,
};

/// A microphone whose samples and clock the test gives. While `held` is taken for writing the capture worker waits before
/// it looks at its ring (it reads the stream's latency first), while `closed` is locked, nothing opens.
struct Desk {
    clock: Mutex<Instant>,
    sink: Mutex<Option<TimedInputSink>>,
    lost: Mutex<Option<OnLost>>,
    /// Streams opened so far.
    opened: AtomicU32,
    held: Arc<RwLock<()>>,
    /// How often the worker looked at its ring.
    looks: Arc<AtomicU32>,
    closed: Mutex<()>,
    /// What each delivery says of its age, and what the stream says when it is asked.
    latency: AtomicU32,
    reported: Arc<AtomicU32>,
    /// Told of each stream that closed.
    gone: std::sync::mpsc::Sender<()>,
    went: Mutex<std::sync::mpsc::Receiver<()>>,
}

struct Open {
    held: Arc<RwLock<()>>,
    looks: Arc<AtomicU32>,
    reported: Arc<AtomicU32>,
    gone: std::sync::mpsc::Sender<()>,
}

impl Drop for Open {
    fn drop(&mut self) {
        let _ = self.gone.send(());
    }
}

impl Running for Open {
    fn latency_ms(&self) -> u32 {
        drop(self.held.read().unwrap());
        self.looks.fetch_add(1, Ordering::SeqCst);
        self.reported.load(Ordering::SeqCst)
    }
}

impl AudioHost for Desk {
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
        on_lost: OnLost,
    ) -> Result<Box<dyn Running>, MediaError> {
        drop(self.closed.lock().unwrap());
        *self.sink.lock().unwrap() = Some(sink);
        *self.lost.lock().unwrap() = Some(on_lost);
        self.opened.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(Open {
            held: self.held.clone(),
            looks: self.looks.clone(),
            reported: self.reported.clone(),
            gone: self.gone.clone(),
        }))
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
        let (gone, went) = std::sync::mpsc::channel();
        Arc::new(Self {
            gone,
            went: Mutex::new(went),
            clock: Mutex::new(Instant::now()),
            sink: Mutex::default(),
            lost: Mutex::default(),
            opened: AtomicU32::new(0),
            held: Arc::default(),
            looks: Arc::default(),
            closed: Mutex::default(),
            latency: AtomicU32::new(latency),
            reported: Arc::new(AtomicU32::new(latency)),
        })
    }

    fn mic(self: &Arc<Self>) -> (Capture, mpsc::Receiver<MicFrame>) {
        self.mic_in(NoiseMode::Off)
    }

    fn mic_in(self: &Arc<Self>, mode: NoiseMode) -> (Capture, mpsc::Receiver<MicFrame>) {
        let config = CaptureConfig {
            host: self.clone(),
            flags: NO_FLAGS,
            ..CaptureConfig::default()
        };
        let mut mic = Capture::open_with(config, None, mode).expect("the fake opens");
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
        self.deliver(&tone);
    }

    fn deliver(&self, samples: &[i16]) {
        let latency = Duration::from_millis(self.latency.load(Ordering::SeqCst).into());
        let mut sink = self.sink.lock().unwrap();
        let sink = sink.as_mut().unwrap();
        for fragment in samples.chunks(FRAME_SAMPLES) {
            sink(fragment, Some(latency));
        }
    }

    /// Waits until the worker has taken all that was delivered so far, unless the test holds it: however busy the machine
    /// is, it falls behind only where a test says so. Its second look from here on comes after the drain of the first,
    /// which found the delivery.
    fn taken(&self) {
        let before = self.looks.load(Ordering::SeqCst);
        let deadline = Instant::now() + Duration::from_secs(60);
        while self.held.try_read().is_ok()
            && self.looks.load(Ordering::SeqCst).wrapping_sub(before) < 2
        {
            assert!(Instant::now() < deadline, "the worker does not look");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// 10 ms go by, `deliver` hands over what was captured in them, and the worker takes it: at real time's pace, or slower
    /// when the worker is.
    fn live(&self, deliver: impl FnOnce()) {
        let next = Instant::now() + Duration::from_millis(10);
        self.pass(10);
        deliver();
        self.taken();
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
    }

    /// `frames` of 10 ms of the tone as they are captured.
    fn say(&self, peak: f32, frames: usize) {
        for _ in 0..frames {
            self.live(|| self.hand_over(peak, FRAME_SAMPLES));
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
        self.rest()
    }

    fn rest(self) -> Vec<i16> {
        self.rt.block_on(self.feed).unwrap();
        std::thread::sleep(Duration::from_millis(400));
        // Every test says something quiet at the end: on a busy machine it may take longer to come out.
        let quiet = |s: &i16| (2_000..HEARD).contains(s);
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline
            && !self
                .heard
                .lock()
                .unwrap()
                .iter()
                .any(|(_, f)| f.iter().any(quiet))
        {
            std::thread::sleep(Duration::from_millis(10));
        }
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
    desk.taken();
    mute.set(false, desk.now());
    let sent = Sent::new(frames, mute);
    desk.say(OPEN, 30);
    only_the_open_part("the partial frame", &sent.all(mic));

    // In the ring: the worker is held.
    let (desk, mute) = (Desk::new(10), Arc::new(Mute::new(true)));
    let (mic, frames) = desk.mic();
    let sent = Sent::new(frames, mute.clone());
    desk.say(MUTED, 10);
    let held = desk.held.write().unwrap();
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

/// How many frames are silent after an unmute at the `unmuted`th delivery of steady speech in blocks of `block`, each saying
/// it is `said` ms late. Without a mute nothing is lost.
fn silent_after(block: usize, unmuted: usize, said: impl Fn(usize) -> u32) -> usize {
    let desk = Desk::new(said(0));
    let (_mic, mut frames) = desk.mic();
    let never = Mute::new(false);
    never.set(false, desk.now());
    let mute = Mute::new(true);
    let (mut given, mut got, mut silent) = (0usize, 0usize, 0usize);
    for n in 0..unmuted + 150 {
        if n == unmuted {
            mute.set(false, desk.now());
        }
        // The clock in whole blocks, without drift.
        let before = given * 1_000_000 / 48;
        given += block;
        let after = given * 1_000_000 / 48;
        *desk.clock.lock().unwrap() += Duration::from_nanos((after - before) as u64);
        desk.latency.store(said(n), Ordering::SeqCst);
        desk.hand_over(OPEN, block);
        waiting(&frames, given / FRAME_SAMPLES - got);
        while let Ok(f) = frames.try_recv() {
            got += 1;
            assert!(!f.skipped);
            assert!(!never.covers(f.captured), "block {block}: never muted");
            if n >= unmuted && mute.covers(f.captured) {
                silent += 1;
            }
        }
    }
    silent
}

/// An unmute costs what the device's own latency hides anyway, what the stages hold and the margin, never a syllable: with
/// blocks of 10 ms, 21 ms and 43 ms, every frame whose samples were all captured later than that after it is sent, and
/// speech without a mute loses nothing.
#[test]
fn steady_speech_is_sent_whole_and_soon_after_an_unmute() {
    for (block, latency) in [(480, 13), (1024, 34), (2048, 76)] {
        let silent = silent_after(block, 50, |_| latency);
        println!("block {block}: {silent} frames silent after the unmute");
        // The latency (captured before the unmute, whatever the block), what the audio processing holds (two frames), the
        // margin, a frame's own length, rounding.
        assert!(silent <= latency as usize / 10 + 2 + 1 + 1 + 1, "{silent}");
    }
}

/// A latency read far too high costs an unmute only while it is read: one of a second in full, one of hours (a driver
/// without a clock) the 200 ms that a host which does not say is taken to be late.
#[test]
fn a_latency_read_too_high_is_not_remembered() {
    let usual = silent_after(480, 100, |_| 13);
    let mut wrong = Vec::new();
    for (high, always) in [(1_000, usual + 99), (3 * 3_600_000, usual + 20)] {
        let at = |delivery| move |n| if n == delivery { high } else { 13 };
        for (place, silent, most) in [
            (
                "once, just before the unmute",
                silent_after(480, 100, at(99)),
                usual,
            ),
            // That delivery's frame, and the two the stages hold it for.
            (
                "once, 100 ms after it",
                silent_after(480, 100, at(110)),
                usual + 3,
            ),
            ("always", silent_after(480, 100, |_| high), always),
        ] {
            let said = format!("{high} ms {place}: {silent} frames silent, usually {usual}");
            println!("{said}");
            if silent > most {
                wrong.push(said);
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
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
        // Twenty are the limit.
        for n in 0..20 {
            tx.try_send(numbered(n, at)).unwrap();
        }
        for n in 0..20 {
            let f = next_frame(&mut rx, &mut backlog).await.unwrap();
            assert_eq!((f.samples[0], f.skipped), (n, false));
        }
        for n in 0..21 {
            tx.try_send(numbered(n, at)).unwrap();
        }
        let f = next_frame(&mut rx, &mut backlog).await.unwrap();
        assert_eq!((f.samples[0], f.skipped), (19, true), "one more than that");
        next_frame(&mut rx, &mut backlog).await.unwrap();
        for n in 0..100 {
            tx.try_send(numbered(n, None)).unwrap();
        }
        for n in 0..100 {
            let f = next_frame(&mut rx, &mut backlog).await.unwrap();
            assert_eq!((f.samples[0], f.skipped), (n, false), "a PCM microphone");
        }
    });
}

/// A voice that never pauses, loud while muted and quiet after: speech, which the suppressors let through.
struct Speaker {
    desk: Arc<Desk>,
    mute: Arc<Mute>,
    voice: Vec<i16>,
    at: usize,
}

const LOUD: f32 = 1.5;
/// Peaks under 4,000, so under [`HEARD`].
const QUIET: f32 = 0.25;

impl Speaker {
    /// `ms` of the voice, handed over at once.
    fn hand_over(&mut self, gain: f32, ms: usize) {
        let samples: Vec<i16> = (0..ms * 48)
            .map(|i| (f32::from(self.voice[(self.at + i) % self.voice.len()]) * gain) as i16)
            .collect();
        self.at += samples.len();
        self.desk.deliver(&samples);
    }

    /// `ms` of the voice as it is captured.
    fn say(&mut self, gain: f32, ms: usize) {
        let desk = self.desk.clone();
        for _ in 0..ms / 10 {
            desk.live(|| self.hand_over(gain, 10));
        }
    }

    fn set(&self, muted: bool) {
        self.mute.set(muted, self.desk.now());
    }

    /// Runs `during` between a request for a new stream and its opening.
    fn reopening(&mut self, ask: impl FnOnce(), during: impl FnOnce(&mut Self)) {
        let desk = self.desk.clone();
        let before = desk.opened.load(Ordering::SeqCst);
        let closed = desk.closed.lock().unwrap();
        ask();
        during(self);
        drop(closed);
        while desk.opened.load(Ordering::SeqCst) == before {
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn lose(&mut self, during: impl FnOnce(&mut Self)) {
        let lost = self.desk.lost.lock().unwrap().take().unwrap();
        self.reopening(lost, during);
    }
}

/// Runs `script` from a muted start in every noise mode, with a device `latency` ms late, and answers where something loud
/// was sent (or nothing at all).
fn never_sends_the_muted_part(
    place: &str,
    latency: u32,
    script: impl Fn(&mut Speaker, &Capture, NoiseMode),
) -> Vec<String> {
    let mut wrong = Vec::new();
    for mode in NoiseMode::ALL {
        let desk = Desk::new(latency);
        let mute = Arc::new(Mute::new(true));
        let (mic, frames) = desk.mic_in(mode);
        let sent = Sent::new(frames, mute.clone());
        let voice = super::gate_tests::speech_frames()[9..30].concat();
        let mut speaker = Speaker {
            desk,
            mute,
            voice,
            at: 0,
        };
        script(&mut speaker, &mic, mode);
        // Longer than the 200 ms that a new stream's first samples count as older.
        speaker.say(QUIET, 500);
        let sent = sent.all(mic);
        let peak = sent.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
        let loud = sent.iter().filter(|s| s.unsigned_abs() > HEARD as u16);
        let loud = loud.count();
        let said = format!("{place}, {mode:?}: {loud} muted samples sent (peak {peak})");
        println!("{said}");
        if loud > 0 || peak < 1_000 {
            wrong.push(said);
        }
    }
    wrong
}

/// The backlog of a stall is thrown away, but what the suppressor still holds is from before it.
#[test]
fn an_unmute_during_a_stall_sends_nothing_from_before_it() {
    let mut wrong = Vec::new();
    wrong.extend(never_sends_the_muted_part(
        "a server's stall of 1 s",
        10,
        |s, _, _| {
            s.say(LOUD, 200);
            s.desk.pass(500);
            s.set(false);
            s.desk.pass(500);
            s.hand_over(LOUD, 510);
            s.hand_over(QUIET, 490);
        },
    ));
    wrong.extend(never_sends_the_muted_part(
        "a server's stall of 150 ms",
        10,
        |s, _, _| {
            s.say(LOUD, 200);
            s.desk.pass(80);
            s.set(false);
            s.desk.pass(70);
            s.hand_over(LOUD, 90);
            s.hand_over(QUIET, 60);
        },
    ));
    wrong.extend(never_sends_the_muted_part(
        "the worker's stall",
        10,
        |s, _, _| {
            s.say(LOUD, 200);
            let desk = s.desk.clone();
            let held = desk.held.write().unwrap();
            s.say(LOUD, 100);
            s.set(false);
            s.say(LOUD, 10);
            s.say(QUIET, 300);
            drop(held);
        },
    ));
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A new stream: what the stages hold is the old one's, and its first block may be from before it opened.
#[test]
fn an_unmute_around_a_new_stream_sends_nothing_from_before_it() {
    let mut wrong = Vec::new();
    wrong.extend(never_sends_the_muted_part(
        "a loss, unmuted before the reopening",
        10,
        |s, _, _| {
            s.say(LOUD, 200);
            s.lose(|s| {
                s.desk.pass(30);
                s.set(false);
                s.desk.pass(100);
            });
        },
    ));
    wrong.extend(never_sends_the_muted_part(
        "a loss, the first block from before",
        40,
        |s, _, _| {
            s.say(LOUD, 200);
            s.lose(|s| {
                s.desk.pass(50);
                s.set(false);
                s.desk.pass(5);
            });
            s.say(LOUD, 40);
        },
    ));
    wrong.extend(never_sends_the_muted_part(
        "a loss and reopening while muted",
        40,
        |s, _, _| {
            s.say(LOUD, 200);
            s.lose(|s| s.desk.pass(50));
            s.say(LOUD, 100);
            s.set(false);
            s.say(LOUD, 40);
        },
    ));
    wrong.extend(never_sends_the_muted_part(
        "a switch, unmuted before it opens",
        40,
        |s, mic, mode| {
            s.say(LOUD, 200);
            let mut reply = None;
            s.reopening(
                || reply = Some(mic.request_switch(None, mode).unwrap()),
                |s| {
                    s.desk.pass(30);
                    s.set(false);
                    s.desk.pass(5);
                },
            );
            reply.unwrap().wait().unwrap();
            s.say(LOUD, 40);
        },
    ));
    wrong.extend(never_sends_the_muted_part(
        "a switch while muted",
        40,
        |s, mic, mode| {
            s.say(LOUD, 200);
            mic.switch(None, mode).unwrap();
            s.say(LOUD, 100);
            s.set(false);
            s.say(LOUD, 40);
        },
    ));
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A stream's first deliveries, which nothing prompt came before: they may all be late.
#[test]
fn a_streams_first_delivery_may_be_late() {
    let mut wrong = Vec::new();
    wrong.extend(never_sends_the_muted_part(
        "a first delivery of 150 ms",
        10,
        |s, _, _| {
            s.desk.pass(100);
            s.set(false);
            s.desk.pass(50);
            s.hand_over(LOUD, 110);
            s.hand_over(QUIET, 40);
        },
    ));
    wrong.extend(never_sends_the_muted_part(
        "a first delivery in parts",
        10,
        |s, _, _| {
            s.desk.pass(100);
            s.set(false);
            s.desk.pass(50);
            for _ in 0..11 {
                s.hand_over(LOUD, 10);
                // The worker takes each part before the next.
                s.desk.taken();
            }
            s.hand_over(QUIET, 40);
        },
    ));
    wrong.extend(never_sends_the_muted_part(
        "a first backlog of 300 ms in parts",
        10,
        |s, _, _| {
            s.desk.pass(60);
            s.set(false);
            s.desk.pass(240);
            for n in 0..30 {
                s.hand_over(if n < 7 { LOUD } else { QUIET }, 10);
                s.desk.taken();
            }
        },
    ));
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Two long stalls, and only a part of the backlog between them: that part is no measure of what is prompt.
#[test]
fn a_part_of_a_backlog_is_not_taken_for_prompt() {
    let wrong = never_sends_the_muted_part("two stalls of 6 s", 10, |s, _, _| {
        s.say(LOUD, 200);
        s.desk.pass(3_000);
        s.set(false);
        s.desk.pass(3_000);
        s.hand_over(LOUD, 20);
        s.desk.taken();
        s.desk.pass(6_000);
        s.hand_over(LOUD, 100);
        s.desk.taken();
        s.hand_over(LOUD, 2_890);
        s.hand_over(QUIET, 8_990);
        s.desk.taken();
    });
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// How old a sample is, is what its own delivery says, not what the stream says when the worker comes to look.
#[test]
fn a_changing_latency_makes_no_sample_newer() {
    let mut wrong = Vec::new();
    wrong.extend(never_sends_the_muted_part(
        "a latency that fell",
        77,
        |s, _, _| {
            s.say(LOUD, 200);
            let desk = s.desk.clone();
            let held = desk.held.write().unwrap();
            s.set(false);
            s.say(LOUD, 80);
            desk.latency.store(15, Ordering::SeqCst);
            desk.reported.store(15, Ordering::SeqCst);
            s.hand_over(QUIET, 62);
            drop(held);
        },
    ));
    wrong.extend(never_sends_the_muted_part(
        "a latency not yet read",
        77,
        |s, _, _| {
            s.desk.reported.store(0, Ordering::SeqCst);
            s.say(LOUD, 200);
            s.set(false);
            s.say(LOUD, 80);
            s.desk.reported.store(77, Ordering::SeqCst);
        },
    ));
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A backlog that is as old as it says, too old to be remembered: the prompt deliveries before the stall date it, and what it says.
#[test]
fn a_true_latency_of_a_second_makes_no_sample_newer() {
    let mut wrong = Vec::new();
    wrong.extend(never_sends_the_muted_part(
        "1 s late and says so",
        10,
        |s, _, _| {
            s.say(LOUD, 200);
            s.desk.pass(1_000);
            s.set(false);
            s.desk.latency.store(1_000, Ordering::SeqCst);
            s.hand_over(LOUD, 1_010);
            s.desk.latency.store(10, Ordering::SeqCst);
        },
    ));
    wrong.extend(never_sends_the_muted_part(
        "1 s late and says so, in parts",
        10,
        |s, _, _| {
            s.say(LOUD, 200);
            s.desk.pass(500);
            s.set(false);
            s.desk.pass(500);
            for part in 0..10 {
                // The worker takes each before the next, so none is a backlog to throw away.
                s.desk.latency.store(1_000 - part * 100, Ordering::SeqCst);
                s.hand_over(if part < 6 { LOUD } else { QUIET }, 100);
                s.desk.taken();
            }
            s.desk.latency.store(10, Ordering::SeqCst);
        },
    ));
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A device that is always that late, so no delivery is ever prompt: only what each says of itself dates it.
#[test]
fn a_device_that_is_always_very_late_sends_nothing_said_while_muted() {
    let mut wrong = Vec::new();
    for late in [800, 1_900] {
        wrong.extend(never_sends_the_muted_part(
            &format!("always {late} ms late"),
            late,
            |s, _, _| {
                s.say(LOUD, 400);
                s.set(false);
                s.say(LOUD, late as usize);
            },
        ));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Two edges close together: the last unmute decides, and a mute in force covers everything.
#[test]
fn quick_mutes_send_nothing_said_while_muted() {
    let mut wrong = Vec::new();
    wrong.extend(never_sends_the_muted_part(
        "unmuted for 2 ms inside a frame",
        10,
        |s, _, _| {
            s.say(LOUD, 200);
            s.desk.pass(4);
            s.set(false);
            s.desk.pass(2);
            s.set(true);
            s.desk.pass(4);
            s.hand_over(LOUD, 10);
            s.say(LOUD, 100);
            s.set(false);
            s.say(LOUD, 10);
        },
    ));
    wrong.extend(never_sends_the_muted_part(
        "two unmutes 60 ms apart",
        10,
        |s, _, _| {
            s.say(LOUD, 200);
            s.set(false);
            s.say(LOUD, 10);
            s.say(QUIET, 20);
            s.set(true);
            s.say(QUIET, 10);
            s.say(LOUD, 20);
            s.set(false);
            s.say(LOUD, 10);
        },
    ));
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A frame's time is the oldest of all that can be heard in it: after a voice that ends in digital silence, no frame that
/// counts as captured in the silence carries any of it over a 64th of its peak (36 dB: under that only the high-pass
/// filter's last ringing is left). Without the margin's help. Enhanced takes that ringing away too, so there every sound
/// counts, down to the faint edge of its window: the audio processing's two frames and its own six.
#[test]
fn a_frame_is_as_old_as_the_oldest_sound_in_it() {
    let mut wrong = Vec::new();
    for echo in [false, true] {
        for mode in NoiseMode::ALL {
            let desk = Desk::new(0);
            let config = CaptureConfig {
                host: desk.clone(),
                flags: ApmFlags { echo, agc: echo },
                ..CaptureConfig::default()
            };
            let mut mic = Capture::open_with(config, None, mode).unwrap();
            let mut frames = mic.take_frames().unwrap();
            let voice = super::gate_tests::speech_frames()[9..30].concat();
            let mut ended = desk.now();
            let mut heard = Vec::new();
            for n in 0..70 {
                let from = n % 21 * FRAME_SAMPLES;
                desk.pass(10);
                if n < 42 {
                    ended = desk.now();
                    desk.deliver(&voice[from..from + FRAME_SAMPLES]);
                } else {
                    desk.deliver(&[0; FRAME_SAMPLES]);
                }
                waiting(&frames, 1);
                let f = frames.try_recv().unwrap();
                let at = f.captured.unwrap() + MARGIN;
                heard.push((
                    at,
                    f.samples.iter().map(|s| s.unsigned_abs()).max().unwrap(),
                ));
            }
            let peak = heard.iter().map(|(_, p)| *p).max().unwrap();
            let faint = if mode == NoiseMode::Enhanced && !echo {
                1
            } else {
                peak / 64
            };
            let last = heard.iter().rfind(|(_, p)| *p > faint).unwrap().0;
            // At the end of the sound itself is too late already.
            let late = (last + Duration::from_nanos(1)).saturating_duration_since(ended);
            println!("echo and gain {echo}, {mode:?}: sound {late:?} too late");
            if late > Duration::ZERO {
                wrong.push((echo, mode, late));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// What was said just before a mute and still waits in the audio source is not sent after a quick unmute.
#[test]
fn a_quick_unmute_sends_nothing_from_before_the_mute() {
    // The source plays in real time. When this thread is held up for longer than the source holds, everything was played
    // before the mute and the try says nothing; without the rule every try plays all eight.
    let mut tries = Vec::new();
    while tries.len() < 10 && tries.last().is_none_or(|loud| *loud > 5) {
        let mute = Arc::new(Mute::new(false));
        let (tx, frames) = mpsc::channel(100);
        let sent = Sent::new(frames, mute.clone());
        let before = Instant::now();
        for _ in 0..8 {
            tx.try_send(numbered(MUTED as usize, Some(before))).unwrap();
        }
        while tx.capacity() < tx.max_capacity() {
            std::thread::sleep(Duration::from_millis(1));
        }
        let edge = before + Duration::from_millis(1);
        mute.set(true, edge);
        mute.set(false, edge);
        tx.try_send(numbered(OPEN as usize, Some(before))).unwrap();
        for _ in 0..10 {
            tx.try_send(numbered(OPEN as usize, Some(edge))).unwrap();
        }
        drop(tx);
        let sent = sent.rest();
        assert!(sent.iter().any(|s| (1_000..HEARD).contains(s)), "speech");
        let loud = sent.iter().filter(|s| **s > HEARD).count();
        tries.push(loud / FRAME_SAMPLES);
    }
    println!("frames from before the mute sent, of 8: {tries:?}");
    assert!(*tries.last().unwrap() <= 5, "{tries:?} of 8 frames sent");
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
    let stop_for_1_s = || {
        let script = format!(
            "kill -STOP {0}; sleep 1; kill -CONT {0}",
            std::process::id()
        );
        let mut sh = std::process::Command::new("sh");
        sh.args(["-c", &script]).spawn().unwrap()
    };
    let stop = Instant::now();
    let mut stopper = stop_for_1_s();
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
    let mut ages = |when: &str| {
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
            "{when}: a frame counts as captured {} to {} ms before it comes (median {})",
            ages[0],
            ages[ages.len() - 1],
            ages[ages.len() / 2]
        );
    };
    ages("steady");
    stop_for_1_s().wait().unwrap();
    std::thread::sleep(Duration::from_millis(500));
    ages("0.5 s after a stop of 1 s");
    std::thread::sleep(Duration::from_secs(10));
    ages("13.5 s after it");
    assert!(
        after <= block_ms.max(10.0) + 5.0,
        "{after} ms later than before the stall"
    );
}

/// A stop closes the device at once, though a switch of the microphone still holds the capture; one asked for after it
/// opens nothing.
#[test]
fn a_stopped_microphone_closes_its_stream_while_another_holder_lives() {
    let desk = Desk::new(0);
    let (mic, _frames) = desk.mic();
    let mic = Arc::new(mic);
    let other = mic.clone();
    let went = || {
        let went = desk.went.lock().unwrap();
        went.recv_timeout(Duration::from_secs(5))
    };
    assert_eq!(desk.opened.load(Ordering::SeqCst), 1);
    mic.stop();
    went().expect("the stream closes");
    assert!(other.switch(None, NoiseMode::Off).is_err());
    assert_eq!(desk.opened.load(Ordering::SeqCst), 1, "nothing opens again");
}
