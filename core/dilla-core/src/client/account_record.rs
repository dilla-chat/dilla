//! Part C wave 2: the signed, padded account-record sections (protocol/06 § Account record).
//!
//! Each section is one backup kind, sealed under K_backup and signed by the writing device's DSK.
//! A section opens only when its writer is listed and unrevoked in the newest own device list this
//! device accepted, and only when it is above this kind's rollback floor. Bodies, K_backup and the
//! DSK never reach an error, a log or a `Debug` rendering.

use super::error::{E_CORE_INPUT, E_CORE_MLS, E_CORE_STATE, E_CORE_STORAGE};
use super::identity::{Unsealed, decode_phase, load_phase, malformed, open_sealed, ready, seal};
use super::{ClientCore, ClientError, schema};
use crate::cbor::{Encoder, decode_strict};
use crate::identity::DeviceList;
use crate::ids::DeviceId;
use crate::mls::StorageError;
use ed25519_dalek::{Signature, VerifyingKey};
use openmls_traits::signatures::Signer;
use rusqlite::OptionalExtension;
use zeroize::Zeroizing;

/// The section numbers are the backup kinds (`09` § Backups).
pub(crate) const SETTINGS: u8 = 4;
pub(crate) const READ: u8 = 5;
pub(crate) const BLOCKS: u8 = 6;
pub(crate) const VERIFIED: u8 = 7;

/// The signature's domain and the aad's prefix.
const DOMAIN: &[u8; 16] = b"dilla account v1";
/// The plaintext sizes a section pads to: 4, 16, 64 and 256 KiB.
const BUCKETS: [usize; 4] = [4 << 10, 16 << 10, 64 << 10, 256 << 10];
/// The largest stored object: the largest plaintext, its 16-byte tag, and the CBOR around them.
const MAX_STORED: usize = (256 << 10) + 64;

/// The absolute cap on `hlc_wall_ms`, read and written: 2^53 ms, about 285,000 years after 1970.
pub(crate) const HLC_WALL_MAX: u64 = 1 << 53;
/// The cap on `hlc_counter`, read and written, so a writer never produces a stamp its readers
/// refuse. A clock whose counter reaches it at one wall time cannot tick until real time passes
/// that wall; the skew rule bounds how far ahead a merged wall can be, and so how long that lasts.
pub(crate) const HLC_COUNTER_MAX: u64 = u32::MAX as u64;
/// How far ahead of the reader's own time a stamp's wall may be: 24 hours.
pub(crate) const MAX_SKEW_MS: u64 = 24 * 60 * 60 * 1000;

/// Whether an incoming hybrid-clock stamp is acceptable at the reader's time `now_ms`
/// (protocol/06 § Account record, "Clock bounds"): its wall at most `MAX_SKEW_MS` ahead of
/// `now_ms` and at most `HLC_WALL_MAX`, its counter at most `HLC_COUNTER_MAX`. A stamp outside
/// them is refused before it moves a floor or a clock.
pub(crate) fn hlc_in_bounds(wall_ms: u64, counter: u64, now_ms: u64) -> bool {
    wall_ms <= HLC_WALL_MAX
        && wall_ms <= now_ms.saturating_add(MAX_SKEW_MS)
        && counter <= HLC_COUNTER_MAX
}

/// `(version, hlc_wall_ms, hlc_counter)`, compared in that order.
type Stamp = (u64, u64, u64);

fn input(detail: &'static str) -> ClientError {
    ClientError::new(E_CORE_INPUT, detail)
}

fn check_kind(kind: u8) -> Result<(), ClientError> {
    if [SETTINGS, READ, BLOCKS, VERIFIED].contains(&kind) {
        Ok(())
    } else {
        Err(input("kind is not an account section"))
    }
}

/// SQLite stores a signed 64-bit integer: a larger value is refused rather than wrapped.
fn fits(v: u64) -> bool {
    i64::try_from(v).is_ok()
}

fn aad(kind: u8) -> [u8; 17] {
    let mut a = [0u8; 17];
    a[..16].copy_from_slice(DOMAIN);
    a[16] = kind;
    a
}

