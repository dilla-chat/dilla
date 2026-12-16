//! The picture pipeline: what a chosen file may be ([`probe`], from headers only), the stored form it becomes
//! ([`process`]: crop, scale, encode) and what a received picture is decoded to ([`decode_stored`]). Every function is
//! pure, so a caller runs them on a blocking thread. A hostile header never allocates: the caps and the picture meta's
//! own size are checked from a header scan before any decode, and every decode runs under `image::Limits`.
//!
//! The stored forms (protocol/04): a still is 256 x 256, PNG or (when under half the PNG's size) JPEG; an animation is a
//! 128 x 128 GIF of at most 2 MiB plus a 256 x 256 still of its first frame. A picture's plaintext is `[main][still]`.

use std::io::Cursor;
use std::sync::Arc;
use std::time::Duration;

use ::image::codecs::gif::{GifDecoder, GifEncoder, Repeat};
use ::image::codecs::jpeg::JpegEncoder;
use ::image::codecs::png::PngEncoder;
use ::image::codecs::webp::WebPDecoder;
use ::image::imageops::{self, FilterType};
use ::image::metadata::Orientation;
use ::image::{
    AnimationDecoder, Delay, DynamicImage, ExtendedColorType, Frame, Frames, ImageDecoder,
    ImageEncoder, ImageFormat, ImageReader, Limits, RgbaImage,
};
use dilla_core::assets::{Part, PictureMeta, PictureMime};

use crate::features::attachments::{gif_frames, webp_frames};

/// The most a chosen file may be (10 MiB).
pub const MAX_INPUT_BYTES: usize = 10_485_760;
/// The longest side of a still, decoded.
pub const MAX_STILL_SIDE: u32 = 4096;
/// The longest side of an animation, decoded.
pub const MAX_ANIMATED_SIDE: u32 = 1024;
/// The most frames an animation has.
pub const MAX_FRAMES: usize = 300;
/// The longest an animation lasts.
pub const MAX_DURATION: Duration = Duration::from_millis(15_000);
/// The side of a stored still.
pub const STILL_OUT: u32 = 256;
/// The side of a stored animation.
pub const ANIMATED_OUT: u32 = 128;
/// The most the stored GIF of an animation may be (2 MiB).
pub const MAX_ANIMATED_BYTES: usize = 2_097_152;
/// The most a stored picture's ciphertext may be (3 MiB), and so its plaintext plus the 16-byte tag.
pub const MAX_STORED: u64 = 3_145_728;

/// The JPEG quality of a stored still.
const JPEG_QUALITY: u8 = 85;
/// The encoder speed of the stored GIF (1 is best and slowest, 30 fastest).
const GIF_SPEED: i32 = 10;
/// AES-GCM's tag, added to the plaintext by the seal.
const SEAL_OVERHEAD: u64 = 16;

/// A square of the source picture, in source pixels: the part the stored picture is made from.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct Crop {
    pub x: u32,
    pub y: u32,
    pub side: u32,
}

/// Why a picture was refused. Each variant has a string of its own (Task 7's `avatar.error.*`).
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum PictureRefused {
    /// Not a PNG, JPEG, WebP or GIF.
    Format,
    /// Over 10 MiB.
    TooLarge,
    /// A side or a frame over the decoded caps.
    TooManyPixels,
    /// An animation of more than 300 frames.
    TooManyFrames,
    /// An animation of more than 15 seconds.
    TooLong,
    /// An animation that cannot be made 2 MiB or less by dropping frames.
    AnimatedTooLarge,
    /// The bytes do not decode, or do not match what they claim.
    Undecodable,
}

impl PictureRefused {
    /// The strings table key of the refusal's line.
    pub fn key(self) -> &'static str {
        match self {
            Self::Format => "avatar.error.format",
            Self::TooLarge => "avatar.error.tooLarge",
            Self::TooManyPixels => "avatar.error.pixels",
            Self::TooManyFrames => "avatar.error.frames",
            Self::TooLong => "avatar.error.long",
            Self::AnimatedTooLarge => "avatar.error.animatedTooLarge",
            Self::Undecodable => "avatar.error.undecodable",
        }
    }
}

/// What the headers of a picture say.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct Probe {
    pub w: u32,
    pub h: u32,
    /// More than one frame, in a GIF or a WebP.
    pub animated: bool,
    pub frames: usize,
    pub duration: Duration,
}

/// A frame's delay as a viewer plays it: a missing or tiny delay is 100 ms, and every delay is a multiple of 10 ms (a
/// GIF counts in centiseconds).
fn norm_ms(ms: u64) -> u64 {
    if ms < 20 { 100 } else { (ms + 5) / 10 * 10 }
}

/// What a GIF's blocks say of its timing: the sum of its frames' delays. Like `gif_frames` it reads blocks and never
/// decodes.
fn gif_duration_ms(b: &[u8]) -> Option<u64> {
    let packed = *b.get(10)?;
    let mut at = 13
        + if packed & 0x80 != 0 {
            3 << ((packed & 7) + 1)
        } else {
            0
        };
    let skip_blocks = |mut at: usize| -> Option<usize> {
        loop {
            let len = usize::from(*b.get(at)?);
            at += 1 + len;
            if len == 0 {
                return Some(at);
            }
        }
    };
    let mut total = 0u64;
    let mut pending: Option<u64> = None;
    while let Some(&tag) = b.get(at) {
        match tag {
            0x2c => {
                total += norm_ms(pending.take().unwrap_or(0));
                let packed = *b.get(at + 9)?;
                at += 10
                    + if packed & 0x80 != 0 {
                        3 << ((packed & 7) + 1)
                    } else {
                        0
                    };
                at = skip_blocks(at + 1)?;
            }
            0x21 => {
                if b.get(at + 1) == Some(&0xf9) && b.get(at + 2) == Some(&4) {
                    let cs = u16::from_le_bytes([*b.get(at + 4)?, *b.get(at + 5)?]);
                    pending = Some(u64::from(cs) * 10);
                }
                at = skip_blocks(at + 2)?;
            }
            _ => break,
        }
    }
    Some(total)
}

/// What an animated WebP's `ANMF` chunks say: the sum of their durations and the largest frame side.
fn webp_scan(b: &[u8]) -> (u64, u32, u32) {
    let (mut total, mut max_w, mut max_h) = (0u64, 0u32, 0u32);
    let mut at = 12usize;
    while at.saturating_add(8) <= b.len() {
        let len = u32::from_le_bytes([b[at + 4], b[at + 5], b[at + 6], b[at + 7]]) as usize;
        if &b[at..at + 4] == b"ANMF"
            && let Some(p) = b.get(at + 8..at + 24)
        {
            let u24 = |i: usize| u32::from_le_bytes([p[i], p[i + 1], p[i + 2], 0]);
            max_w = max_w.max(u24(6) + 1);
            max_h = max_h.max(u24(9) + 1);
            total += norm_ms(u64::from(u24(12)));
        }
        at = at.saturating_add(8).saturating_add(len + (len & 1));
    }
    (total, max_w, max_h)
}

