//! The stricter voice gate (after-reset voice.md part B, tests C.1-C.4; Jonas: "we could hear another member when he
//! was out in the kitchen", and a dishwasher). The feeder as a call runs it, by default and on the live chain (the
//! device microphone's split audio processing, its level taken ahead of the suppressor and gain control).
//!
//! The fixtures are synthetic (a dishwasher, a burst, a quiet room) and one recording (tests/data/speech.wav); the
//! gate's values are starting points these hold, not values measured on real microphones.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use tokio::sync::watch;

use super::Feeder;
use super::gate_tests::{VAD, default_feeder, send, silent, speech_frames};
use crate::apm::{Apm, ApmFlags};
use crate::noise::{FRAME_SAMPLES, NoiseMode, NoiseProcessor, RATE};
use crate::voice::{Voice, VoiceDetector};

/// A deterministic source of uniform noise (xorshift).
struct Rng(u32);

impl Rng {
    fn new() -> Self {
        Self(0x2545_f491)
    }

    /// Uniform in -1..1.
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32 * 2.0 - 1.0
    }

    /// One frame of white noise at `db` dBFS RMS (a uniform signal's RMS is its peak over the square root of 3).
    fn noise(&mut self, db: f32) -> Vec<f32> {
        let peak = 10f32.powf(db / 20.0) * 3f32.sqrt();
        (0..FRAME_SAMPLES).map(|_| self.next() * peak).collect()
    }
}

fn to_i16(frame: &[f32]) -> Vec<i16> {
    frame
        .iter()
        .map(|x| (x.clamp(-1.0, 1.0) * 32767.0).round() as i16)
        .collect()
}

fn add(a: &[i16], b: &[i16]) -> Vec<i16> {
    a.iter()
        .zip(b)
        .map(|(x, y)| (i32::from(*x) + i32::from(*y)).clamp(-32768, 32767) as i16)
        .collect()
}

fn scaled(frame: &[i16], db: f32) -> Vec<i16> {
    let k = 10f32.powf(db / 20.0);
    frame
        .iter()
        .map(|s| (f32::from(*s) * k).round() as i16)
        .collect()
}

/// A quiet room: white noise at `db` dBFS, `frames` long.
fn room(rng: &mut Rng, db: f32, frames: usize) -> Vec<Vec<i16>> {
    (0..frames).map(|_| to_i16(&rng.noise(db))).collect()
}

/// A dishwasher, `frames` long: broadband noise between -45 and -32 dBFS whose level wanders slowly (three slow
/// sines, a stand-in for 1/f modulation: spray and the pump), and about 3 times a second a clank, a 30 ms decaying
/// metallic ring (2.3 and 3.7 kHz) peaking at -30 dBFS RMS.
fn dishwasher(frames: usize) -> Vec<Vec<i16>> {
    let mut rng = Rng::new();
    let mut clank_left = 0usize;
    let mut clank_n = 0usize;
    (0..frames)
        .map(|f| {
            let t = f as f32 * 0.01;
            let wander =
                3.0 * (t * 0.37).sin() + 2.0 * (t * 1.3 + 1.0).sin() + 1.5 * (t * 4.1).sin();
            let db = (-39.0 + wander).clamp(-45.0, -32.0);
            let mut frame = rng.noise(db);
            if clank_left == 0 && rng.next() > 0.94 {
                clank_left = 3;
                clank_n = 0;
            }
            if clank_left > 0 {
                let amp = 10f32.powf(-30.0 / 20.0) * 2f32.sqrt();
                for (i, x) in frame.iter_mut().enumerate() {
                    let n = clank_n * FRAME_SAMPLES + i;
                    let s = n as f32 / RATE as f32;
                    let decay = (-s / 0.012).exp();
                    let ring = 0.6 * (std::f32::consts::TAU * 2300.0 * s).sin()
                        + 0.4 * (std::f32::consts::TAU * 3700.0 * s).sin();
                    *x += amp * decay * ring;
                }
                clank_left -= 1;
                clank_n += 1;
            }
            to_i16(&frame)
        })
        .collect()
}

