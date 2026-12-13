//! The canonical clip (spec § 6): a WAV file, PCM 16-bit little-endian, one channel, 48 000 Hz, at most 480 000
//! samples (10 s). [`canonical_wav`] writes it; [`validate_clip`] checks a clip a receiver opened before its first use
//! (the GCM tag is the core's `open_sound`). A clip that fails is marked bad and never fetched again.

use std::sync::Arc;

/// The canonical clip's rate.
pub const SAMPLE_RATE: u32 = 48_000;
/// The most samples a clip holds: 10 s at 48 kHz.
pub const MAX_SAMPLES: usize = 480_000;
/// The canonical header's length: `RIFF`, `WAVE`, a 16-byte `fmt ` chunk and the `data` chunk's header.
pub const HEADER_LEN: usize = 44;

/// Why a clip was refused. Never carries a byte of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ClipError {
    /// Not a RIFF/WAVE file, or its chunks run past the end.
    #[error("E_CLIP_SHAPE")]
    Shape,
    /// A `fmt ` chunk that is not PCM 1, mono, 48 000 Hz, 16 bits.
    #[error("E_CLIP_FORMAT")]
    Format,
    /// More than [`MAX_SAMPLES`] samples, or none.
    #[error("E_CLIP_LENGTH")]
    Length,
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// The clip's samples, after checking the WAV header's fixed shape: `RIFF` … `WAVE`, a `fmt ` chunk with format 1
/// (PCM), 1 channel, 48 000 Hz, 16 bits (block align 2, byte rate 96 000), then a `data` chunk of at most
/// [`MAX_SAMPLES`] samples. Chunks other than `fmt ` and `data` (a `LIST`, say) are skipped; a `data` chunk before the
/// `fmt ` chunk, an odd data length or a chunk that runs past the end is refused.
pub fn validate_clip(bytes: &[u8]) -> Result<Arc<[i16]>, ClipError> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(ClipError::Shape);
    }
    let mut at = 12usize;
    let mut fmt_ok = false;
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let len = u32_at(bytes, at + 4).ok_or(ClipError::Shape)? as usize;
        let body = at + 8;
        let end = body.checked_add(len).ok_or(ClipError::Shape)?;
        if end > bytes.len() {
            return Err(ClipError::Shape);
        }
        match id {
            b"fmt " => {
                if len < 16 {
                    return Err(ClipError::Shape);
                }
                let format = u16_at(bytes, body).ok_or(ClipError::Shape)?;
                let channels = u16_at(bytes, body + 2).ok_or(ClipError::Shape)?;
                let rate = u32_at(bytes, body + 4).ok_or(ClipError::Shape)?;
                let byte_rate = u32_at(bytes, body + 8).ok_or(ClipError::Shape)?;
                let align = u16_at(bytes, body + 12).ok_or(ClipError::Shape)?;
                let bits = u16_at(bytes, body + 14).ok_or(ClipError::Shape)?;
                if format != 1
                    || channels != 1
                    || rate != SAMPLE_RATE
                    || bits != 16
                    || align != 2
                    || byte_rate != SAMPLE_RATE * 2
                {
                    return Err(ClipError::Format);
                }
                fmt_ok = true;
            }
            b"data" => {
                if !fmt_ok || !len.is_multiple_of(2) {
                    return Err(ClipError::Shape);
                }
                let n = len / 2;
                if n == 0 || n > MAX_SAMPLES {
                    return Err(ClipError::Length);
                }
                return Ok(bytes[body..end]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| i16::from_le_bytes(*c))
                    .collect());
            }
            _ => {}
        }
        // RIFF chunks are padded to an even length.
        at = end + (len & 1);
    }
    Err(ClipError::Shape)
}

/// The canonical clip of `samples` (mono, 48 kHz): the 44-byte header and the samples, little-endian. The caller keeps
/// to [`MAX_SAMPLES`]; [`validate_clip`] refuses more.
pub fn canonical_wav(samples: &[i16]) -> Vec<u8> {
    let data = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(HEADER_LEN + samples.len() * 2);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    out.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(format: u16, channels: u16, rate: u32, bits: u16, data_len: u32) -> Vec<u8> {
        let align = channels * bits / 8;
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_len).to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&format.to_le_bytes());
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * u32::from(align)).to_le_bytes());
        out.extend_from_slice(&align.to_le_bytes());
        out.extend_from_slice(&bits.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_len.to_le_bytes());
        out.resize(out.len() + data_len as usize, 0);
        out
    }

    #[test]
    fn validate_clip_rejects_each_bad_shape() {
        // The canonical shape passes.
        assert_eq!(
            validate_clip(&header(1, 1, 48_000, 16, 200)).unwrap().len(),
            100
        );
        // Stereo, 44.1 kHz, 8-bit and a non-PCM format (3, IEEE float) are each refused by the fmt check.
        assert_eq!(
            validate_clip(&header(1, 2, 48_000, 16, 200)),
            Err(ClipError::Format)
        );
        assert_eq!(
            validate_clip(&header(1, 1, 44_100, 16, 200)),
            Err(ClipError::Format)
        );
        assert_eq!(
            validate_clip(&header(1, 1, 48_000, 8, 200)),
            Err(ClipError::Format)
        );
        assert_eq!(
            validate_clip(&header(3, 1, 48_000, 16, 200)),
            Err(ClipError::Format)
        );
        // A truncated header: cut inside the fmt chunk, and a data chunk that claims more than is there.
        let whole = header(1, 1, 48_000, 16, 200);
        assert_eq!(validate_clip(&whole[..30]), Err(ClipError::Shape));
        assert_eq!(validate_clip(&whole[..60]), Err(ClipError::Shape));
        assert_eq!(validate_clip(b"RIFF"), Err(ClipError::Shape));
        let mut not_wave = whole.clone();
        not_wave[8..12].copy_from_slice(b"AVI ");
        assert_eq!(validate_clip(&not_wave), Err(ClipError::Shape));
        // 480 001 samples is one past the cap; 480 000 is the cap.
        assert_eq!(
            validate_clip(&header(1, 1, 48_000, 16, 2 * 480_001)),
            Err(ClipError::Length)
        );
        assert_eq!(
            validate_clip(&header(1, 1, 48_000, 16, 2 * 480_000))
                .unwrap()
                .len(),
            480_000
        );
        // No samples at all.
        assert_eq!(
            validate_clip(&header(1, 1, 48_000, 16, 0)),
            Err(ClipError::Length)
        );
    }

    #[test]
    fn canonical_wav_round_trips_through_validate() {
        let samples: Vec<i16> = (0..4_800)
            .map(|i| ((i * 37) % 65_536 - 32_768) as i16)
            .collect();
        let wav = canonical_wav(&samples);
        assert_eq!(wav.len(), HEADER_LEN + samples.len() * 2);
        let back = validate_clip(&wav).unwrap();
        assert_eq!(&back[..], &samples[..]);
        // A chunk before `data` (a LIST) is skipped.
        let mut listed = wav[..36].to_vec();
        listed.extend_from_slice(b"LIST");
        listed.extend_from_slice(&3u32.to_le_bytes());
        listed.extend_from_slice(&[1, 2, 3, 0]);
        listed.extend_from_slice(&wav[36..]);
        assert_eq!(&validate_clip(&listed).unwrap()[..], &samples[..]);
    }
}
