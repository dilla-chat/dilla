//! The canonical clip (spec § 6, Adding): a picked file is decoded with the decoders the inline player already has
//! ([`open_audio`]), downmixed to mono, resampled to 48 kHz, trimmed to the person's selection, levelled to voice
//! loudness and written as the canonical WAV (`dilla_client`'s `canonical_wav`). Its waveform is drawn by the add
//! dialog.
//!
//! The picked file stays in memory: it is read through the [`Zeroizing`] buffer and nothing is written to disk.

use std::sync::Arc;

use dilla_client::features::soundboard::clip::{SAMPLE_RATE, canonical_wav};
use dilla_media::resample::Linear;
use zeroize::{Zeroize, Zeroizing};

use crate::screens::attachments::media::{MediaDecoder, open_audio};

/// The largest picked file decoded: 50 MB (spec § Limits).
pub const MAX_INPUT_BYTES: usize = 50_000_000;
/// The longest picked file decoded: 10 minutes (spec § Limits).
pub const MAX_DECODED_MS: u32 = 10 * 60 * 1000;
/// The longest clip: 10 s, 480 000 samples at 48 kHz (spec § Limits).
pub const MAX_CLIP_MS: u32 = 10_000;
/// The shortest clip: 10 ms; a shorter selection is refused like an unreadable file (Review Focus 1).
pub const MIN_CLIP_MS: u32 = 10;
/// Voice loudness: every clip is levelled to this RMS level.
pub const TARGET_RMS_DBFS: f32 = -20.0;
/// No levelled sample goes above this peak level.
pub const PEAK_DBFS: f32 = -1.0;
/// Below this RMS a clip counts as silence and is left as it is (no division by zero, no noise floor raised).
const SILENCE_RMS: f64 = 1e-6;
/// Samples per millisecond at 48 kHz.
const PER_MS: usize = (SAMPLE_RATE / 1000) as usize;

/// Why a picked file or a selection gives no clip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeError {
    /// The file is over [`MAX_INPUT_BYTES`].
    TooLarge,
    /// It decodes to more than [`MAX_DECODED_MS`].
    TooLong,
    /// No decoder here reads it, or it holds no audio.
    Unreadable,
    /// The selection is over [`MAX_CLIP_MS`], under [`MIN_CLIP_MS`], or empty.
    Selection,
}

/// The part of the decoded file the person chose, in milliseconds from its start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub start_ms: u32,
    pub end_ms: u32,
}

/// A decoded file: mono samples at 48 kHz, in -1.0 to 1.0. They are the plaintext of a sound that becomes an end-to-end
/// encrypted asset, so they are zeroized when it goes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Decoded {
    pub mono: Vec<f32>,
    pub duration_ms: u32,
}

impl Drop for Decoded {
    fn drop(&mut self) {
        self.mono.zeroize();
    }
}

/// Appends `src` to `dst`, growing it by hand so that no outgrown buffer is freed without being zeroized (a plain
/// `Vec` leaves its old allocation as it was when it grows).
fn append(dst: &mut Zeroizing<Vec<f32>>, src: &[f32]) {
    if dst.capacity() - dst.len() < src.len() {
        let mut grown = Zeroizing::new(Vec::with_capacity(
            (dst.capacity() * 2).max(dst.len() + src.len()),
        ));
        grown.extend_from_slice(dst);
        *dst = grown;
    }
    dst.extend_from_slice(src);
}

