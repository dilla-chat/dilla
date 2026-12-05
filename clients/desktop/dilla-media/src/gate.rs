//! The microphone's input stage: the input volume, then two gates in series, both of which must be open for a frame to
//! be sent: the gate on the input level in dB (packages/media/src/audio/sensitivity.ts `SensitivityGate`, README §5.9
//! Input sensitivity) and voice activity's gate on the voice ([`crate::voice`]: RNNoise's voice probability, gate.ts
//! `VoiceGate`, gpui13 Task 7); then the gate's ramp (input-stage-worklet.ts). A key click or a steady room over the
//! line is not a voice, and a soft sound RNNoise takes for one stays under the line. It runs per 10 ms frame.
//!
//! One deviation from the web client, which ran the level gate on the voice gate's output (rnnoise-worklet.ts, then
//! `DillaInputStage`): the level gate measures the frame as it comes, so its automatic line is the room's floor plus
//! 15 dB rather than the voice gate's silence (-100 dB, a line pinned at -70 dB), and it still keeps out what RNNoise
//! mistakes for a voice (white noise with soft bursts, `room_noise_alone_is_sent_as_silence`).
//!
//! The call's feeder ([`crate::room`]) and Settings' microphone test both run this one [`InputStage`], so the meter's
//! line shows the threshold the call uses.
//!
//! A closed gate gives zeros. The call's microphone is encoded with Opus DTX, so that silence leaves as no packets at
//! all, bar the encoder's sealed comfort-noise frames, about 5 a second (protocol/05: only a zero-byte audio frame
//! passes unsealed, and libwebrtc sends no packet for it).

use std::collections::VecDeque;

use crate::noise::FRAME_SAMPLES;
use crate::voice::{Voice, VoiceStage};

/// The automatic line before any room noise was measured (the prototype's resting -48 dB).
pub const AUTO_START_DB: f32 = -48.0;
pub const MIN_DB: f32 = -100.0;
pub const MAX_DB: f32 = 0.0;
/// The automatic threshold sits this far above the noise floor...
const AUTO_MARGIN_DB: f32 = 15.0;
/// ...but never below or above these: a dead-silent input still needs a voice, a loud room never needs a shout.
const AUTO_MIN_DB: f32 = -70.0;
const AUTO_MAX_DB: f32 = -30.0;
/// The floor is the quietest frame of the last 1.5 s (15 blocks of 10 frames).
const FLOOR_BLOCK_FRAMES: u32 = 10;
const FLOOR_BLOCKS: usize = 15;
/// The floor rises toward a louder room at most this fast.
const FLOOR_RISE_DB_PER_S: f32 = 6.0;
/// Attack is one frame; the gate stays open this long after the last frame over the line.
pub const HOLD_MS: f64 = 300.0;
/// One frame.
pub const FRAME_MS: f64 = 10.0;
/// The gate's ramps (sensitivity.ts `attackRampMs` and `releaseRampMs`), in samples at 48 kHz: 5 ms up, 60 ms down.
const ATTACK_SAMPLES: f32 = 48.0 * 5.0;
const RELEASE_SAMPLES: f32 = 48.0 * 60.0;

/// What the gate is told: off (push to talk), the automatic threshold, or a fixed one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SensitivityConfig {
    /// False: the gate stays open (push to talk governs the microphone instead).
    pub enabled: bool,
    /// Automatic sensitivity: the threshold follows the room's noise floor.
    pub auto: bool,
    /// The manual threshold, -100..0 dB; ignored while `auto`.
    pub threshold_db: f32,
}

impl SensitivityConfig {
    /// A config with every value usable: a non-finite threshold reads as -50.
    pub fn sanitized(self) -> Self {
        Self {
            threshold_db: if self.threshold_db.is_finite() {
                self.threshold_db.clamp(MIN_DB, MAX_DB)
            } else {
                -50.0
            },
            ..self
        }
    }
}

impl Default for SensitivityConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            auto: true,
            threshold_db: -50.0,
        }
    }
}

/// A frame's RMS (0..1 full scale) in dBFS, clamped to -100..0.
pub fn db_of(rms: f32) -> f32 {
    if rms > 0.0 {
        (20.0 * rms.log10()).clamp(MIN_DB, MAX_DB)
    } else {
        MIN_DB
    }
}

/// JavaScript's `Math.round`: halves go up.
fn js_round(x: f32) -> f32 {
    (x + 0.5).floor()
}

#[derive(Clone, Debug)]
pub struct SensitivityGate {
    cfg: SensitivityConfig,
    floor: Option<f32>,
    blocks: VecDeque<f32>,
    block_min: f32,
    block_frames: u32,
    open: bool,
    last_over_ms: Option<f64>,
    last_ms: Option<f64>,
}

