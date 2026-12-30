//! The boxes of a film's or a HEIC picture's coding that stay: whether one holds the numbers it is there for, and nothing
//! that could be a text or a block of its own. What is not known to be so is not.

use super::{be16, take};

/// Boxes of numbers in fixed places, by the longest they are.
const NUMBERS: [(&[u8; 4], usize); 41] = [
    (b"dvcC", 24),
    (b"dvvC", 24),
    (b"dvwC", 24),
    (b"vpcC", 12),
    (b"apvC", 64),
    (b"ACLR", 16),
    (b"APRG", 16),
    (b"ARES", 112),
    (b"ADHR", 16),
    (b"pasp", 8),
    (b"clap", 32),
    (b"fiel", 2),
    (b"gama", 4),
    (b"btrt", 12),
    (b"mdcv", 24),
    (b"clli", 4),
    (b"cclv", 36),
    (b"SmDm", 28),
    (b"CoLL", 8),
    (b"amve", 8),
    (b"chrm", 4),
    (b"alac", 52),
    (b"dac3", 3),
    (b"dec3", 36),
    (b"dmlp", 10),
    (b"ddts", 20),
    (b"pcmC", 6),
    (b"srat", 8),
    (b"frma", 4),
    (b"mp4a", 4),
    (b"enda", 2),
    (b"samr", 4),
    (b"\0\0\0\0", 0),
    (b"ispe", 12),
    (b"pixi", 24),
    (b"rloc", 12),
    (b"irot", 1),
    (b"imir", 1),
    (b"lsel", 2),
    (b"a1op", 1),
    (b"a1lx", 13),
];

pub(super) fn plain(kind: &[u8; 4], b: &[u8]) -> bool {
    if let Some((_, longest)) = NUMBERS.iter().find(|(k, _)| *k == kind) {
        return b.len() <= *longest;
    }
    match kind {
        // Looked into where they are found: a profile, a FLAC sound's blocks, and more boxes.
        b"colr" | b"dfLa" | b"wave" => true,
        b"avcC" | b"avcE" | b"mvcC" | b"svcC" => avc(b),
        b"hvcC" | b"hvcE" => hevc(b, 22),
        b"lhvC" => hevc(b, 5),
        b"av1C" => av1(b),
        b"esds" => descriptors(b),
        // Which decoder, of which maker: `coding` blanks the maker.
        b"d263" => b.len() == 7,
        b"damr" => b.len() == 9,
        b"dOps" => match (b.get(1), b.get(10)) {
            (Some(_), Some(0)) => b.len() == 11,
            (Some(channels), Some(_)) => b.len() == 13 + usize::from(*channels),
            _ => false,
        },
        // Where each sound comes from.
        b"chan" => take(b, 12, 4).is_some_and(|n| {
            b.len() - 16 == 20 * u32::from_be_bytes([n[0], n[1], n[2], n[3]]) as usize
        }),
        b"SA3D" => b.len() >= 12 && b.len() <= 12 + 4 * 64,
        // What a second picture is for, by a name that is registered.
        b"auxC" | b"auxi" => auxiliary(b.get(4..)),
        _ => false,
    }
}

fn auxiliary(b: Option<&[u8]>) -> bool {
    let Some(b) = b else { return false };
    let name = b.split(|c| *c == 0).next().unwrap_or_default();
    [&b"urn:mpeg:"[..], b"urn:com:apple:photo:"]
        .iter()
        .any(|known| name.starts_with(known))
        && b.len() <= 128
}

/// Parts with their length before them, each of a kind that `may` be there. What is left after `count` of them.
fn units(mut b: &[u8], count: usize, may: impl Fn(u8) -> bool) -> Option<&[u8]> {
    for _ in 0..count {
        let len = be16(b, 0)?;
        if !may(*b.get(2..2 + len)?.first()?) {
            return None;
        }
        b = &b[2 + len..];
    }
    Some(b)
}

/// H.264: its parameter sets, and nothing else such a stream may hold.
fn avc(b: &[u8]) -> bool {
    let read = || {
        let first = units(b.get(6..)?, usize::from(b[5] & 31), |k| {
            matches!(k & 31, 7 | 15)
        })?;
        let rest = units(first.get(1..)?, usize::from(first[0]), |k| k & 31 == 8)?;
        if rest.is_empty() {
            return Some(true);
        }
        let last = units(rest.get(4..)?, usize::from(rest[3]), |k| k & 31 == 13)?;
        Some(last.is_empty())
    };
    read().unwrap_or(false)
}

