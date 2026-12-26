//! Voice activity on the voice itself (gpui13 Task 7), the primary gate: RNNoise's per-frame voice
//! probability ([`VoiceDetector`], through `nnnoiseless`, the pure-Rust RNNoise port) decides whether the microphone
//! may be heard ([`VoiceGate`]), in series with the level gate
//! ([`crate::gate::InputStage`]). A key click or a steady room is over the level line often enough, but it is not a
//! voice, so it is not sent.
//!
//! Where the probability comes from follows the web client:
//! - Off and Standard (rnnoise-worklet.ts with onset-gate.ts's buffer): the probability of the frame that is sent,
//!   after libwebrtc's suppressor; the audio waits three frames (30 ms) so a word's start is sent once the voice is
//!   recognised.
//! - Enhanced (deepfilter-worker.ts with lookahead-gate.ts): the probability of the raw frame ahead of DeepFilterNet3,
//!   which already delays its output by about three frames; the raw decision one frame late opens 20 ms before the
//!   enhanced speech arrives, so no further delay is added.
//!
//! Without a probability (no detector yet) voice activity sends nothing: it fails closed, as rnnoise-worklet.ts did
//! until RNNoise loaded. Push to talk turns the gate off altogether ([`crate::gate::InputStage`]).
//!
//! Never logged: a probability is a property of the audio.

use std::time::Instant;

use nnnoiseless::DenoiseState;

use crate::noise::FRAME_SAMPLES;

/// The gate opens at this probability (gate.ts `VoiceGate` opened at 0.6; RNNoise gives clean near speech over 0.9 on
/// its voiced frames, a dishwasher's clank or far speech rarely this much: after-reset voice.md B.4 item 6)...
pub const OPEN_AT: f32 = 0.85;
/// ...stays open while the probability is at least this (owner 2026-12-23: soft word endings were cut at 0.5; RNNoise
/// gives a soft ending 0.3-0.5). While it is at or over this, only [`STRONG_GAP_MS`] ends the gate...
pub const CLOSE_AT: f32 = 0.3;
/// ...and once it falls under [`CLOSE_AT`] the gate closes after this long (owner 2026-12-23: 200 ms cut the voice too
/// fast; hard to open, slow to close)...
pub const VOICE_HOLD_MS: f64 = 400.0;
/// ...or once no frame reached [`OPEN_AT`] for longer than this, however long the probability stays at or over
/// [`CLOSE_AT`]: a soft continuation holds the gate up to 800 ms after the last strong frame, and a steady noise RNNoise
/// half takes for a voice cannot hold the microphone open longer. A drop under [`CLOSE_AT`] right after the speech
/// closes after [`VOICE_HOLD_MS`], the earlier of the two.
pub const STRONG_GAP_MS: f64 = 800.0;
/// onset-gate.ts: the audio waits this many frames (30 ms) when the probability is the frame's own.
pub const ONSET_FRAMES: usize = 3;

/// One frame's voice probability as the input stage takes it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Voice {
    /// No probability (the detector is not there): voice activity sends nothing.
    Unknown,
    /// The probability of the frame itself (Off, Standard): the onset delay applies (onset-gate.ts).
    Frame(f32),
    /// The probability of the raw frame ahead of a suppressor that delays its output (Enhanced): the decision is taken
    /// one frame late and the audio is not delayed further (lookahead-gate.ts).
    Ahead(f32),
}

/// One processed 10 ms microphone frame (48 kHz mono), its voice probability and its level: what a device microphone
/// ([`crate::capture::Mic::take_frames`]) gives, the probability taken where its noise mode needs it.
#[derive(Clone, Debug, PartialEq)]
pub struct MicFrame {
    pub samples: Vec<i16>,
    pub voice: Voice,
    /// The frame's level in dBFS after the echo canceller and before the noise suppressor and gain control
    /// ([`crate::apm::Apm::process_capture`]): what the level gate decides on. `None`: the samples are as they came
    /// (a PCM microphone), and the feeder measures them before its own processor.
    pub level_db: Option<f32>,
    /// No sample of the frame was captured later than this: what a mute is judged by, however late the frame comes.
    /// `None`: not known (a PCM microphone, whose application gives its frames as it captures them).
    pub captured: Option<Instant>,
    /// Older samples were thrown away before this frame (a stall's backlog): what still waits ahead of it is late too.
    pub skipped: bool,
}

