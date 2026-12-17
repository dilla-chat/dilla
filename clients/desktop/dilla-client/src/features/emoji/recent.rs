//! The recently picked emoji (`emoji.recent`, protocol/06 § Account record, ruling R3): a CBOR list, newest first, of
//! Unicode emoji (`tstr`, at most 32 bytes) and custom emoji `asset_id`s (`bstr`, 16 bytes), stored as the unpadded
//! base64url of that CBOR. The list is distinct and move-to-front, holds at most [`MAX_RECENT`] entries and, encoded, at
//! most [`MAX_VALUE`] bytes (the account record's value cap), trimmed from the oldest end. A custom entry no catalog this
//! device sees names is kept: it may belong to a server it has not joined here. A stored value that does not decode is
//! ignored by its caller, never a crash.

use crate::state::emoji::RecentEntry;

/// The most entries the list holds.
pub const MAX_RECENT: usize = 32;
/// The most bytes the encoded value may be (the account record's value cap).
pub const MAX_VALUE: usize = 1024;
/// The most bytes a Unicode emoji entry may be.
const MAX_UNICODE: usize = 32;
/// An `asset_id`.
const ID_LEN: usize = 16;

/// `list` as the stored value: at most [`MAX_RECENT`] entries, the oldest dropped until the unpadded base64url of the
/// CBOR is at most [`MAX_VALUE`] bytes. An entry no entry of the format (a text over 32 bytes or empty) is left out.
pub fn encode_recent(list: &[RecentEntry]) -> String {
    let mut kept: Vec<&RecentEntry> = list
        .iter()
        .filter(|e| match e {
            RecentEntry::Unicode(s) => (1..=MAX_UNICODE).contains(&s.len()),
            RecentEntry::Custom(_) => true,
        })
        .take(MAX_RECENT)
        .collect();
    loop {
        let value = base64url(&cbor(&kept));
        if value.len() <= MAX_VALUE || kept.is_empty() {
            return value;
        }
        kept.pop();
    }
}

/// The list a stored value holds, or `None` when it is malformed in any way: not canonical unpadded base64url, not a
/// definite CBOR array of at most [`MAX_RECENT`] entries each a `tstr` of 1 to 32 bytes or a `bstr` of 16, an entry
/// twice, bytes after the array.
pub fn decode_recent(value: &str) -> Option<Vec<RecentEntry>> {
    if value.len() > MAX_VALUE {
        return None;
    }
    let bytes = unbase64url(value)?;
    let mut r = Reader {
        bytes: &bytes,
        at: 0,
    };
    let count = r.head(4)?;
    if count > MAX_RECENT as u64 {
        return None;
    }
    let mut out: Vec<RecentEntry> = Vec::new();
    for _ in 0..count {
        let entry = match *r.bytes.get(r.at)? >> 5 {
            3 => {
                let len = r.head(3)? as usize;
                if !(1..=MAX_UNICODE).contains(&len) {
                    return None;
                }
                let text = std::str::from_utf8(r.take(len)?).ok()?;
                RecentEntry::Unicode(text.to_owned())
            }
            2 => {
                if r.head(2)? as usize != ID_LEN {
                    return None;
                }
                RecentEntry::Custom(r.take(ID_LEN)?.try_into().ok()?)
            }
            _ => return None,
        };
        if out.contains(&entry) {
            return None;
        }
        out.push(entry);
    }
    (r.at == bytes.len()).then_some(out)
}

/// `e` picked: moved to the front of `list`, which stays distinct and at most [`MAX_RECENT`] long. A custom entry is
/// kept whatever catalogs this device sees.
pub fn push_recent(list: &mut Vec<RecentEntry>, e: RecentEntry) {
    list.retain(|x| *x != e);
    list.insert(0, e);
    list.truncate(MAX_RECENT);
}

// ---- CBOR (definite, canonical, only what the list uses) -------------------------------------------------------------

/// A head of major type `major` and argument `n` (below 256: the shortest form).
fn head(out: &mut Vec<u8>, major: u8, n: usize) {
    if n < 24 {
        out.push(major << 5 | n as u8);
    } else {
        out.push(major << 5 | 24);
        out.push(n as u8);
    }
}

fn cbor(list: &[&RecentEntry]) -> Vec<u8> {
    let mut out = Vec::new();
    head(&mut out, 4, list.len());
    for e in list {
        match e {
            RecentEntry::Unicode(s) => {
                head(&mut out, 3, s.len());
                out.extend_from_slice(s.as_bytes());
            }
            RecentEntry::Custom(id) => {
                head(&mut out, 2, ID_LEN);
                out.extend_from_slice(id);
            }
        }
    }
    out
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    /// A head of `major`, its argument in the shortest form (a longer form is not canonical and is refused).
    fn head(&mut self, major: u8) -> Option<u64> {
        let b = *self.bytes.get(self.at)?;
        if b >> 5 != major {
            return None;
        }
        self.at += 1;
        match b & 31 {
            n @ 0..=23 => Some(u64::from(n)),
            24 => {
                let n = *self.bytes.get(self.at)?;
                self.at += 1;
                (n >= 24).then_some(u64::from(n))
            }
            _ => None,
        }
    }

    fn take(&mut self, len: usize) -> Option<&[u8]> {
        let s = self.bytes.get(self.at..self.at.checked_add(len)?)?;
        self.at += len;
        Some(s)
    }
}

// ---- unpadded base64url ----------------------------------------------------------------------------------------------

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn base64url(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |acc, (i, b)| acc | u32::from(*b) << (16 - 8 * i));
        for i in 0..=chunk.len() {
            out.push(char::from(ALPHABET[(n >> (18 - 6 * i) & 63) as usize]));
        }
    }
    out
}

/// The bytes of canonical unpadded base64url `s`; `None` for any other alphabet, padding, a stray length or non-zero
/// spare bits (what [`base64url`] would not write).
fn unbase64url(s: &str) -> Option<Vec<u8>> {
    if s.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    for chunk in s.as_bytes().chunks(4) {
        let mut acc = 0u32;
        for (i, c) in chunk.iter().enumerate() {
            let v = ALPHABET.iter().position(|a| a == c)? as u32;
            acc |= v << (18 - 6 * i);
        }
        out.extend_from_slice(&acc.to_be_bytes()[1..chunk.len()]);
    }
    (base64url(&out) == s).then_some(out)
}