/// HEVC: the same, in lists of one kind each. What x265 says of itself, for one, is a list of another kind.
fn hevc(b: &[u8], from: usize) -> bool {
    let read = || {
        let mut rest = b.get(from + 1..)?;
        for _ in 0..b[from] {
            let kind = rest.first()? & 63;
            if !matches!(kind, 32..=34) {
                return None;
            }
            rest = units(rest.get(3..)?, be16(rest, 1)?, |k| (k >> 1) & 63 == kind)?;
        }
        Some(rest.is_empty())
    };
    read().unwrap_or(false)
}

/// AV1: the sequence's header, and how bright the picture is.
fn av1(b: &[u8]) -> bool {
    let read = || {
        let mut rest = b.get(4..)?;
        while let Some(head) = rest.first() {
            let from = if head & 4 == 0 { 1 } else { 2 };
            // The last one may leave its length out.
            let (body, next) = if head & 2 == 0 {
                (rest.get(from..)?, rest.len())
            } else {
                let (len, n) = short(rest.get(from..)?, |b| (b & 127, 7), false)?;
                (take(rest, from + n, len)?, from + n + len)
            };
            match (head >> 3) & 15 {
                1 if body.len() <= 64 => {}
                5 if matches!(body, [1 | 2, more @ ..] if more.len() <= 25) => {}
                _ => return None,
            }
            rest = &rest[next..];
        }
        Some(())
    };
    read().is_some()
}

/// A length in up to four bytes of seven bits, and in how many: the first is the highest where `high_first`.
fn short(b: &[u8], part: impl Fn(u8) -> (u8, u32), high_first: bool) -> Option<(usize, usize)> {
    let mut len = 0usize;
    for i in 0..4 {
        let byte = *b.get(i)?;
        let (bits, width) = part(byte);
        len = if high_first {
            (len << width) | usize::from(bits)
        } else {
            len | (usize::from(bits) << (width * i as u32))
        };
        if byte & 128 == 0 {
            return Some((len, i + 1));
        }
    }
    None
}

/// MPEG-4's description of a stream: what codes it, how fast, and what its decoder begins with.
fn descriptors(b: &[u8]) -> bool {
    let descriptor = |b: &'_ [u8], kind: u8| -> Option<(usize, usize)> {
        if *b.first()? != kind {
            return None;
        }
        let (len, n) = short(&b[1..], |b| (b & 127, 7), true)?;
        (1 + n + len <= b.len()).then_some((1 + n, 1 + n + len))
    };
    let read = || {
        let b = b.get(4..)?;
        let (from, to) = descriptor(b, 3)?;
        // Another stream's number, an address or a clock may stand here: none of them is needed in a file.
        if to != b.len() || *b[from..to].get(2)? & 0xe0 != 0 {
            return None;
        }
        let stream = &b[from + 3..to];
        let (from, decoder_to) = descriptor(stream, 4)?;
        let decoder = &stream[from..decoder_to];
        let (coding, begins) = (*decoder.first()?, decoder.get(13..)?);
        if !begins.is_empty() {
            let (from, to) = descriptor(begins, 5)?;
            if to != begins.len() || !begins_plainly(coding, &begins[from..to]) {
                return None;
            }
        }
        let sync = &stream[decoder_to..];
        if !sync.is_empty() {
            let (from, to) = descriptor(sync, 6)?;
            if to != sync.len() || to - from > 16 {
                return None;
            }
        }
        Some(())
    };
    read().is_some()
}

/// What an MPEG-4 decoder begins with: AAC's few numbers, or a picture's headers without the program's own words.
fn begins_plainly(coding: u8, b: &[u8]) -> bool {
    match coding {
        // A layout of its own (channels 0) can hold a comment, the kinds from 31 on blocks of their own.
        0x40 | 0x66..=0x68 => match b {
            [one, two, ..] => {
                one >> 3 != 31
                    && ((one & 7) << 1 | two >> 7) != 15
                    && (two >> 3) & 15 != 0
                    && b.len() <= 16
            }
            _ => false,
        },
        0x20 => b.len() <= 128 && !b.windows(4).any(|w| w == b"\0\0\x01\xb2"),
        _ => false,
    }
}