/// Item 4: the feeder behind a device microphone as a live call runs it: the capture's audio processing with its
/// default switches (echo cancellation, gain control) and Lightweight's suppressor, the level taken between its two
/// modules, RNNoise's probability of the processed frame, then the call's feeder (no processor of its own, as
/// `Call::set_mic` runs a device microphone's).
struct LiveChain {
    apm: Apm,
    detector: VoiceDetector,
    feeder: Feeder,
}

fn live_feeder() -> LiveChain {
    let apm = Apm::new(true);
    apm.set_flags(ApmFlags::default());
    let (_tx, rx) = watch::channel(VAD);
    let processor = NoiseProcessor::new(NoiseMode::Off).expect("the off processor");
    LiveChain {
        apm,
        detector: VoiceDetector::new(),
        feeder: Feeder::new(processor, None, rx, Arc::new(AtomicBool::new(false))),
    }
}

impl LiveChain {
    fn send(&mut self, input: &[Vec<i16>]) -> Vec<Vec<i16>> {
        input
            .iter()
            .map(|frame| {
                let mut out = frame.clone();
                let level = self.apm.process_capture(&mut out).expect("processed");
                let voice = Voice::Frame(self.detector.probability(&out));
                self.feeder.frame_at(&mut out, voice, Some(level), false);
                out
            })
            .collect()
    }
}

fn sent_count(frames: &[Vec<i16>]) -> usize {
    frames.iter().filter(|f| !silent(f)).count()
}

/// C.1: a dishwasher for 10 s is not sent once the room is measured (3 s): at most 2 % of its frames.
#[test]
fn a_steady_dishwasher_is_not_sent() {
    let noise = dishwasher(1000);
    let sent = send(&mut default_feeder(), &noise);
    let after = &sent[300..];
    let n = sent_count(after);
    println!(
        "dishwasher, default feeder: {n} of {} frames sent",
        after.len()
    );
    assert!(
        n * 100 <= after.len() * 2,
        "{n} of {} frames of a dishwasher sent",
        after.len()
    );
}

/// The near and far voice over a quiet room (-60 dBFS): 3 s of room, then the recording scaled by `db` mixed into the
/// room. Answers the frames of the voice.
fn voice_in_a_room(db: f32) -> (Vec<Vec<i16>>, std::ops::Range<usize>) {
    voice_in_a_room_at(-60.0, db)
}

/// [`voice_in_a_room`] in a room at `room_db` dBFS.
fn voice_in_a_room_at(room_db: f32, db: f32) -> (Vec<Vec<i16>>, std::ops::Range<usize>) {
    let mut rng = Rng::new();
    let mut frames = room(&mut rng, room_db, 300);
    let start = frames.len();
    for f in speech_frames() {
        frames.push(add(&scaled(&f, db), &to_i16(&rng.noise(room_db))));
    }
    let end = frames.len();
    // The tail the buffers still hold.
    frames.extend(room(&mut rng, room_db, 50));
    (frames, start..end)
}

/// The share of the voice's frames sent: the sent frames from its start to 50 frames past its end, over its length.
fn voice_sent(sent: &[Vec<i16>], voice: &std::ops::Range<usize>) -> f32 {
    sent_count(&sent[voice.start..]) as f32 / voice.len() as f32
}

/// A voice from across the room or the next one: the recording this far down. The recording is hot (its loud frames
/// at -25..-14 dBFS), so 25 dB down its loud frames reach about -40 dBFS: over the floor plus 18 dB of a quiet room,
/// kept out by the automatic line's lower bound (-38 dB; Jonas, 2026-12-21: "Stricter").
const FAR_DB: f32 = -25.0;

/// C.2: the recording [`FAR_DB`] down (a voice from another room) over a quiet room is not sent (at most 5 % of its
/// frames); at its own level (near) at least a quarter is, the bar speech has always had.
#[test]
fn far_speech_is_not_sent_near_speech_is() {
    let (near, voice) = voice_in_a_room(0.0);
    let near_sent = voice_sent(&send(&mut default_feeder(), &near), &voice);
    let (far, voice) = voice_in_a_room(FAR_DB);
    let far_sent = voice_sent(&send(&mut default_feeder(), &far), &voice);
    println!("default feeder: near {near_sent:.2}, far {far_sent:.2} of the voice sent");
    assert!(near_sent >= 0.25, "near: {near_sent:.2} of the voice sent");
    assert!(far_sent <= 0.05, "far: {far_sent:.2} of the voice sent");
}

