//! Part C wave 2: the signed, padded account-record sections (protocol/06 § Account record).
//!
//! Each section is one backup kind, sealed under K_backup and signed by the writing device's DSK.
//! A section opens only when its writer is listed and unrevoked in the newest own device list this
//! device accepted, and only when it is above this kind's rollback floor. Bodies, K_backup and the
//! DSK never reach an error, a log or a `Debug` rendering.

use super::error::{E_CORE_INPUT, E_CORE_MLS, E_CORE_STATE, E_CORE_STORAGE};
use super::identity::{
    IdentityRecord, Unsealed, decode_phase, load_phase, malformed, open_sealed, ready, seal,
};
use super::{ClientCore, ClientError, schema};
use crate::cbor::{Encoder, decode_strict};
use crate::identity::DeviceList;
use crate::ids::DeviceId;
use crate::mls::StorageError;
use ed25519_dalek::{Signature, VerifyingKey};
use openmls_traits::signatures::Signer;
use rusqlite::OptionalExtension;
use std::collections::BTreeMap;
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
/// The most a READ body holds, so it always fits the largest bucket with its envelope: 192 KiB.
const READ_BUDGET: usize = 192 << 10;
/// A READ body's own heads: the outer 2-array and each list's array head (at most 5 bytes).
const READ_HEADS: usize = 1 + 5 + 5;

