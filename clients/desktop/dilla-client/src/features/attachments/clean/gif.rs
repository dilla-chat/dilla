//! GIF: blocks up to the trailer.

use std::ops::Range;

use super::{Done, buffer, icc, take};

/// Whether `b` begins as a GIF does.
pub(super) fn is(b: &[u8]) -> bool {
    b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a")
}

pub(super) fn clean(b: &[u8]) -> Option<Done> {
    let mut out = buffer(b.len());
    let mut partly = false;
    let mut at = 13usize.checked_add(table(*b.get(10)?))?;
    out.extend_from_slice(b.get(..at)?);
    // Where the last block that says how the next picture is drawn begins, while no picture followed it.
    let mut control = None;
    loop {
        let from = at;
        match *b.get(at)? {
            0x3b => {
                out.push(0x3b);
                return Some(Done { bytes: out, partly });
            }
            0x2c => {
                let packed = *b.get(at.checked_add(9)?)?;
                // The place, the colours and the code size, then the data.
                at = blocks(b, at.checked_add(11 + table(packed))?)?;
                control = None;
                out.extend_from_slice(b.get(from..at)?);
            }
            0x21 => {
                let label = *b.get(at + 1)?;
                at = blocks(b, at + 2)?;
                let whole = b.get(from..at)?;
                match label {
                    0xf9 => {
                        control = Some(out.len());
                        out.extend_from_slice(whole);
                    }
                    0xff if loops(whole) => out.extend_from_slice(whole),
                    // Its colour profile.
                    0xff if take(whole, 2, 12) == Some(b"\x0bICCRGBG1012") => {
                        let begin = out.len();
                        out.extend_from_slice(whole);
                        partly |= !icc::clean_pieces(&mut out[begin..], &pieces(whole));
                    }
                    // A text drawn by itself, which no reader shows, takes its control block with it.
                    0x01 => {
                        if let Some(control) = control.take() {
                            out.truncate(control);
                        }
                    }
                    _ => {}
                }
            }
            _ => return None,
        }
    }
}

/// The bytes of the colour table `packed` announces.
fn table(packed: u8) -> usize {
    if packed & 0x80 == 0 {
        0
    } else {
        3 << ((packed & 7) + 1)
    }
}

/// Where the sub-blocks at `at` end.
fn blocks(b: &[u8], mut at: usize) -> Option<usize> {
    loop {
        let len = usize::from(*b.get(at)?);
        at = at.checked_add(1 + len)?;
        if len == 0 {
            return Some(at);
        }
    }
}

/// Where the data of an application's block lies, sub-block by sub-block.
fn pieces(block: &[u8]) -> Vec<Range<usize>> {
    let mut pieces = Vec::new();
    let mut at = 14;
    while let Some(len) = block.get(at).map(|l| usize::from(*l)).filter(|l| *l > 0) {
        pieces.push(at + 1..at + 1 + len);
        at += 1 + len;
    }
    pieces
}

/// An application's block that says how often the picture repeats: one number.
fn loops(block: &[u8]) -> bool {
    matches!(
        take(block, 2, 12),
        Some(b"\x0bNETSCAPE2.0" | b"\x0bANIMEXTS1.0")
    ) && block.len() == 19
        && block[14] == 3
}