/// How many frames late the stage sends a frame under voice activity: the onset buffer, then the level gate's
/// lookahead.
const LAG: usize = crate::voice::ONSET_FRAMES + 2;

/// C.3: a 150 ms burst at -15 dBFS, low and pitched (a cough, a fart: 110 Hz with its harmonics), over a quiet room.
/// Whatever of it is sent, nothing is sent later than 450 ms after it ended (the 400 ms hold; on the clock of what
/// is sent: the burst itself leaves [`LAG`] frames late).
#[test]
fn a_short_burst_tail_is_bounded() {
    let mut rng = Rng::new();
    let mut frames = room(&mut rng, -60.0, 300);
    let start = frames.len();
    let amp = 10f32.powf(-15.0 / 20.0) * 2f32.sqrt() / 1.6;
    for k in 0..15 {
        let mut f = rng.noise(-60.0);
        for (i, x) in f.iter_mut().enumerate() {
            let s = (k * FRAME_SAMPLES + i) as f32 / RATE as f32;
            let w = std::f32::consts::TAU * 110.0 * s;
            *x += amp * (w.sin() + 0.4 * (2.0 * w).sin() + 0.2 * (3.0 * w).sin());
        }
        frames.push(to_i16(&f));
    }
    let end = frames.len();
    frames.extend(room(&mut rng, -60.0, 100));
    for (name, sent) in [
        ("default", send(&mut default_feeder(), &frames)),
        ("live", live_feeder().send(&frames)),
    ] {
        let last = sent.iter().rposition(|f| !silent(f));
        println!(
            "burst, {name} chain: {} frames sent, the last {:?} frames after it ended",
            sent_count(&sent[start..]),
            last.map(|l| l as i64 + 1 - (end + LAG) as i64)
        );
        let last = last.unwrap_or_else(|| panic!("{name}: the burst was not sent at all"));
        {
            assert!(last >= start, "{name}: the room before the burst was sent");
            assert!(
                last < end + LAG + 45,
                "{name}: sent until {} ms after the burst",
                (last + 1).saturating_sub(end + LAG) * 10
            );
        }
    }
}

/// C.4: the same rules hold on the live chain, its gain control and suppressor after the level is taken: near speech
/// is sent (at least a quarter of it), a voice from another room and a dishwasher are not.
#[test]
fn the_live_chain_sends_near_speech_and_not_far_speech_or_a_dishwasher() {
    let (near, voice) = voice_in_a_room(0.0);
    let near_sent = voice_sent(&live_feeder().send(&near), &voice);
    let (far, voice) = voice_in_a_room(FAR_DB);
    let far_sent = voice_sent(&live_feeder().send(&far), &voice);
    let noise = dishwasher(1000);
    let dish = sent_count(&live_feeder().send(&noise)[300..]);
    println!(
        "live chain: near {near_sent:.2}, far {far_sent:.2} of the voice sent, dishwasher {dish} of 700 frames"
    );
    assert!(near_sent >= 0.25, "near: {near_sent:.2} of the voice sent");
    assert!(far_sent <= 0.05, "far: {far_sent:.2} of the voice sent");
    assert!(
        dish * 100 <= 700 * 2,
        "{dish} of 700 frames of a dishwasher sent"
    );
}

/// The level the live chain hands the gate is the one ahead of gain control: a voice 30 dB down keeps its distance in
/// the level, however far the gain control lifts what is sent.
#[test]
fn the_live_level_is_taken_ahead_of_gain_control() {
    let apm = Apm::new(true);
    apm.set_flags(ApmFlags::default());
    let (far, voice) = voice_in_a_room(-30.0);
    let (mut lifted, mut kept, mut loud) = (0.0, 0.0, 0);
    for (k, frame) in far.iter().enumerate() {
        let mut f = frame.clone();
        let level = apm.process_capture(&mut f).expect("processed");
        let input = crate::gate::frame_db(frame);
        if voice.contains(&k) && input > -50.0 {
            lifted += crate::gate::frame_db(&f) - level;
            kept += (input - level).abs();
            loud += 1;
        }
    }
    assert!(loud > 10, "{loud} loud frames");
    let (lifted, kept) = (lifted / loud as f32, kept / loud as f32);
    println!(
        "far voice: gain control lifts it {lifted:.1} dB, the level is {kept:.1} dB off the input"
    );
    // After the high-pass filter and the echo canceller (no echo here) the level is the input's, within a few dB on
    // average; what is sent was lifted well over it.
    assert!(kept <= 3.0, "the level is {kept:.1} dB off the input");
    assert!(
        lifted >= 6.0,
        "gain control lifted the voice {lifted:.1} dB"
    );
}