fn dbfs(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

/// Decodes the picked file `bytes` (typed by `mime`): every channel averaged into one, resampled to 48 kHz. A file over
/// 50 MB is refused before it is read, and one that decodes to more than 10 minutes as soon as it does.
pub fn decode_file(bytes: Arc<Zeroizing<Vec<u8>>>, mime: &str) -> Result<Decoded, DecodeError> {
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(DecodeError::TooLarge);
    }
    let mut decoder = open_audio(bytes, mime).map_err(|_| DecodeError::Unreadable)?;
    let channels = usize::from(decoder.channels());
    let rate = decoder.sample_rate();
    if channels == 0 || rate == 0 {
        return Err(DecodeError::Unreadable);
    }
    let max_frames = u64::from(rate) * u64::from(MAX_DECODED_MS / 1000);
    let mut resampler = (rate != SAMPLE_RATE).then(|| Linear::new(rate, SAMPLE_RATE));
    let mut frames: u64 = 0;
    // Every buffer that holds the file's samples is zeroized when it goes (review m7).
    let mut block_mono: Zeroizing<Vec<f32>> = Zeroizing::new(Vec::new());
    let mut resampled: Zeroizing<Vec<f32>> = Zeroizing::new(Vec::new());
    let mut mono: Zeroizing<Vec<f32>> = Zeroizing::new(Vec::new());
    while let Some(block) = decoder.next_block() {
        let block = Zeroizing::new(block);
        frames += (block.len() / channels) as u64;
        if frames > max_frames {
            return Err(DecodeError::TooLong);
        }
        block_mono.clear();
        block_mono.extend(block.chunks_exact(channels).map(|frame| {
            let sum: f32 = frame
                .iter()
                .map(|s| if s.is_finite() { *s } else { 0.0 })
                .sum();
            sum / channels as f32
        }));
        match resampler.as_mut() {
            Some(r) => {
                resampled.clear();
                r.run(&block_mono, &mut resampled);
                append(&mut mono, &resampled);
            }
            None => append(&mut mono, &block_mono),
        }
    }
    if mono.is_empty() {
        return Err(DecodeError::Unreadable);
    }
    let duration_ms = (mono.len() / PER_MS) as u32;
    Ok(Decoded {
        mono: std::mem::take(&mut *mono),
        duration_ms,
    })
}

/// Levels `samples` in place to voice loudness: one gain that brings the RMS level to −20 dBFS, lowered where needed so
/// that no peak goes above −1 dBFS. A loud clip is never left louder than −20 dBFS RMS; silence stays silent; a sample
/// that is not a number becomes 0.
pub fn level(samples: &mut [f32]) {
    for s in samples.iter_mut() {
        if !s.is_finite() {
            *s = 0.0;
        }
    }
    if samples.is_empty() {
        return;
    }
    let energy: f64 = samples.iter().map(|s| f64::from(*s) * f64::from(*s)).sum();
    let rms = (energy / samples.len() as f64).sqrt();
    if rms < SILENCE_RMS {
        return;
    }
    let peak = samples.iter().fold(0f32, |m, s| m.max(s.abs()));
    let gain = (f64::from(dbfs(TARGET_RMS_DBFS)) / rms)
        .min(f64::from(dbfs(PEAK_DBFS)) / f64::from(peak)) as f32;
    for s in samples.iter_mut() {
        *s *= gain;
    }
}