/// `"dilla account v1" || CBOR([v, kind, version, writer_device, hlc_wall_ms, hlc_counter, body])`.
fn signed_part(
    kind: u8,
    version: u64,
    writer: &[u8; 16],
    wall: u64,
    counter: u64,
    body: &[u8],
) -> Zeroizing<Vec<u8>> {
    let mut e = Encoder::with_capacity(body.len() + 64);
    e.array(7)
        .uint(1)
        .uint(u64::from(kind))
        .uint(version)
        .bytes(writer)
        .uint(wall)
        .uint(counter)
        .bytes(body);
    let mut m = Zeroizing::new(Vec::with_capacity(DOMAIN.len() + e.as_slice().len()));
    m.extend_from_slice(DOMAIN);
    m.extend_from_slice(e.as_slice());
    m
}

/// The length of a CBOR byte-string head for `n` bytes (minimal encoding).
fn bstr_head(n: usize) -> usize {
    match n {
        0..=23 => 1,
        24..=0xff => 2,
        0x100..=0xffff => 3,
        _ => 5,
    }
}

/// The pad length that makes a plaintext of `rest` bytes besides the pad element exactly `bucket`
/// bytes, if one exists: the pad's own head grows with it, so a few totals have none.
fn pad_for(rest: usize, bucket: usize) -> Option<usize> {
    let room = bucket.checked_sub(rest)?;
    [1, 2, 3, 5]
        .into_iter()
        .filter_map(|h| room.checked_sub(h))
        .find(|p| bstr_head(*p) + p == room)
}