/// The length of a minimal CBOR unsigned integer.
fn uint_len(v: u64) -> usize {
    match v {
        0..=23 => 1,
        24..=0xff => 2,
        0x100..=0xffff => 3,
        0x1_0000..=0xffff_ffff => 5,
        _ => 9,
    }
}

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
            u.with_conn(|c| {
                put_clock(c, wall, counter)?;
                // What `account_section_uploaded` confirms: this seal's stamp, and the changes
                // it covers when it carries this device's current body.
                let changes: i64 = c
                    .query_row(
                        "SELECT changes FROM app_sync_dirty WHERE kind = ?1",
                        [i64::from(kind)],
                        |r| r.get(0),
                    )
                    .optional()?
                    .unwrap_or(0);
                let covered = (build_body(c, kind)?.as_slice() == body).then_some(changes);
                c.execute(
                    "INSERT INTO app_sync_dirty (kind, sealed_changes, sealed_version, \
                     sealed_wall, sealed_counter) VALUES (?1, ?2, ?3, ?4, ?5) \
                     ON CONFLICT (kind) DO UPDATE SET sealed_changes = excluded.sealed_changes, \
                     sealed_version = excluded.sealed_version, sealed_wall = excluded.sealed_wall, \
                     sealed_counter = excluded.sealed_counter",
                    rusqlite::params![
                        i64::from(kind),
                        covered,
                        version as i64,
                        wall as i64,
                        counter as i64
                    ],
                )?;
                Ok(())
            })?;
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
    ///
    /// Test-only: a client applies a fetched section with `account_section_apply`, which never
    /// raises a floor without merging.
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn account_section_open(
        &mut self,
        kind: u8,
        stored: &[u8],
        served_version: u64,
        now_ms: u64,
    ) -> Result<Option<Vec<u8>>, ClientError> {
        let s = self.unseal_section(kind, stored, served_version, now_ms)?;
        self.write(|_, u| {
            let rec = ready_record(u)?;
            if !admit(u, &rec, kind, &s)? {
                return Ok(None);
            }
            let mut s = s;
            Ok(Some(core::mem::take(&mut *s.body)))
        })
    }

    /// Opens a fetched section and merges it, in one write unit: the checks of
    /// `account_section_open`, then the merge of `account_section_merge`, with the floor raise and
    /// the clock merge. A section whose body does not merge (malformed, or an entry stamp outside
    /// the clock bounds at `now_ms`) is `E_CORE_INPUT` and moves nothing, the floor included, so a
    /// later fetch of the same version can still apply. `None` when the section is at or below
    /// this kind's floor; otherwise what `account_section_merge` returns.
    pub fn account_section_apply(
        &mut self,
        kind: u8,
        stored: &[u8],
        served_version: u64,
        now_ms: u64,
    ) -> Result<Option<Vec<u8>>, ClientError> {
        let s = self.unseal_section(kind, stored, served_version, now_ms)?;
        self.write(|_, u| {
            let rec = ready_record(u)?;
            if !admit(u, &rec, kind, &s)? {
                return Ok(None);
            }
            // Decoded after the floor check, inside the unit: a body that does not merge rolls the
            // floor raise back with it.
            let parsed = parse_body(kind, &s.body, now_ms)?;
            let changed = u.with_conn(|c| merge_parsed(c, &rec.user_id, &parsed, now_ms))?;
            Ok(Some(changed))
        })
    }

    /// The checks of a fetched section that need no store: it opens under K_backup and this kind,
    /// is padded to a bucket with a zero pad, is this kind at `served_version`, and its stamp is
    /// in the clock bounds at `now_ms`.
    fn unseal_section(
        &self,
        kind: u8,
        stored: &[u8],
        served_version: u64,
        now_ms: u64,
    ) -> Result<Opened, ClientError> {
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
        Ok(s)
    }

    /// Builds the body of section `kind` from this device's state (protocol/06 § Account record,
    /// "Section bodies"): every entry this device holds (for READ, the newest within its budget),
    /// in key order. `E_CORE_INPUT` for a kind outside 4..=7.
    pub fn account_section_body(&self, kind: u8) -> Result<Vec<u8>, ClientError> {
        check_kind(kind)?;
        let mut body = self.read(|c| build_body(c, kind))?;
        Ok(core::mem::take(&mut *body))
    }

    /// Merges a section body into this device's state (protocol/06 § Account record, "Merging")
    /// at this device's time `now_ms`, in one write unit, and returns the `SETTINGS` keys whose
    /// value changed as `[[key, value|null]…]` in key order (an empty array for the other kinds),
    /// for the client to apply to its preferences. A fetched section goes through
    /// `account_section_apply`, which checks and raises the floor in the same unit.
    ///
    /// Fail closed, `E_CORE_INPUT` with nothing changed: a malformed body, a repeated key, or any
    /// entry stamp outside the clock bounds at `now_ms`.
    ///
    /// Test-only: a client merges only through `account_section_apply`.
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn account_section_merge(
        &mut self,
        kind: u8,
        body: &[u8],
        now_ms: u64,
    ) -> Result<Vec<u8>, ClientError> {
        check_kind(kind)?;
        let parsed = parse_body(kind, body, now_ms)?;
        self.write(|_, u| {
            let rec = ready_record(u)?;
            u.with_conn(|c| merge_parsed(c, &rec.user_id, &parsed, now_ms))
                .map_err(Into::into)
        })
    }

    /// Records a change of a synced preference at this device's time `now_ms`; `None` clears it.
    /// Only `SYNCED_SETTINGS` and keys under `SYNCED_SETTING_PREFIXES` sync: any other key (the
    /// per-device ones among them) is `E_CORE_INPUT`, as is a value over 1024 bytes. Recording the
    /// value the entry already holds changes nothing.
    pub fn sync_setting_record(
        &mut self,
        key: &str,
        value: Option<&str>,
        now_ms: u64,
    ) -> Result<(), ClientError> {
        if !synced_setting(key) {
            return Err(input("the setting does not sync"));
        }
        if value.is_some_and(|v| v.len() > MAX_SETTING_VALUE) {
            return Err(input("value must be at most 1024 bytes"));
        }
        let value = value.map(str::as_bytes);
        self.write(|_, u| {
            u.with_conn(|c| {
                if let Some((_, _, held)) = entry(c, SETTINGS, key.as_bytes())?
                    && held.as_deref() == value
                {
                    return Ok(());
                }
                record_entry(c, SETTINGS, key.as_bytes(), value, now_ms)
            })
            .map_err(Into::into)
        })
    }

    /// Seeds a synced preference this device held before sync was turned on: stored at stamp
    /// `(0, 0)` only when the account has no entry for `key`, so any value set on any device wins
    /// over it; `SETTINGS` becomes dirty. Turning sync on never overwrites the account's settings.
    /// The keys and caps are `sync_setting_record`'s (`E_CORE_INPUT`).
    pub fn sync_setting_seed(&mut self, key: &str, value: &str) -> Result<(), ClientError> {
        if !synced_setting(key) {
            return Err(input("the setting does not sync"));
        }
        if value.len() > MAX_SETTING_VALUE {
            return Err(input("value must be at most 1024 bytes"));
        }
        self.write(|_, u| {
            u.with_conn(|c| {
                if entry(c, SETTINGS, key.as_bytes())?.is_some() {
                    return Ok(());
                }
                put_entry(c, SETTINGS, key.as_bytes(), 0, 0, Some(value.as_bytes()))?;
                bump_changes(c, SETTINGS)
            })
            .map_err(Into::into)
        })
    }

    /// The section kinds changed on this device since their last confirmed upload, ascending, one
    /// byte each.
    pub fn account_section_dirty(&self) -> Result<Vec<u8>, ClientError> {
        let kinds: Vec<i64> = self.read(|c| {
            let mut stmt = c.prepare(
                "SELECT kind FROM app_sync_dirty WHERE changes > uploaded ORDER BY kind",
            )?;
            stmt.query_map([], |r| r.get(0))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(Into::into)
        })?;
        Ok(kinds
            .into_iter()
            .filter_map(|k| u8::try_from(k).ok())
            .collect())
    }

    /// The instance stored this device's last sealed section of `kind` at `version`. This kind's
    /// floor rises to that section's stamp, so an older copy the instance serves later is not
    /// applied below it; and when the seal carried this device's current body, the changes it
    /// covered are no longer dirty. A repeat for a version at or below this kind's floor changes
    /// nothing. Otherwise `E_CORE_INPUT` when the last seal of `kind` was not at `version`.
    pub fn account_section_uploaded(&mut self, kind: u8, version: u64) -> Result<(), ClientError> {
        check_kind(kind)?;
        if !fits(version) {
            return Err(input("version is out of range"));
        }
        let done = self.write(|_, u| {
            u.with_conn(|c| {
                let sealed: Option<SealedRow> = c
                    .query_row(
                        "SELECT sealed_version, sealed_wall, sealed_counter FROM app_sync_dirty \
                         WHERE kind = ?1",
                        [i64::from(kind)],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?;
                let floor = read_stamp(
                    c,
                    "SELECT version, hlc_wall_ms, hlc_counter FROM app_sync_floor WHERE kind = ?1",
                    [i64::from(kind)],
                )?;
                let floored = floor.is_some_and(|f| f.0 >= version as i64);
                let Some((Some(v), Some(wall), Some(counter))) = sealed else {
                    return Ok(floored);
                };
                if v != version as i64 {
                    return Ok(floored);
                }
                if floor.is_none_or(|f| (v, wall, counter) > f) {
                    put_floor(c, kind, v, wall, counter)?;
                }
                c.execute(
                    "UPDATE app_sync_dirty SET \
                     uploaded = MAX(uploaded, COALESCE(sealed_changes, uploaded)), \
                     sealed_changes = NULL, sealed_version = NULL, sealed_wall = NULL, \
                     sealed_counter = NULL WHERE kind = ?1",
                    [i64::from(kind)],
                )?;
                Ok(true)
            })
            .map_err(ClientError::from)
        })?;
        if done {
            Ok(())
        } else {
            Err(input("no section of this kind was sealed at this version"))
        }
    }
}

