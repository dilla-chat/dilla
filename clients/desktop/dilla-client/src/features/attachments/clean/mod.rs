//! A picture, a film or a sound is sent without what it says about its making: the place, the device, the time, the
//! texts. [`clean`] runs on every file before it is sealed ([`super::Tray`]).
//!
//! The kind is read from the file's own bytes, never from its name or type. What may stay is listed for each kind (the
//! picture itself, its colours, the direction it is turned, its loop), so a part nobody here knows goes too. The picture
//! is never coded anew. A file that does not add up is left as it is, and says so ([`Cleaning::NotCleaned`]); so does one
//! of which a part could not be looked into, whose other parts are cleaned all the same. [`Cleaning::Cleaned`] is said only
//! when everything known here was looked for in the file around the picture and the sound; the coded picture and sound
//! themselves are not looked into. A file that is not cleaned also says whether it is a picture or a film ([`kinds`]).
//!
//! These are parsers of foreign bytes: every read is checked, nothing calls itself, and what a file says of its own size
//! is held against the bytes that are there. A file is in memory already and at most
//! [`ATTACHMENT_CAP`](super::ATTACHMENT_CAP) long.

mod bmff;
mod boxes;
mod gif;
mod icc;
mod jpeg;
mod kinds;
mod png;
#[cfg(test)]
mod tests;
mod tiff;
mod webp;

use zeroize::Zeroizing;

use crate::state::attachments::Cleaning;
use kinds::Kind;

type Bytes = Zeroizing<Vec<u8>>;

/// A file without what it said of its making, or `partly`: with a part that could not be looked into.
struct Done {
    bytes: Bytes,
    partly: bool,
}

/// `file` as it is sent, and what became of it.
pub(super) fn clean(file: Bytes) -> (Bytes, Cleaning) {
    let kind = kinds::of(&file);
    let cleaned = match kind {
        Kind::Jpeg => jpeg::clean(&file),
        Kind::Png => png::clean(&file),
        Kind::Gif => gif::clean(&file),
        Kind::WebP => webp::clean(&file),
        Kind::Boxes => bmff::clean(&file),
        Kind::Known | Kind::Other => None,
    };
    let not_cleaned = |file: &[u8]| Cleaning::NotCleaned {
        picture: kinds::shows(kind, file),
    };
    match cleaned {
        None => {
            let said = not_cleaned(&file);
            (file, said)
        }
        Some(done) if done.partly => (done.bytes, not_cleaned(&file)),
        Some(done) if *done.bytes == *file => (file, Cleaning::Nothing),
        Some(done) => (done.bytes, Cleaning::Cleaned),
    }
}

/// An empty buffer for a file of at most about `len` bytes.
fn buffer(len: usize) -> Bytes {
    Zeroizing::new(Vec::with_capacity(len + 64))
}

/// `n` bytes of `b` from `at` on.
fn take(b: &[u8], at: usize, n: usize) -> Option<&[u8]> {
    b.get(at..at.checked_add(n)?)
}

fn array<const N: usize>(b: &[u8], at: usize) -> Option<[u8; N]> {
    take(b, at, N)?.try_into().ok()
}

fn be16(b: &[u8], at: usize) -> Option<usize> {
    array(b, at).map(|x| usize::from(u16::from_be_bytes(x)))
}

fn be32(b: &[u8], at: usize) -> Option<usize> {
    usize::try_from(u32::from_be_bytes(array(b, at)?)).ok()
}

fn be64(b: &[u8], at: usize) -> Option<usize> {
    usize::try_from(u64::from_be_bytes(array(b, at)?)).ok()
}

fn le32(b: &[u8], at: usize) -> Option<usize> {
    usize::try_from(u32::from_le_bytes(array(b, at)?)).ok()
}
