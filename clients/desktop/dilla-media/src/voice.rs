//! Voice activity on the voice itself (gpui13 Task 7), the web client's primary gate: RNNoise's per-frame voice
//! probability ([`VoiceDetector`], through `nnnoiseless`, the pure-Rust RNNoise port) decides whether the microphone
//! may be heard ([`VoiceGate`], packages/media/src/audio/gate.ts), in series with the level gate
//! ([`crate::gate::InputStage`]). A key click or a steady room is over the level line often enough, but it is not a
//! voice, so it is not sent.
//!
//! Where the probability comes from follows the web client:
//! - Off and Standard (rnnoise-worklet.ts with onset-gate.ts's buffer): the probability of the frame that is sent,
//!   after libwebrtc's suppressor; the audio waits two frames (20 ms) so a word's start is sent once the voice is
//!   recognised.
//! - Enhanced (deepfilter-worker.ts with lookahead-gate.ts): the probability of the raw frame ahead of DeepFilterNet3,
//!   which already delays its output by about three frames; the raw decision one frame late opens 20 ms before the
//!   enhanced speech arrives, so no further delay is added.
//!
//! Without a probability (no detector yet) voice activity sends nothing: it fails closed, as rnnoise-worklet.ts did
//! until RNNoise loaded. Push to talk turns the gate off altogether ([`crate::gate::InputStage`]).
//!
//! Never logged: a probability is a property of the audio.

use nnnoiseless::DenoiseState;

use crate::noise::FRAME_SAMPLES;

/// gate.ts `VoiceGate`: the gate opens at this probability...
pub const OPEN_AT: f32 = 0.6;
/// ...stays open while the probability is at least this...
pub const CLOSE_AT: f32 = 0.3;
/// ...and closes once it was under [`CLOSE_AT`] for longer than this.
pub const VOICE_HOLD_MS: f64 = 300.0;
/// onset-gate.ts: the audio waits this many frames (20 ms) when the probability is the frame's own.
pub const ONSET_FRAMES: usize = 2;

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

/// One processed 10 ms microphone frame (48 kHz mono) and its voice probability: what a device microphone
/// ([`crate::capture::Mic::take_frames`]) gives, the probability taken where its noise mode needs it.
#[derive(Clone, Debug, PartialEq)]
pub struct MicFrame {
    pub samples: Vec<i16>,
    pub voice: Voice,
}

/// Samples alone carry no probability.
impl From<Vec<i16>> for MicFrame {
    fn from(samples: Vec<i16>) -> Self {
        Self {
            samples,
            voice: Voice::Unknown,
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
/// and closes after [`VOICE_HOLD_MS`] under it.
#[derive(Clone, Debug, Default)]
pub struct VoiceGate {
    open: bool,
    silence_since: Option<f64>,
}

impl VoiceGate {
    pub fn update(&mut self, probability: f32, now_ms: f64) -> bool {
        if probability >= OPEN_AT {
            self.open = true;
            self.silence_since = None;
        } else if probability >= CLOSE_AT {
            self.silence_since = None;
        } else if self.open {
            let since = *self.silence_since.get_or_insert(now_ms);
            if now_ms - since > VOICE_HOLD_MS {
                self.open = false;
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

/// The voice gate ahead of the level gate: [`VoiceGate`] with onset-gate.ts's two-frame buffer for a frame's own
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
    /// decides on now: the one of two frames ago for a frame's own probability (onset-gate.ts), this one for a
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
            // onset-gate.ts `process` in 'vad': the frame of two frames ago goes out while the gate is open.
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

    /// gate.ts: opens at 0.6, holds while at least 0.3, closes 300 ms after it fell under 0.3.
    #[test]
    fn the_gate_opens_at_0_6_holds_over_0_3_and_closes_after_300_ms() {
        let mut g = VoiceGate::default();
        assert!(!g.update(0.5, 0.0), "0.5 does not open");
        assert!(g.update(0.6, 10.0));
        assert!(g.update(0.3, 20.0), "0.3 holds");
        assert!(g.update(0.1, 30.0), "under 0.3: the hold starts");
        assert!(g.update(0.1, 330.0), "300 ms: still held");
        assert!(!g.update(0.1, 340.0), "over 300 ms: closed");
        assert!(!g.update(0.5, 350.0), "0.5 does not open again");
    }

    /// audio-buffer.test.ts 'VAD onset buffer': at most 20 ms before the speech is sent, and nothing from before a
    /// reset.
    #[test]
    fn the_onset_buffer_sends_the_20_ms_before_the_voice() {
        let mut s = VoiceStage::default();
        assert_eq!(pass(&mut s, 1.0, Voice::Frame(0.0), 0.0), 0.0);
        assert_eq!(pass(&mut s, 2.0, Voice::Frame(0.0), 10.0), 0.0);
        assert_eq!(
            pass(&mut s, 3.0, Voice::Frame(1.0), 20.0),
            1.0,
            "the frame of 20 ms before"
        );
        s.reset();
        assert_eq!(pass(&mut s, 4.0, Voice::Frame(1.0), 30.0), 0.0);
        assert_eq!(pass(&mut s, 5.0, Voice::Frame(1.0), 40.0), 0.0);
        assert_eq!(pass(&mut s, 6.0, Voice::Frame(1.0), 50.0), 4.0);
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