/// The caps a chosen file is held to before anything is decoded: what a picture of one kind (a profile picture, a custom
/// emoji) may be. [`probe_with`] applies them from the headers alone.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct PictureLimits {
    /// The most the file may be.
    pub max_input: usize,
    /// The longest side of a still, decoded.
    pub still_side: u32,
    /// The longest side of an animation, decoded.
    pub animated_side: u32,
    /// The most frames an animation has.
    pub max_frames: usize,
    /// The longest an animation lasts.
    pub max_duration: Duration,
}

/// A profile picture's or a server icon's caps.
pub const PICTURE_LIMITS: PictureLimits = PictureLimits {
    max_input: MAX_INPUT_BYTES,
    still_side: MAX_STILL_SIDE,
    animated_side: MAX_ANIMATED_SIDE,
    max_frames: MAX_FRAMES,
    max_duration: MAX_DURATION,
};

/// What the headers of `bytes` say, refusing what is over the caps. Nothing is decoded: a lying header (a GIF whose
/// frame declares 65 535 x 65 535, a flood of frames) is refused from a scan of its blocks.
pub fn probe(bytes: &[u8]) -> Result<Probe, PictureRefused> {
    probe_with(bytes, &PICTURE_LIMITS)
}

/// [`probe`] under `caps`.
pub fn probe_with(bytes: &[u8], caps: &PictureLimits) -> Result<Probe, PictureRefused> {
    if bytes.len() > caps.max_input {
        return Err(PictureRefused::TooLarge);
    }
    let format = ::image::guess_format(bytes).map_err(|_| PictureRefused::Format)?;
    let undecodable = |_| PictureRefused::Undecodable;
    // The canvas, the frames, the timing, and the largest frame's sides (all of them, for a format that says).
    let (w, h, frames, duration_ms, frame_w, frame_h, frame_area) = match format {
        ImageFormat::Gif => {
            let (frames, area) = gif_frames(bytes).ok_or(PictureRefused::Undecodable)?;
            let side = |at: usize| u32::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]));
            let (w, h) = (side(6), side(8));
            let ms = gif_duration_ms(bytes).ok_or(PictureRefused::Undecodable)?;
            (w, h, frames, ms, 0, 0, area)
        }
        ImageFormat::WebP => {
            let (w, h) = dimensions(bytes).map_err(undecodable)?;
            let (ms, fw, fh) = webp_scan(bytes);
            (w, h, webp_frames(bytes), ms, fw, fh, 0)
        }
        ImageFormat::Png | ImageFormat::Jpeg => {
            let (w, h) = dimensions(bytes).map_err(undecodable)?;
            (w, h, 1, 0, 0, 0, 0)
        }
        _ => return Err(PictureRefused::Format),
    };
    if w == 0 || h == 0 {
        return Err(PictureRefused::Undecodable);
    }
    let animated = frames > 1;
    let cap = if animated {
        caps.animated_side
    } else {
        caps.still_side
    };
    if w > cap
        || h > cap
        || frame_w > cap
        || frame_h > cap
        || frame_area > u64::from(cap) * u64::from(cap)
    {
        return Err(PictureRefused::TooManyPixels);
    }
    if animated && frames > caps.max_frames as u64 {
        return Err(PictureRefused::TooManyFrames);
    }
    let duration = Duration::from_millis(duration_ms);
    if animated && duration > caps.max_duration {
        return Err(PictureRefused::TooLong);
    }
    Ok(Probe {
        w,
        h,
        animated,
        frames: usize::try_from(frames).unwrap_or(usize::MAX),
        duration: if animated { duration } else { Duration::ZERO },
    })
}

/// The size a picture is shown at, from the headers alone: its stored size, with the sides swapped when its EXIF
/// orientation turns it a quarter.
fn dimensions(bytes: &[u8]) -> Result<(u32, u32), ::image::ImageError> {
    let mut decoder = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()?
        .into_decoder()?;
    let (w, h) = decoder.dimensions();
    let turned = matches!(
        decoder.orientation().unwrap_or(Orientation::NoTransforms),
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    );
    Ok(if turned { (h, w) } else { (w, h) })
}

/// The limits of a decode of one picture: no side over `w` x `h`, and no allocation over `alloc` bytes.
pub(crate) fn limits(w: u32, h: u32, alloc: u64) -> Limits {
    let mut l = Limits::default();
    l.max_image_width = Some(w);
    l.max_image_height = Some(h);
    l.max_alloc = Some(alloc);
    l
}

/// The allocation a still of up to `w` x `h` may take while it decodes (its RGBA twice over).
pub(crate) fn still_alloc(w: u32, h: u32) -> u64 {
    u64::from(w) * u64::from(h) * 8
}

/// The allocation an animation of up to `w` x `h` may take while it decodes (a few full canvases: the frame being
/// drawn, the one before it, the screen).
pub(crate) fn animated_alloc(w: u32, h: u32) -> u64 {
    u64::from(w) * u64::from(h) * 16
}

/// The first frame of `bytes` (a still, or an animation's cover) as RGBA, under `limits`, turned as its EXIF orientation
/// says: the pixels as they are displayed, which is the space a [`Crop`] is in.
pub(crate) fn decode_rgba(bytes: &[u8], limits: Limits) -> Result<RgbaImage, PictureRefused> {
    let bad = |_: ::image::ImageError| PictureRefused::Undecodable;
    let mut decoder = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| PictureRefused::Undecodable)?
        .into_decoder()
        .map_err(bad)?;
    decoder.set_limits(limits).map_err(bad)?;
    let orientation = decoder.orientation().map_err(bad)?;
    let mut img = DynamicImage::from_decoder(decoder).map_err(bad)?;
    img.apply_orientation(orientation);
    Ok(img.into_rgba8())
}

/// Calls `each` with every frame of the GIF or animated WebP `bytes` (composed to the whole canvas) and its normalised
/// delay in milliseconds, in order. `each` may stop the walk with an error.
pub(crate) fn for_each_frame(
    bytes: &[u8],
    format: ImageFormat,
    limits: Limits,
    mut each: impl FnMut(RgbaImage, u64) -> Result<(), PictureRefused>,
) -> Result<(), PictureRefused> {
    let bad = |_| PictureRefused::Undecodable;
    let frames: Frames<'_> = match format {
        ImageFormat::Gif => {
            let mut d = GifDecoder::new(Cursor::new(bytes)).map_err(bad)?;
            d.set_limits(limits).map_err(bad)?;
            d.into_frames()
        }
        ImageFormat::WebP => {
            let mut d = WebPDecoder::new(Cursor::new(bytes)).map_err(bad)?;
            d.set_limits(limits).map_err(bad)?;
            d.into_frames()
        }
        _ => return Err(PictureRefused::Format),
    };
    for frame in frames {
        let frame = frame.map_err(bad)?;
        let (numer, denom) = frame.delay().numer_denom_ms();
        let ms = u64::from(numer) / u64::from(denom.max(1));
        each(frame.into_buffer(), norm_ms(ms))?;
    }
    Ok(())
}

