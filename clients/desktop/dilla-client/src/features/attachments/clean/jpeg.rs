//! JPEG: segments up to the end of the picture. What lies after it (a motion photo's film) is no part of the picture.

use std::ops::Range;

use super::{Bytes, Done, be16, buffer, icc, take, tiff};

const EXIF: &[u8] = b"Exif\0\0";
const ICC: &[u8] = b"ICC_PROFILE\0";
const ADOBE: &[u8] = b"Adobe";

pub(super) fn clean(b: &[u8]) -> Option<Done> {
    let mut out = buffer(b.len());
    out.extend_from_slice(&[0xff, 0xd8]);
    let mut at = 2;
    let mut turned = false;
    let mut profile = Vec::new();
    let mut scanned = false;
    loop {
        // Up to the next marker: readers skip what is no marker here, and fill bytes.
        let Some(found) = b
            .get(at..)?
            .windows(2)
            .position(|w| w[0] == 0xff && !matches!(w[1], 0 | 0xff))
        else {
            // Cut in the picture's data, which is all that is left of it.
            // More than the picture may have been cut into it: nothing tells where it ends.
            return scanned.then(|| Done {
                partly: true,
                ..done(out, profile)
            });
        };
        let marker = b[at + found + 1];
        at += found + 2;
        match marker {
            0xd9 => {
                out.extend_from_slice(&[0xff, 0xd9]);
                return Some(done(out, profile));
            }
            // Outside of the picture's data these stand for nothing.
            0x01 | 0xd0..=0xd7 => continue,
            0xd8 => return None,
            _ => {}
        }
        let len = be16(b, at)?;
        let body = take(b, at.checked_add(2)?, len.checked_sub(2)?)?;
        at += len;
        let kept = match marker {
            0xe0 => jfif(body),
            0xe1 if body.starts_with(EXIF) && !turned => {
                let direction = tiff::direction(&body[EXIF.len()..]);
                turned = direction.is_some();
                direction.map(|d| [EXIF, &tiff::block(d)].concat())
            }
            0xe2 if body.starts_with(ICC) => Some(body.to_vec()),
            // How the colours are coded: 12 bytes.
            0xee if body.starts_with(ADOBE) => body.get(..12).map(<[u8]>::to_vec),
            // The tables, the frame and the scans.
            0xc0..=0xcf | 0xda..=0xdf => Some(body.to_vec()),
            _ => None,
        };
        if let Some(kept) = kept {
            let len = u16::try_from(kept.len() + 2).ok()?;
            out.extend_from_slice(&[0xff, marker]);
            out.extend_from_slice(&len.to_be_bytes());
            if marker == 0xe2 {
                // Which of how many pieces it is, then the piece.
                let (which, of) = (*kept.get(ICC.len())?, *kept.get(ICC.len() + 1)?);
                let from = out.len() + ICC.len() + 2;
                profile.push((which, of, from..out.len() + kept.len()));
            }
            out.extend_from_slice(&kept);
        }
        if marker == 0xda {
            scanned = true;
            // The scan's data runs to the next marker that is no restart and no stuffed byte.
            let data = b.get(at..)?;
            let end = data
                .windows(2)
                .position(|w| w[0] == 0xff && !matches!(w[1], 0 | 0xd0..=0xd7 | 0xff))
                .unwrap_or(data.len());
            out.extend_from_slice(&data[..end]);
            at += end;
        }
    }
}

/// The picture with its colour profile cleaned, whose pieces are numbered from one.
fn done(mut out: Bytes, mut profile: Vec<(u8, u8, Range<usize>)>) -> Done {
    profile.sort_unstable_by_key(|p| p.0);
    let pieces = profile.len();
    let adds_up = profile
        .iter()
        .enumerate()
        .all(|(i, (which, of, _))| usize::from(*which) == i + 1 && usize::from(*of) == pieces);
    let places: Vec<_> = profile.into_iter().map(|p| p.2).collect();
    let partly = pieces > 0 && !(adds_up && icc::clean_pieces(&mut out, &places));
    Done { bytes: out, partly }
}

/// The JFIF header without its small picture.
fn jfif(body: &[u8]) -> Option<Vec<u8>> {
    let mut head = body.strip_prefix(b"JFIF\0").and(body.get(..14))?.to_vec();
    head[12..].fill(0);
    Some(head)
}