/// `(sealed_version, sealed_wall, sealed_counter)` of `app_sync_dirty`.
type SealedRow = (Option<i64>, Option<i64>, Option<i64>);

/// The ready identity record, read inside the unit.
fn ready_record(u: &crate::mls::UnitScope<'_>) -> Result<IdentityRecord, ClientError> {
    let (identity, signup, enrol) = u.with_conn(load_phase)?;
    ready(decode_phase(identity, signup, enrol)?)
}

fn put_floor(
    c: &rusqlite::Connection,
    kind: u8,
    version: i64,
    wall: i64,
    counter: i64,
) -> Result<(), StorageError> {
    c.execute(
        "INSERT INTO app_sync_floor (kind, version, hlc_wall_ms, hlc_counter) \
         VALUES (?1, ?2, ?3, ?4) ON CONFLICT (kind) DO UPDATE SET \
         version = excluded.version, hlc_wall_ms = excluded.hlc_wall_ms, \
         hlc_counter = excluded.hlc_counter",
        rusqlite::params![i64::from(kind), version, wall, counter],
    )?;
    Ok(())
}

/// The in-unit checks of an unsealed section: its writer is listed and unrevoked in the newest
/// own device list this device accepted, and the signature verifies under that entry's DSK (else
/// `E_CORE_INPUT`). False when its stamp is at or below this kind's floor; otherwise the floor
/// rises to it and the clock merges with it, and true.
fn admit(
    u: &crate::mls::UnitScope<'_>,
    rec: &IdentityRecord,
    kind: u8,
    s: &Opened,
) -> Result<bool, ClientError> {
    // The writer check reads the accepted list inside the unit that raises the floor.
    let accepted = DeviceList::decode(&rec.device_list).map_err(|_| malformed(schema::IDENTITY))?;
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
        return Ok(false);
    }
    let (wall, counter) = clock(u)?;
    u.with_conn(|c| {
        put_floor(c, kind, s.version as i64, s.wall as i64, s.counter as i64)?;
        if (s.wall, s.counter) > (wall, counter) {
            put_clock(c, s.wall, s.counter)?;
        }
        Ok(())
    })?;
    Ok(true)
}

// ---------------------------------------------------------------------------------------------
// Section entries (protocol/06 § Account record, "Section bodies" and "Merging").

/// The preferences that follow the account (Jonas decision 1: `keys.*` chords sync).
pub const SYNCED_SETTINGS: &[&str] = &[
    "density",
    "reduceMotion",
    "notify.default",
    "notify.sounds",
    "keys.mute",
    "keys.deafen",
    "voice.pttChord",
];
/// Key prefixes that sync: a key is the prefix and at least one more byte.
pub const SYNCED_SETTING_PREFIXES: &[&str] = &["notify.mute.channel.", "notify.mute.community."];
/// A setting key's and value's caps, as `app_settings`' (`settings.rs`).
const MAX_SETTING_KEY: usize = 128;
const MAX_SETTING_VALUE: usize = 1024;

/// Whether `key` is a synced preference. Every other key, the per-device ones among them
/// (`voice.*` but `pttChord`, `layout.*`, `keys.global*`, `notify.desktop`, `drafts.*`), never
/// leaves the device.
fn synced_setting(key: &str) -> bool {
    key.len() <= MAX_SETTING_KEY
        && (SYNCED_SETTINGS.contains(&key)
            || SYNCED_SETTING_PREFIXES
                .iter()
                .any(|p| key.len() > p.len() && key.starts_with(p)))
}

/// A stored integer that must be non-negative.
fn stored_u64(v: i64) -> Result<u64, StorageError> {
    u64::try_from(v).map_err(|_| StorageError::Codec("app_sync_keys is malformed".into()))
}

/// Unix seconds as the clock's milliseconds.
pub(super) fn ms_of_secs(now: u64) -> u64 {
    now.saturating_mul(1000)
}

/// Ticks this device's clock for a local change at `now_ms` and returns the change's stamp: a
/// wall above the clock's takes `now_ms` with counter 0, otherwise the clock's wall with the next
/// counter. A local change is never refused for the clock: at `HLC_COUNTER_MAX` the counter stays
/// there (an entry stamped equal to another orders by its value) until real time passes the wall.
fn tick_local(c: &rusqlite::Connection, now_ms: u64) -> Result<(u64, u64), StorageError> {
    let now_ms = now_ms.min(HLC_WALL_MAX);
    let (wall, counter) = match read_stamp(
        c,
        "SELECT wall_ms, counter, 0 FROM app_sync_clock WHERE k = 'hlc'",
        [],
    )? {
        None => (0, 0),
        Some((w, n, _)) => (stored_u64(w)?, stored_u64(n)?),
    };
    let next = if now_ms > wall {
        (now_ms, 0)
    } else {
        (wall, counter.saturating_add(1).min(HLC_COUNTER_MAX))
    };
    put_clock(c, next.0, next.1)?;
    Ok(next)
}

