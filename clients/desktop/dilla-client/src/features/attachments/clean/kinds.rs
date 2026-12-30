//! What a file is, by its own bytes: the kinds that are cleaned, and the other pictures and films, which are only known.

use super::{bmff, gif, png, take};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Jpeg,
    Png,
    Gif,
    WebP,
    /// HEIF, AVIF, MP4, QuickTime.
    Boxes,
    /// A picture or a film that is not cleaned.
    Known,
    Other,
}

/// The kind of `b`.
pub(super) fn of(b: &[u8]) -> Kind {
    if b.starts_with(&[0xff, 0xd8, 0xff]) {
        Kind::Jpeg
    } else if b.starts_with(png::SIGNATURE) {
        Kind::Png
    } else if gif::is(b) {
        Kind::Gif
    } else if riff(b, b"WEBP") {
        Kind::WebP
    } else if bmff::is(b) {
        Kind::Boxes
    } else if known(b) {
        Kind::Known
    } else {
        Kind::Other
    }
}

/// Whether `b`, a file of `kind`, is a picture or a film. A sound in the same kind of file is none.
pub(super) fn shows(kind: Kind, b: &[u8]) -> bool {
    match kind {
        Kind::Boxes => boxes_show(b),
        Kind::Known => !b.starts_with(MATROSKA) || matroska_shows(b),
        Kind::Other => false,
        _ => true,
    }
}

const MATROSKA: &[u8] = b"\x1a\x45\xdf\xa3";

/// The first bytes of the pictures and films that are not cleaned: TIFF (also of 64 bits) and the raw photos that begin as
/// it does or as they please, JPEG XL, Matroska and WebM, MPEG.
const BEGINNINGS: [&[u8]; 14] = [
    b"II*\0",
    b"MM\0*",
    b"II+\0",
    b"MM\0+",
    b"IIU\0",
    b"IIRO\x08\0\0\0",
    b"IIRS\x08\0\0\0",
    b"MMOR\0\0\0\x08",
    b"FUJIFILMCCD-RAW",
    b"\xff\x0a",
    b"\0\0\0\x0cJXL ",
    MATROSKA,
    b"\0\0\x01\xba",
    b"\0\0\x01\xb3",
];

fn known(b: &[u8]) -> bool {
    BEGINNINGS.iter().any(|x| b.starts_with(x))
        || riff(b, b"AVI ")
        || transport(b, 188, 0)
        || transport(b, 192, 4)
}

/// An MPEG transport stream: packets of `every` bytes, each with its mark at `from`.
fn transport(b: &[u8], every: usize, from: usize) -> bool {
    (0..5).all(|n| b.get(from + n * every) == Some(&b'G'))
}

fn riff(b: &[u8], kind: &[u8; 4]) -> bool {
    b.starts_with(b"RIFF") && take(b, 8, 4) == Some(kind)
}

/// Whether a file of boxes has a picture or a picture track. Its tracks are looked for wherever they are, since a damaged
/// file is asked too; one of which none is found is a film, unless it is called a sound.
fn boxes_show(b: &[u8]) -> bool {
    const SOUNDS: [&[u8; 4]; 5] = [b"M4A ", b"M4B ", b"M4P ", b"F4A ", b"F4B "];
    // A text may have the name of a box at that place; the length before it begins with no letter in a file of this size.
    if b.first().is_none_or(|&high| high >= b' ') {
        return false;
    }
    let has = |handler: &[u8]| {
        b.windows(16)
            .any(|w| w.starts_with(b"hdlr") && w.ends_with(handler))
    };
    if has(b"vide") || has(b"pict") {
        return true;
    }
    let brand = take(b, 4, 4)
        .filter(|kind| kind == b"ftyp")
        .and_then(|_| take(b, 8, 4));
    !has(b"soun") && !SOUNDS.iter().any(|x| brand == Some(*x))
}

/// Whether a Matroska file has a picture track: the names of its codings, before its first cluster, begin with `V_` for a
/// picture's and `A_` for a sound's. One that names none is a film.
fn matroska_shows(b: &[u8]) -> bool {
    const CLUSTER: &[u8] = b"\x1f\x43\xb6\x75";
    let end = b.windows(4).position(|w| w == CLUSTER).unwrap_or(b.len());
    let names = |letter: u8| {
        b[..end]
            .windows(4)
            .any(|w| w[0] == 0x86 && w[1] & 0x80 != 0 && w[2] == letter && w[3] == b'_')
    };
    names(b'V') || !names(b'A')
}
