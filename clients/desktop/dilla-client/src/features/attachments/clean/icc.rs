//! Colour profiles (ICC). One that a system made for a screen tells whose and which it is: a name, a maker, a serial
//! number, a date. The numbers that say how colours look stay as they are, and so does its length.

use std::ops::Range;

use zeroize::Zeroizing;

use super::{be32, take};

/// The most entries of a profile that is looked through; ordinary ones have about 20.
const MAX_TAGS: usize = 200;
/// The header, the number of entries, and an entry's length.
const HEAD: usize = 128;
const TABLE: usize = HEAD + 4;
const ROW: usize = 12;

/// The kinds of entry that are numbers.
const NUMBERS: [&[u8; 4]; 14] = [
    b"XYZ ", b"curv", b"para", b"mft1", b"mft2", b"mAB ", b"mBA ", b"mpet", b"sf32", b"sig ",
    b"meas", b"view", b"cicp", b"chrm",
];

/// Takes out of the profile in place what is not needed to show the colours. Answers whether it adds up: one that does
/// not is left as it is.
pub(super) fn clean(profile: &mut [u8]) -> bool {
    match cleaned(profile) {
        Some(new) => {
            profile.copy_from_slice(&new);
            true
        }
        None => false,
    }
}

/// [`clean`] for a profile that lies in `file` in `pieces`, in their order.
pub(super) fn clean_pieces(file: &mut [u8], pieces: &[Range<usize>]) -> bool {
    let mut profile = Zeroizing::new(Vec::new());
    for piece in pieces {
        let Some(piece) = file.get(piece.clone()) else {
            return false;
        };
        profile.extend_from_slice(piece);
    }
    if !clean(&mut profile) {
        return false;
    }
    let mut rest = &profile[..];
    for piece in pieces {
        let (now, later) = rest.split_at(piece.len());
        file[piece.clone()].copy_from_slice(now);
        rest = later;
    }
    true
}

fn cleaned(p: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    let len = be32(p, 0)?;
    let rows = be32(p, HEAD)?;
    if take(p, 36, 4)? != b"acsp" || rows > MAX_TAGS {
        return None;
    }
    let entries = TABLE + ROW * rows;
    let mut out = Zeroizing::new(vec![0; p.len()]);
    out.get_mut(..entries)?.copy_from_slice(p.get(..entries)?);
    // The program that made it; the date; the screen's maker and model; who made it, its fingerprint and the unused rest.
    for blank in [4..8, 24..36, 48..56, 80..HEAD] {
        out[blank].fill(0);
    }
    let (mut numbers, mut texts) = (Vec::new(), Vec::new());
    for row in 0..rows {
        let at = TABLE + ROW * row;
        let name = take(p, at, 4)?;
        let from = be32(p, at + 4)?;
        let to = from.checked_add(be32(p, at + 8)?)?;
        if from < entries || to > len {
            return None;
        }
        let kind: [u8; 4] = super::array(p.get(from..to)?, 0)?;
        if NUMBERS.contains(&&kind) {
            out[from..to].copy_from_slice(&p[from..to]);
            numbers.push(from..to);
        } else if colours(name) {
            // Numbers of a kind that is not known here.
            return None;
        } else {
            texts.push((from..to, kind));
        }
    }
    for (at, kind) in &texts {
        let shares = |other: &Range<usize>| other.start < at.end && at.start < other.end;
        if numbers.iter().any(shares) || texts.iter().any(|(t, _)| t != at && shares(t)) {
            return None;
        }
        nothing(&mut out[at.clone()], kind);
    }
    Some(out)
}

/// Whether an entry of this name says how colours look.
fn colours(name: &[u8]) -> bool {
    name.ends_with(b"XYZ")
        || name.ends_with(b"TRC")
        || matches!(name.get(..3), Some(b"A2B" | b"B2A" | b"D2B" | b"B2D"))
        || matches!(name, b"wtpt" | b"chad" | b"cicp")
}

/// An entry that says nothing, in place of one of `kind`: an empty text, of the same kind if that is one.
fn nothing(entry: &mut [u8], kind: &[u8; 4]) {
    let empty: &[u8] = match kind {
        // One character, the end.
        b"desc" => b"desc\0\0\0\0\0\0\0\x01",
        // No texts, of 12 bytes each.
        b"mluc" => b"mluc\0\0\0\0\0\0\0\0\0\0\0\x0c",
        _ => b"text",
    };
    entry.fill(0);
    let len = empty.len().min(entry.len());
    entry[..len].copy_from_slice(&empty[..len]);
}
