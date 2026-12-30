//! WebP, still or moving: a RIFF file's chunks.

use zeroize::Zeroizing;

use super::{Bytes, Done, buffer, icc, le32, take, tiff};

/// The extended header's marks for the two parts that go.
const EXIF_MARK: u8 = 0x08;
const XMP_MARK: u8 = 0x04;

pub(super) fn clean(b: &[u8]) -> Option<Done> {
    // The file ends where it says; what lies after it is no part of the picture.
    let b = b.get(..le32(b, 4)?.checked_add(8)?)?;
    let mut out = buffer(b.len());
    out.extend_from_slice(b.get(..12)?);
    let mut marks = None;
    let mut turned = false;
    let mut partly = false;
    let mut at = 12;
    while at < b.len() {
        let (kind, data, next) = chunk(b, at)?;
        at = next;
        match &kind {
            b"VP8X" => {
                marks = Some(out.len() + 8);
                put(&mut out, &kind, data);
            }
            b"VP8 " | b"VP8L" | b"ALPH" | b"ANIM" => put(&mut out, &kind, data),
            b"ICCP" => {
                let mut profile = Zeroizing::new(data.to_vec());
                partly |= !icc::clean(&mut profile);
                put(&mut out, &kind, &profile);
            }
            b"ANMF" => put(&mut out, &kind, &frame(data)?),
            b"EXIF" if !turned => {
                let block = data.strip_prefix(b"Exif\0\0").unwrap_or(data);
                if let Some(direction) = tiff::direction(block) {
                    turned = true;
                    put(&mut out, &kind, &tiff::block(direction));
                }
            }
            _ => {}
        }
    }
    if let Some(marks) = marks {
        let marks = out.get_mut(marks)?;
        *marks &= !(EXIF_MARK | XMP_MARK);
        if turned {
            *marks |= EXIF_MARK;
        }
    }
    let len = u32::try_from(out.len() - 8).ok()?;
    out[4..8].copy_from_slice(&len.to_le_bytes());
    Some(Done { bytes: out, partly })
}

/// A moving picture's frame: 16 bytes of its own, then chunks.
fn frame(data: &[u8]) -> Option<Bytes> {
    let mut out = buffer(data.len());
    out.extend_from_slice(data.get(..16)?);
    let mut at = 16;
    while at < data.len() {
        let (kind, part, next) = chunk(data, at)?;
        at = next;
        if matches!(&kind, b"VP8 " | b"VP8L" | b"ALPH") {
            put(&mut out, &kind, part);
        }
    }
    Some(out)
}

/// The chunk at `at`: its kind, its data, and where the next one begins (an odd length is filled up to an even one).
fn chunk(b: &[u8], at: usize) -> Option<([u8; 4], &[u8], usize)> {
    let len = le32(b, at.checked_add(4)?)?;
    let data = take(b, at + 8, len)?;
    Some((super::array(b, at)?, data, at + 8 + len + len % 2))
}

fn put(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(kind);
    // No longer than what was read, whose length was 32 bits.
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    if data.len() % 2 == 1 {
        out.push(0);
    }
}
