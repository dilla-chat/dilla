//! A preview's picture (ruling R9): a page's `og:image`, at most 2 MiB, whose header says at most 4096 x 4096 before
//! anything is decoded; then its first frame, decoded under `image::Limits`, fitted into 256 x 256 and re-encoded as a
//! baseline JPEG from quality 80 down to 40, then at 192 and 128 px, until it is at most 16 384 bytes. The re-encode
//! keeps pixels only: no EXIF, no ICC profile, no comment of the source survives. Pure; the fetcher runs it on a
//! blocking thread.

use std::io::Cursor;

use ::image::codecs::jpeg::JpegEncoder;
use ::image::imageops::FilterType;
use ::image::{DynamicImage, ImageFormat, ImageReader, RgbImage, RgbaImage};

use super::{MAX_IMAGE_BYTES, MAX_IMAGE_SIDE, MAX_PREVIEW_IMAGE};
use crate::features::avatars::image::{decode_rgba, limits, still_alloc};

/// The sides tried, largest first.
const SIDES: [u32; 3] = [256, 192, 128];
/// The JPEG qualities tried at each side, best first.
const QUALITIES: [u8; 5] = [80, 70, 60, 50, 40];

/// The JPEG a preview carries for the picture `bytes`, or `None` when it is not a PNG, JPEG, GIF or WebP, claims more
/// than 4096 px a side, does not decode, or cannot be made 16 384 bytes.
pub fn preview_image(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.len() > MAX_IMAGE_BYTES {
        return None;
    }
    let format = ::image::guess_format(bytes).ok()?;
    if !matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif | ImageFormat::WebP
    ) {
        return None;
    }
    // The header alone: a lying 60 000 x 60 000 PNG stops here, before any pixel buffer exists.
    let (w, h) = header_dimensions(bytes, format)?;
    if w == 0 || h == 0 || w > MAX_IMAGE_SIDE || h > MAX_IMAGE_SIDE {
        return None;
    }
    let caps = limits(MAX_IMAGE_SIDE, MAX_IMAGE_SIDE, still_alloc(w, h));
    let rgba = decode_rgba(bytes, caps).ok()?;
    let flat = on_white(&rgba);
    let source = DynamicImage::ImageRgb8(flat);
    for side in SIDES {
        let fitted = if source.width() <= side && source.height() <= side {
            source.clone()
        } else {
            source.resize(side, side, FilterType::Triangle)
        };
        let rgb = fitted.to_rgb8();
        for quality in QUALITIES {
            let mut out = Vec::new();
            JpegEncoder::new_with_quality(&mut out, quality)
                .encode_image(&rgb)
                .ok()?;
            if out.len() <= MAX_PREVIEW_IMAGE {
                return Some(out);
            }
        }
    }
    None
}

fn header_dimensions(bytes: &[u8], format: ImageFormat) -> Option<(u32, u32)> {
    let mut reader = ImageReader::new(Cursor::new(bytes));
    reader.set_format(format);
    reader.into_dimensions().ok()
}

/// `rgba` composed over white: a JPEG has no alpha, and a transparent logo should not turn black.
fn on_white(rgba: &RgbaImage) -> RgbImage {
    RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let [r, g, b, a] = rgba.get_pixel(x, y).0;
        let over = |c: u8| {
            let c = u32::from(c) * u32::from(a) + 255 * (255 - u32::from(a));
            (c / 255) as u8
        };
        ::image::Rgb([over(r), over(g), over(b)])
    })
}