/// The square `crop` of `img`, scaled to `side` x `side`.
fn crop_to(img: &RgbaImage, crop: Crop, side: u32) -> RgbaImage {
    let square = imageops::crop_imm(img, crop.x, crop.y, crop.side, crop.side).to_image();
    imageops::resize(&square, side, side, FilterType::Lanczos3)
}

/// The one place a still is encoded: PNG, or JPEG (quality 85) when the JPEG is under half the PNG's size. A picture
/// with any transparency stays PNG: a JPEG has no alpha.
fn encode_still(img: &RgbaImage) -> Result<(Vec<u8>, PictureMime), PictureRefused> {
    let fail = |_| PictureRefused::Undecodable;
    let (w, h) = img.dimensions();
    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(img.as_raw(), w, h, ExtendedColorType::Rgba8)
        .map_err(fail)?;
    if img.pixels().all(|p| p.0[3] == 255) {
        let rgb = DynamicImage::ImageRgba8(img.clone()).into_rgb8();
        let mut jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpeg, JPEG_QUALITY)
            .write_image(rgb.as_raw(), w, h, ExtendedColorType::Rgb8)
            .map_err(fail)?;
        if jpeg.len() * 2 < png.len() {
            return Ok((jpeg, PictureMime::Jpeg));
        }
    }
    Ok((png, PictureMime::Png))
}

/// `frames` as an endlessly looping GIF.
pub(crate) fn encode_gif(frames: &[(RgbaImage, u64)]) -> Result<Vec<u8>, PictureRefused> {
    let fail = |_| PictureRefused::Undecodable;
    let mut out = Vec::new();
    {
        let mut enc = GifEncoder::new_with_speed(&mut out, GIF_SPEED);
        enc.set_repeat(Repeat::Infinite).map_err(fail)?;
        for (img, ms) in frames {
            let delay = Delay::from_numer_denom_ms(u32::try_from(*ms).unwrap_or(u32::MAX), 1);
            enc.encode_frame(Frame::from_parts(img.clone(), 0, 0, delay))
                .map_err(fail)?;
        }
    }
    Ok(out)
}

/// Every `k`-th frame of `frames`, each keeping the delays of the frames dropped after it, so the animation lasts as
/// long as before.
pub(crate) fn thin(frames: &[(RgbaImage, u64)], k: usize) -> Vec<(RgbaImage, u64)> {
    frames
        .chunks(k)
        .map(|c| (c[0].0.clone(), c.iter().map(|f| f.1).sum()))
        .collect()
}

/// The most frames a crop preview keeps: a longer animation keeps every `k`-th, with the delays summed.
pub const PREVIEW_FRAMES: usize = 90;

/// What the crop dialog shows of a chosen file: the whole picture scaled to fit `longest` pixels on its longer side, as it
/// is displayed (EXIF-turned), and for an animation its frames (thinned to [`PREVIEW_FRAMES`]) with their delays. A still
/// has one frame. `probe` is the file's own [`probe`]: the caps are already held.
pub fn preview(
    bytes: &[u8],
    probe: &Probe,
    longest: u32,
) -> Result<Vec<(RgbaFrame, Duration)>, PictureRefused> {
    let longest = longest.max(1);
    let fit = |img: &RgbaImage| -> RgbaImage {
        let (w, h) = img.dimensions();
        let scale = f64::from(longest) / f64::from(w.max(h));
        if scale >= 1.0 {
            return img.clone();
        }
        let size = |side: u32| ((f64::from(side) * scale).round() as u32).max(1);
        imageops::resize(img, size(w), size(h), imageops::FilterType::Triangle)
    };
    if !probe.animated {
        let img = decode_rgba(
            bytes,
            limits(
                MAX_STILL_SIDE,
                MAX_STILL_SIDE,
                still_alloc(MAX_STILL_SIDE, MAX_STILL_SIDE),
            ),
        )?;
        if img.dimensions() != (probe.w, probe.h) {
            return Err(PictureRefused::Undecodable);
        }
        return Ok(vec![(RgbaFrame::of(fit(&img)), Duration::ZERO)]);
    }
    let format = ::image::guess_format(bytes).map_err(|_| PictureRefused::Format)?;
    let keep_every = probe.frames.div_ceil(PREVIEW_FRAMES).max(1);
    let lim = limits(probe.w, probe.h, animated_alloc(probe.w, probe.h));
    let mut seen = 0usize;
    let mut out: Vec<(RgbaFrame, u64)> = Vec::new();
    for_each_frame(bytes, format, lim, |img, ms| {
        if seen >= MAX_FRAMES {
            return Err(PictureRefused::TooManyFrames);
        }
        if img.dimensions() != (probe.w, probe.h) {
            return Err(PictureRefused::Undecodable);
        }
        if seen.is_multiple_of(keep_every) {
            out.push((RgbaFrame::of(fit(&img)), ms));
        } else if let Some(last) = out.last_mut() {
            last.1 += ms;
        }
        seen += 1;
        Ok(())
    })?;
    if out.is_empty() {
        return Err(PictureRefused::Undecodable);
    }
    Ok(out
        .into_iter()
        .map(|(f, ms)| (f, Duration::from_millis(ms)))
        .collect())
}

/// A picture ready to seal: its plaintext (`[main][still]`) and the meta that says where each part is.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Processed {
    pub plain: Vec<u8>,
    pub meta: PictureMeta,
}

/// Makes the stored picture of `bytes`: the square `crop` (in source pixels), scaled to 256 (a still) or 128 (an
/// animation, with a 256 still of its first frame).
pub fn process(bytes: &[u8], crop: Crop) -> Result<Processed, PictureRefused> {
    let probe = probe(bytes)?;
    let inside = |from: u32| u64::from(from) + u64::from(crop.side);
    if crop.side == 0 || inside(crop.x) > u64::from(probe.w) || inside(crop.y) > u64::from(probe.h)
    {
        return Err(PictureRefused::Undecodable);
    }
    let (main, mime, side, still) = if probe.animated {
        let (frames, cover) = animation_frames(bytes, &probe, crop)?;
        (
            fit_animation(&frames)?,
            PictureMime::Gif,
            ANIMATED_OUT,
            Some(encode_still(&cover)?),
        )
    } else {
        let img = decode_rgba(
            bytes,
            limits(
                MAX_STILL_SIDE,
                MAX_STILL_SIDE,
                still_alloc(MAX_STILL_SIDE, MAX_STILL_SIDE),
            ),
        )?;
        if img.dimensions() != (probe.w, probe.h) {
            return Err(PictureRefused::Undecodable);
        }
        let (main, mime) = encode_still(&crop_to(&img, crop, STILL_OUT))?;
        (main, mime, STILL_OUT, None)
    };
    let part = |offset: usize, len: usize| -> Result<Part, PictureRefused> {
        Ok(Part {
            offset: u32::try_from(offset).map_err(|_| PictureRefused::Undecodable)?,
            len: u32::try_from(len).map_err(|_| PictureRefused::Undecodable)?,
        })
    };
    let mut plain = main;
    let main_part = part(0, plain.len())?;
    let still_part = match still {
        Some((still, _)) => {
            let p = part(plain.len(), still.len())?;
            plain.extend_from_slice(&still);
            Some(p)
        }
        None => None,
    };
    if plain.len() as u64 + SEAL_OVERHEAD > MAX_STORED {
        return Err(PictureRefused::AnimatedTooLarge);
    }
    let side = u16::try_from(side).map_err(|_| PictureRefused::Undecodable)?;
    let meta = PictureMeta {
        mime,
        animated: probe.animated,
        width: side,
        height: side,
        main: main_part,
        still: still_part,
    };
    meta.check(plain.len() as u64)
        .map_err(|_| PictureRefused::Undecodable)?;
    Ok(Processed { plain, meta })
}