fn read_stamp(
    c: &rusqlite::Connection,
    sql: &str,
    params: impl rusqlite::Params,
) -> Result<Option<(i64, i64, i64)>, StorageError> {
    c.query_row(sql, params, |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()
        .map_err(Into::into)
}

fn unsigned(row: (i64, i64, i64), table: &str) -> Result<Stamp, ClientError> {
    match (
        u64::try_from(row.0),
        u64::try_from(row.1),
        u64::try_from(row.2),
    ) {
        (Ok(a), Ok(b), Ok(c)) => Ok((a, b, c)),
        _ => Err(ClientError::new(
            E_CORE_STORAGE,
            format!("{table} is malformed"),
        )),
    }
}

/// The device's clock, `(wall_ms, counter)`; `(0, 0)` before its first tick.
fn clock(u: &crate::mls::UnitScope<'_>) -> Result<(u64, u64), ClientError> {
    let row = u.with_conn(|c| {
        read_stamp(
            c,
            "SELECT wall_ms, counter, 0 FROM app_sync_clock WHERE k = 'hlc'",
            [],
        )
    })?;
    match row {
        None => Ok((0, 0)),
        Some(row) => unsigned(row, "app_sync_clock").map(|(w, n, _)| (w, n)),
    }
}

fn put_clock(c: &rusqlite::Connection, wall: u64, counter: u64) -> Result<(), StorageError> {
    c.execute(
        "INSERT INTO app_sync_clock (k, wall_ms, counter) VALUES ('hlc', ?1, ?2) \
         ON CONFLICT (k) DO UPDATE SET wall_ms = excluded.wall_ms, counter = excluded.counter",
        rusqlite::params![wall as i64, counter as i64],
    )?;
    Ok(())
}

struct Opened {
    kind: u64,
    version: u64,
    writer: [u8; 16],
    wall: u64,
    counter: u64,
    body: Zeroizing<Vec<u8>>,
    sig: [u8; 64],
}

impl ClientCore {
    /// Seals one account section (protocol/06 § Account record): ticks this device's hybrid
    /// logical clock, signs with this device's DSK, pads to the smallest bucket the plaintext fills
    /// exactly, and returns the stored object for `PUT /v1/backups/{kind}`. Sync off is
    /// `E_CORE_STATE`; a kind outside 4..=7 or a body that does not fit 256 KiB is `E_CORE_INPUT`.
    pub fn account_section_seal(
        &mut self,
        kind: u8,
        version: u64,
        body: &[u8],
        now_ms: u64,
    ) -> Result<Vec<u8>, ClientError> {
        check_kind(kind)?;
        if !fits(version) || now_ms > HLC_WALL_MAX {
            return Err(input("version or time is out of range"));
        }
        if body.len() > BUCKETS[3] {
            return Err(input("the section body does not fit 256 KiB"));
        }
        let key = self.k_backup()?;
        self.write(|ctx, u| {
            let (identity, signup, enrol) = u.with_conn(load_phase)?;
            let rec = ready(decode_phase(identity, signup, enrol)?)?;
            let signer = ctx
                .signer
                .ok_or_else(|| ClientError::new(E_CORE_STATE, "the device key is not loaded"))?;
            let (last_wall, last_counter) = clock(u)?;
            let (wall, counter) = if now_ms > last_wall {
                (now_ms, 0)
            } else {
                let next = last_counter
                    .checked_add(1)
                    .filter(|n| *n <= HLC_COUNTER_MAX)
                    .ok_or_else(|| ClientError::new(E_CORE_STATE, "the clock is exhausted"))?;
                (last_wall, next)
            };
            let sig = signer
                .sign(&signed_part(
                    kind,
                    version,
                    &rec.device_id,
                    wall,
                    counter,
                    body,
                ))
                .map_err(|_| ClientError::new(E_CORE_MLS, "sign: failure"))?;
            let encode = |pad: usize| {
                let mut e = Encoder::with_capacity(body.len() + pad + 160);
                e.array(9)
                    .uint(1)
                    .uint(u64::from(kind))
                    .uint(version)
                    .bytes(&rec.device_id)
                    .uint(wall)
                    .uint(counter)
                    .bytes(body)
                    .bytes(&vec![0; pad])
                    .bytes(&sig);
                Zeroizing::new(e.into_vec())
            };
            // Everything but the pad element: the plaintext with an empty pad, less its 1-byte head.
            let rest = encode(0).len() - 1;
            let pad = BUCKETS
                .iter()
                .find_map(|b| pad_for(rest, *b))
                .ok_or_else(|| input("the section body does not fit 256 KiB"))?;
            let plaintext = encode(pad);
            debug_assert!(BUCKETS.contains(&plaintext.len()));
            let stored = seal(ctx.provider, &key, &aad(kind), &plaintext)?;
            u.with_conn(|c| put_clock(c, wall, counter))?;
            Ok(stored)
        })
    }

    /// Opens one account section the instance served at `served_version`, at this device's time
    /// `now_ms`, and returns its body.
    ///
    /// Fail closed, `E_CORE_INPUT` with nothing moved: the object does not open under K_backup and
    /// this kind; its plaintext is not a padded section of this kind at `served_version`; its
    /// writer is not listed and unrevoked in the newest own device list this device accepted;
    /// the signature does not verify under that entry's DSK; or its stamp is outside the clock
    /// bounds at `now_ms` (`hlc_in_bounds`), which a later fetch may no longer be. `None` when
    /// `(version, hlc_wall_ms, hlc_counter)` is at or below this kind's floor. Otherwise the floor
    /// rises to it and the clock merges with it, in the same unit.
    pub fn account_section_open(
        &mut self,
        kind: u8,
        stored: &[u8],
        served_version: u64,
        now_ms: u64,
    ) -> Result<Option<Vec<u8>>, ClientError> {
        check_kind(kind)?;
        if stored.len() > MAX_STORED {
            return Err(input("the section is too large"));
        }
        let key = self.k_backup()?;
        let plaintext = open_sealed(&key, &aad(kind), stored).map_err(|e| match e {
            Unsealed::Malformed => input("the section is malformed"),
            Unsealed::Refused => input("the section does not open"),
        })?;
        drop(key);
        if !BUCKETS.contains(&plaintext.len()) {
            return Err(input("the section is not padded to a bucket"));
        }
        let s = decode_strict(&plaintext, |d| {
            d.array(9)?;
            if d.uint()? != 1 {
                return Err(crate::cbor::CborError::TypeMismatch {
                    expected: "v = 1",
                    offset: 0,
                });
            }
            let kind = d.uint()?;
            let version = d.uint()?;
            let writer = d.bytes_exact()?;
            let wall = d.uint()?;
            let counter = d.uint()?;
            let body = Zeroizing::new(d.bytes()?.to_vec());
            let pad_zero = d.bytes()?.iter().all(|b| *b == 0);
            let sig = d.bytes_exact()?;
            Ok((
                Opened {
                    kind,
                    version,
                    writer,
                    wall,
                    counter,
                    body,
                    sig,
                },
                pad_zero,
            ))
        });
        drop(plaintext);
        let s = match s {
            Ok((s, true)) => s,
            Ok((_, false)) => return Err(input("the section pad is not zero")),
            Err(_) => return Err(input("the section plaintext is malformed")),
        };
        if s.kind != u64::from(kind) {
            return Err(input("the section is another kind"));
        }
        if s.version != served_version {
            return Err(input("the section version disagrees with the served one"));
        }
        if !fits(s.version) || !hlc_in_bounds(s.wall, s.counter, now_ms) {
            return Err(input("the section stamp is out of range"));
        }
        self.write(|_, u| {
            let (identity, signup, enrol) = u.with_conn(load_phase)?;
            let rec = ready(decode_phase(identity, signup, enrol)?)?;
            // The writer check reads the accepted list inside the unit that raises the floor.
            let accepted =
                DeviceList::decode(&rec.device_list).map_err(|_| malformed(schema::IDENTITY))?;
            let entry = accepted
                .lookup(&DeviceId::from_bytes(s.writer))
                .filter(|e| e.revoked_at.is_none())
                .ok_or_else(|| input("the section writer is not a listed, unrevoked device"))?;
            let verified = VerifyingKey::from_bytes(&entry.dsk_pub).is_ok_and(|k| {
                k.verify_strict(
                    &signed_part(kind, s.version, &s.writer, s.wall, s.counter, &s.body),
                    &Signature::from_bytes(&s.sig),
                )
                .is_ok()
            });
            if !verified {
                return Err(input("the section signature does not verify"));
            }
            let stamp = (s.version, s.wall, s.counter);
            let floor = u.with_conn(|c| {
                read_stamp(
                    c,
                    "SELECT version, hlc_wall_ms, hlc_counter FROM app_sync_floor WHERE kind = ?1",
                    [i64::from(kind)],
                )
            })?;
            if let Some(row) = floor
                && stamp <= unsigned(row, "app_sync_floor")?
            {
                return Ok(None);
            }
            let (wall, counter) = clock(u)?;
            u.with_conn(|c| {
                c.execute(
                    "INSERT INTO app_sync_floor (kind, version, hlc_wall_ms, hlc_counter) \
                     VALUES (?1, ?2, ?3, ?4) ON CONFLICT (kind) DO UPDATE SET \
                     version = excluded.version, hlc_wall_ms = excluded.hlc_wall_ms, \
                     hlc_counter = excluded.hlc_counter",
                    rusqlite::params![
                        i64::from(kind),
                        s.version as i64,
                        s.wall as i64,
                        s.counter as i64
                    ],
                )?;
                if (s.wall, s.counter) > (wall, counter) {
                    put_clock(c, s.wall, s.counter)?;
                }
                Ok(())
            })?;
            let mut s = s;
            Ok(Some(core::mem::take(&mut *s.body)))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{BUCKETS, bstr_head, pad_for};

    #[test]
    fn every_pad_fills_its_bucket_exactly_or_none_exists() {
        for bucket in BUCKETS {
            for rest in 0..=bucket {
                if let Some(p) = pad_for(rest, bucket) {
                    assert_eq!(rest + bstr_head(p) + p, bucket);
                }
            }
        }
        // The head grows from 1 to 2 bytes at 24: a room of 25 has no pad.
        assert_eq!(pad_for(4096 - 25, 4096), None);
        assert_eq!(pad_for(4096 - 24, 4096), Some(23));
        assert_eq!(pad_for(4096 - 26, 4096), Some(24));
    }
}