impl Default for SensitivityGate {
    fn default() -> Self {
        Self::new(SensitivityConfig::default())
    }
}

impl SensitivityGate {
    pub fn new(cfg: SensitivityConfig) -> Self {
        Self {
            cfg: cfg.sanitized(),
            floor: None,
            blocks: VecDeque::new(),
            block_min: MAX_DB,
            block_frames: 0,
            open: false,
            last_over_ms: None,
            last_ms: None,
        }
    }

    pub fn configure(&mut self, cfg: SensitivityConfig) {
        self.cfg = cfg.sanitized();
    }

    /// Whether the gates run at all: false under push to talk.
    pub fn enabled(&self) -> bool {
        self.cfg.enabled
    }

    /// The threshold in force: the manual one, or the automatic one from the measured floor.
    pub fn threshold(&self) -> f32 {
        if !self.cfg.auto {
            return self.cfg.threshold_db;
        }
        match self.floor {
            None => AUTO_START_DB,
            Some(floor) => js_round((floor + AUTO_MARGIN_DB).clamp(AUTO_MIN_DB, AUTO_MAX_DB)),
        }
    }

    /// The floor from every frame: each 100 ms block's minimum, the floor the minimum of the last 15 blocks.
    fn learn(&mut self, db: f32, dt_ms: f64) {
        if db < self.block_min {
            self.block_min = db;
        }
        self.block_frames += 1;
        if self.block_frames < FLOOR_BLOCK_FRAMES {
            return;
        }
        self.blocks.push_back(self.block_min);
        if self.blocks.len() > FLOOR_BLOCKS {
            self.blocks.pop_front();
        }
        self.block_min = MAX_DB;
        let elapsed = f64::from(self.block_frames) * dt_ms;
        self.block_frames = 0;
        let window_min = self.blocks.iter().copied().fold(f32::INFINITY, f32::min);
        self.floor = Some(match self.floor {
            None => window_min,
            Some(floor) if window_min <= floor => window_min,
            Some(floor) => window_min.min(floor + FLOOR_RISE_DB_PER_S * (elapsed / 1000.0) as f32),
        });
    }

    /// One frame's level in dB at `now_ms`; true while the microphone may be heard.
    pub fn update(&mut self, db: f32, now_ms: f64) -> bool {
        let dt = self
            .last_ms
            .map_or(FRAME_MS, |last| (now_ms - last).clamp(0.0, 1000.0));
        self.last_ms = Some(now_ms);
        self.learn(if db.is_finite() { db } else { MIN_DB }, dt);
        let threshold = self.threshold();
        if !self.cfg.enabled {
            self.open = true;
            return true;
        }
        if db >= threshold {
            self.open = true;
            self.last_over_ms = Some(now_ms);
        } else if self.open && self.last_over_ms.is_none_or(|over| now_ms - over > HOLD_MS) {
            self.open = false;
        }
        self.open
    }

    /// A mute: closed, the hold forgotten (the floor is kept: it is the room's).
    pub fn reset(&mut self) {
        self.open = false;
        self.last_over_ms = None;
        self.last_ms = None;
    }

    /// A new capture (another device, other processing): the room is measured again from the start.
    pub fn reset_floor(&mut self) {
        self.reset();
        self.floor = None;
        self.blocks.clear();
        self.block_min = MAX_DB;
        self.block_frames = 0;
    }
}

/// What the input stage applies: the input volume and the gate (Settings -> Voice: input volume, sensitivity, mode).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InputConfig {
    /// The input volume as a gain, 0..2 (0..200 %).
    pub gain: f32,
    pub gate: SensitivityConfig,
}

impl InputConfig {
    /// Unity gain and no gate: the frames pass as they come (one frame late).
    pub const OPEN: Self = Self {
        gain: 1.0,
        gate: SensitivityConfig {
            enabled: false,
            auto: false,
            threshold_db: -50.0,
        },
    };

    /// The gate for the log: `off` (push to talk), `auto`, or `manual:-50dB`. A mode name and a number only.
    pub fn gate_label(&self) -> String {
        let gate = self.gate.sanitized();
        if !gate.enabled {
            "off".into()
        } else if gate.auto {
            "auto".into()
        } else {
            format!("manual:{}dB", gate.threshold_db.round() as i32)
        }
    }

    /// The input volume in percent, for the log.
    pub fn gain_percent(&self) -> u32 {
        (self.sanitized_gain() * 100.0).round() as u32
    }

    fn sanitized_gain(&self) -> f32 {
        if self.gain.is_finite() {
            self.gain.clamp(0.0, 2.0)
        } else {
            1.0
        }
    }
}