/// One stored entry: `(wall, counter, value)`, a `None` value a tombstone.
type Entry = (u64, u64, Option<Vec<u8>>);

fn entry(c: &rusqlite::Connection, kind: u8, key: &[u8]) -> Result<Option<Entry>, StorageError> {
    let row: Option<(i64, i64, Option<Vec<u8>>)> = c
        .query_row(
            "SELECT hlc_wall_ms, hlc_counter, value FROM app_sync_keys WHERE kind = ?1 AND key = ?2",
            rusqlite::params![i64::from(kind), key],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    row.map(|(w, n, v)| Ok((stored_u64(w)?, stored_u64(n)?, v)))
        .transpose()
}

fn put_entry(
    c: &rusqlite::Connection,
    kind: u8,
    key: &[u8],
    wall: u64,
    counter: u64,
    value: Option<&[u8]>,
) -> Result<(), StorageError> {
    c.execute(
        "INSERT INTO app_sync_keys (kind, key, hlc_wall_ms, hlc_counter, value) \
         VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT (kind, key) DO UPDATE SET \
         hlc_wall_ms = excluded.hlc_wall_ms, hlc_counter = excluded.hlc_counter, \
         value = excluded.value",
        rusqlite::params![i64::from(kind), key, wall as i64, counter as i64, value],
    )?;
    Ok(())
}

/// Counts a local change of `kind`, which makes it dirty until an upload covers it.
fn bump_changes(c: &rusqlite::Connection, kind: u8) -> Result<(), StorageError> {
    c.execute(
        "INSERT INTO app_sync_dirty (kind, changes) VALUES (?1, 1) \
         ON CONFLICT (kind) DO UPDATE SET changes = changes + 1",
        [i64::from(kind)],
    )?;
    Ok(())
}

/// Records a local change of one entry, stamped at this device's time `now_ms`.
fn record_entry(
    c: &rusqlite::Connection,
    kind: u8,
    key: &[u8],
    value: Option<&[u8]>,
    now_ms: u64,
) -> Result<(), StorageError> {
    let (wall, counter) = tick_local(c, now_ms)?;
    put_entry(c, kind, key, wall, counter, value)?;
    bump_changes(c, kind)
}

/// A block entry's value: `since`, 8 bytes big-endian; `None` (an unblock) is a tombstone.
fn block_value(since: Option<u64>) -> Option<[u8; 8]> {
    since.map(u64::to_be_bytes)
}

/// Records a local block (`since`) or unblock (`None`) of `user` at Unix seconds `now`.
pub(super) fn record_block(
    c: &rusqlite::Connection,
    user: &[u8; 16],
    since: Option<u64>,
    now: u64,
) -> Result<(), StorageError> {
    let value = block_value(since);
    record_entry(
        c,
        BLOCKS,
        user,
        value.as_ref().map(|v| v.as_slice()),
        ms_of_secs(now),
    )
}

/// A verification entry's value: `umk_pub || verified (1 byte)`.
fn verified_value(umk: &[u8; 32], verified: bool) -> [u8; 33] {
    let mut v = [0u8; 33];
    v[..32].copy_from_slice(umk);
    v[32] = u8::from(verified);
    v
}

/// Records a local verification of, or a key change for, `user`'s `umk` at Unix seconds `now`.
pub(super) fn record_verified(
    c: &rusqlite::Connection,
    user: &[u8; 16],
    umk: &[u8; 32],
    verified: bool,
    now: u64,
) -> Result<(), StorageError> {
    record_entry(
        c,
        VERIFIED,
        user,
        Some(&verified_value(umk, verified)),
        ms_of_secs(now),
    )
}

/// A read entry's key: the group, or the group and the thread's root.
fn read_key(group: &[u8; 16], root: Option<&[u8; 16]>) -> Vec<u8> {
    let mut k = group.to_vec();
    if let Some(root) = root {
        k.extend_from_slice(root);
    }
    k
}

/// A read entry's value: `last_read_seq || last_read_at`, 8 bytes big-endian each.
fn read_value(seq: u64, at: u64) -> [u8; 16] {
    let mut v = [0u8; 16];
    v[..8].copy_from_slice(&seq.to_be_bytes());
    v[8..].copy_from_slice(&at.to_be_bytes());
    v
}

fn decode_read_value(v: Option<&[u8]>) -> Result<(u64, u64), StorageError> {
    match v {
        Some(v) if v.len() == 16 => {
            let (seq, at) = v.split_at(8);
            Ok((
                u64::from_be_bytes(seq.try_into().expect("8 bytes")),
                u64::from_be_bytes(at.try_into().expect("8 bytes")),
            ))
        }
        _ => Err(StorageError::Codec("app_sync_keys is malformed".into())),
    }
}

/// The highest marker synced for a group or thread, `0` when none.
fn synced_read(c: &rusqlite::Connection, key: &[u8]) -> Result<u64, StorageError> {
    match entry(c, READ, key)? {
        None => Ok(0),
        Some((_, _, v)) => Ok(decode_read_value(v.as_deref())?.0),
    }
}

/// Records a local move of a read marker to `seq` at `at`. Only a move above the highest marker
/// synced for that group or thread syncs: a move back ("Mark unread") stays on this device.
pub(super) fn record_read(
    c: &rusqlite::Connection,
    group: &[u8; 16],
    root: Option<&[u8; 16]>,
    seq: i64,
    at: i64,
) -> Result<(), StorageError> {
    let key = read_key(group, root);
    let (seq, at) = (seq.max(0) as u64, at.max(0) as u64);
    if seq <= synced_read(c, &key)? {
        return Ok(());
    }
    put_entry(c, READ, &key, 0, 0, Some(&read_value(seq, at)))?;
    bump_changes(c, READ)
}

/// Seeds the entries once (meta `sync_keys_v1`) from the blocks and the verifications this
/// device held before account sync, stamped `(0, 0)` so that any change made since on any device
/// orders after them; the kinds seeded are dirty.
pub(super) fn seed_sync_keys(c: &rusqlite::Connection) -> Result<(), StorageError> {
    if schema::meta_get(c, "sync_keys_v1")?.is_some() {
        return Ok(());
    }
    let blocks: Vec<([u8; 16], i64)> = {
        let mut stmt = c.prepare("SELECT user_id, since FROM app_blocked_users")?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?
    };
    for (user, since) in &blocks {
        let value = block_value(Some(since.max(&0).unsigned_abs()));
        put_entry(c, BLOCKS, user, 0, 0, value.as_ref().map(|v| v.as_slice()))?;
    }
    if !blocks.is_empty() {
        bump_changes(c, BLOCKS)?;
    }
    let pins = super::trust::synced_pins(c)?;
    for (user, umk, verified) in &pins {
        put_entry(
            c,
            VERIFIED,
            user,
            0,
            0,
            Some(&verified_value(umk, *verified)),
        )?;
    }
    if !pins.is_empty() {
        bump_changes(c, VERIFIED)?;
    }
    schema::meta_put(c, "sync_keys_v1", &[1])
}

/// The body of `kind` from this device's state.
fn build_body(c: &rusqlite::Connection, kind: u8) -> Result<Zeroizing<Vec<u8>>, StorageError> {
    let mut e = Encoder::new();
    if kind == READ {
        type Markers = BTreeMap<Vec<u8>, (u64, u64)>;
        let mut groups: Markers = BTreeMap::new();
        let mut threads: Markers = BTreeMap::new();
        {
            let mut stmt =
                c.prepare("SELECT group_id, last_read_seq, last_read_at FROM app_read_state")?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, Vec<u8>>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })?;
            for row in rows {
                let (g, seq, at) = row?;
                groups.insert(g, (seq.max(0) as u64, at.max(0) as u64));
            }
            let mut stmt = c.prepare(
                "SELECT group_id, root, last_read_seq, last_read_at FROM app_thread_read_state",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, Vec<u8>>(0)?,
                    r.get::<_, Vec<u8>>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            })?;
            for row in rows {
                let (mut g, root, seq, at) = row?;
                g.extend_from_slice(&root);
                threads.insert(g, (seq.max(0) as u64, at.max(0) as u64));
            }
        }
        for (key, _, _, value) in entries_of(c, READ)? {
            let synced = decode_read_value(value.as_deref())?;
            let into = match key.len() {
                16 => &mut groups,
                32 => &mut threads,
                _ => return Err(StorageError::Codec("app_sync_keys is malformed".into())),
            };
            let held = into.entry(key).or_insert(synced);
            if synced.0 > held.0 {
                *held = synced;
            }
        }
        // A bounded subset, so a heavy reader still seals: the most recently read markers, ranked
        // by (last_read_at desc, key asc), while the encoded entries fit READ_BUDGET; emitted in
        // key order. The others stay on this device (a merge only raises markers, so leaving one
        // out deletes nothing elsewhere). Deterministic for the same state.
        let mut ranked: Vec<(&Vec<u8>, u64, u64)> = groups
            .iter()
            .chain(threads.iter())
            .map(|(k, (seq, at))| (k, *seq, *at))
            .collect();
        ranked.sort_by(|x, y| y.2.cmp(&x.2).then_with(|| x.0.cmp(y.0)));
        let mut used = READ_HEADS;
        let mut kept: std::collections::BTreeSet<Vec<u8>> = std::collections::BTreeSet::new();
        for (k, seq, at) in ranked {
            // `[bstr 16 (, bstr 16), seq, at]`: a 1-byte array head and 17 bytes per id.
            let size = 1 + 17 * (k.len() / 16) + uint_len(seq) + uint_len(at);
            if used + size > READ_BUDGET {
                break;
            }
            used += size;
            kept.insert(k.clone());
        }
        groups.retain(|k, _| kept.contains(k));
        threads.retain(|k, _| kept.contains(k));
        e.array(2).array(groups.len());
        for (g, (seq, at)) in &groups {
            e.array(3).bytes(g).uint(*seq).uint(*at);
        }
        e.array(threads.len());
        for (k, (seq, at)) in &threads {
            e.array(4)
                .bytes(&k[..16])
                .bytes(&k[16..])
                .uint(*seq)
                .uint(*at);
        }
        return Ok(Zeroizing::new(e.into_vec()));
    }
    let rows = entries_of(c, kind)?;
    e.array(rows.len());
    let bad = || StorageError::Codec("app_sync_keys is malformed".into());
    for (key, wall, counter, value) in &rows {
        match kind {
            BLOCKS => {
                let since = match value.as_deref() {
                    None => None,
                    Some(v) => Some(u64::from_be_bytes(v.try_into().map_err(|_| bad())?)),
                };
                if key.len() != 16 {
                    return Err(bad());
                }
                e.array(4)
                    .bytes(key)
                    .uint(*wall)
                    .uint(*counter)
                    .opt_uint(since);
            }
            SETTINGS => {
                let k = core::str::from_utf8(key).map_err(|_| bad())?;
                e.array(4).text(k).uint(*wall).uint(*counter);
                match value.as_deref() {
                    None => e.null(),
                    Some(v) => e.text(core::str::from_utf8(v).map_err(|_| bad())?),
                };
            }
            _ => {
                let v = value.as_deref().filter(|v| v.len() == 33 && v[32] <= 1);
                let (Some(v), 16) = (v, key.len()) else {
                    return Err(bad());
                };
                e.array(5)
                    .bytes(key)
                    .bytes(&v[..32])
                    .uint(u64::from(v[32]))
                    .uint(*wall)
                    .uint(*counter);
            }
        }
    }
    Ok(Zeroizing::new(e.into_vec()))
}