/// The frames of an animation, each cropped and scaled to 128 with its delay, and the 256 crop of the first frame.
fn animation_frames(
    bytes: &[u8],
    probe: &Probe,
    crop: Crop,
) -> Result<(Vec<(RgbaImage, u64)>, RgbaImage), PictureRefused> {
    let format = ::image::guess_format(bytes).map_err(|_| PictureRefused::Format)?;
    let mut frames: Vec<(RgbaImage, u64)> = Vec::new();
    let mut cover: Option<RgbaImage> = None;
    let mut total = 0u64;
    let lim = limits(probe.w, probe.h, animated_alloc(probe.w, probe.h));
    for_each_frame(bytes, format, lim, |img, ms| {
        if frames.len() >= MAX_FRAMES {
            return Err(PictureRefused::TooManyFrames);
        }
        total += ms;
        if total > MAX_DURATION.as_millis() as u64 {
            return Err(PictureRefused::TooLong);
        }
        if img.dimensions() != (probe.w, probe.h) {
            return Err(PictureRefused::Undecodable);
        }
        if cover.is_none() {
            cover = Some(crop_to(&img, crop, STILL_OUT));
        }
        frames.push((crop_to(&img, crop, ANIMATED_OUT), ms));
        Ok(())
    })?;
    let cover = cover.ok_or(PictureRefused::Undecodable)?;
    Ok((frames, cover))
}

/// The GIF of `frames`, with every `k`-th frame kept for `k = 1, 2, 3, ...` until it is at most 2 MiB. When `k` passes
/// the frame count it cannot be made small enough.
fn fit_animation(frames: &[(RgbaImage, u64)]) -> Result<Vec<u8>, PictureRefused> {
    for k in 1..=frames.len() {
        let gif = if k == 1 {
            encode_gif(frames)?
        } else {
            encode_gif(&thin(frames, k))?
        };
        if gif.len() <= MAX_ANIMATED_BYTES {
            return Ok(gif);
        }
    }
    Err(PictureRefused::AnimatedTooLarge)
}

/// One decoded frame: straight RGBA, `w * h * 4` bytes.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct RgbaFrame {
    pub w: u32,
    pub h: u32,
    pub rgba: Arc<[u8]>,
}

impl RgbaFrame {
    pub(crate) fn of(img: RgbaImage) -> Self {
        let (w, h) = img.dimensions();
        Self {
            w,
            h,
            rgba: Arc::from(img.into_raw()),
        }
    }
}

/// A decoded picture: the still (a still's whole picture, an animation's first frame at 256) and, for an animation,
/// every frame with its delay.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Picture {
    pub still: RgbaFrame,
    pub frames: Option<Arc<[(RgbaFrame, Duration)]>>,
}

impl Picture {
    /// What the picture takes decoded, in bytes (the LRU's weight).
    pub fn bytes(&self) -> usize {
        let frames = self.frames.as_ref().map_or(0, |f| {
            f.iter().map(|(frame, _)| frame.rgba.len()).sum::<usize>()
        });
        self.still.rgba.len() + frames
    }
}

/// The bytes of `part` in `plain`, when it lies inside.
fn slice(plain: &[u8], part: Part) -> Result<&[u8], PictureRefused> {
    let start = part.offset as usize;
    let end = start + part.len as usize;
    plain.get(start..end).ok_or(PictureRefused::Undecodable)
}

/// The format a stored part must have for `mime`.
fn format_of(mime: PictureMime) -> ImageFormat {
    match mime {
        PictureMime::Png => ImageFormat::Png,
        PictureMime::Jpeg => ImageFormat::Jpeg,
        PictureMime::Gif => ImageFormat::Gif,
    }
}

/// A still main part, decoded: its header size is `w` x `h` (checked by the caller) and so is the picture.
fn decode_main_still(main: &[u8], w: u32, h: u32) -> Result<RgbaFrame, PictureRefused> {
    let img = decode_rgba(main, limits(w, h, still_alloc(w, h)))?;
    if img.dimensions() != (w, h) {
        return Err(PictureRefused::Undecodable);
    }
    Ok(RgbaFrame::of(img))
}

/// The 256 still of an animated picture, checked from its header (a PNG or JPEG of at most 256 x 256, one frame) and
/// decoded under limits. The animation's own part is never read.
fn decode_cover(plain: &[u8], meta: &PictureMeta) -> Result<RgbaFrame, PictureRefused> {
    let cover = slice(plain, meta.still.ok_or(PictureRefused::Undecodable)?)?;
    let head = probe(cover)?;
    let ok = !head.animated
        && head.w <= STILL_OUT
        && head.h <= STILL_OUT
        && matches!(
            ::image::guess_format(cover),
            Ok(ImageFormat::Png | ImageFormat::Jpeg)
        );
    if !ok {
        return Err(PictureRefused::Undecodable);
    }
    let img = decode_rgba(cover, limits(head.w, head.h, still_alloc(head.w, head.h)))?;
    if img.dimensions() != (head.w, head.h) {
        return Err(PictureRefused::Undecodable);
    }
    Ok(RgbaFrame::of(img))
}

/// Only the still of a received picture: a still's whole picture, or an animation's 256 cover (what Reduce Motion and
/// every first-frame view shows). It runs the meta's rules and checks the still's header, then decodes that one part;
/// the GIF is never read.
pub fn decode_stored_still(plain: &[u8], meta: &PictureMeta) -> Result<RgbaFrame, PictureRefused> {
    meta.check(plain.len() as u64)
        .map_err(|_| PictureRefused::Undecodable)?;
    if meta.animated {
        return decode_cover(plain, meta);
    }
    let (w, h) = (u32::from(meta.width), u32::from(meta.height));
    let main = slice(plain, meta.main)?;
    let head = probe(main)?;
    if head.animated
        || (head.w, head.h) != (w, h)
        || ::image::guess_format(main).ok() != Some(format_of(meta.mime))
    {
        return Err(PictureRefused::Undecodable);
    }
    decode_main_still(main, w, h)
}

