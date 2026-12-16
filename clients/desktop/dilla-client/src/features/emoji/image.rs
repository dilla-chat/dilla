//! The custom emoji pipeline (wire 10): what a chosen file may be and the stored form it becomes. It is the avatars'
//! pipeline under an emoji's own caps ([`crate::features::avatars::image::probe_with`], the same decoders and the same
//! GIF encoder): a file is probed from its headers, decoded under limits, fitted into 128 x 128 on transparent padding
//! (never cropped), and encoded as a PNG; an animation is a GIF of at most the bytes left after its PNG still of frame
//! one. A received emoji is decoded by the avatars' `decode_stored` (an emoji's meta is a picture meta). Every function
//! is pure, so a caller runs them on a blocking thread.

use std::time::Duration;

use ::image::codecs::png::PngEncoder;
use ::image::imageops::{self, FilterType};
use ::image::{ExtendedColorType, ImageEncoder, ImageFormat, RgbaImage};
pub use dilla_core::assets::MAX_EMOJI_STORED;
use dilla_core::assets::{Part, PictureMeta, PictureMime};

use crate::features::avatars::image::{
    PictureLimits, PictureRefused, animated_alloc, decode_rgba, encode_gif, for_each_frame, limits,
    probe_with, still_alloc, thin,
};

/// The most a chosen file may be (2 MiB).
pub const MAX_EMOJI_INPUT: usize = 2_097_152;
/// The longest side of a chosen picture, decoded, still or animated.
pub const MAX_EMOJI_SIDE_IN: u32 = 1024;
/// The most frames an animation has.
pub const MAX_EMOJI_FRAMES: usize = 120;
/// The longest an animation lasts.
pub const MAX_EMOJI_DURATION: Duration = Duration::from_millis(10_000);
/// The side of a stored emoji.
pub const EMOJI_OUT: u32 = 128;
/// The most plaintext an emoji may hold: its GIF and its still together, so the sealed bytes stay within
/// [`MAX_EMOJI_STORED`]. The GIF's own budget is this minus the still's measured size ([`gif_budget`]), never an
/// assumed one.
pub const MAX_EMOJI_PLAIN: usize = MAX_EMOJI_STORED - 16;

/// What a chosen emoji file is held to.
pub const EMOJI_LIMITS: PictureLimits = PictureLimits {
    max_input: MAX_EMOJI_INPUT,
    still_side: MAX_EMOJI_SIDE_IN,
    animated_side: MAX_EMOJI_SIDE_IN,
    max_frames: MAX_EMOJI_FRAMES,
    max_duration: MAX_EMOJI_DURATION,
};

/// The bytes an animation's GIF may take when its still is `still_len` bytes: what is left of [`MAX_EMOJI_PLAIN`].
pub fn gif_budget(still_len: usize) -> usize {
    MAX_EMOJI_PLAIN.saturating_sub(still_len)
}

/// An emoji ready to seal: its plaintext (a still's PNG, or an animation's `[gif][still]`) and the meta that says where
/// each part is (128 x 128, a PNG or a GIF).
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct ProcessedEmoji {
    pub plain: Vec<u8>,
    pub picture: PictureMeta,
}

/// `img` fitted into 128 x 128, centred on transparent padding: scaled (up or down) until its longer side is 128, its
/// proportions kept.
fn fit(img: &RgbaImage) -> RgbaImage {
    let (w, h) = img.dimensions();
    let scale = f64::from(EMOJI_OUT) / f64::from(w.max(h).max(1));
    let size = |side: u32| ((f64::from(side) * scale).round() as u32).clamp(1, EMOJI_OUT);
    let (nw, nh) = (size(w), size(h));
    let scaled;
    let inner = if (nw, nh) == (w, h) {
        img
    } else {
        scaled = imageops::resize(img, nw, nh, FilterType::Lanczos3);
        &scaled
    };
    let mut canvas = RgbaImage::new(EMOJI_OUT, EMOJI_OUT);
    imageops::replace(
        &mut canvas,
        inner,
        i64::from((EMOJI_OUT - nw) / 2),
        i64::from((EMOJI_OUT - nh) / 2),
    );
    canvas
}

fn encode_png(img: &RgbaImage) -> Result<Vec<u8>, PictureRefused> {
    let (w, h) = img.dimensions();
    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(img.as_raw(), w, h, ExtendedColorType::Rgba8)
        .map_err(|_| PictureRefused::Undecodable)?;
    Ok(png)
}

