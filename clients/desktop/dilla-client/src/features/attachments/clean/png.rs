//! PNG and APNG: chunks up to `IEND`.

use std::io::{Read, Write};

use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use zeroize::Zeroizing;

use super::{Bytes, Done, be32, buffer, icc, take, tiff};

pub(super) const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// The longest colour profile that is looked into.
const MAX_PROFILE: u64 = 8 * 1024 * 1024;
/// What a profile is called here: its own name may be a screen's.
const PROFILE_NAME: &[u8] = b"ICC\0\0";

/// The chunks that stay: the picture and its frames, how its colours and its sheer places are read, and its density.
const KEPT: [&[u8; 4]; 17] = [
    b"IHDR", b"PLTE", b"IDAT", b"IEND", b"acTL", b"fcTL", b"fdAT", b"tRNS", b"cHRM", b"gAMA",
    b"sBIT", b"sRGB", b"cICP", b"mDCV", b"cLLI", b"bKGD", b"pHYs",
];

pub(super) fn clean(b: &[u8]) -> Option<Done> {
    let mut out = buffer(b.len());
    let mut partly = false;
    let mut profiled = false;
    out.extend_from_slice(SIGNATURE);
    let mut at = SIGNATURE.len();
    loop {
        let len = be32(b, at)?;
        let kind = super::array::<4>(b, at + 4)?;
        let whole = take(b, at, len.checked_add(12)?)?;
        if (at == SIGNATURE.len()) != (&kind == b"IHDR") {
            return None;
        }
        at += whole.len();
        if KEPT.contains(&&kind) {
            out.extend_from_slice(whole);
        } else if &kind == b"iCCP" {
            // There is one: unpacking any number of them would be work without a bound.
            if std::mem::replace(&mut profiled, true) {
                continue;
            }
            match profile(&whole[8..8 + len]) {
                Some(data) => chunk(&mut out, &kind, &data),
                None => {
                    partly = true;
                    out.extend_from_slice(whole);
                }
            }
        } else if &kind == b"eXIf" {
            if let Some(direction) = tiff::direction(&whole[8..8 + len]) {
                chunk(&mut out, &kind, &tiff::block(direction));
            }
        } else if kind[0].is_ascii_uppercase() {
            // One a reader must know to draw the picture.
            return None;
        }
        if &kind == b"IEND" {
            return Some(Done { bytes: out, partly });
        }
    }
}

/// A profile's chunk, cleaned: its name, how it is packed (there is one way), and the packed profile.
fn profile(data: &[u8]) -> Option<Bytes> {
    let name = data.iter().take(80).position(|c| *c == 0)?;
    let packed = data.get(name + 1..)?.strip_prefix(&[0])?;
    let mut profile = Zeroizing::new(Vec::new());
    let mut unpacker = ZlibDecoder::new(packed);
    (&mut unpacker)
        .take(MAX_PROFILE + 1)
        .read_to_end(&mut profile)
        .ok()?;
    let before = profile.clone();
    if profile.len() as u64 > MAX_PROFILE || !icc::clean(&mut profile) {
        return None;
    }
    // Something may stand behind the end of what is packed.
    let whole = unpacker.total_in() == packed.len() as u64;
    if whole && *before == *profile && data.starts_with(PROFILE_NAME) {
        return Some(Zeroizing::new(data.to_vec()));
    }
    let mut out = ZlibEncoder::new(PROFILE_NAME.to_vec(), Compression::best());
    out.write_all(&profile).ok()?;
    out.finish().ok().map(Zeroizing::new)
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    // No longer than what was read, whose length was 32 bits, or than a profile's bound.
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc = !0u32;
    for byte in kind.iter().chain(data) {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
        }
    }
    out.extend_from_slice(&(!crc).to_be_bytes());
}