impl Default for InputConfig {
    fn default() -> Self {
        Self::OPEN
    }
}

/// One frame through the stage: its level after the input volume, and the gate's decision on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Staged {
    pub db: f32,
    pub open: bool,
}

/// The input stage (input-stage-worklet.ts `DillaInputStage`): per 10 ms frame the input volume, the frame's level and
/// the level gate's decision, the voice gate ([`VoiceStage`]: a frame it does not let through is silenced at once), and
/// the ramp of the envelope toward open (5 ms, both gates open) or closed (60 ms). The audio leaves one frame late, so
/// the frame that opened the gate is sent whole (no clipped word start). With the gate off (push to talk) neither gate
/// runs and the envelope stays open.
#[derive(Clone, Debug)]
pub struct InputStage {
    voice: VoiceStage,
    gate: SensitivityGate,
    gain: f32,
    delayed: [f32; FRAME_SAMPLES],
    env: f32,
    target: f32,
    frames: u64,
}

impl InputStage {
    pub fn new(cfg: InputConfig) -> Self {
        Self {
            voice: VoiceStage::default(),
            gate: SensitivityGate::new(cfg.gate),
            gain: cfg.sanitized_gain(),
            delayed: [0.0; FRAME_SAMPLES],
            env: 0.0,
            target: 0.0,
            frames: 0,
        }
    }

    /// New settings, from the next frame on; the measured room is kept.
    pub fn configure(&mut self, cfg: InputConfig) {
        let was = self.gate.enabled();
        self.gate.configure(cfg.gate);
        if self.gate.enabled() != was {
            // Into or out of push to talk: the voice gate starts closed, with nothing buffered.
            self.voice.reset();
        }
        self.gain = cfg.sanitized_gain();
    }

    /// The threshold in force (dB).
    pub fn threshold(&self) -> f32 {
        self.gate.threshold()
    }

    /// One 10 ms frame in, with its voice probability; the previous one out through the envelope, in -1..1 before any
    /// clamp. `input` and `out` are [`FRAME_SAMPLES`] long. Under voice activity a frame without a probability
    /// ([`Voice::Unknown`]) is not sent.
    pub fn process(&mut self, input: &[i16], voice: Voice, out: &mut [f32]) -> Staged {
        let mut now = [0.0f32; FRAME_SAMPLES];
        for (slot, s) in now.iter_mut().zip(input) {
            *slot = (f32::from(*s) / 32768.0) * self.gain;
        }
        self.frames += 1;
        let now_ms = self.frames as f64 * FRAME_MS;
        // The level gate on the frame as it comes, so its line stays the room's floor plus 15 dB (not the voice gate's
        // silence): a soft sound RNNoise takes for a voice stays under it.
        let sum: f32 = now.iter().map(|x| x * x).sum();
        let db = db_of((sum / FRAME_SAMPLES as f32).sqrt());
        let level = self.gate.update(db, now_ms);
        // The voice gate; `now` becomes the frame it releases (20 ms late for a frame's own probability).
        let voiced = !self.gate.enabled() || self.voice.process(&mut now, voice, now_ms);
        let open = level && voiced;
        if !voiced {
            // A closed voice gate cuts at once (onset-gate.ts fills zeros).
            now.fill(0.0);
        }
        self.target = if open { 1.0 } else { 0.0 };
        for (slot, delayed) in out.iter_mut().zip(self.delayed) {
            if self.env < self.target {
                self.env = (self.env + 1.0 / ATTACK_SAMPLES).min(self.target);
            } else if self.env > self.target {
                self.env = (self.env - 1.0 / RELEASE_SAMPLES).max(self.target);
            }
            *slot = delayed * self.env;
        }
        self.delayed = now;
        Staged { db, open }
    }