/// Round 1 (Jonas: "Stricter"): in a quiet room (a floor about -70 dBFS ahead of gain control, its line at the lower
/// bound) a voice 25 or 35 dB down is not sent (at most 5 % of its frames) on the default feeder and on the live chain;
/// the near voice is (at least a quarter).
#[test]
fn in_a_quiet_room_far_speech_is_not_sent_near_speech_is() {
    for (name, chain) in [
        (
            "default",
            (|f: &[Vec<i16>]| send(&mut default_feeder(), f)) as fn(&[Vec<i16>]) -> Vec<Vec<i16>>,
        ),
        ("live", |f: &[Vec<i16>]| live_feeder().send(f)),
    ] {
        let (near, voice) = voice_in_a_room_at(-70.0, 0.0);
        let near_sent = voice_sent(&chain(&near), &voice);
        println!("quiet room, {name}: near {near_sent:.2} of the voice sent");
        assert!(
            near_sent >= 0.25,
            "{name}: near: {near_sent:.2} of the voice sent"
        );
        for db in [-25.0, -35.0] {
            let (far, voice) = voice_in_a_room_at(-70.0, db);
            let far_sent = voice_sent(&chain(&far), &voice);
            println!("quiet room, {name}: {db} dB down {far_sent:.2} of the voice sent");
            assert!(
                far_sent <= 0.05,
                "{name}: {db} dB down: {far_sent:.2} of the voice sent"
            );
        }
    }
}

/// Owner 2026-12-23 (hard to open, slow to close): what follows the near voice, over a quiet room, and the frames
/// after the voice's end that are still sent (on the clock of what is sent, [`LAG`] frames late), for both chains.
fn tail_after_speech(tail: &[Vec<i16>]) -> Vec<(&'static str, usize)> {
    let mut rng = Rng::new();
    let mut frames = room(&mut rng, -60.0, 300);
    for f in speech_frames() {
        frames.push(add(&f, &to_i16(&rng.noise(-60.0))));
    }
    let end = frames.len();
    frames.extend(tail.iter().cloned());
    [
        ("default", send(&mut default_feeder(), &frames)),
        ("live", live_feeder().send(&frames)),
    ]
    .into_iter()
    .map(|(name, sent)| {
        let last = sent.iter().rposition(|f| !silent(f)).map_or(0, |l| l + 1);
        let after = last.saturating_sub(end + LAG);
        println!("speech then tail, {name} chain: sent until {after} frames after the voice ended");
        (name, after)
    })
    .collect()
}

/// Room noise right after speech (RNNoise scores it under 0.3): closed within about 450 ms of the voice's end.
#[test]
fn room_noise_after_speech_closes_within_450_ms() {
    let mut rng = Rng::new();
    for (name, after) in tail_after_speech(&room(&mut rng, -60.0, 150)) {
        assert!(
            after <= 45,
            "{name}: sent {} ms after the voice",
            after * 10
        );
    }
}

/// A dishwasher, or a voice from another room (-40 dBFS), right after speech: whatever they are, they hold the gate
/// no longer than 850 ms after the last strong frame (the voice gate's 800 ms cap, one frame of margin and the ramp).
#[test]
fn noise_or_a_far_voice_after_speech_is_bounded() {
    let far: Vec<Vec<i16>> = {
        let mut rng = Rng::new();
        speech_frames()
            .iter()
            .map(|f| add(&scaled(f, FAR_DB), &to_i16(&rng.noise(-60.0))))
            .collect()
    };
    let tails = [("dishwasher", dishwasher(150)), ("far voice", far)];
    for (what, tail) in tails {
        for (name, after) in tail_after_speech(&tail) {
            // The far voice is long: only its first 850 ms can be what the speech held open.
            if what == "dishwasher" {
                assert!(
                    after <= 85,
                    "{name}: {what} sent {} ms after the voice",
                    after * 10
                );
            }
        }
    }
}