/// Samples alone carry no probability and no level.
impl From<Vec<i16>> for MicFrame {
    fn from(samples: Vec<i16>) -> Self {
        Self {
            samples,
            voice: Voice::Unknown,
            level_db: None,
            captured: None,
            skipped: false,
        }
    }
}

/// RNNoise's voice probability, per 10 ms frame of 48 kHz mono (RNNoise's own frame: 480 samples, no resampling).
/// Its state and buffers are allocated once; a frame allocates nothing (the FFT's scratch is cached per thread on
/// first use).
pub struct VoiceDetector {
    state: Box<DenoiseState<'static>>,
    input: [f32; FRAME_SAMPLES],
    output: [f32; FRAME_SAMPLES],
}

impl Default for VoiceDetector {
    fn default() -> Self {
        Self::new()
    }
}

impl VoiceDetector {
    pub fn new() -> Self {
        const { assert!(DenoiseState::FRAME_SIZE == FRAME_SAMPLES) };
        Self {
            state: DenoiseState::new(),
            input: [0.0; FRAME_SAMPLES],
            output: [0.0; FRAME_SAMPLES],
        }
    }

    /// The probability (0..1) that `frame` ([`FRAME_SAMPLES`] samples) is a voice. RNNoise takes 16-bit values as
    /// floats, as rnnoise-worklet.ts fed it (`x * 32768`).
    pub fn probability(&mut self, frame: &[i16]) -> f32 {
        for (slot, s) in self.input.iter_mut().zip(frame) {
            *slot = f32::from(*s);
        }
        let p = self.state.process_frame(&mut self.output, &self.input);
        if p.is_finite() {
            p.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

/// gate.ts `VoiceGate` in voice activity: opens at [`OPEN_AT`], stays while the probability is at least [`CLOSE_AT`],
/// and closes after [`VOICE_HOLD_MS`] under it, or [`STRONG_GAP_MS`] after the last frame at [`OPEN_AT`].
#[derive(Clone, Debug, Default)]
pub struct VoiceGate {
    open: bool,
    silence_since: Option<f64>,
    last_strong: Option<f64>,
}

impl VoiceGate {
    pub fn update(&mut self, probability: f32, now_ms: f64) -> bool {
        if probability >= OPEN_AT {
            self.open = true;
            self.silence_since = None;
            self.last_strong = Some(now_ms);
        } else if self.open {
            let since = if probability >= CLOSE_AT {
                None
            } else {
                Some(*self.silence_since.get_or_insert(now_ms))
            };
            let strong_gap = self
                .last_strong
                .is_none_or(|strong| now_ms - strong > STRONG_GAP_MS);
            if strong_gap || since.is_some_and(|since| now_ms - since > VOICE_HOLD_MS) {
                self.open = false;
            }
            if since.is_none() || !self.open {
                self.silence_since = None;
            }
        }
        self.open
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Which buffering the stage runs; a change starts it over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Onset,
    Ahead,
}

/// The voice gate ahead of the level gate: [`VoiceGate`] with onset-gate.ts's buffer ([`ONSET_FRAMES`]) for a frame's own
/// probability, or lookahead-gate.ts's one-frame-late decision for a raw probability ahead of the suppressor.
#[derive(Clone, Debug)]
pub struct VoiceStage {
    gate: VoiceGate,
    kind: Kind,
    history: [[f32; FRAME_SAMPLES]; ONSET_FRAMES],
    index: usize,
    ahead: f32,
}

impl Default for VoiceStage {
    fn default() -> Self {
        Self {
            gate: VoiceGate::default(),
            kind: Kind::Onset,
            history: [[0.0; FRAME_SAMPLES]; ONSET_FRAMES],
            index: 0,
            ahead: 0.0,
        }
    }
}

impl VoiceStage {
    /// One frame (`frame`, [`FRAME_SAMPLES`] samples, -1..1) at `now_ms`, replaced in place by the frame the gate
    /// decides on now: the one of [`ONSET_FRAMES`] frames ago for a frame's own probability (onset-gate.ts), this one for a
    /// probability ahead (lookahead-gate.ts). Answers whether the voice gate lets it through; the caller silences it
    /// otherwise.
    pub fn process(&mut self, frame: &mut [f32; FRAME_SAMPLES], voice: Voice, now_ms: f64) -> bool {
        let (kind, probability) = match voice {
            Voice::Unknown => {
                // Fail closed, and nothing from before is sent once a probability arrives.
                self.reset();
                return false;
            }
            Voice::Frame(p) => (Kind::Onset, p),
            Voice::Ahead(p) => (Kind::Ahead, p),
        };
        if kind != self.kind {
            self.reset();
            self.kind = kind;
        }
        match kind {
            // onset-gate.ts `process` in 'vad': the frame of `ONSET_FRAMES` frames ago goes out while the gate is open.
            Kind::Onset => {
                let open = self.gate.update(probability, now_ms);
                std::mem::swap(&mut self.history[self.index], frame);
                self.index = (self.index + 1) % ONSET_FRAMES;
                open
            }
            // lookahead-gate.ts `process`: the previous raw frame's probability decides this frame.
            Kind::Ahead => {
                let open = self.gate.update(self.ahead, now_ms);
                self.ahead = probability;
                open
            }
        }
    }

    /// Closed, the buffered frames dropped (a mute, a new capture, a mode change).
    pub fn reset(&mut self) {
        self.gate.reset();
        for h in &mut self.history {
            h.fill(0.0);
        }
        self.index = 0;
        self.ahead = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One frame of `x` through the stage: what goes out (0 while the voice gate is closed, as the input stage silences
    /// it).
    fn pass(s: &mut VoiceStage, x: f32, voice: Voice, now_ms: f64) -> f32 {
        let mut f = [x; FRAME_SAMPLES];
        if s.process(&mut f, voice, now_ms) {
            f[0]
        } else {
            0.0
        }
    }

    /// Opens at 0.85, holds while at least 0.3, closes 400 ms after it fell under 0.3 (owner 2026-12-23: hard to open,
    /// slow to close).
    #[test]
    fn the_gate_opens_at_0_85_holds_over_0_3_and_closes_after_400_ms() {
        let mut g = VoiceGate::default();
        assert!(!g.update(0.8, 0.0), "0.8 does not open");
        assert!(g.update(0.85, 10.0));
        assert!(g.update(0.3, 20.0), "0.3 holds");
        assert!(g.update(0.2, 30.0), "under 0.3: the hold starts");
        assert!(g.update(0.2, 430.0), "400 ms under 0.3: still held");
        assert!(!g.update(0.2, 440.0), "over 400 ms: closed");
        assert!(!g.update(0.8, 450.0), "0.8 does not open again");
    }

    /// A soft continuation (probability 0.4-0.6) 700 ms after strong speech stays open; past 800 ms it closes; and a
    /// drop under 0.3 right after the speech closes 400 ms later.
    #[test]
    fn a_soft_continuation_holds_up_to_800_ms_and_a_drop_under_0_3_closes_after_400() {
        let mut g = VoiceGate::default();
        assert!(g.update(0.95, 0.0));
        for n in 1..=70 {
            let p = if n % 2 == 0 { 0.4 } else { 0.6 };
            assert!(g.update(p, f64::from(n) * 10.0), "soft at {} ms", n * 10);
        }
        assert!(g.update(0.5, 800.0), "800 ms: still held");
        assert!(!g.update(0.5, 810.0), "over 800 ms: closed");
        let mut g = VoiceGate::default();
        assert!(g.update(0.95, 0.0));
        assert!(g.update(0.2, 10.0));
        assert!(g.update(0.2, 410.0), "400 ms under 0.3: held");
        assert!(!g.update(0.2, 420.0), "over 400 ms under 0.3: closed");
    }

    /// Owner 2026-12-23 ("we are cutting the voice too fast"): a soft word ending (probability 0.35-0.45) for 350 ms
    /// after strong speech stays sent; the same ending past 400 ms does not hold the gate forever.
    #[test]
    fn a_soft_word_ending_stays_sent_and_a_long_one_closes() {
        let mut g = VoiceGate::default();
        assert!(g.update(0.95, 0.0));
        for n in 1..=35 {
            let p = if n % 2 == 0 { 0.35 } else { 0.45 };
            assert!(
                g.update(p, f64::from(n) * 10.0),
                "soft tail at {} ms",
                n * 10
            );
        }
        // A tail under the stay line still holds 350 ms...
        let mut g = VoiceGate::default();
        assert!(g.update(0.95, 0.0));
        for n in 1..=35 {
            assert!(
                g.update(0.1, f64::from(n) * 10.0),
                "quiet tail at {} ms",
                n * 10
            );
        }
        // ...and 400 ms past the last strong frame nothing holds it.
        assert!(!g.update(0.1, 420.0), "closed after 400 ms of non-voice");
        assert!(!g.update(0.45, 430.0), "a soft tail does not reopen it");
    }

    /// After-reset voice.md C.5 (a dishwasher RNNoise half takes for a voice): one strong frame, then a probability in
    /// the stay band for 2 s. The gate holds at most 800 ms after the strong frame, then stays closed.
    #[test]
    fn the_stay_band_closes_after_800_ms_without_a_strong_frame() {
        let mut g = VoiceGate::default();
        assert!(g.update(0.9, 0.0));
        let mut closed_at = None;
        for n in 1..=200 {
            let now = f64::from(n) * 10.0;
            let open = g.update(0.7, now);
            if open {
                assert!(closed_at.is_none(), "opened again at {now} ms");
            } else {
                closed_at.get_or_insert(now);
            }
        }
        assert_eq!(
            closed_at,
            Some(810.0),
            "closed once 800 ms passed without a strong frame"
        );
        // A strong frame opens it again, and the 800 ms count from it.
        assert!(g.update(0.9, 2010.0));
        assert!(g.update(0.7, 2810.0));
        assert!(!g.update(0.7, 2820.0));
    }

    /// audio-buffer.test.ts 'VAD onset buffer': at most 30 ms before the speech is sent, and nothing from before a
    /// reset.
    #[test]
    fn the_onset_buffer_sends_the_30_ms_before_the_voice() {
        let mut s = VoiceStage::default();
        assert_eq!(pass(&mut s, 1.0, Voice::Frame(0.0), 0.0), 0.0);
        assert_eq!(pass(&mut s, 2.0, Voice::Frame(0.0), 10.0), 0.0);
        assert_eq!(pass(&mut s, 3.0, Voice::Frame(0.0), 20.0), 0.0);
        assert_eq!(
            pass(&mut s, 4.0, Voice::Frame(1.0), 30.0),
            1.0,
            "the frame of 30 ms before"
        );
        s.reset();
        assert_eq!(pass(&mut s, 5.0, Voice::Frame(1.0), 40.0), 0.0);
        assert_eq!(pass(&mut s, 6.0, Voice::Frame(1.0), 50.0), 0.0);
        assert_eq!(pass(&mut s, 7.0, Voice::Frame(1.0), 60.0), 0.0);
        assert_eq!(pass(&mut s, 8.0, Voice::Frame(1.0), 70.0), 5.0);
    }

    /// audio-enhanced.test.ts: the raw probability decides one frame late, and the enhanced audio is not delayed.
    #[test]
    fn a_raw_probability_decides_one_frame_late() {
        let mut s = VoiceStage::default();
        let out: Vec<f32> = [(1.0, 0.0), (2.0, 0.0), (3.0, 1.0), (4.0, 1.0)]
            .into_iter()
            .map(|(n, p)| pass(&mut s, n, Voice::Ahead(p), f64::from(n) * 10.0))
            .collect();
        assert_eq!(out, vec![0.0, 0.0, 0.0, 4.0]);
        s.reset();
        assert_eq!(pass(&mut s, 5.0, Voice::Ahead(0.0), 50.0), 0.0);
    }

    /// Without a probability nothing is sent, and the frames seen meanwhile are not sent later.
    #[test]
    fn no_probability_sends_nothing() {
        let mut s = VoiceStage::default();
        for n in 0..5 {
            assert_eq!(pass(&mut s, 1.0, Voice::Unknown, f64::from(n) * 10.0), 0.0);
        }
        assert_eq!(
            pass(&mut s, 2.0, Voice::Frame(1.0), 50.0),
            0.0,
            "nothing buffered while there was no probability"
        );
    }

    /// A silent frame is not a voice.
    #[test]
    fn silence_is_not_a_voice() {
        let mut d = VoiceDetector::new();
        for _ in 0..10 {
            assert!(d.probability(&[0; FRAME_SAMPLES]) < CLOSE_AT);
        }
    }
}
