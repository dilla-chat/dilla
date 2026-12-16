//! Part C wave 2: the signed, padded account-record sections (protocol/06 § Account record).
//!
//! Each section is one backup kind, sealed under K_backup and signed by the writing device's DSK.
//! A section opens only when its writer is listed and unrevoked in the newest own device list this
//! device accepted, and only when it is above this kind's rollback floor. Bodies, K_backup and the
//! DSK never reach an error, a log or a `Debug` rendering.

use super::error::{
    E_CORE_INPUT, E_CORE_MLS, E_CORE_ROLLBACK, E_CORE_STATE, E_CORE_STORAGE, E_CORE_WRITER_REVOKED,
};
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
use std::collections::{BTreeMap, BTreeSet};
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
/// The plaintext sizes a sealed section pads to (`BUCKETS`), for a client that checks what it uploads.
pub const SECTION_BUCKETS: &[usize] = &BUCKETS;
/// The largest stored object: the largest plaintext, its 16-byte tag, and the CBOR around them.
const MAX_STORED: usize = (256 << 10) + 64;
/// The most any section body holds, so it always fits the largest bucket with its envelope:
/// 192 KiB.
const BODY_BUDGET: usize = 192 << 10;
/// A body's own heads, at most: READ's outer 2-array and each list's array head (5 bytes).
const BODY_HEADS: usize = 1 + 5 + 5;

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
pub(super) fn pad_for(rest: usize, bucket: usize) -> Option<usize> {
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
            if admit(u, &rec, kind, &s)? != Admit::Above {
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
    /// later fetch of the same version can still apply. `None` when the section is exactly at this
    /// kind's floor (the copy this device last took or wrote, served again); `E_CORE_ROLLBACK`, with
    /// nothing merged or moved, when it is below the floor: the instance serves an older copy than
    /// one this device already took (a restored database, or a replay), whose entries never merge.
    /// Otherwise what `account_section_merge` returns.
    pub fn account_section_apply(
        &mut self,
        kind: u8,
        stored: &[u8],
        served_version: u64,
        now_ms: u64,
    ) -> Result<Option<Vec<u8>>, ClientError> {
        let s = self.unseal_section(kind, stored, served_version, now_ms)?;
        let sent = self.sync_lacked.get(&kind).cloned().unwrap_or_default();
        let applied = self.write(|_, u| {
            let rec = ready_record(u)?;
            match admit(u, &rec, kind, &s)? {
                Admit::Above => {}
                Admit::AtFloor => return Ok(None),
                Admit::BelowFloor => {
                    return Err(ClientError::new(
                        E_CORE_ROLLBACK,
                        "the section is older than one this device took",
                    ));
                }
            }
            // Decoded after the floor check, inside the unit: a body that does not merge rolls the
            // floor raise back with it.
            let parsed = parse_body(kind, &s.body, now_ms)?;
            let merged = u.with_conn(|c| merge_parsed(c, &rec.user_id, &parsed, now_ms, &sent))?;
            Ok(Some(merged))
        });
        let applied = applied.inspect_err(|e| {
            if e.code == E_CORE_ROLLBACK {
                self.forget_lacked(kind);
            }
        })?;
        Ok(applied.map(|(changed, lacked)| {
            self.sync_lacked.insert(kind, lacked);
            self.after_merge(kind, now_ms);
            changed
        }))
    }

    /// Ruling R37: a rollback this device meets (a copy below its floor, or its own write stored at
    /// or below it) forgets what earlier copies of `kind` lacked. Those entries may be lost with the
    /// rolled-back versions, so a copy that lacks them now came from a writer that never saw them,
    /// not one that cannot keep them, and they are sent again.
    fn forget_lacked(&mut self, kind: u8) {
        self.sync_lacked.remove(&kind);
    }

    /// After a merge of the synced verifications: a key change this device learned that one of
    /// the account's own devices verified is accepted here too (Jonas, ruling R32). Best effort:
    /// the merge stands either way, and the next merge or ingest tries again.
    fn after_merge(&mut self, kind: u8, now_ms: u64) {
        if kind == VERIFIED {
            let _ = self.follow_synced_verifications(now_ms / 1000);
        }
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
        let sent = self.sync_lacked.get(&kind).cloned().unwrap_or_default();
        let (changed, lacked) = self.write(|_, u| {
            let rec = ready_record(u)?;
            u.with_conn(|c| merge_parsed(c, &rec.user_id, &parsed, now_ms, &sent))
                .map_err(Into::into)
        })?;
        self.sync_lacked.insert(kind, lacked);
        self.after_merge(kind, now_ms);
        Ok(changed)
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

    /// The value the synced settings entry `key` holds now: `None` for a tombstone or no entry.
    /// The client applies a merged or queued setting with the value its entry holds when it
    /// writes it, so a change recorded since is never reverted.
    pub fn sync_setting_value(&self, key: &str) -> Result<Option<String>, ClientError> {
        let held = self.read(|c| entry(c, SETTINGS, key.as_bytes()))?;
        match held.and_then(|(_, _, v)| v) {
            None => Ok(None),
            Some(v) => String::from_utf8(v)
                .map(Some)
                .map_err(|_| ClientError::new(E_CORE_STORAGE, "app_sync_keys is malformed")),
        }
    }

    /// The wall-clock part (ms) of the stamp the synced settings entry `key` holds now; `None`
    /// with no entry. The client records a change made at a known time only when no entry
    /// stamped after that time arrived meanwhile.
    pub fn sync_setting_wall(&self, key: &str) -> Result<Option<u64>, ClientError> {
        Ok(self
            .read(|c| entry(c, SETTINGS, key.as_bytes()))?
            .map(|(wall, _, _)| wall))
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

    /// Seeds the synced preferences this device holds, `rows` of `(key, value)`, as
    /// `sync_setting_seed` does each, in one unit, and marks this store seeded (meta
    /// `sync_settings_seeded_v1`). With `once`, a store already seeded changes nothing (a device
    /// that holds K_backup seeds on its first engine start); without it (turning sync on) every row
    /// is seeded again under any entry the account holds. A key that does not sync or a value over
    /// its cap is skipped. Answers whether it seeded.
    pub fn sync_settings_seed(
        &mut self,
        rows: &[(String, String)],
        once: bool,
    ) -> Result<bool, ClientError> {
        self.write(|_, u| {
            u.with_conn(|c| {
                if once && schema::meta_get(c, SETTINGS_SEEDED)?.is_some() {
                    return Ok(false);
                }
                let mut seeded = false;
                for (key, value) in rows {
                    if !synced_setting(key)
                        || value.len() > MAX_SETTING_VALUE
                        || entry(c, SETTINGS, key.as_bytes())?.is_some()
                    {
                        continue;
                    }
                    put_entry(c, SETTINGS, key.as_bytes(), 0, 0, Some(value.as_bytes()))?;
                    seeded = true;
                }
                if seeded {
                    bump_changes(c, SETTINGS)?;
                }
                schema::meta_put(c, SETTINGS_SEEDED, &[1])?;
                Ok(true)
            })
            .map_err(Into::into)
        })
    }

    /// Synced settings that became applicable outside a merge, as `[[key, value|null]…]` in key
    /// order (`null` a tombstone; a key with no entry left is skipped), and clears them. A mute synced for a channel or community this device did not know
    /// is kept, not handed out; when a group of that channel or community appears (or returns
    /// from left), its live mutes are queued here. The client drains this after group changes, as
    /// it applies what `account_section_apply` returns.
    pub fn account_sync_take_applied(&mut self) -> Result<Vec<u8>, ClientError> {
        self.write(|_, u| {
            u.with_conn(|c| {
                let rows: Vec<(String, Option<Vec<u8>>)> = {
                    // The value each entry holds now, not when it was queued: a newer change
                    // since (a merge, a local unmute) is never reverted. A tombstone is `null`;
                    // a key whose entry is gone (pruned since) is not handed out, so its local
                    // effect stays.
                    let mut stmt = c.prepare(
                        "SELECT a.k, s.value FROM app_sync_applied a JOIN app_sync_keys s \
                         ON s.kind = 4 AND s.key = CAST(a.k AS BLOB) ORDER BY a.k",
                    )?;
                    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                        .collect::<Result<_, _>>()?
                };
                c.execute("DELETE FROM app_sync_applied", [])?;
                let mut e = Encoder::new();
                e.array(rows.len());
                for (k, v) in &rows {
                    e.array(2).text(k);
                    match v.as_deref().map(core::str::from_utf8) {
                        Some(Ok(v)) => e.text(v),
                        Some(Err(_)) => {
                            return Err(StorageError::Codec(
                                "app_sync_applied is malformed".into(),
                            ));
                        }
                        None => e.null(),
                    };
                }
                Ok(e.into_vec())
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

    /// The version of this kind's floor (the newest copy this device took or wrote), `None` before
    /// any. A copy the instance serves at or below it never applies here: after a rollback the
    /// client writes until a copy lands above it. `E_CORE_INPUT` for a kind outside 4..=7.
    pub fn account_section_floor(&self, kind: u8) -> Result<Option<u64>, ClientError> {
        check_kind(kind)?;
        let row = self.read(|c| {
            read_stamp(
                c,
                "SELECT version, hlc_wall_ms, hlc_counter FROM app_sync_floor WHERE kind = ?1",
                [i64::from(kind)],
            )
        })?;
        row.map(|r| unsigned(r, "app_sync_floor").map(|(v, ..)| v))
            .transpose()
    }

    /// The instance stored this device's last sealed section of `kind` at `version`. This kind's
    /// floor rises to that section's stamp, so an older copy the instance serves later is not
    /// applied below it; and when the seal carried this device's current body, the changes it
    /// covered are no longer dirty. A seal at or below the floor (the instance rolled back below a
    /// copy this device took) is stored where no device that took the newer copy applies it: the
    /// kind stays dirty, so this device writes it again until a copy lands above the floor. A
    /// repeat for a version at or below this kind's floor changes nothing. Otherwise
    /// `E_CORE_INPUT` when the last seal of `kind` was not at `version`.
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
                    return Ok((floored, false));
                };
                if v != version as i64 {
                    return Ok((floored, false));
                }
                let above = floor.is_none_or(|f| (v, wall, counter) > f);
                if above {
                    put_floor(c, kind, v, wall, counter)?;
                }
                // Below the floor, the devices that took the newer copy refuse this one: nothing
                // it covered counts as uploaded.
                c.execute(
                    "UPDATE app_sync_dirty SET \
                     uploaded = CASE WHEN ?2 THEN MAX(uploaded, COALESCE(sealed_changes, uploaded)) \
                     ELSE uploaded END, \
                     sealed_changes = NULL, sealed_version = NULL, sealed_wall = NULL, \
                     sealed_counter = NULL WHERE kind = ?1",
                    rusqlite::params![i64::from(kind), above],
                )?;
                Ok((true, !above))
            })
            .map_err(ClientError::from)
        })?;
        let (done, below) = done;
        if below {
            self.forget_lacked(kind);
        }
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

/// The in-unit checks of an unsealed section: its writer is listed in the newest own device list
/// this device accepted and the signature verifies under that entry's DSK (else `E_CORE_INPUT`),
/// and the entry is not revoked (else `E_CORE_WRITER_REVOKED`: a genuine section of a device since
/// removed). Nothing moves when its stamp is at or below this kind's floor; otherwise the floor
/// rises to it and the clock merges with it.
fn admit(
    u: &crate::mls::UnitScope<'_>,
    rec: &IdentityRecord,
    kind: u8,
    s: &Opened,
) -> Result<Admit, ClientError> {
    // The writer check reads the accepted list inside the unit that raises the floor.
    let accepted = DeviceList::decode(&rec.device_list).map_err(|_| malformed(schema::IDENTITY))?;
    let entry = accepted
        .lookup(&DeviceId::from_bytes(s.writer))
        .ok_or_else(|| input("the section writer is not a listed device"))?;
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
    // Only a section its revoked writer really signed is told apart: anything else stays E_CORE_INPUT.
    if entry.revoked_at.is_some() {
        return Err(ClientError::new(
            E_CORE_WRITER_REVOKED,
            "the section writer is a revoked device",
        ));
    }
    let stamp = (s.version, s.wall, s.counter);
    let floor = u.with_conn(|c| {
        read_stamp(
            c,
            "SELECT version, hlc_wall_ms, hlc_counter FROM app_sync_floor WHERE kind = ?1",
            [i64::from(kind)],
        )
    })?;
    if let Some(row) = floor {
        let floor = unsigned(row, "app_sync_floor")?;
        if stamp == floor {
            return Ok(Admit::AtFloor);
        }
        if stamp < floor {
            return Ok(Admit::BelowFloor);
        }
    }
    let (wall, counter) = clock(u)?;
    u.with_conn(|c| {
        put_floor(c, kind, s.version as i64, s.wall as i64, s.counter as i64)?;
        if (s.wall, s.counter) > (wall, counter) {
            put_clock(c, s.wall, s.counter)?;
        }
        Ok(())
    })?;
    Ok(Admit::Above)
}

/// Where an opened section's stamp stands against its kind's floor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Admit {
    /// Above it: the floor rose to it.
    Above,
    /// Exactly at it: the copy this device last took or wrote, served again.
    AtFloor,
    /// Below it: an older copy than one this device took (the instance rolled back).
    BelowFloor,
}

// ---------------------------------------------------------------------------------------------
// Section entries (protocol/06 § Account record, "Section bodies" and "Merging").

/// The preferences that follow the account (Jonas decision 1: `keys.*` chords sync).
pub const SYNCED_SETTINGS: &[&str] = &[
    "density",
    "reduceMotion",
    "notify.default",
    "notify.sounds",
    "notify.sound.voice",
    "notify.sound.ring",
    "keys.mute",
    "keys.deafen",
    "voice.pttChord",
    // Wire 9: the owner's current profile-picture record (`ClientCore::avatar_own_export`), sealed
    // under K_backup with the rest of the section (ruling R2).
    "avatar.record",
    // Wire 10 (protocol/06 § Section bodies): the default skin tone, "1" to "5" (a tombstone is
    // no tone), and the recently picked emoji, the unpadded base64url of a CBOR list (rulings R3,
    // R4). Both are bounded as every value is (1024 bytes).
    "emoji.tone",
    "emoji.recent",
];
/// Key prefixes that sync: a key is the prefix and at least one more byte.
/// Each names a channel (`notify.mute.channel.`, `notify.channel.`) or a community (the others) by
/// the lowercase hex of its 16-byte id; ruling R19 adds the notification modes. Wire 8 adds the
/// soundboard favourites, `soundboard.fav.<community id hex>.<asset_id hex>` (80 bytes), value
/// `"1"` or a tombstone (protocol/06 § Section bodies).
pub const SYNCED_SETTING_PREFIXES: &[&str] = &[
    "notify.mute.channel.",
    "notify.mute.community.",
    "notify.channel.",
    "notify.community.",
    "notify.everyone.community.",
    "soundboard.fav.",
];
/// The meta key marking a store whose synced preferences were seeded.
const SETTINGS_SEEDED: &str = "sync_settings_seeded_v1";
/// A setting key's and value's caps, as `app_settings`' (`settings.rs`).
const MAX_SETTING_KEY: usize = 128;
const MAX_SETTING_VALUE: usize = 1024;

/// Whether `key` is a synced preference. Every other key, the per-device ones among them
/// (`voice.*` but `pttChord`, `layout.*`, `keys.global*`, `notify.desktop`, `drafts.*`), never
/// leaves the device. The client records and seeds through this predicate.
pub fn synced_setting(key: &str) -> bool {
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
    // Any write clears the own-origin mark; `mark_own` sets it again for this device's own blocks.
    c.execute(
        "INSERT INTO app_sync_keys (kind, key, hlc_wall_ms, hlc_counter, value, local) \
         VALUES (?1, ?2, ?3, ?4, ?5, 0) ON CONFLICT (kind, key) DO UPDATE SET \
         hlc_wall_ms = excluded.hlc_wall_ms, hlc_counter = excluded.hlc_counter, \
         value = excluded.value, local = 0",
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

/// Whether the stored synced entry for `user` is a live block (a synced-only block gates through
/// `synced_live_blocks` without a local row, so an unblock must tombstone it).
pub(super) fn synced_block_live(
    c: &rusqlite::Connection,
    user: &[u8; 16],
) -> Result<bool, StorageError> {
    Ok(matches!(entry(c, BLOCKS, user)?, Some((_, _, Some(_)))))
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
    )?;
    mark_own(c, BLOCKS, user)
}

/// Marks an entry as this device's own explicit decision (local-only metadata, never sent), so
/// it ranks first in its body and no flood displaces it. A newer entry from elsewhere clears it.
fn mark_own(c: &rusqlite::Connection, kind: u8, key: &[u8]) -> Result<(), StorageError> {
    c.execute(
        "UPDATE app_sync_keys SET local = 1 WHERE kind = ?1 AND key = ?2",
        rusqlite::params![i64::from(kind), key],
    )?;
    Ok(())
}

/// The own-origin column of `app_sync_keys` (additive).
pub(super) fn ensure_own_mark(c: &rusqlite::Connection) -> Result<(), StorageError> {
    let has: bool = c.query_row(
        "SELECT EXISTS (SELECT 1 FROM pragma_table_info('app_sync_keys') WHERE name = 'local')",
        [],
        |r| r.get(0),
    )?;
    if !has {
        c.execute_batch(
            "ALTER TABLE app_sync_keys ADD COLUMN local INTEGER NOT NULL DEFAULT 0 \
             CHECK (local IN (0, 1))",
        )?;
    }
    Ok(())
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
    put_entry(c, READ, &key, seq, at, Some(&read_value(seq, at)))?;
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
        // Blocks this device made before sync are its own.
        mark_own(c, BLOCKS, user)?;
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

/// One entry a body may carry, for the emit budget.
struct Candidate {
    /// Lower tiers are kept first.
    tier: u8,
    /// Within a tier, the higher rank first (a stamp, or a read time), then the key ascending.
    rank: (u64, u64),
    key: Vec<u8>,
    /// Its encoded size in the body.
    size: usize,
}

/// The budget of one body (protocol/06 § Account record, "Bodies are bounded"): candidates
/// ranked by `(tier asc, rank desc, key asc)` are kept while their encoded sizes fit
/// `BODY_BUDGET`. Returns the kept keys, and the keys left out with their ranks. Deterministic
/// for the same candidates.
fn budget(mut candidates: Vec<Candidate>) -> (BTreeSet<Vec<u8>>, Vec<Pruned>) {
    candidates.sort_by(|x, y| {
        x.tier
            .cmp(&y.tier)
            .then_with(|| y.rank.cmp(&x.rank))
            .then_with(|| x.key.cmp(&y.key))
    });
    let mut used = BODY_HEADS;
    let mut kept = BTreeSet::new();
    let mut pruned = Vec::new();
    let mut full = false;
    for cand in candidates {
        if !full && used + cand.size <= BODY_BUDGET {
            used += cand.size;
            kept.insert(cand.key);
        } else {
            // Once one entry does not fit, none ranked below it is kept, so the kept set is a
            // prefix of the ranking.
            full = true;
            pruned.push((cand.key, cand.rank));
        }
    }
    (kept, pruned)
}

/// The length of a CBOR text or byte string of `n` bytes, head included.
fn str_len(n: usize) -> usize {
    bstr_head(n) + n
}

/// Whether `group` is one this device holds (a row in `app_groups`).
fn holds_group(c: &rusqlite::Connection, group: &[u8]) -> Result<bool, StorageError> {
    Ok(c.query_row(
        "SELECT EXISTS (SELECT 1 FROM app_groups WHERE group_id = ?1 AND state <> 4)",
        [group],
        |r| r.get(0),
    )?)
}

/// The body of `kind` from this device's state, within the emit budget.
fn build_body(c: &rusqlite::Connection, kind: u8) -> Result<Zeroizing<Vec<u8>>, StorageError> {
    Ok(select_body(c, kind)?.0)
}

/// The app_meta key of a kind's pruned watermark.
fn mark_key(kind: u8) -> String {
    format!("sync_pruned_{kind}")
}

/// The newest stamp this device ever pruned for `kind`; `None` until a prune dropped an entry,
/// so an entry stamped `(0, 0)` (a seed) is taken by a device that never pruned.
fn pruned_mark(c: &rusqlite::Connection, kind: u8) -> Result<Option<(u64, u64)>, StorageError> {
    match schema::meta_get(c, &mark_key(kind))? {
        None => Ok(None),
        Some(v) if v.len() == 16 => Ok(Some((
            u64::from_be_bytes(v[..8].try_into().expect("8 bytes")),
            u64::from_be_bytes(v[8..].try_into().expect("8 bytes")),
        ))),
        Some(_) => Err(StorageError::Codec(
            "the pruned watermark is malformed".into(),
        )),
    }
}

/// Whether `stamp` is at or below the pruned watermark `mark`: never before a prune ran.
fn below(mark: Option<(u64, u64)>, stamp: (u64, u64)) -> bool {
    mark.is_some_and(|m| stamp <= m)
}

/// Holds the store of `kind` to its body's budget: every stored entry outside it is dropped, live
/// ones included (their local effect, a block or a mute, stays on this device). For the
/// last-writer-wins kinds the newest stamp dropped raises the kind's pruned watermark, below which
/// a merge takes no entry for a key it does not hold, so an older relay cannot bring a dropped
/// entry (an unblock, an unmute, an unverify) back.
fn prune(c: &rusqlite::Connection, kind: u8) -> Result<(), StorageError> {
    let mut mark = pruned_mark(c, kind)?;
    let before = mark;
    for (key, rank) in select_body(c, kind)?.1 {
        let dropped = c.execute(
            "DELETE FROM app_sync_keys WHERE kind = ?1 AND key = ?2",
            rusqlite::params![i64::from(kind), key],
        )?;
        if dropped > 0 && kind != READ {
            mark = Some(mark.map_or(rank, |m| m.max(rank)));
        }
    }
    if let Some(mark) = mark
        && Some(mark) != before
    {
        let mut v = [0u8; 16];
        v[..8].copy_from_slice(&mark.0.to_be_bytes());
        v[8..].copy_from_slice(&mark.1.to_be_bytes());
        schema::meta_put(c, &mark_key(kind), &v)?;
    }
    Ok(())
}

/// A key left out of a body, with its rank.
type Pruned = (Vec<u8>, (u64, u64));

/// A body and the stored keys outside its budget.
type Selected = (Zeroizing<Vec<u8>>, Vec<Pruned>);

/// Whether a synced-prefix setting (a mute, a notification mode or a soundboard favourite) names a
/// channel or community this device knows (a group whose target or community it is); its id is the
/// lowercase hex of 16 bytes. A favourite names its community, then `.` and the sound's `asset_id`
/// in the same hex.
fn known_mute(c: &rusqlite::Connection, key: &str) -> Result<bool, StorageError> {
    let channel = ["notify.mute.channel.", "notify.channel."]
        .iter()
        .find_map(|p| key.strip_prefix(p));
    let favourite = key.strip_prefix("soundboard.fav.").and_then(|rest| {
        let (community, asset) = rest.split_once('.')?;
        let asset_hex = asset.len() == 32
            && asset
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        asset_hex.then_some(community)
    });
    let community = [
        "notify.mute.community.",
        "notify.community.",
        "notify.everyone.community.",
    ]
    .iter()
    .find_map(|p| key.strip_prefix(p))
    .or(favourite);
    let (column, hex) = match (channel, community) {
        (Some(h), _) => ("target_id", h),
        (None, Some(h)) => ("community_id", h),
        (None, None) => return Ok(false),
    };
    let lower = |b: u8| matches!(b, b'0'..=b'9' | b'a'..=b'f');
    if hex.len() != 32 || !hex.bytes().all(lower) {
        return Ok(false);
    }
    let nibble = |b: u8| if b <= b'9' { b - b'0' } else { b - b'a' + 10 };
    let bytes = hex.as_bytes();
    let mut id = [0u8; 16];
    for (i, byte) in id.iter_mut().enumerate() {
        *byte = (nibble(bytes[2 * i]) << 4) | nibble(bytes[2 * i + 1]);
    }
    Ok(c.query_row(
        &format!("SELECT EXISTS (SELECT 1 FROM app_groups WHERE {column} = ?1 AND state <> 4)"),
        [id.as_slice()],
        |r| r.get(0),
    )?)
}

/// The settings tier of `key`: 0 an exact synced key; 1 a synced-prefix key naming a channel or
/// community this device knows; 2 anything else (relayed only).
fn setting_tier(c: &rusqlite::Connection, key: &str) -> Result<u8, StorageError> {
    Ok(if SYNCED_SETTINGS.contains(&key) {
        0
    } else if synced_setting(key) && known_mute(c, key)? {
        1
    } else {
        2
    })
}

/// The body of `kind` and the stored keys outside its budget.
///
/// Tiers, kept in this order, each ranked by stamp (read markers: by read time) with live entries
/// and tombstones together, so a newer tombstone outranks an older live entry:
/// - READ: markers of groups this device holds, then the others.
/// - SETTINGS: the exact synced keys; synced-prefix keys naming a channel or community this
///   device knows; everything else.
/// - BLOCKS: one tier.
/// - VERIFIED: contacts this device has pinned, then the others.
fn select_body(c: &rusqlite::Connection, kind: u8) -> Result<Selected, StorageError> {
    let mut e = Encoder::new();
    let bad = || StorageError::Codec("app_sync_keys is malformed".into());
    if kind == READ {
        // key -> (seq, at, held)
        let mut markers: BTreeMap<Vec<u8>, (u64, u64, bool)> = BTreeMap::new();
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
                let held = holds_group(c, &g)?;
                markers.insert(g, (seq.max(0) as u64, at.max(0) as u64, held));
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
                let held = holds_group(c, &g)?;
                g.extend_from_slice(&root);
                markers.insert(g, (seq.max(0) as u64, at.max(0) as u64, held));
            }
        }
        for (key, _, _, value) in entries_of(c, READ)? {
            let (seq, at) = decode_read_value(value.as_deref())?;
            if key.len() != 16 && key.len() != 32 {
                return Err(bad());
            }
            match markers.get_mut(&key) {
                Some(m) => {
                    if seq > m.0 {
                        (m.0, m.1) = (seq, at);
                    }
                }
                // Held only from sync: a relayed marker.
                None => {
                    markers.insert(key, (seq, at, false));
                }
            }
        }
        let candidates = markers
            .iter()
            .map(|(k, (seq, at, held))| Candidate {
                tier: u8::from(!held),
                rank: (*at, 0),
                key: k.clone(),
                // `[bstr 16 (, bstr 16), seq, at]`.
                size: 1 + 17 * (k.len() / 16) + uint_len(*seq) + uint_len(*at),
            })
            .collect();
        let (kept, pruned) = budget(candidates);
        let (groups, threads): (Vec<_>, Vec<_>) = markers
            .iter()
            .filter(|(k, _)| kept.contains(*k))
            .partition(|(k, _)| k.len() == 16);
        e.array(2).array(groups.len());
        for (g, (seq, at, ..)) in &groups {
            e.array(3).bytes(g).uint(*seq).uint(*at);
        }
        e.array(threads.len());
        for (k, (seq, at, ..)) in &threads {
            e.array(4)
                .bytes(&k[..16])
                .bytes(&k[16..])
                .uint(*seq)
                .uint(*at);
        }
        return Ok((Zeroizing::new(e.into_vec()), pruned));
    }
    let rows = entries_of(c, kind)?;
    let own: BTreeSet<Vec<u8>> = {
        let mut stmt = c.prepare("SELECT key FROM app_sync_keys WHERE kind = ?1 AND local = 1")?;
        stmt.query_map([i64::from(kind)], |r| r.get(0))?
            .collect::<Result<_, _>>()?
    };
    let mut candidates = Vec::with_capacity(rows.len());
    for (key, wall, counter, value) in &rows {
        let stamp = uint_len(*wall) + uint_len(*counter);
        let (tier, size) = match kind {
            BLOCKS => {
                let user: [u8; 16] = key.as_slice().try_into().map_err(|_| bad())?;
                // This device's own blocks first, then pinned users, then the others.
                let tier = if own.contains(key) {
                    0
                } else if super::trust::sync_pin(c, &user)?.is_some() {
                    1
                } else {
                    2
                };
                (tier, 1 + str_len(16) + stamp + 9)
            }
            SETTINGS => {
                let k = core::str::from_utf8(key).map_err(|_| bad())?;
                let v = value.as_ref().map_or(1, |v| str_len(v.len()));
                (setting_tier(c, k)?, 1 + str_len(key.len()) + stamp + v)
            }
            _ => {
                let user: [u8; 16] = key.as_slice().try_into().map_err(|_| bad())?;
                let pinned = super::trust::sync_pin(c, &user)?.is_some();
                (u8::from(!pinned), 1 + str_len(16) + str_len(32) + 1 + stamp)
            }
        };
        candidates.push(Candidate {
            tier,
            rank: (*wall, *counter),
            key: key.clone(),
            size,
        });
    }
    let (kept, pruned) = budget(candidates);
    let rows: Vec<_> = rows.iter().filter(|r| kept.contains(&r.0)).collect();
    e.array(rows.len());
    for (key, wall, counter, value) in rows {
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
                let Some(v) = v else {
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
    Ok((Zeroizing::new(e.into_vec()), pruned))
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
///
/// `sent` is what the previous merged copy of this kind lacked (ruling R35); also returned is what
/// this copy lacks, for the next merge.
fn merge_parsed(
    c: &rusqlite::Connection,
    own_user: &[u8; 16],
    parsed: &Parsed,
    now_ms: u64,
    sent: &Lacked,
) -> Result<(Vec<u8>, Lacked), StorageError> {
    let mut changed: BTreeMap<&str, Option<&str>> = BTreeMap::new();
    let mut newest = (0u64, 0u64);
    match parsed {
        Parsed::Read(rows) => {
            for (group, root, seq, at) in rows {
                let key = read_key(group, root.as_ref());
                if *seq <= synced_read(c, &key)? {
                    continue;
                }
                // A read time is never ranked ahead of the reader's own time.
                // `at` is Unix seconds (`last_read_at`), the reader's time milliseconds.
                let at = (*at).min(now_ms / 1000);
                put_entry(c, READ, &key, *seq, at, Some(&read_value(*seq, at)))?;
                // Only a group this device holds gets a local marker; any other marker is kept
                // and relayed (and bounded by the body's budget).
                if !holds_group(c, group)? {
                    continue;
                }
                let (seq, at) = (*seq as i64, at as i64);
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
            let mark = pruned_mark(c, BLOCKS)?;
            for (user, wall, counter, since) in rows {
                if user == own_user {
                    continue;
                }
                let value = block_value(*since);
                let value = value.as_ref().map(|v| v.as_slice());
                let held = entry(c, BLOCKS, user)?;
                // Nothing at or below the pruned watermark comes back for a key not held: it may
                // be an entry this device dropped, and an older relay must not revive it.
                if held.is_none() && below(mark, (*wall, *counter)) {
                    continue;
                }
                if !remote_wins((*wall, *counter, value), held.as_ref()) {
                    continue;
                }
                put_entry(c, BLOCKS, user, *wall, *counter, value)?;
                newest = newest.max((*wall, *counter));
                // A synced block takes effect only for a user this device knows (has pinned); for
                // anyone else it is kept and relayed, and applies when they are pinned (`trust`),
                // so a flood of blocks cannot grow the local block list. An unblock only ever
                // shrinks it and always applies.
                if since.is_none() || super::trust::sync_pin(c, user)?.is_some() {
                    apply_block(c, user, *since)?;
                }
            }
        }
        Parsed::Settings(rows) => {
            let mark = pruned_mark(c, SETTINGS)?;
            for (key, wall, counter, value) in rows {
                if per_device_setting(key) {
                    continue;
                }
                let value_bytes = value.as_deref().map(str::as_bytes);
                let held = entry(c, SETTINGS, key.as_bytes())?;
                if held.is_none() && below(mark, (*wall, *counter)) {
                    continue;
                }
                if !remote_wins((*wall, *counter, value_bytes), held.as_ref()) {
                    continue;
                }
                put_entry(c, SETTINGS, key.as_bytes(), *wall, *counter, value_bytes)?;
                newest = newest.max((*wall, *counter));
                // Only a key this release syncs, and for a mute a channel or community this device
                // knows, is handed to the client; anything else is relayed.
                if setting_tier(c, key)? < 2
                    && held.is_none_or(|(_, _, v)| v.as_deref() != value_bytes)
                {
                    changed.insert(key, value.as_deref());
                }
            }
        }
        Parsed::Verified(rows) => {
            let mark = pruned_mark(c, VERIFIED)?;
            for (user, umk, verified, wall, counter) in rows {
                if user == own_user {
                    continue;
                }
                let held = entry(c, VERIFIED, user)?;
                // A dropped unverify is never upgraded by an older verification.
                if held.is_none() && below(mark, (*wall, *counter)) {
                    continue;
                }
                // Only a strictly newer stamp is taken. At an equal stamp the stored entry stays:
                // the verified direction is not settled by a value order, and an equal stamp
                // from two devices (a saturated counter) must never turn a verification on.
                if held.is_some_and(|(w, n, _)| (*wall, *counter) <= (w, n)) {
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
                    // A key change pending here un-verifies everywhere: a verification of any other
                    // key never crosses it, and the change is asserted again above it. Only a
                    // `verified = 1` is answered, and only ever with a `verified = 0`, so two
                    // devices with different pending keys settle instead of answering each other.
                    // Every unverify, and a verification of the pending key itself (another
                    // device's decision), is kept and relayed; the latter is followed once the
                    // merge is done (`follow_synced_verifications`, ruling R32).
                    Some(key) if *verified && *umk != key => {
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
    let kind = match parsed {
        Parsed::Read(_) => READ,
        Parsed::Blocks(_) => BLOCKS,
        Parsed::Settings(_) => SETTINGS,
        Parsed::Verified(_) => VERIFIED,
    };
    // What this device stores of others' entries stays what its body would carry.
    prune(c, kind)?;
    // Ruling R33: a copy that lacks something this device holds (an entry it has newer, or not at
    // all) left this device's state behind on the instance, as after a rollback that another
    // device climbed over without it: the kind is sent again on the next tick. A copy that holds
    // everything this device would send changes nothing, so the steady state never re-sends.
    //
    // Ruling R35: a copy merged after this device sent what the previous one lacked, and that
    // still lacks nothing beyond it, was written by a device that cannot keep it (over its budget,
    // or below its pruned watermark): sending it again would only answer an answer, every tick.
    // Only an entry the previous copy held, or a newer stamp, is sent again. While the kind is
    // dirty the pending upload carries all of it.
    let lacked = lacking(c, kind, parsed)?;
    if !lacked.is_empty() && !lacked.is_subset(sent) && !dirty(c, kind)? {
        bump_changes(c, kind)?;
    }
    // A key the prune dropped is not handed out: a missing entry is not a cleared setting.
    let mut kept = BTreeMap::new();
    for (key, value) in changed {
        if entry(c, SETTINGS, key.as_bytes())?.is_some() {
            kept.insert(key, value);
        }
    }
    let changed = kept;
    let mut e = Encoder::new();
    e.array(changed.len());
    for (key, value) in changed {
        e.array(2).text(key);
        match value {
            Some(v) => e.text(v),
            None => e.null(),
        };
    }
    Ok((e.into_vec(), lacked))
}

/// The entries of this device's body that a merged copy lacks: each key with its rank.
pub(super) type Lacked = BTreeSet<(Vec<u8>, (u64, u64))>;

/// Whether `kind` has a local change no upload has covered yet.
fn dirty(c: &rusqlite::Connection, kind: u8) -> Result<bool, StorageError> {
    Ok(c.query_row(
        "SELECT EXISTS (SELECT 1 FROM app_sync_dirty WHERE kind = ?1 AND changes > uploaded)",
        [i64::from(kind)],
        |r| r.get(0),
    )?)
}

/// Each key of a parsed body with its rank: a read marker's sequence number, an entry's stamp.
fn ranks(parsed: &Parsed) -> BTreeMap<Vec<u8>, (u64, u64)> {
    match parsed {
        Parsed::Read(rows) => rows
            .iter()
            .map(|(g, r, seq, _)| (read_key(g, r.as_ref()), (*seq, 0)))
            .collect(),
        Parsed::Blocks(rows) => rows
            .iter()
            .map(|(u, w, n, _)| (u.to_vec(), (*w, *n)))
            .collect(),
        Parsed::Settings(rows) => rows
            .iter()
            .map(|(k, w, n, _)| (k.as_bytes().to_vec(), (*w, *n)))
            .collect(),
        Parsed::Verified(rows) => rows
            .iter()
            .map(|(u, _, _, w, n)| (u.to_vec(), (*w, *n)))
            .collect(),
    }
}

/// The entries of the body this device would send for `kind` that the merged copy `parsed` lacks:
/// a key it does not hold, or one it holds at a lower stamp (a read marker: a lower sequence
/// number). An equal stamp never counts, so two devices that hold the same entries never answer
/// each other.
fn lacking(c: &rusqlite::Connection, kind: u8, parsed: &Parsed) -> Result<Lacked, StorageError> {
    let own = build_body(c, kind)?;
    // This device's own body: its stamps are within the absolute caps.
    let own = parse_body(kind, &own, HLC_WALL_MAX)
        .map_err(|_| StorageError::Codec("app_sync_keys is malformed".into()))?;
    let theirs = ranks(parsed);
    Ok(ranks(&own)
        .into_iter()
        .filter(|(key, rank)| theirs.get(key).is_none_or(|t| rank > t))
        .collect())
}

/// Applies a block (`since`) or an unblock (`None`) to this device's block list; a block already
/// in place keeps its first `since`.
fn apply_block(
    c: &rusqlite::Connection,
    user: &[u8; 16],
    since: Option<u64>,
) -> Result<(), StorageError> {
    match since {
        Some(since) => c.execute(
            "INSERT INTO app_blocked_users (user_id, since) VALUES (?1, ?2) \
             ON CONFLICT (user_id) DO NOTHING",
            rusqlite::params![user.as_slice(), since as i64],
        )?,
        None => c.execute(
            "DELETE FROM app_blocked_users WHERE user_id = ?1",
            [user.as_slice()],
        )?,
    };
    Ok(())
}

/// Every live stored block entry, `(user, since)`: the synced part of the effective block list
/// (`app_blocked_effective`).
pub(super) fn synced_live_blocks(
    c: &rusqlite::Connection,
) -> Result<Vec<([u8; 16], u64)>, StorageError> {
    let bad = || StorageError::Codec("app_sync_keys is malformed".into());
    let mut out = Vec::new();
    for (key, _, _, value) in entries_of(c, BLOCKS)? {
        let Some(v) = value else { continue };
        let user: [u8; 16] = key.as_slice().try_into().map_err(|_| bad())?;
        let since: [u8; 8] = v.as_slice().try_into().map_err(|_| bad())?;
        out.push((user, u64::from_be_bytes(since)));
    }
    Ok(out)
}

/// When `user` is pinned, applies the stored synced block entry for them, if any: a block kept
/// while they were unknown takes effect, in the unit that pins them and so before anything they
/// sent is shown.
pub(super) fn apply_stored_block(
    c: &rusqlite::Connection,
    user: &[u8; 16],
) -> Result<(), StorageError> {
    match entry(c, BLOCKS, user)? {
        Some((_, _, None)) => apply_block(c, user, None),
        Some((_, _, Some(v))) if v.len() == 8 => apply_block(
            c,
            user,
            Some(u64::from_be_bytes(
                v.as_slice().try_into().expect("8 bytes"),
            )),
        ),
        Some(_) => Err(StorageError::Codec("app_sync_keys is malformed".into())),
        None => Ok(()),
    }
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