/// Every stored entry of `kind`, in key order: `(key, wall, counter, value)`.
fn entries_of(c: &rusqlite::Connection, kind: u8) -> Result<Vec<StoredRow>, StorageError> {
    let mut stmt = c.prepare(
        "SELECT key, hlc_wall_ms, hlc_counter, value FROM app_sync_keys WHERE kind = ?1 ORDER BY key",
    )?;
    let rows = stmt.query_map([i64::from(kind)], |r| {
        Ok((
            r.get::<_, Vec<u8>>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, Option<Vec<u8>>>(3)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (k, w, n, v) = row?;
        out.push((k, stored_u64(w)?, stored_u64(n)?, v));
    }
    Ok(out)
}

/// `(key, wall, counter, value)` of `app_sync_keys`.
type StoredRow = (Vec<u8>, u64, u64, Option<Vec<u8>>);
/// `(group, root, last_read_seq, last_read_at)`.
type ReadRow = ([u8; 16], Option<[u8; 16]>, u64, u64);
/// `(user, umk_pub, verified, wall, counter)`.
type VerifiedRow = ([u8; 16], [u8; 32], bool, u64, u64);

/// A decoded, checked section body.
enum Parsed {
    /// `(group, root, last_read_seq, last_read_at)`; a group's own marker has no root.
    Read(Vec<ReadRow>),
    /// `(user, wall, counter, since|None)`.
    Blocks(Vec<([u8; 16], u64, u64, Option<u64>)>),
    /// `(key, wall, counter, value|None)`.
    Settings(Vec<(String, u64, u64, Option<String>)>),
    /// `(user, umk_pub, verified, wall, counter)`.
    Verified(Vec<VerifiedRow>),
}

fn cbor_bad() -> crate::cbor::CborError {
    crate::cbor::CborError::TypeMismatch {
        expected: "a section entry",
        offset: 0,
    }
}

fn opt_text(d: &mut crate::cbor::Decoder<'_>) -> Result<Option<String>, crate::cbor::CborError> {
    if d.try_null()? {
        Ok(None)
    } else {
        Ok(Some(d.text()?.to_owned()))
    }
}

/// Decodes and checks a body of `kind` at the reader's time `now_ms` (protocol/06 § Account
/// record, "Section bodies"). The whole body is refused, `E_CORE_INPUT`, when it is malformed,
/// repeats a key, holds a number SQLite cannot store, a setting over its caps, or any entry stamp
/// outside the clock bounds at `now_ms`.
fn parse_body(kind: u8, body: &[u8], now_ms: u64) -> Result<Parsed, ClientError> {
    let malformed_body = || input("the section body is malformed");
    let parsed = decode_strict(body, |d| {
        Ok(match kind {
            READ => {
                let mut out = Vec::new();
                d.array(2)?;
                for _ in 0..d.array_len()? {
                    d.array(3)?;
                    out.push((d.bytes_exact()?, None, d.uint()?, d.uint()?));
                }
                for _ in 0..d.array_len()? {
                    d.array(4)?;
                    out.push((
                        d.bytes_exact()?,
                        Some(d.bytes_exact()?),
                        d.uint()?,
                        d.uint()?,
                    ));
                }
                Parsed::Read(out)
            }
            BLOCKS => {
                let mut out = Vec::new();
                for _ in 0..d.array_len()? {
                    d.array(4)?;
                    out.push((d.bytes_exact()?, d.uint()?, d.uint()?, d.opt_uint()?));
                }
                Parsed::Blocks(out)
            }
            SETTINGS => {
                let mut out = Vec::new();
                for _ in 0..d.array_len()? {
                    d.array(4)?;
                    let key = d.text()?.to_owned();
                    let (wall, counter) = (d.uint()?, d.uint()?);
                    out.push((key, wall, counter, opt_text(d)?));
                }
                Parsed::Settings(out)
            }
            _ => {
                let mut out = Vec::new();
                for _ in 0..d.array_len()? {
                    d.array(5)?;
                    let user = d.bytes_exact()?;
                    let umk = d.bytes_exact()?;
                    let verified = match d.uint()? {
                        0 => false,
                        1 => true,
                        _ => return Err(cbor_bad()),
                    };
                    out.push((user, umk, verified, d.uint()?, d.uint()?));
                }
                Parsed::Verified(out)
            }
        })
    })
    .map_err(|_| malformed_body())?;
    let stamps_ok = |stamps: &mut dyn Iterator<Item = (u64, u64)>| {
        stamps.fold(true, |ok, (w, n)| ok && hlc_in_bounds(w, n, now_ms))
    };
    let (keys, numbers_fit, in_bounds): (Vec<Vec<u8>>, bool, bool) = match &parsed {
        Parsed::Read(rows) => (
            rows.iter()
                .map(|(g, r, ..)| read_key(g, r.as_ref()))
                .collect(),
            rows.iter().all(|(.., seq, at)| fits(*seq) && fits(*at)),
            true,
        ),
        Parsed::Blocks(rows) => (
            rows.iter().map(|r| r.0.to_vec()).collect(),
            rows.iter().all(|r| r.3.is_none_or(fits)),
            stamps_ok(&mut rows.iter().map(|r| (r.1, r.2))),
        ),
        Parsed::Settings(rows) => (
            rows.iter().map(|r| r.0.as_bytes().to_vec()).collect(),
            rows.iter().all(|r| {
                (1..=MAX_SETTING_KEY).contains(&r.0.len())
                    && r.3.as_ref().is_none_or(|v| v.len() <= MAX_SETTING_VALUE)
            }),
            stamps_ok(&mut rows.iter().map(|r| (r.1, r.2))),
        ),
        Parsed::Verified(rows) => (
            rows.iter().map(|r| r.0.to_vec()).collect(),
            true,
            stamps_ok(&mut rows.iter().map(|r| (r.3, r.4))),
        ),
    };
    if !in_bounds {
        return Err(input("a section entry stamp is out of range"));
    }
    let distinct: std::collections::BTreeSet<&[u8]> = keys.iter().map(Vec::as_slice).collect();
    if !numbers_fit || distinct.len() != keys.len() {
        return Err(malformed_body());
    }
    Ok(parsed)
}

/// Whether a remote entry wins over the stored one: last writer wins by `(wall, counter)`, and
/// at an equal stamp by the value (a tombstone lowest, then by its bytes), so every device that
/// holds both settles on the same one.
fn remote_wins(remote: (u64, u64, Option<&[u8]>), local: Option<&Entry>) -> bool {
    local.is_none_or(|(w, n, v)| remote > (*w, *n, v.as_deref()))
}

/// Whether `key` matches a per-device pattern (`voice.*` but `voice.pttChord`, `layout.*`,
/// `keys.global*`, `notify.desktop`, `drafts.*`): such a key is never stored, written or relayed.
fn per_device_setting(key: &str) -> bool {
    (key.starts_with("voice.") && key != "voice.pttChord")
        || key.starts_with("layout.")
        || key.starts_with("keys.global")
        || key == "notify.desktop"
        || key.starts_with("drafts.")
}

/// Moves this device's clock up to `(wall, counter)` when it is behind it.
fn raise_clock(c: &rusqlite::Connection, wall: u64, counter: u64) -> Result<(), StorageError> {
    let held = match read_stamp(
        c,
        "SELECT wall_ms, counter, 0 FROM app_sync_clock WHERE k = 'hlc'",
        [],
    )? {
        None => (0, 0),
        Some((w, n, _)) => (stored_u64(w)?, stored_u64(n)?),
    };
    if (wall, counter) > held {
        put_clock(c, wall, counter)?;
    }
    Ok(())
}

/// Merges a checked body into this device's state at its time `now_ms`; returns the changed
/// synced settings as CBOR `[[key, value|null]…]` in key order (empty for the other kinds).
///
/// Every well-formed entry is stored last-writer-wins whether or not it takes effect here, so this
/// device's next upload (its whole state, replacing the instance's copy) relays what it cannot
/// apply: a verification for a contact it has not pinned, a setting key it does not know. Only the
/// local effect is gated. Entries naming this account and per-device setting keys are skipped.
/// The clock rises to the newest stamp stored, so a later local change orders after it.
fn merge_parsed(
    c: &rusqlite::Connection,
    own_user: &[u8; 16],
    parsed: &Parsed,
    now_ms: u64,
) -> Result<Vec<u8>, StorageError> {
    let mut changed: BTreeMap<&str, Option<&str>> = BTreeMap::new();
    let mut newest = (0u64, 0u64);
    match parsed {
        Parsed::Read(rows) => {
            for (group, root, seq, at) in rows {
                let key = read_key(group, root.as_ref());
                if *seq <= synced_read(c, &key)? {
                    continue;
                }
                put_entry(c, READ, &key, 0, 0, Some(&read_value(*seq, *at)))?;
                let (seq, at) = (*seq as i64, *at as i64);
                // The higher marker wins: a synced marker never moves this device's back.
                match root {
                    None => c.execute(
                        "INSERT INTO app_read_state (group_id, last_read_seq, last_read_at) \
                         VALUES (?1, ?2, ?3) ON CONFLICT (group_id) DO UPDATE SET \
                         last_read_at = CASE WHEN excluded.last_read_seq > last_read_seq \
                         THEN excluded.last_read_at ELSE last_read_at END, \
                         last_read_seq = MAX(last_read_seq, excluded.last_read_seq)",
                        rusqlite::params![group.as_slice(), seq, at],
                    )?,
                    Some(root) => c.execute(
                        "INSERT INTO app_thread_read_state (group_id, root, last_read_seq, \
                         last_read_at) VALUES (?1, ?2, ?3, ?4) ON CONFLICT (group_id, root) DO \
                         UPDATE SET last_read_at = CASE WHEN excluded.last_read_seq > \
                         last_read_seq THEN excluded.last_read_at ELSE last_read_at END, \
                         last_read_seq = MAX(last_read_seq, excluded.last_read_seq)",
                        rusqlite::params![group.as_slice(), root.as_slice(), seq, at],
                    )?,
                };
            }
        }
        Parsed::Blocks(rows) => {
            for (user, wall, counter, since) in rows {
                if user == own_user {
                    continue;
                }
                let value = block_value(*since);
                let value = value.as_ref().map(|v| v.as_slice());
                if !remote_wins((*wall, *counter, value), entry(c, BLOCKS, user)?.as_ref()) {
                    continue;
                }
                put_entry(c, BLOCKS, user, *wall, *counter, value)?;
                newest = newest.max((*wall, *counter));
                match since {
                    Some(since) => c.execute(
                        "INSERT INTO app_blocked_users (user_id, since) VALUES (?1, ?2) \
                         ON CONFLICT (user_id) DO NOTHING",
                        rusqlite::params![user.as_slice(), *since as i64],
                    )?,
                    None => c.execute(
                        "DELETE FROM app_blocked_users WHERE user_id = ?1",
                        [user.as_slice()],
                    )?,
                };
            }
        }
        Parsed::Settings(rows) => {
            for (key, wall, counter, value) in rows {
                if per_device_setting(key) {
                    continue;
                }
                let value_bytes = value.as_deref().map(str::as_bytes);
                let held = entry(c, SETTINGS, key.as_bytes())?;
                if !remote_wins((*wall, *counter, value_bytes), held.as_ref()) {
                    continue;
                }
                put_entry(c, SETTINGS, key.as_bytes(), *wall, *counter, value_bytes)?;
                newest = newest.max((*wall, *counter));
                // Only a key this release syncs is handed to the client; an unknown one is relayed.
                if synced_setting(key) && held.is_none_or(|(_, _, v)| v.as_deref() != value_bytes) {
                    changed.insert(key, value.as_deref());
                }
            }
        }
        Parsed::Verified(rows) => {
            for (user, umk, verified, wall, counter) in rows {
                if user == own_user {
                    continue;
                }
                // Only a strictly newer stamp is taken. At an equal stamp the stored entry stays:
                // the verified direction is not settled by a value order, and an equal stamp
                // from two devices (a saturated counter) must never turn a verification on.
                if entry(c, VERIFIED, user)?.is_some_and(|(w, n, _)| (*wall, *counter) <= (w, n)) {
                    continue;
                }
                put_entry(
                    c,
                    VERIFIED,
                    user,
                    *wall,
                    *counter,
                    Some(&verified_value(umk, *verified)),
                )?;
                newest = newest.max((*wall, *counter));
                let Some((pinned, _, pending)) = super::trust::sync_pin(c, user)? else {
                    // Kept and relayed; it applies when the contact is pinned (`trust`).
                    continue;
                };
                match pending {
                    // A key change pending here un-verifies everywhere: an entry about any other
                    // key never crosses it, and the change is asserted again above that entry.
                    Some(key) if !(*umk == key && !*verified) => {
                        raise_clock(c, *wall, *counter)?;
                        record_entry(
                            c,
                            VERIFIED,
                            user,
                            Some(&verified_value(&key, false)),
                            now_ms,
                        )?;
                    }
                    Some(_) => {}
                    // Un-verifying is always safe: a newer unverify of any key clears the flag. A
                    // verification takes effect only for the pinned key.
                    None if !*verified => super::trust::sync_set_verified(c, user, false)?,
                    None if *umk == pinned => super::trust::sync_set_verified(c, user, true)?,
                    None => {}
                }
            }
        }
    }
    if newest > (0, 0) {
        raise_clock(c, newest.0, newest.1)?;
    }
    let mut e = Encoder::new();
    e.array(changed.len());
    for (key, value) in changed {
        e.array(2).text(key);
        match value {
            Some(v) => e.text(v),
            None => e.null(),
        };
    }
    Ok(e.into_vec())
}

/// The stored verification of `user`, `(umk, verified)`, for applying it when the contact is
/// pinned.
pub(super) fn stored_verification(
    c: &rusqlite::Connection,
    user: &[u8; 16],
) -> Result<Option<([u8; 32], bool)>, StorageError> {
    match entry(c, VERIFIED, user)? {
        Some((_, _, Some(v))) if v.len() == 33 && v[32] <= 1 => {
            let mut umk = [0u8; 32];
            umk.copy_from_slice(&v[..32]);
            Ok(Some((umk, v[32] == 1)))
        }
        _ => Ok(None),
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