/// The GIF of `frames` with every `k`-th frame kept (the delays of the frames dropped added to the one kept before
/// them) for the smallest `k` that makes it at most `budget` bytes. The next `k` is estimated from the size so far, so a
/// large animation is not encoded once per `k`; each result is checked, so the answer always fits.
fn fit_gif(frames: &[(RgbaImage, u64)], budget: usize) -> Result<Vec<u8>, PictureRefused> {
    let n = frames.len();
    let mut k = 1usize;
    while k <= n {
        let kept = n.div_ceil(k);
        let gif = if k == 1 {
            encode_gif(frames)?
        } else {
            encode_gif(&thin(frames, k))?
        };
        if gif.len() <= budget {
            return Ok(gif);
        }
        // The frames that would fit if the size were proportional to their count; never the same `k` again.
        let fitting = (kept as u128 * budget as u128 / gif.len().max(1) as u128) as usize;
        let next = if fitting == 0 { n } else { n.div_ceil(fitting) };
        k = next.max(k + 1);
    }
    Err(PictureRefused::AnimatedTooLarge)
}

/// Makes the stored emoji of `bytes`: a PNG, or for an animation a GIF with a PNG still of its first frame, every one
/// fitted into 128 x 128. An animation drops frames evenly until it fits; [`PictureRefused::AnimatedTooLarge`] when
/// even one frame does not.
pub fn process_emoji(bytes: &[u8]) -> Result<ProcessedEmoji, PictureRefused> {
    let probe = probe_with(bytes, &EMOJI_LIMITS)?;
    let part = |offset: usize, len: usize| -> Result<Part, PictureRefused> {
        Ok(Part {
            offset: u32::try_from(offset).map_err(|_| PictureRefused::Undecodable)?,
            len: u32::try_from(len).map_err(|_| PictureRefused::Undecodable)?,
        })
    };
    let side = u16::try_from(EMOJI_OUT).map_err(|_| PictureRefused::Undecodable)?;
    let (plain, picture) = if probe.animated {
        let format = ::image::guess_format(bytes).map_err(|_| PictureRefused::Format)?;
        if !matches!(format, ImageFormat::Gif | ImageFormat::WebP) {
            return Err(PictureRefused::Format);
        }
        let mut frames: Vec<(RgbaImage, u64)> = Vec::new();
        let mut total = 0u64;
        let lim = limits(probe.w, probe.h, animated_alloc(probe.w, probe.h));
        for_each_frame(bytes, format, lim, |img, ms| {
            if frames.len() >= MAX_EMOJI_FRAMES {
                return Err(PictureRefused::TooManyFrames);
            }
            total += ms;
            if total > MAX_EMOJI_DURATION.as_millis() as u64 {
                return Err(PictureRefused::TooLong);
            }
            if img.dimensions() != (probe.w, probe.h) {
                return Err(PictureRefused::Undecodable);
            }
            frames.push((fit(&img), ms));
            Ok(())
        })?;
        let cover = frames.first().ok_or(PictureRefused::Undecodable)?;
        let still = encode_png(&cover.0)?;
        let gif = fit_gif(&frames, gif_budget(still.len()))?;
        let main = part(0, gif.len())?;
        let still_part = part(gif.len(), still.len())?;
        let mut plain = gif;
        plain.extend_from_slice(&still);
        (
            plain,
            PictureMeta {
                mime: PictureMime::Gif,
                animated: true,
                width: side,
                height: side,
                main,
                still: Some(still_part),
            },
        )
    } else {
        let img = decode_rgba(
            bytes,
            limits(
                MAX_EMOJI_SIDE_IN,
                MAX_EMOJI_SIDE_IN,
                still_alloc(MAX_EMOJI_SIDE_IN, MAX_EMOJI_SIDE_IN),
            ),
        )?;
        if img.dimensions() != (probe.w, probe.h) {
            return Err(PictureRefused::Undecodable);
        }
        let png = encode_png(&fit(&img))?;
        let main = part(0, png.len())?;
        (
            png,
            PictureMeta {
                mime: PictureMime::Png,
                animated: false,
                width: side,
                height: side,
                main,
                still: None,
            },
        )
    };
    if plain.len() > MAX_EMOJI_PLAIN {
        return Err(PictureRefused::AnimatedTooLarge);
    }
    picture
        .check(plain.len() as u64)
        .map_err(|_| PictureRefused::Undecodable)?;
    Ok(ProcessedEmoji { plain, picture })
}

/// A name for a file picked as an emoji: its stem with every character outside `[A-Za-z0-9_]` made `_`, runs of `_`
/// collapsed, cut to 32 and padded with `_` to 2 (`Party Parrot!.gif` is `Party_Parrot_`, `x.png` is `x_`).
pub fn default_name(file_name: &str) -> String {
    let base = file_name.rsplit(['/', '\\']).next().unwrap_or(file_name);
    let stem = base.rsplit_once('.').map_or(base, |(stem, _)| stem);
    let mut out = String::new();
    for c in stem.chars() {
        let c = if c.is_ascii_alphanumeric() || c == '_' {
            c
        } else {
            '_'
        };
        if c == '_' && out.ends_with('_') {
            continue;
        }
        out.push(c);
    }
    out.truncate(32);
    while out.len() < 2 {
        out.push('_');
    }
    out
}
