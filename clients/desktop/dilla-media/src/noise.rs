//! The microphone's noise suppression, the desktop's counterpart of the web client's Voice settings
//! (the retired web client's DeepFilterNet3 evaluation):
//!
//! - [`NoiseMode::Off`]: the samples pass unchanged.
//! - [`NoiseMode::Standard`]: libwebrtc's own noise suppressor (the audio processing module LiveKit
//!   ships; on a device microphone the ADM's software or hardware suppressor).
//! - [`NoiseMode::Enhanced`]: DeepFilterNet3 through `deep-filter-rt` (MIT OR Apache-2.0, the model
//!   embedded; its weights are licensed like the code since upstream 7b14b89, NOTICE.md of the
//!   crate), full band, 10 ms frames at 48 kHz, about 30 ms of added delay.
//!
//! Every mode takes and gives 10 ms of 48 kHz mono 16-bit samples ([`FRAME_SAMPLES`]), the frame
//! LiveKit's audio source takes.

use livekit::webrtc::native::apm::AudioProcessingModule;
#[cfg(feature = "enhanced-noise")]
use ndarray::Array2;

use crate::MediaError;

pub const RATE: u32 = 48_000;
/// 10 ms of mono audio at 48 kHz.
pub const FRAME_SAMPLES: usize = (RATE / 100) as usize;
/// The enhanced processor's per-frame budget the web client's evaluation enforces (p99 inference
/// under 8 ms of the 10 ms frame).
pub const ENHANCED_P99_BUDGET_MS: f64 = 8.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum NoiseMode {
    Off,
    #[default]
    Standard,
    Enhanced,
}

impl NoiseMode {
    pub const ALL: [NoiseMode; 3] = [NoiseMode::Off, NoiseMode::Standard, NoiseMode::Enhanced];

    /// The processor's name as the settings show it.
    pub fn processor(self) -> &'static str {
        match self {
            NoiseMode::Off => "off",
            NoiseMode::Standard => "WebRTC",
            NoiseMode::Enhanced => "DeepFilterNet3",
        }
    }
}

/// The loaded enhanced model.
#[cfg(feature = "enhanced-noise")]
pub use deep_filter_rt::tract::DfTract as EnhancedModel;
/// Without the `enhanced-noise` feature there is no model: none can be made.
#[cfg(not(feature = "enhanced-noise"))]
pub enum EnhancedModel {}

/// Loads the enhanced model. The shipping loader is [`embedded_model`]; a test (or a build without
/// the weights) gives one that fails, and the microphone falls back to `Standard` visibly
/// ([`crate::MediaEvent::EnhancedUnavailable`]).
pub type ModelLoader = std::sync::Arc<dyn Fn() -> Result<EnhancedModel, MediaError> + Send + Sync>;

/// DeepFilterNet3 with the weights embedded in `deep-filter-rt`.
#[cfg(feature = "enhanced-noise")]
pub fn embedded_model() -> Result<EnhancedModel, MediaError> {
    let mut model = std::panic::catch_unwind(EnhancedModel::default)
        .map_err(|_| MediaError::Audio("the DeepFilterNet3 model did not load".into()))?;
    // The runtime leaves the second stage out where it takes the noise for low (over 20 dB), to save time. The model was
    // never taught that: in its training the second stage always replaced all below 4.8 kHz, so the first stage's gains
    // there mean nothing, and a voice in a quiet room dropped by 10 dB for as long as the stage was out.
    model.max_db_df_thresh = f32::INFINITY;
    Ok(model)
}

/// This build has no enhanced model (no `enhanced-noise` feature).
#[cfg(not(feature = "enhanced-noise"))]
pub fn embedded_model() -> Result<EnhancedModel, MediaError> {
    Err(MediaError::Audio(
        "this build has no DeepFilterNet3 model".into(),
    ))
}

enum Engine {
    Off,
    Standard(AudioProcessingModule),
    #[cfg(feature = "enhanced-noise")]
    Enhanced {
        df: Box<EnhancedModel>,
        input: Array2<f32>,
        output: Array2<f32>,
    },
}

/// One microphone's noise processor.
pub struct NoiseProcessor {
    mode: NoiseMode,
    engine: Engine,
}

impl NoiseProcessor {
    pub fn new(mode: NoiseMode) -> Result<Self, MediaError> {
        let engine = match mode {
            NoiseMode::Off => Engine::Off,
            // Noise suppression alone: echo cancellation and gain control belong to the device path.
            NoiseMode::Standard => {
                Engine::Standard(AudioProcessingModule::new(false, false, false, true))
            }
            NoiseMode::Enhanced => return Self::enhanced_from(embedded_model()?),
        };
        Ok(Self { mode, engine })
    }

    /// The enhanced processor around an already loaded model (the capture chain loads it through
    /// its [`ModelLoader`], so a missing model is a visible fallback, not a failure).
    #[cfg(feature = "enhanced-noise")]
    pub fn enhanced_from(df: EnhancedModel) -> Result<Self, MediaError> {
        if df.sr != RATE as usize || df.hop_size != FRAME_SAMPLES || df.ch != 1 {
            return Err(MediaError::Audio(format!(
                "DeepFilterNet3 runs at {} Hz, {} samples, {} channels",
                df.sr, df.hop_size, df.ch
            )));
        }
        Ok(Self {
            mode: NoiseMode::Enhanced,
            engine: Engine::Enhanced {
                input: Array2::zeros((1, FRAME_SAMPLES)),
                output: Array2::zeros((1, FRAME_SAMPLES)),
                df: Box::new(df),
            },
        })
    }