    /// [`process`](Self::process) in place on 16-bit samples, clamped: what the call sends. A closed gate whose ramp is
    /// down writes exact zeros.
    pub fn process_samples(&mut self, samples: &mut [i16], voice: Voice) -> Staged {
        let mut out = [0.0f32; FRAME_SAMPLES];
        let staged = self.process(samples, voice, &mut out);
        for (s, x) in samples.iter_mut().zip(out) {
            *s = (x.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        }
        staged
    }

    /// A mute (input-stage-worklet.ts `clear`): nothing captured before it is sent after it. The delay line, the voice
    /// gate's onset buffer and the envelope start over and both gates close; the measured room is kept.
    pub fn clear(&mut self) {
        self.voice.reset();
        self.delayed = [0.0; FRAME_SAMPLES];
        self.env = 0.0;
        self.target = 0.0;
        self.gate.reset();
    }

    /// A new capture (another device or another noise mode; input-stage-worklet.ts `restart`): silence first, and the
    /// room is measured again from the start.
    pub fn restart(&mut self) {
        self.clear();
        self.gate.reset_floor();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(gate: &mut SensitivityGate, db: f32, frames: u32, from_ms: f64) -> (bool, f64) {
        let mut now = from_ms;
        let mut open = false;
        for _ in 0..frames {
            now += FRAME_MS;
            open = gate.update(db, now);
        }
        (open, now)
    }

    fn manual(threshold_db: f32) -> SensitivityGate {
        SensitivityGate::new(SensitivityConfig {
            enabled: true,
            auto: false,
            threshold_db,
        })
    }

    #[test]
    fn a_level_under_a_manual_threshold_is_not_sent() {
        // sensitivity.spec.ts: the fake microphone's tone (about -9 dBFS) under a line at 0 dB is not heard.
        let mut gate = manual(0.0);
        let (open, _) = run(&mut gate, -9.0, 100, 0.0);
        assert!(!open);
        // With the line at -100 dB it is heard.
        gate.configure(SensitivityConfig {
            enabled: true,
            auto: false,
            threshold_db: -100.0,
        });
        assert!(gate.update(-9.0, 1010.0));
    }

    #[test]
    fn one_frame_over_the_line_opens_and_the_hold_keeps_it_open() {
        let mut gate = manual(-50.0);
        let (_, now) = run(&mut gate, -90.0, 5, 0.0);
        assert!(gate.update(-40.0, now + 10.0));
        // Quiet again: open for the hold (300 ms), closed after it.
        let (open, _) = run(&mut gate, -90.0, 30, now + 10.0);
        assert!(open, "30 frames = 300 ms: still held");
        assert!(!gate.update(-90.0, now + 10.0 + 310.0 + 10.0));
    }

    #[test]
    fn a_disabled_gate_stays_open() {
        let mut gate = SensitivityGate::new(SensitivityConfig {
            enabled: false,
            auto: false,
            threshold_db: 0.0,
        });
        assert!(gate.update(-100.0, 10.0));
    }

    #[test]
    fn automatic_starts_at_minus_48_then_follows_the_floor_plus_15() {
        let mut gate = SensitivityGate::default();
        assert_eq!(gate.threshold(), -48.0);
        // A room at -60 dB: after the first 100 ms block the floor is -60, the line -45.
        run(&mut gate, -60.0, 10, 0.0);
        assert_eq!(gate.threshold(), -45.0);
        // Never below -70 or above -30.
        let mut quiet = SensitivityGate::default();
        run(&mut quiet, -100.0, 10, 0.0);
        assert_eq!(quiet.threshold(), -70.0);
        let mut loud = SensitivityGate::default();
        run(&mut loud, -5.0, 10, 0.0);
        assert_eq!(loud.threshold(), -30.0);
    }

    #[test]
    fn the_floor_rises_slowly_toward_a_louder_room() {
        let mut gate = SensitivityGate::default();
        run(&mut gate, -80.0, 10, 0.0);
        assert_eq!(gate.threshold(), -65.0);
        // The window still holds the -80 block for 1.5 s, so the floor cannot rise yet.
        run(&mut gate, -40.0, 100, 100.0);
        assert_eq!(gate.threshold(), -65.0);
        // After the window moved on, the floor rises at most 6 dB per second.
        run(&mut gate, -40.0, 100, 1100.0);
        let t = gate.threshold();
        assert!(t > -65.0 && t < -25.0, "{t}");
    }

    #[test]
    fn reset_floor_measures_the_room_again() {
        let mut gate = SensitivityGate::default();
        run(&mut gate, -60.0, 10, 0.0);
        gate.reset_floor();
        assert_eq!(gate.threshold(), AUTO_START_DB);
    }

    #[test]
    fn db_of_clamps_and_a_silent_frame_is_minus_100() {
        assert_eq!(db_of(0.0), -100.0);
        assert_eq!(db_of(1.0), 0.0);
        assert_eq!(db_of(2.0), 0.0);
        assert!((db_of(0.1) + 20.0).abs() < 1e-4);
        assert_eq!(db_of(1e-9), -100.0);
    }

    #[test]
    fn a_non_finite_threshold_reads_as_the_default() {
        let cfg = SensitivityConfig {
            enabled: true,
            auto: false,
            threshold_db: f32::NAN,
        };
        assert_eq!(cfg.sanitized().threshold_db, -50.0);
        assert_eq!(
            SensitivityConfig {
                threshold_db: 40.0,
                ..cfg
            }
            .sanitized()
            .threshold_db,
            0.0
        );
    }
}