/// Decodes a received picture's plaintext as `meta` describes it. Each part is probed first, and its header size must
/// be the meta's own (the main part) or at most 256 x 256 (the still part) before anything is decoded; a decode then
/// runs under limits the cap implies. A part that lies is `Undecodable` or over a cap, never a large allocation.
pub fn decode_stored(plain: &[u8], meta: &PictureMeta) -> Result<Picture, PictureRefused> {
    // The meta's own rules: a still is at most 256 x 256, an animation at most 128 x 128.
    meta.check(plain.len() as u64)
        .map_err(|_| PictureRefused::Undecodable)?;
    let (w, h) = (u32::from(meta.width), u32::from(meta.height));
    let main = slice(plain, meta.main)?;
    let head = probe(main)?;
    if head.animated != meta.animated
        || (head.w, head.h) != (w, h)
        || ::image::guess_format(main).ok() != Some(format_of(meta.mime))
    {
        return Err(PictureRefused::Undecodable);
    }
    if !meta.animated {
        return Ok(Picture {
            still: decode_main_still(main, w, h)?,
            frames: None,
        });
    }
    let still = decode_cover(plain, meta)?;
    let mut frames: Vec<(RgbaFrame, Duration)> = Vec::new();
    for_each_frame(
        main,
        ImageFormat::Gif,
        limits(w, h, animated_alloc(w, h)),
        |img, ms| {
            if frames.len() >= MAX_FRAMES {
                return Err(PictureRefused::TooManyFrames);
            }
            if img.dimensions() != (w, h) {
                return Err(PictureRefused::Undecodable);
            }
            frames.push((RgbaFrame::of(img), Duration::from_millis(ms)));
            Ok(())
        },
    )?;
    if frames.is_empty() {
        return Err(PictureRefused::Undecodable);
    }
    Ok(Picture {
        still,
        frames: Some(frames.into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32, px: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
        let img = RgbaImage::from_fn(w, h, |x, y| ::image::Rgba(px(x, y)));
        let mut out = Vec::new();
        DynamicImage::ImageRgba8(img)
            .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .expect("a png encodes");
        out
    }

    /// A GIF of `n` frames of `side` x `side`, each frame `px(frame, x, y)`, each lasting `cs` centiseconds.
    fn gif(side: u32, n: u32, cs: u32, px: impl Fn(u32, u32, u32) -> [u8; 4]) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut enc = GifEncoder::new_with_speed(&mut out, 30);
            enc.set_repeat(Repeat::Infinite).expect("repeat");
            for f in 0..n {
                let img = RgbaImage::from_fn(side, side, |x, y| ::image::Rgba(px(f, x, y)));
                let delay = Delay::from_numer_denom_ms(cs * 10, 1);
                enc.encode_frame(Frame::from_parts(img, 0, 0, delay))
                    .expect("a frame encodes");
            }
        }
        out
    }

    /// A GIF with only headers and no pixel data: a screen and frames of the sizes and delays (in centiseconds) given.
    /// A probe reads it whole; a decode of it fails.
    fn header_gif(screen: (u16, u16), frames: &[(u16, u16, u16)]) -> Vec<u8> {
        let mut b = b"GIF89a".to_vec();
        b.extend_from_slice(&screen.0.to_le_bytes());
        b.extend_from_slice(&screen.1.to_le_bytes());
        b.extend_from_slice(&[0, 0, 0]);
        for (w, h, cs) in frames {
            b.extend_from_slice(&[0x21, 0xf9, 4, 0]);
            b.extend_from_slice(&cs.to_le_bytes());
            b.extend_from_slice(&[0, 0]);
            b.extend_from_slice(&[0x2c, 0, 0, 0, 0]);
            b.extend_from_slice(&w.to_le_bytes());
            b.extend_from_slice(&h.to_le_bytes());
            b.push(0);
            b.extend_from_slice(&[2, 0]);
        }
        b.push(0x3b);
        b
    }

    /// Smooth shading with a little noise: a photograph-like picture a JPEG holds in far fewer bytes than a PNG.
    fn photo(x: u32, y: u32) -> [u8; 4] {
        let noise = (x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503)) % 9;
        let v =
            |k: f32| (128.0 + 100.0 * ((x as f32) / k).sin() * ((y as f32) / 23.0).cos()) as u32;
        [
            (v(17.0) + noise) as u8,
            (v(29.0) + noise) as u8,
            (v(41.0) + noise) as u8,
            255,
        ]
    }

    fn unit(blob_len: u32, meta_side: u16, animated: bool, mime: PictureMime) -> PictureMeta {
        PictureMeta {
            mime,
            animated,
            width: meta_side,
            height: meta_side,
            main: Part {
                offset: 0,
                len: blob_len,
            },
            still: animated.then_some(Part {
                offset: blob_len,
                len: 10,
            }),
        }
    }

    #[test]
    fn a_lying_gif_frame_is_refused_before_decode() {
        // Screen 1 x 1, one frame that says 65 535 x 65 535.
        let lying = header_gif((1, 1), &[(65_535, 65_535, 10)]);
        assert_eq!(probe(&lying), Err(PictureRefused::TooManyPixels));
        // Stored as an animated picture of 128 x 128: refused by the header scan, before any decode.
        let mut plain = lying.clone();
        plain.extend_from_slice(&[0; 10]);
        let meta = unit(lying.len() as u32, 128, true, PictureMime::Gif);
        assert_eq!(
            decode_stored(&plain, &meta),
            Err(PictureRefused::TooManyPixels)
        );
        // A screen that lies about its size is refused the same way.
        let screen = header_gif((60_000, 60_000), &[(1, 1, 10)]);
        assert_eq!(probe(&screen), Err(PictureRefused::TooManyPixels));
        // A header that fits the meta but carries no pixels fails inside the decode's limits: no panic, no picture.
        let hollow = header_gif((128, 128), &[(128, 128, 10), (128, 128, 10)]);
        let cover = png(256, 256, |_, _| [9, 9, 9, 255]);
        let mut plain = hollow.clone();
        plain.extend_from_slice(&cover);
        let mut meta = unit(hollow.len() as u32, 128, true, PictureMime::Gif);
        meta.still = Some(Part {
            offset: hollow.len() as u32,
            len: cover.len() as u32,
        });
        assert_eq!(
            decode_stored(&plain, &meta),
            Err(PictureRefused::Undecodable)
        );
        // And a header that does not say the meta's size is refused before any decode.
        let small = header_gif((64, 64), &[(64, 64, 10), (64, 64, 10)]);
        let mut plain = small.clone();
        plain.extend_from_slice(&[0; 10]);
        let meta = unit(small.len() as u32, 128, true, PictureMime::Gif);
        assert_eq!(
            decode_stored(&plain, &meta),
            Err(PictureRefused::Undecodable)
        );
    }

    #[test]
    fn a_stored_part_the_meta_misdescribes_is_refused() {
        let ok = process(
            &png(300, 300, |x, y| [x as u8, y as u8, 7, 255]),
            Crop {
                x: 0,
                y: 0,
                side: 300,
            },
        )
        .expect("a still processes");
        assert_eq!(
            decode_stored(&ok.plain, &ok.meta).map(|p| p.still.w),
            Ok(256)
        );
        // The same bytes under a different mime.
        let mut wrong = ok.meta;
        wrong.mime = if ok.meta.mime == PictureMime::Png {
            PictureMime::Jpeg
        } else {
            PictureMime::Png
        };
        assert_eq!(
            decode_stored(&ok.plain, &wrong),
            Err(PictureRefused::Undecodable)
        );
        // A still meta claiming 255 x 255 for a 256 x 256 picture.
        let mut small = ok.meta;
        small.width = 255;
        small.height = 255;
        assert_eq!(
            decode_stored(&ok.plain, &small),
            Err(PictureRefused::Undecodable)
        );
        // A still over 256 (R6) is refused by the meta's own rule even when the header says so.
        let big = png(300, 300, |_, _| [1, 2, 3, 255]);
        let meta = unit(big.len() as u32, 300, false, PictureMime::Png);
        assert_eq!(decode_stored(&big, &meta), Err(PictureRefused::Undecodable));
    }

    #[test]
    fn caps_on_input() {
        assert_eq!(probe(&vec![0u8; 10_485_761]), Err(PictureRefused::TooLarge));
        assert_eq!(
            probe(&png(4097, 1, |_, _| [0, 0, 0, 255])),
            Err(PictureRefused::TooManyPixels)
        );
        assert_eq!(
            probe(&png(4096, 1, |_, _| [0, 0, 0, 255])).map(|p| (p.w, p.h, p.animated)),
            Ok((4096, 1, false))
        );
        assert_eq!(
            probe(&header_gif(
                (1025, 1025),
                &[(1025, 1025, 5), (1025, 1025, 5)]
            )),
            Err(PictureRefused::TooManyPixels)
        );
        assert_eq!(
            probe(&header_gif(
                (1024, 1024),
                &[(1024, 1024, 5), (1024, 1024, 5)]
            ))
            .map(|p| p.frames),
            Ok(2)
        );
        let many = vec![(1u16, 1u16, 5u16); 301];
        assert_eq!(
            probe(&header_gif((1, 1), &many)),
            Err(PictureRefused::TooManyFrames)
        );
        let long = vec![(1u16, 1u16, 10u16); 160];
        assert_eq!(
            probe(&header_gif((1, 1), &long)),
            Err(PictureRefused::TooLong)
        );
        // Exactly 15 s is allowed.
        let exact = vec![(1u16, 1u16, 10u16); 150];
        assert_eq!(
            probe(&header_gif((1, 1), &exact)).map(|p| p.duration),
            Ok(Duration::from_millis(15_000))
        );
        assert_eq!(
            probe(b"this is a text file, not a picture"),
            Err(PictureRefused::Format)
        );
    }

    #[test]
    fn a_missing_delay_counts_as_100_ms() {
        // A frame with a delay of 0 and one of 1 cs both play for 100 ms.
        let zero = header_gif((1, 1), &[(1, 1, 0), (1, 1, 1), (1, 1, 20)]);
        assert_eq!(
            probe(&zero).map(|p| p.duration),
            Ok(Duration::from_millis(100 + 100 + 200))
        );
    }

    #[test]
    fn a_still_becomes_256_square() {
        let src = png(1000, 600, |x, y| [(x / 4) as u8, (y / 3) as u8, 90, 255]);
        let out = process(
            &src,
            Crop {
                x: 200,
                y: 0,
                side: 600,
            },
        )
        .expect("a still processes");
        assert_eq!((out.meta.width, out.meta.height), (256, 256));
        assert_eq!((out.meta.animated, out.meta.still), (false, None));
        assert!(matches!(
            out.meta.mime,
            PictureMime::Png | PictureMime::Jpeg
        ));
        assert_eq!(
            out.meta.main,
            Part {
                offset: 0,
                len: out.plain.len() as u32
            }
        );
        let picture = decode_stored(&out.plain, &out.meta).expect("it decodes back");
        assert_eq!((picture.still.w, picture.still.h), (256, 256));
        assert_eq!(picture.still.rgba.len(), 256 * 256 * 4);
        assert!(picture.frames.is_none());
    }

    #[test]
    fn the_crop_picks_the_pixels_it_names() {
        // Left half red, right half blue; a crop of the right half is blue everywhere.
        let src = png(400, 200, |x, _| {
            if x < 200 {
                [255, 0, 0, 255]
            } else {
                [0, 0, 255, 255]
            }
        });
        let out = process(
            &src,
            Crop {
                x: 200,
                y: 0,
                side: 200,
            },
        )
        .expect("processes");
        let pic = decode_stored(&out.plain, &out.meta).expect("decodes");
        let px = |x: usize, y: usize| {
            let at = (y * 256 + x) * 4;
            [
                pic.still.rgba[at],
                pic.still.rgba[at + 1],
                pic.still.rgba[at + 2],
            ]
        };
        // JPEG may shift a channel a little; the colour stays unmistakably blue.
        for (x, y) in [(0, 0), (128, 128), (255, 255)] {
            let [r, g, b] = px(x, y);
            assert!(
                r < 20 && g < 20 && b > 235,
                "pixel ({x},{y}) is {r},{g},{b}"
            );
        }
    }

    /// A JPEG of `w` x `h` (left half red, right half blue) with an EXIF orientation tag of `orientation`.
    fn jpeg_with_orientation(w: u32, h: u32, orientation: u8) -> Vec<u8> {
        let img = RgbaImage::from_fn(w, h, |x, _| {
            ::image::Rgba(if x < w / 2 {
                [255, 0, 0, 255]
            } else {
                [0, 0, 255, 255]
            })
        });
        let rgb = DynamicImage::ImageRgba8(img).into_rgb8();
        let mut jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpeg, 95)
            .write_image(rgb.as_raw(), w, h, ExtendedColorType::Rgb8)
            .expect("a jpeg encodes");
        // APP1: "Exif\0\0", a big-endian TIFF header and one IFD entry (0x0112 Orientation, SHORT, 1).
        let mut app1 = b"Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01".to_vec();
        app1.extend_from_slice(&[0, orientation, 0, 0, 0, 0, 0, 0]);
        let mut out = jpeg[..2].to_vec();
        out.extend_from_slice(&[0xff, 0xe1]);
        out.extend_from_slice(&((app1.len() + 2) as u16).to_be_bytes());
        out.extend_from_slice(&app1);
        out.extend_from_slice(&jpeg[2..]);
        out
    }

    #[test]
    fn exif_orientation_6_turns_the_picture_before_the_crop() {
        // Stored 16 x 8, red left and blue right; orientation 6 shows it turned 90 degrees clockwise: 8 x 16 with the
        // red half on top and the blue half below.
        let src = jpeg_with_orientation(16, 8, 6);
        let p = probe(&src).expect("probes");
        assert_eq!((p.w, p.h), (8, 16));
        let pixel = |pic: &Picture, x: usize, y: usize| {
            let at = (y * 256 + x) * 4;
            [
                pic.still.rgba[at],
                pic.still.rgba[at + 1],
                pic.still.rgba[at + 2],
            ]
        };
        let top = process(
            &src,
            Crop {
                x: 0,
                y: 0,
                side: 8,
            },
        )
        .expect("the top square");
        let top = decode_stored(&top.plain, &top.meta).expect("decodes");
        let [r, g, b] = pixel(&top, 128, 128);
        assert!(r > 235 && g < 20 && b < 20, "top is {r},{g},{b}");
        let low = process(
            &src,
            Crop {
                x: 0,
                y: 8,
                side: 8,
            },
        )
        .expect("the lower square");
        let low = decode_stored(&low.plain, &low.meta).expect("decodes");
        let [r, g, b] = pixel(&low, 128, 128);
        assert!(r < 20 && g < 20 && b > 235, "bottom is {r},{g},{b}");
        // A crop that fits the stored sides but not the displayed ones is refused.
        assert_eq!(
            process(
                &src,
                Crop {
                    x: 8,
                    y: 0,
                    side: 8
                }
            ),
            Err(PictureRefused::Undecodable)
        );
    }

    #[test]
    fn the_stored_picture_carries_no_exif() {
        for orientation in [1u8, 6] {
            let src = jpeg_with_orientation(16, 8, orientation);
            let out = process(
                &src,
                Crop {
                    x: 0,
                    y: 0,
                    side: 8,
                },
            )
            .expect("processes");
            assert!(
                !out.plain.windows(4).any(|w| w == b"Exif" || w == b"eXIf"),
                "orientation {orientation} leaked metadata"
            );
        }
        // Orientation 1 leaves the sides alone.
        let flat = jpeg_with_orientation(16, 8, 1);
        assert_eq!(probe(&flat).map(|p| (p.w, p.h)), Ok((16, 8)));
    }

    #[test]
    fn the_still_alone_never_reads_the_gif() {
        let src = gif(300, 40, 5, |f, x, _| {
            [(f * 6) as u8, (x / 2) as u8, 200, 255]
        });
        let out = process(
            &src,
            Crop {
                x: 0,
                y: 0,
                side: 300,
            },
        )
        .expect("processes");
        let full = decode_stored(&out.plain, &out.meta).expect("decodes");
        let cover = decode_stored_still(&out.plain, &out.meta).expect("the cover decodes");
        assert_eq!((cover.w, cover.h), (256, 256));
        assert_eq!(cover, full.still);
        // Frame 0 has red 0, green x/2 (x = 128 of the 256 cover is source x = 150: green 75), blue 200.
        let at = (100 * 256 + 128) * 4;
        let px = [cover.rgba[at], cover.rgba[at + 1], cover.rgba[at + 2]];
        assert!(
            px[0] < 12 && px[1].abs_diff(75) < 12 && px[2].abs_diff(200) < 12,
            "pixel {px:?}"
        );
        // Overwrite the GIF part with junk: the still is unaffected, the full decode refuses.
        let mut broken = out.plain.clone();
        for b in &mut broken[..out.meta.main.len as usize] {
            *b = 0xff;
        }
        assert_eq!(decode_stored_still(&broken, &out.meta), Ok(cover));
        assert_eq!(
            decode_stored(&broken, &out.meta),
            Err(PictureRefused::Format)
        );
        // A broken cover is refused by the still path.
        let mut no_cover = out.plain.clone();
        let c = out.meta.still.expect("still");
        for b in &mut no_cover[c.offset as usize..] {
            *b = 0;
        }
        assert_eq!(
            decode_stored_still(&no_cover, &out.meta),
            Err(PictureRefused::Format)
        );
    }

    #[test]
    fn the_still_of_a_still_is_the_whole_picture() {
        let src = png(300, 300, |x, y| [x as u8, y as u8, 7, 255]);
        let out = process(
            &src,
            Crop {
                x: 0,
                y: 0,
                side: 300,
            },
        )
        .expect("processes");
        let full = decode_stored(&out.plain, &out.meta).expect("decodes");
        let still = decode_stored_still(&out.plain, &out.meta).expect("decodes");
        assert_eq!((still.w, still.h), (256, 256));
        assert_eq!(still, full.still);
    }

    #[test]
    fn a_crop_outside_the_picture_is_refused() {
        let src = png(100, 100, |_, _| [1, 2, 3, 255]);
        assert_eq!(
            process(
                &src,
                Crop {
                    x: 1,
                    y: 0,
                    side: 100
                }
            ),
            Err(PictureRefused::Undecodable)
        );
        assert_eq!(
            process(
                &src,
                Crop {
                    x: 0,
                    y: 0,
                    side: 0
                }
            ),
            Err(PictureRefused::Undecodable)
        );
    }

    #[test]
    fn jpeg_only_when_under_half() {
        let flat = png(300, 300, |_, _| [30, 120, 200, 255]);
        let out = process(
            &flat,
            Crop {
                x: 0,
                y: 0,
                side: 300,
            },
        )
        .expect("flat");
        assert_eq!(out.meta.mime, PictureMime::Png);
        let shot = png(300, 300, photo);
        let out = process(
            &shot,
            Crop {
                x: 0,
                y: 0,
                side: 300,
            },
        )
        .expect("photo");
        assert_eq!(out.meta.mime, PictureMime::Jpeg);
        // A transparent picture keeps its alpha: PNG, whatever the sizes.
        let see_through = png(300, 300, |x, y| {
            let p = photo(x, y);
            [p[0], p[1], p[2], 100]
        });
        let out = process(
            &see_through,
            Crop {
                x: 0,
                y: 0,
                side: 300,
            },
        )
        .expect("alpha");
        assert_eq!(out.meta.mime, PictureMime::Png);
    }

    #[test]
    fn a_still_previews_whole_and_scaled_to_the_longest_side() {
        let src = png(300, 100, |x, _| [x as u8, 0, 0, 255]);
        let p = probe(&src).expect("probes");
        let frames = preview(&src, &p, 150).expect("a preview");
        assert_eq!(frames.len(), 1);
        let (still, delay) = &frames[0];
        assert_eq!(
            (still.w, still.h),
            (150, 50),
            "the whole picture, not a square"
        );
        assert_eq!(*delay, Duration::ZERO);
        // Under the cap it keeps its own size.
        let small = preview(&src, &p, 1000).expect("a preview");
        assert_eq!((small[0].0.w, small[0].0.h), (300, 100));
    }

    #[test]
    fn an_animation_previews_thinned_with_its_length_kept() {
        let src = gif(20, 200, 5, |f, x, y| [f as u8, x as u8, y as u8, 255]);
        let p = probe(&src).expect("probes");
        let frames = preview(&src, &p, 10).expect("a preview");
        // 200 frames keep every third: 67, and the animation lasts as long as before.
        assert_eq!(
            frames.len(),
            200usize.div_ceil(200usize.div_ceil(PREVIEW_FRAMES))
        );
        assert!(frames.len() <= PREVIEW_FRAMES);
        assert_eq!((frames[0].0.w, frames[0].0.h), (10, 10));
        let total: Duration = frames.iter().map(|f| f.1).sum();
        assert_eq!(total, Duration::from_millis(200 * 50));
    }

    #[test]
    fn an_animation_becomes_128_gif_with_a_256_first_frame_still() {
        let src = gif(300, 40, 5, |f, x, y| {
            [(f * 6) as u8, (x / 2) as u8, (y / 2) as u8, 255]
        });
        let out = process(
            &src,
            Crop {
                x: 0,
                y: 0,
                side: 300,
            },
        )
        .expect("an animation processes");
        assert_eq!(out.meta.mime, PictureMime::Gif);
        assert!(out.meta.animated);
        assert_eq!((out.meta.width, out.meta.height), (128, 128));
        let still = out.meta.still.expect("an animation carries a still");
        assert_eq!(out.meta.main.offset, 0);
        assert_eq!(still.offset, out.meta.main.len);
        assert_eq!(out.plain.len() as u32, still.offset + still.len);
        let picture = decode_stored(&out.plain, &out.meta).expect("it decodes back");
        let frames = picture.frames.expect("an animation has frames");
        assert_eq!(frames.len(), 40);
        assert_eq!((frames[0].0.w, frames[0].0.h), (128, 128));
        assert_eq!(frames[0].1, Duration::from_millis(50));
        assert_eq!((picture.still.w, picture.still.h), (256, 256));
    }

    #[test]
    fn frames_drop_evenly_until_2mb() {
        // 300 noisy frames of 128 x 128 (an input under 10 MiB), 50 ms each: 15 s, far over 2 MiB as a GIF.
        let src = gif(128, 300, 5, |f, x, y| {
            let n = (x.wrapping_mul(31) ^ y.wrapping_mul(17) ^ f.wrapping_mul(2_654_435_761))
                .wrapping_mul(2_246_822_519);
            [(n >> 8) as u8, (n >> 16) as u8, (n >> 24) as u8, 255]
        });
        assert!(
            src.len() < MAX_INPUT_BYTES,
            "the test input is {} bytes",
            src.len()
        );
        let out = process(
            &src,
            Crop {
                x: 0,
                y: 0,
                side: 128,
            },
        )
        .expect("it fits after thinning");
        assert!(out.meta.main.len as usize <= MAX_ANIMATED_BYTES);
        let picture = decode_stored(&out.plain, &out.meta).expect("it decodes back");
        let frames = picture.frames.expect("frames");
        assert!(frames.len() < 300, "{} frames kept", frames.len());
        assert!(frames.len() > 1);
        let total: Duration = frames.iter().map(|(_, d)| *d).sum();
        assert_eq!(total, Duration::from_millis(15_000));
    }

    /// An animated WebP of `durations` (ms) frames of 8 x 8, built by hand around a real lossless frame.
    fn webp(durations: &[u32]) -> Vec<u8> {
        let frame = RgbaImage::from_fn(8, 8, |x, y| {
            ::image::Rgba([(x * 30) as u8, (y * 30) as u8, 50, 255])
        });
        let mut still = Vec::new();
        DynamicImage::ImageRgba8(frame)
            .write_to(&mut Cursor::new(&mut still), ImageFormat::WebP)
            .expect("a webp encodes");
        let chunks = &still[12..];
        let chunk = |tag: &[u8; 4], body: &[u8]| {
            let mut c = tag.to_vec();
            c.extend_from_slice(&(body.len() as u32).to_le_bytes());
            c.extend_from_slice(body);
            if body.len() % 2 == 1 {
                c.push(0);
            }
            c
        };
        let u24 = |v: u32| v.to_le_bytes()[..3].to_vec();
        let mut body = b"WEBP".to_vec();
        let mut vp8x = vec![0x12, 0, 0, 0];
        vp8x.extend(u24(7));
        vp8x.extend(u24(7));
        body.extend(chunk(b"VP8X", &vp8x));
        body.extend(chunk(b"ANIM", &[0, 0, 0, 0, 0, 0]));
        for d in durations {
            let mut anmf = Vec::new();
            anmf.extend(u24(0));
            anmf.extend(u24(0));
            anmf.extend(u24(7));
            anmf.extend(u24(7));
            anmf.extend(u24(*d));
            anmf.push(0);
            anmf.extend_from_slice(chunks);
            body.extend(chunk(b"ANMF", &anmf));
        }
        let mut out = b"RIFF".to_vec();
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend(body);
        out
    }

    #[test]
    fn animated_webp_is_accepted() {
        let src = webp(&[40, 60]);
        let p = probe(&src).expect("an animated webp probes");
        assert_eq!((p.w, p.h, p.animated, p.frames), (8, 8, true, 2));
        assert_eq!(p.duration, Duration::from_millis(100));
        // A webp of 301 frames is refused from its chunks.
        assert_eq!(
            probe(&webp(&vec![40; 301])),
            Err(PictureRefused::TooManyFrames)
        );
        assert_eq!(probe(&webp(&vec![200; 76])), Err(PictureRefused::TooLong));
        // It becomes a 128 GIF with both frames and their delays.
        let out = process(
            &src,
            Crop {
                x: 0,
                y: 0,
                side: 8,
            },
        )
        .expect("an animated webp processes");
        assert_eq!(out.meta.mime, PictureMime::Gif);
        let picture = decode_stored(&out.plain, &out.meta).expect("decodes");
        let delays: Vec<Duration> = picture
            .frames
            .expect("frames")
            .iter()
            .map(|f| f.1)
            .collect();
        assert_eq!(
            delays,
            vec![Duration::from_millis(40), Duration::from_millis(60)]
        );
    }

    #[test]
    fn every_refusal_has_its_own_key() {
        let all = [
            PictureRefused::Format,
            PictureRefused::TooLarge,
            PictureRefused::TooManyPixels,
            PictureRefused::TooManyFrames,
            PictureRefused::TooLong,
            PictureRefused::AnimatedTooLarge,
            PictureRefused::Undecodable,
        ];
        let keys: Vec<&str> = all.iter().map(|r| r.key()).collect();
        assert_eq!(
            keys,
            [
                "avatar.error.format",
                "avatar.error.tooLarge",
                "avatar.error.pixels",
                "avatar.error.frames",
                "avatar.error.long",
                "avatar.error.animatedTooLarge",
                "avatar.error.undecodable",
            ]
        );
    }
}