    /// No build without the `enhanced-noise` feature has a model to hand in.
    #[cfg(not(feature = "enhanced-noise"))]
    pub fn enhanced_from(model: EnhancedModel) -> Result<Self, MediaError> {
        match model {}
    }

    pub fn mode(&self) -> NoiseMode {
        self.mode
    }

    /// Processes one 10 ms frame in place. A frame of another length, or a processor failure, is
    /// an error and the frame is silenced: never a half-processed or unprocessed frame in a mode
    /// that promised suppression.
    pub fn process(&mut self, frame: &mut [i16]) -> Result<(), MediaError> {
        if frame.len() != FRAME_SAMPLES {
            frame.fill(0);
            return Err(MediaError::Audio(format!(
                "a frame is {FRAME_SAMPLES} samples, not {}",
                frame.len()
            )));
        }
        let result = match &mut self.engine {
            Engine::Off => Ok(()),
            Engine::Standard(apm) => apm
                .process_stream(frame, RATE as i32, 1)
                .map_err(|e| MediaError::Audio(e.message)),
            #[cfg(feature = "enhanced-noise")]
            Engine::Enhanced { df, input, output } => {
                for (d, s) in input.iter_mut().zip(frame.iter()) {
                    *d = f32::from(*s) / 32768.0;
                }
                match df.process(input.view(), output.view_mut()) {
                    Ok(_) => {
                        for (d, s) in frame.iter_mut().zip(output.iter()) {
                            *d = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
                        }
                        Ok(())
                    }
                    Err(e) => Err(MediaError::Audio(e.to_string())),
                }
            }
        };
        if result.is_err() {
            frame.fill(0);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The root mean square of `x` in dB.
    fn db(x: &[f64]) -> f64 {
        let power = x.iter().map(|s| s * s).sum::<f64>() / x.len() as f64;
        10.0 * power.max(1e-20).log10()
    }

    /// A voice in a quiet room, with the noise 20 dB under it, comes through at its own level and does not jump.
    #[cfg(feature = "enhanced-noise")]
    #[test]
    fn enhanced_keeps_a_voice_steady_in_a_little_noise() {
        // DeepFilterNet3's delay.
        const DELAY: usize = 1440;
        const LEAD: usize = 100 * FRAME_SAMPLES;
        // 48 kHz mono 16-bit after a header of 44 bytes.
        let voice: Vec<f64> = include_bytes!("../tests/data/speech.wav")[44..]
            .as_chunks()
            .0
            .iter()
            .map(|s| f64::from(i16::from_le_bytes(*s)) * 0.5)
            .collect();
        let mut clean = vec![0.0; LEAD];
        for _ in 0..2 {
            clean.extend(&voice);
        }
        clean.resize(clean.len().next_multiple_of(FRAME_SAMPLES), 0.0);

        // White noise, even over -peak to peak, whose power is a third of the peak's.
        let peak = 10f64.powf((db(&voice) - 20.0) / 20.0) * 3f64.sqrt();
        let mut x = 0x2545_f491_u32;
        let mut noise = || {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (f64::from(x) / f64::from(u32::MAX) * 2.0 - 1.0) * peak
        };
        let mut processor = NoiseProcessor::new(NoiseMode::Enhanced).unwrap();
        let mut out = Vec::new();
        for frame in clean.as_chunks::<FRAME_SAMPLES>().0 {
            let mut frame = frame.map(|s| (s + noise()).round() as i16);
            processor.process(&mut frame).unwrap();
            out.extend(frame.map(f64::from));
        }

        // The voice's frames within 20 dB of the loudest, by windows of 20 ms, and how much each was changed.
        let window = |x: &[f64], n: usize| db(&x[n * FRAME_SAMPLES..][..2 * FRAME_SAMPLES]);
        let frames = (out.len() - DELAY) / FRAME_SAMPLES - 1;
        let levels: Vec<f64> = (0..frames).map(|n| window(&clean, n)).collect();
        let loudest = levels.iter().copied().fold(f64::MIN, f64::max);
        let changes: Vec<Option<f64>> = levels
            .iter()
            .enumerate()
            .map(|(n, level)| (*level > loudest - 20.0).then(|| window(&out[DELAY..], n) - level))
            .collect();

        let heard = LEAD..out.len() - DELAY;
        let kept = db(&out[DELAY..][heard.clone()]) - db(&clean[heard]);
        let jump = changes
            .windows(2)
            .filter_map(|two| Some((two[1]? - two[0]?).abs()))
            .fold(0.0, f64::max);
        println!("level {kept:.1} dB, largest jump {jump:.1} dB");
        assert!(kept.abs() < 2.0, "the level changed by {kept:.1} dB");
        assert!(jump < 6.0, "a jump of {jump:.1} dB between two frames");
    }
}