/// The canonical clip of `sel` in `decoded`: trimmed (a selection past the end stops at the end), levelled, as 16-bit
/// samples in the canonical WAV, with its length in milliseconds. A selection over 10 000 ms or under 10 ms is refused.
pub fn canonical(decoded: &Decoded, sel: Selection) -> Result<(Vec<u8>, u32), DecodeError> {
    if sel.end_ms <= sel.start_ms {
        return Err(DecodeError::Selection);
    }
    let asked = sel.end_ms - sel.start_ms;
    if asked > MAX_CLIP_MS {
        return Err(DecodeError::Selection);
    }
    let start = (sel.start_ms as usize * PER_MS).min(decoded.mono.len());
    let end = (sel.end_ms as usize * PER_MS).min(decoded.mono.len());
    let duration_ms = ((end - start) / PER_MS) as u32;
    if duration_ms < MIN_CLIP_MS {
        return Err(DecodeError::Selection);
    }
    let mut clip = Zeroizing::new(decoded.mono[start..end].to_vec());
    level(&mut clip);
    let pcm: Zeroizing<Vec<i16>> = Zeroizing::new(
        clip.iter()
            .map(|s| (s.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16)
            .collect(),
    );
    Ok((canonical_wav(&pcm), duration_ms))
}

/// The waveform the add dialog draws: the peak of each of `buckets` equal parts of the decoded file, 0.0 to 1.0.
pub fn waveform(decoded: &Decoded, buckets: usize) -> Vec<f32> {
    peaks(&decoded.mono, buckets, |s| s.abs())
}

fn peaks<T: Copy>(samples: &[T], buckets: usize, level: impl Fn(T) -> f32) -> Vec<f32> {
    let n = samples.len();
    (0..buckets)
        .map(|i| {
            let (from, to) = (i * n / buckets, (i + 1) * n / buckets);
            samples[from..to]
                .iter()
                .fold(0f32, |m, s| m.max(level(*s)))
                .min(1.0)
        })
        .collect()
}

/// The bars the edit dialog draws of a stored clip: the peak of each of `parts` equal parts against the clip's loudest,
/// 0.0 to 1.0.
pub fn bars(samples: &[i16], parts: usize) -> Vec<f32> {
    let peaks = peaks(samples, parts, |s| f32::from(s).abs() / 32_768.0);
    let top = peaks.iter().fold(1e-6, |a: f32, p| a.max(*p));
    peaks.iter().map(|p| p / top).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dilla_client::features::soundboard::clip::{MAX_SAMPLES, validate_clip};

    /// The stored ciphertext's cap (spec § Limits): the canonical clip fits under it.
    const MAX_STORED: usize = 2_097_152;

    fn fixture(name: &str) -> Vec<u8> {
        let path = format!(
            "{}/tests/fixtures/sounds/{name}",
            env!("CARGO_MANIFEST_DIR")
        );
        std::fs::read(path).expect("the fixture (tests/fixtures/sounds/make.sh)")
    }

    /// The WAV fixture (pre-flight F14): 12 s of a 440 Hz tone, 44.1 kHz stereo 16-bit, written to a temporary directory
    /// (`TMPDIR`) and read back, as the dialog reads a picked file.
    fn tone_wav() -> Vec<u8> {
        let (rate, channels, secs) = (44_100u32, 2u16, 12u32);
        let frames = rate * secs;
        let data_len = frames * u32::from(channels) * 2;
        let mut w = Vec::with_capacity(44 + data_len as usize);
        w.extend_from_slice(b"RIFF");
        w.extend_from_slice(&(36 + data_len).to_le_bytes());
        w.extend_from_slice(b"WAVEfmt ");
        w.extend_from_slice(&16u32.to_le_bytes());
        w.extend_from_slice(&1u16.to_le_bytes());
        w.extend_from_slice(&channels.to_le_bytes());
        w.extend_from_slice(&rate.to_le_bytes());
        w.extend_from_slice(&(rate * u32::from(channels) * 2).to_le_bytes());
        w.extend_from_slice(&(channels * 2).to_le_bytes());
        w.extend_from_slice(&16u16.to_le_bytes());
        w.extend_from_slice(b"data");
        w.extend_from_slice(&data_len.to_le_bytes());
        for i in 0..frames {
            let v =
                ((i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * 16_000.0) as i16;
            for _ in 0..channels {
                w.extend_from_slice(&v.to_le_bytes());
            }
        }
        let dir = std::env::temp_dir().join(format!("dilla-sound-fixture-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("tone.wav");
        std::fs::write(&path, &w).expect("write tone.wav");
        let read = std::fs::read(&path).expect("read tone.wav");
        let _ = std::fs::remove_dir_all(&dir);
        read
    }

    fn rms(s: &[f32]) -> f32 {
        (s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32).sqrt()
    }

    fn peak(s: &[f32]) -> f32 {
        s.iter().fold(0f32, |m, x| m.max(x.abs()))
    }

    #[test]
    fn each_format_becomes_a_canonical_clip_within_10s_and_2mib() {
        let files = [
            ("tone.wav", tone_wav(), "audio/wav"),
            ("tone.mp3", fixture("tone.mp3"), "audio/mpeg"),
            ("tone.ogg", fixture("tone.ogg"), "audio/ogg"),
            ("tone.opus.ogg", fixture("tone.opus.ogg"), "audio/ogg"),
            ("tone.flac", fixture("tone.flac"), "audio/flac"),
        ];
        for (name, bytes, mime) in files {
            if name != "tone.wav" {
                assert!(bytes.len() <= 1_000_000, "{name} is over 1 MB");
            }
            let decoded = decode_file(Arc::new(Zeroizing::new(bytes)), mime)
                .unwrap_or_else(|e| panic!("{name}: {e:?}"));
            assert!(
                (11_900..=12_200).contains(&decoded.duration_ms),
                "{name}: {} ms",
                decoded.duration_ms
            );
            assert_eq!(
                canonical(
                    &decoded,
                    Selection {
                        start_ms: 0,
                        end_ms: 12_000
                    }
                ),
                Err(DecodeError::Selection),
                "{name}"
            );
            let (wav, ms) = canonical(
                &decoded,
                Selection {
                    start_ms: 0,
                    end_ms: 10_000,
                },
            )
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));
            assert_eq!(ms, 10_000, "{name}");
            assert!(wav.len() < MAX_STORED, "{name}: {} bytes", wav.len());
            let samples = validate_clip(&wav).unwrap_or_else(|e| panic!("{name}: {e:?}"));
            assert_eq!(samples.len(), 480_000, "{name}");
            assert!(samples.len() <= MAX_SAMPLES);
            // Levelled: the tone's RMS is at voice loudness, its peaks under the ceiling.
            let as_f32: Vec<f32> = samples.iter().map(|s| f32::from(*s) / 32767.0).collect();
            assert!(
                (rms(&as_f32) - dbfs(TARGET_RMS_DBFS)).abs() < 0.01,
                "{name}"
            );
            assert!(peak(&as_f32) <= dbfs(PEAK_DBFS) + 1e-3, "{name}");
            let wave = waveform(&decoded, 64);
            assert_eq!(wave.len(), 64);
            assert!(wave.iter().all(|p| (0.0..=1.0).contains(p)));
            assert!(wave[32] > 0.03, "{name}: the tone shows in its waveform");
        }
    }

    #[test]
    fn levelling_handles_silence_and_full_scale_and_tiny_selections() {
        // Silence stays silent, with no NaN, and is still a clip.
        let silent = Decoded {
            mono: vec![0.0; 48_000],
            duration_ms: 1_000,
        };
        let (wav, ms) = canonical(
            &silent,
            Selection {
                start_ms: 0,
                end_ms: 1_000,
            },
        )
        .expect("a silent clip is still added");
        assert_eq!(ms, 1_000);
        assert!(validate_clip(&wav).expect("valid").iter().all(|s| *s == 0));
        let mut zeros = vec![0.0f32; 480];
        level(&mut zeros);
        assert!(zeros.iter().all(|s| *s == 0.0));
        let mut empty: [f32; 0] = [];
        level(&mut empty);

        // A full-scale square wave comes down to voice loudness, never louder.
        let mut full: Vec<f32> = (0..48_000)
            .map(|i| if i % 96 < 48 { 1.0 } else { -1.0 })
            .collect();
        level(&mut full);
        assert!(rms(&full) <= dbfs(TARGET_RMS_DBFS) * 1.001);
        assert!(full.iter().all(|s| s.is_finite()));

        // A lone full-scale click in near-silence is held under the peak ceiling.
        let mut click = vec![0.001f32; 48_000];
        click[100] = 1.0;
        level(&mut click);
        assert!(peak(&click) <= dbfs(PEAK_DBFS) + 1e-6);
        assert!(rms(&click) <= dbfs(TARGET_RMS_DBFS));

        // A quiet tone is brought up to voice loudness.
        let mut quiet: Vec<f32> = (0..48_000)
            .map(|i| (i as f32 * 0.05).sin() * 0.01)
            .collect();
        level(&mut quiet);
        assert!((rms(&quiet) - dbfs(TARGET_RMS_DBFS)).abs() < 1e-3);

        // Not-a-number samples become silence, not NaN.
        let mut nan = vec![f32::NAN, f32::INFINITY, 0.5, -0.5];
        level(&mut nan);
        assert!(nan.iter().all(|s| s.is_finite()));

        // Under 10 ms is refused, like an unreadable file; 10 ms is a clip; an empty or reversed selection is refused.
        let tone = Decoded {
            mono: (0..48_000).map(|i| (i as f32 * 0.05).sin()).collect(),
            duration_ms: 1_000,
        };
        for (start_ms, end_ms) in [(0, 9), (500, 500), (600, 500)] {
            assert_eq!(
                canonical(&tone, Selection { start_ms, end_ms }),
                Err(DecodeError::Selection)
            );
        }
        let (wav, ms) = canonical(
            &tone,
            Selection {
                start_ms: 0,
                end_ms: 10,
            },
        )
        .expect("10 ms");
        assert_eq!((ms, validate_clip(&wav).expect("valid").len()), (10, 480));
        // A selection past the end stops at the end; one that starts there is under 10 ms.
        assert_eq!(
            canonical(
                &tone,
                Selection {
                    start_ms: 995,
                    end_ms: 2_000
                }
            ),
            Err(DecodeError::Selection)
        );
        assert_eq!(
            canonical(
                &tone,
                Selection {
                    start_ms: 500,
                    end_ms: 2_000
                }
            )
            .map(|(_, ms)| ms),
            Ok(500)
        );
    }

    #[test]
    fn oversized_input_refused() {
        let bytes = Arc::new(Zeroizing::new(vec![0u8; MAX_INPUT_BYTES + 1]));
        assert_eq!(decode_file(bytes, "audio/wav"), Err(DecodeError::TooLarge));
        // Not audio at all is unreadable.
        let junk = Arc::new(Zeroizing::new(vec![7u8; 4096]));
        assert_eq!(decode_file(junk, "audio/wav"), Err(DecodeError::Unreadable));
    }
}
