//! The history archive (Part C wave 3, protocol/06 § Archive and § Restore): this device's writer, and the restore a
//! recovery-key sign-in owes. The core does every check (`dilla_core::client::archive`); this module drives it over the
//! instance's backup routes (kinds 2 and 3, protocol/09 § Backups).
//!
//! **Writer** ([`Writer`]), on the sync engine's fixed tick ([`super::sync::SYNC_TICK`]) and never at any other time:
//!
//! 1. The manifest the instance serves is fetched and opened first, on the first tick and again whenever the index (read
//!    on every fetch of the engine, an op 13 nudge included) names another version, or a write lost a race. A copy whose
//!    writer was revoked (`E_CORE_WRITER_REVOKED`) or that is below this device's floor (`E_CORE_ROLLBACK`) is known but
//!    never merged: this device rewrites its held list over it (a restage). Any other refusal stops the pass: nothing
//!    is ever written over a copy this device could not open.
//! 2. At most one chunk a tick, and only when one is due (ruling R59, protocol/06 § Archive): 1 MiB ([`MAX_PLAIN`]) of
//!    new entries waits (`archive_pending_bytes`), or at this device's daily slot (ruling R63: a fixed second of the UTC
//!    day derived locally from the device id, never sent), the first slot at least [`DAY`] after the first new entry
//!    the writer saw since its previous upload (R62). A slot upload tells the instance only that a new entry came at
//!    some point in the one to two days before it. That time is kept in
//!    the data directory ([`WRITER_FILE`]), so a restart does not reset it. A due chunk: `archive_chunk_build` (at most [`MAX_PLAIN`] of entries),
//!    `PUT /v1/backups/2/{seq}`.
//!
//!    **A new own device** (protocol/06 § Archive): at every tick the writer reads the own device list the core
//!    accepted ([`Writer::note_own_list`]). An unrevoked device other than this one, added within
//!    [`NEW_DEVICE_WINDOW`] by the instance's clock and not before this device, that it has not answered yet, is
//!    answered: kept first in the store's encrypted settings ([`ANSWERED_KEY`]), so a restart or a replayed list never
//!    answers it again, then the new
//!    entries go up one chunk a tick, at most [`DRAIN`] chunks, ending at the first tick with nothing new (with nothing
//!    new at all, nothing goes up). Then the 1 MiB and slot rules apply again. The list is accepted on a ready, on op 13
//!    kind 1 and when a trust pass caches a newer own list than the accepted one (`Upkeep::own_list_changed`).
//! 3. The manifest with the chunk added (the held list, every other device's entries as held), sealed at the served
//!    version + 1 and written under compare-and-swap. On a `409` the newer copy is fetched and opened, then the list is
//!    sealed again over it, at most [`ROUNDS`] times a tick. Only once the instance accepted a manifest listing the chunk
//!    is `archive_chunk_uploaded` called (ruling R46). After a rollback of the instance the device keeps writing at the
//!    served version + 1 ([`CLIMB`] writes a tick) until a write lands above its floor; only then is the chunk confirmed.
//! 4. A manifest a revocation staged (`device_list_revoke`, or an earlier pass that did not finish) is uploaded the same
//!    way, restaged over the served version when it is not that version + 1. Sealing a chunk over a copy this device
//!    cannot take is restaged first, so the core's bound applies (one rollback episode past the held version).
//!
//! A chunk or manifest PUT answered `507 E_STORAGE_FULL` (ruling R60) records the instance's `[used, quota]` and works
//! out how many of this device's oldest listed chunks must go for `used - dropped + this upload <= quota` (sizes from
//! the backup index, and this device's orphaned chunks deleted and counted first). They are dropped from the manifest
//! in one write (a smaller manifest, which the quota never refuses), then deleted, and the refused upload is tried once
//! more on the next tick. A second `507` before an upload lands, or not enough of this device's own chunks to make
//! room, stops the writer until the next start: the history is never wiped one tick at a time.
//!
//! A core refusal that would repeat every tick stops the writer until the next start, reported once: a message too
//! large for any chunk bucket and a restage past one rollback episode (`E_CORE_LIMIT`), a seal with no manifest held
//! (`E_CORE_STATE`), and a rollback deeper than [`MAX_ROLLBACK`].
//!
//! After a crash between a chunk's PUT and its manifest, the next start finds the core's pending chunk: one the held
//! manifest lists is confirmed; one the instance stores is read back and listed; any other is built again (its rows may
//! then go twice, which a restore merges). **Orphans**: at every start, and after any delete that failed, the backup
//! index is read and this device's stored chunks that neither the held manifest lists nor the writer still has in
//! hand are deleted (a crash's chunk, a drop whose delete failed); a delete that fails is tried on the next tick.
//!
//! **Restore** ([`run_restore`]), owed after a recovery-key sign-in ([`mark_restore_owed`]: a marker kept in the encrypted
//! store, so a restore cut short by a quit runs again at the next start; an older version's marker file is moved into
//! the store at the start, [`migrate_marker_file`]), started by the first ready pass of a device
//! that holds K_backup: the manifest is fetched and opened, every chunk it lists downloaded newest first and handed to
//! `archive_import`, and [`RestoreState`] published as it goes (`Running` only once the list's length is known). Live
//! sync runs beside it. A chunk that is missing, or that the core reports as a gap, is listed in
//! [`RestoreState::Done`]; nothing of it is stored. A chunk the core refuses as input (a newer manifest dropped it) is
//! skipped, not a gap. A restore fails closed: a served manifest this device cannot take (its writer was revoked, or it
//! is below the floor), a network failure or a core failure ends the attempt with `Idle` published and the marker
//! kept, never `Done`; the attempt is made again after [`RESTORE_RETRY`] or a group change, and at the next ready
//! (imports are idempotent).
//!
//! **Chunks for groups this device does not hold yet** (`unheld_group > 0`): a new device holds none of the account's
//! groups until it joins them (a Welcome, or opening the channel), so most of a restore's entries are unheld at first.
//! Such a chunk is kept (its device, `chunk_seq` and `blob_id`, never its bytes) in a pending list, kept in the store's
//! marker, so it survives a restart. While the list is not empty, every group change the engine reports nudges the
//! restore; it reads this device's groups and, when one appeared since its last import, downloads the pending chunks
//! again and imports them (the core takes what it now holds and skips what it took already). A chunk leaves the list
//! once an import finds no unheld entry in it; the marker goes with the last. A chunk whose groups this device never
//! joins stays pending, and costs nothing until a group appears.
//!
//! **Joining for waiting entries** (protocol/06 § Restore): each import result names the channels its unheld entries
//! wait in (`waiting`). After each round of imports, and at each wake while some wait, the join pass
//! ([`super::restore_join`]) joins those channels that this device holds no group for, through the group the instance
//! already names (never registering one), capped; a join is a group change, so the next round imports their chunks.
//!
//! **Following the manifest** (protocol/06 § Restore, step 4): a device that restored keeps following the manifest for
//! [`FOLLOW`] after its sign-in (the marker keeps `follow_until`), since another device lists its new entries only at its
//! next upload. The writer opens each newer manifest the instance serves at its tick after the index says it moved (op
//! 13 kind 3), so the restore reads the held list, with no request of its own, at every group change and after each
//! [`RESTORE_RETRY`], and imports the chunks it has not tried yet, newest first, except its own uploads. The marker keeps the chunks tried
//! beside those still pending: a chunk that waits for a group, or failed for now, is pending and tried again, never
//! tried. A restart tries the pending ones once. An older version's marker (empty, or the waiting chunks alone) owes the
//! whole archive again, which the core imports without repeats, and follows nothing. The window over and nothing
//! pending, the marker goes.
//!
//! **Edits without a message** ([`settle_edits`]): a chunk can hold an edit whose message is in no chunk, or in one that
//! cannot be read. It is stored, since the message may come with a later chunk, and removed once every listed chunk was
//! tried and none waits for a group; on a device that owes no restore, at a ready. The core knows whether a pass is owed.
//!
//! Nothing here logs a key, a chunk's or a manifest's bytes, a message, a name or an id: only counts, versions, sizes
//! and codes.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tokio::sync::{mpsc, watch};

use crate::gateway::frames::Value;
use crate::http::routes::{self as r, NoBody, Raw};
use crate::state::DeviceId;
use crate::state::restore::{ArchiveReport, ArchiveUsage, RestoreState};
use crate::sync::api::{ApiError, CoreHandle, try_core};
use crate::sync::value::{self, at_least, uint};
use dilla_core::client::ClientError;

use super::Ongoing;
use super::backups::{IndexRow, Live, Versioned};
use super::restore_join::JoinPass;

/// The most entries one chunk takes (plaintext bytes; the core pads to the 64 KiB, 256 KiB or 1 MiB bucket).
pub const MAX_PLAIN: usize = 1024 * 1024;
/// Compare-and-swap rounds the manifest gets per tick.
pub const ROUNDS: usize = 3;
/// Writes per tick to climb back above this device's floor after a rollback of the instance.
pub const CLIMB: usize = 32;
/// The deepest rollback (versions between the served manifest and this device's floor) this device climbs over.
pub const MAX_ROLLBACK: u64 = 1024;
/// The archive manifest's backup kind.
pub const MANIFEST: u8 = 3;
/// The archive chunks' backup kind.
pub const CHUNK: u8 = 2;
/// Where an older version kept the marker of an owed restore, in plaintext in the instance's data directory: moved
/// into the store at the client's start ([`migrate_marker_file`]), then deleted. The marker lives in the encrypted
/// store now (`archive_restore_marker`).
pub const RESTORE_MARKER: &str = "archive-restore";
/// When the writer first saw a new entry after its previous upload, in Unix seconds as decimal text, in the instance's
/// data directory (rulings R59 and R62); absent while nothing new waits.
pub const WRITER_FILE: &str = "archive-writer";
/// The store's setting (inside the encrypted store) that keeps the own devices this writer answered with an early
/// upload (protocol/06 § Archive, "A new own device"), so a restart or a replayed list never answers one again:
/// `2:`, the cutoff in decimal, `:`, and their ids in hex. The cutoff only ever rises: it is the highest "instance time
/// less the window" this writer answered at, and no device added at or before it is ever answered, so an instance that
/// sets its clock back cannot make a device the set no longer keeps look new. A value that does not read so answers
/// nothing.
pub const ANSWERED_KEY: &str = "archive.answered_devices";
/// The most answered ids kept: the newest by `added_at`, of those added after the cutoff (the value's size bound).
pub const ANSWERED_MAX: usize = 30;
/// An own device added longer ago than this, by the instance's clock, is not answered (protocol/06 § Archive).
pub const NEW_DEVICE_WINDOW: u64 = 2 * DAY;
/// The most chunks an answer to a new own device drains, one a tick, before the 1 MiB and daily-slot rules apply again.
pub const DRAIN: u8 = 8;
/// A chunk is due once this long passed since the last (ruling R59, protocol/06 § Archive).
pub const DAY: u64 = 24 * 60 * 60;
/// How long a device that restored keeps following the manifest after its sign-in (protocol/06 § Restore, step 4).
pub const FOLLOW: u64 = 72 * 60 * 60;
/// A restore attempt that failed is made again after this long (one sync tick), or at a group change or a ready.
pub const RESTORE_RETRY: std::time::Duration = super::sync::SYNC_TICK;

const E_CORE_LIMIT: &str = "E_CORE_LIMIT";
const E_CORE_STATE: &str = "E_CORE_STATE";
const E_CORE_INPUT: &str = "E_CORE_INPUT";
const E_CORE_ROLLBACK: &str = "E_CORE_ROLLBACK";
const E_CORE_WRITER_REVOKED: &str = "E_CORE_WRITER_REVOKED";
const E_STORAGE_FULL: &str = "E_STORAGE_FULL";
/// The instance answered a write with another version than the one sealed.
const E_ARCHIVE_VERSION: &str = "E_ARCHIVE_VERSION";

/// The instance's archive routes (protocol/09 § Backups, kinds 2 and 3).
#[async_trait::async_trait]
pub trait ArchivePort: Send + Sync {
    /// `GET /v1/backups/3/0`: the stored manifest and its version, `None` on 404.
    async fn manifest(&self) -> Result<Option<Versioned>, ApiError>;
    /// `PUT /v1/backups/3/0` with `If-Match: "<expected>"` (`If-None-Match: *` for `None`): the version stored. A 409,
    /// a 429 and a 507 reach the caller at once.
    async fn put_manifest(&self, object: &[u8], expected: Option<u64>) -> Result<u64, ApiError>;
    /// `PUT /v1/backups/2/{chunk_seq}`: this device's chunk.
    async fn put_chunk(&self, chunk_seq: u64, object: &[u8]) -> Result<(), ApiError>;
    /// `GET /v1/backups/2/{chunk_seq}?device=`: any device's chunk of the account, `None` on 404.
    async fn get_chunk(
        &self,
        device: &[u8; 16],
        chunk_seq: u64,
    ) -> Result<Option<Vec<u8>>, ApiError>;
    /// `DELETE /v1/backups/2/{chunk_seq}?device=` (a 404: gone already).
    async fn delete_chunk(&self, device: &[u8; 16], chunk_seq: u64) -> Result<(), ApiError>;
    /// `GET /v1/backups/index`, read to its end: every stored chunk with its writer and size.
    async fn index(&self) -> Result<Vec<IndexRow>, ApiError>;
    /// This device: the writer of its own chunks, which a restore that follows the manifest never downloads.
    fn device(&self) -> [u8; 16];
    /// Unix seconds by the instance's clock, if known (else the writer's own clock is taken).
    fn instance_now_s(&self) -> Option<u64> {
        None
    }
}

fn decode_err(e: value::DecodeError) -> ApiError {
    ApiError::local(0, "E_DECODE", e.0)
}

#[async_trait::async_trait]
impl ArchivePort for Live {
    fn device(&self) -> [u8; 16] {
        self.device
    }

    fn instance_now_s(&self) -> Option<u64> {
        Some(self.api.server_now_s())
    }

    async fn manifest(&self) -> Result<Option<Versioned>, ApiError> {
        let reply = self
            .api
            .http_call::<r::GetArchiveManifest>(&[], NoBody, true)
            .await?;
        if reply.status == 404 {
            return Ok(None);
        }
        let v = value::decode(&reply.body).map_err(decode_err)?;
        let a = at_least(&v, 3).map_err(decode_err)?;
        Ok(Some(Versioned {
            object: value::bytes(&a[0]).map_err(decode_err)?,
            version: uint(&a[2]).map_err(decode_err)?,
        }))
    }

    async fn put_manifest(&self, object: &[u8], expected: Option<u64>) -> Result<u64, ApiError> {
        let body = Value::Array(vec![Value::Bytes(object.to_vec())]).encode();
        let precondition = match expected {
            Some(v) => ("If-Match", format!("\"{v}\"")),
            None => ("If-None-Match", "*".to_owned()),
        };
        let Raw(reply) = self
            .api
            .http_call_with_headers::<r::PutArchiveManifest>(&[], Raw(body), true, &[precondition])
            .await?;
        // `[blob_id, size, version]`.
        let v = value::decode(&reply).map_err(decode_err)?;
        let a = at_least(&v, 3).map_err(decode_err)?;
        uint(&a[2]).map_err(decode_err)
    }

    async fn put_chunk(&self, chunk_seq: u64, object: &[u8]) -> Result<(), ApiError> {
        let body = Value::Array(vec![Value::Bytes(object.to_vec())]).encode();
        // No header, but the call that hands a 429 back at once: the tick waits, never a retry loop here.
        self.api
            .http_call_with_headers::<r::PutArchiveChunk>(
                &[&chunk_seq.to_string()],
                Raw(body),
                true,
                &[],
            )
            .await
    }

    async fn get_chunk(
        &self,
        device: &[u8; 16],
        chunk_seq: u64,
    ) -> Result<Option<Vec<u8>>, ApiError> {
        let reply = self
            .api
            .http_call::<r::GetArchiveChunk>(
                &[&chunk_seq.to_string(), &crate::state::hex(device)],
                NoBody,
                true,
            )
            .await?;
        if reply.status == 404 {
            return Ok(None);
        }
        let v = value::decode(&reply.body).map_err(decode_err)?;
        let a = at_least(&v, 3).map_err(decode_err)?;
        Ok(Some(value::bytes(&a[0]).map_err(decode_err)?))
    }

    async fn delete_chunk(&self, device: &[u8; 16], chunk_seq: u64) -> Result<(), ApiError> {
        self.api
            .http_call::<r::DeleteArchiveChunk>(
                &[&chunk_seq.to_string(), &crate::state::hex(device)],
                NoBody,
                true,
            )
            .await
    }

    async fn index(&self) -> Result<Vec<IndexRow>, ApiError> {
        super::backups::BackupPort::index(self).await
    }
}

/// `[device_id, chunk_seq, blob_id]` of a manifest.
pub type ChunkRef = ([u8; 16], u64, [u8; 32]);

/// A manifest's chunk list `[[device_id, chunk_seq, blob_id]…]`.
pub fn decode_chunks(v: &Value) -> Result<Vec<ChunkRef>, value::DecodeError> {
    v.as_array()
        .ok_or(value::DecodeError("chunk list"))?
        .iter()
        .map(|c| {
            let a = at_least(c, 3)?;
            Ok((value::bin16(&a[0])?, uint(&a[1])?, value::bin32(&a[2])?))
        })
        .collect()
}

/// The chunk list, ascending by `(device_id, chunk_seq)` with no repeats, as the core takes it.
pub fn encode_chunks(list: &[ChunkRef]) -> Vec<u8> {
    let mut sorted = list.to_vec();
    sorted.sort_by_key(|a| (a.0, a.1));
    sorted.dedup_by(|a, b| (a.0, a.1) == (b.0, b.1));
    chunks_value(&sorted).encode()
}

fn sha256(b: &[u8]) -> [u8; 32] {
    dilla_core::identity::sha256(b)
}

fn api_code(e: &ApiError) -> String {
    if e.code.is_empty() {
        "E_HTTP".to_owned()
    } else {
        e.code.clone()
    }
}

/// A core call: its code on a refusal, `E_CORE_POISONED` when the core cannot be used.
async fn core<T: Send + 'static>(
    core: &CoreHandle,
    f: impl FnOnce(&mut dilla_core::client::ClientCore) -> Result<T, dilla_core::client::ClientError>
    + Send
    + 'static,
) -> Result<T, String> {
    match try_core(core, f).await {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => Err(e.code.to_owned()),
        Err(_) => Err("E_CORE_POISONED".to_owned()),
    }
}

fn core_decode(e: value::DecodeError) -> String {
    format!("E_CORE_DECODE: {}", e.0)
}

/// The held manifest, `(floor, chunks)`.
async fn held(c: &CoreHandle) -> Result<Option<(u64, Vec<ChunkRef>)>, String> {
    let Some(raw) = core(c, |c| c.archive_manifest_held()).await? else {
        return Ok(None);
    };
    let v = value::decode(&raw).map_err(core_decode)?;
    let a = at_least(&v, 2).map_err(core_decode)?;
    Ok(Some((
        uint(&a[0]).map_err(core_decode)?,
        decode_chunks(&a[1]).map_err(core_decode)?,
    )))
}

/// `[version, stored]` (a staged or restaged manifest).
fn version_and_bytes(raw: &[u8]) -> Result<(u64, Vec<u8>), String> {
    let v = value::decode(raw).map_err(core_decode)?;
    let a = at_least(&v, 2).map_err(core_decode)?;
    Ok((
        uint(&a[0]).map_err(core_decode)?,
        value::bytes(&a[1]).map_err(core_decode)?,
    ))
}

/// Opens the served manifest: `Ok(Some(version))` taken (or the one held), `Ok(None)` none stored, and with the second
/// element the code of a copy this device cannot take and must write over (its writer was revoked, or it is below
/// this device's floor).
async fn open_served(
    c: &CoreHandle,
    port: &dyn ArchivePort,
) -> Result<(Option<u64>, Option<String>), String> {
    let Some(served) = port.manifest().await.map_err(|e| api_code(&e))? else {
        return Ok((None, None));
    };
    let version = served.version;
    let object = served.object;
    match core(c, move |c| c.archive_manifest_open(&object, version)).await {
        Ok(_) => Ok((Some(version), None)),
        Err(code) if code == E_CORE_WRITER_REVOKED || code == E_CORE_ROLLBACK => {
            log::info!("archive: manifest v{version} is not taken ({code})");
            Ok((Some(version), Some(code)))
        }
        Err(code) => {
            log::warn!("archive: manifest v{version} refused ({code})");
            Err(code)
        }
    }
}

/// Fetches and opens the instance's manifest (before this device revokes another, so the rewrite the revocation stages
/// carries the newest list). Best effort: a failure changes nothing, and the revocation goes on.
pub(crate) async fn open_before_revoke(c: &CoreHandle, port: &dyn ArchivePort) {
    let held = matches!(try_core(c, |c| c.k_backup_held()).await, Ok(Ok(true)));
    if held && let Err(code) = open_served(c, port).await {
        log::warn!("archive: the manifest was not opened before the revocation ({code})");
    }
}

/// A chunk this device built: its `chunk_seq`, its bytes and their SHA-256 (its `blob_id`), and whether the instance
/// stores it.
struct Built {
    seq: u64,
    stored: Vec<u8>,
    blob: [u8; 32],
    put: bool,
}

pub use super::backups::{OwnEntry, decode_own_entries};

/// This device's archive writer, run by the sync engine on its tick ([`Writer::tick`]).
pub struct Writer {
    core: CoreHandle,
    port: Arc<dyn ArchivePort>,
    device: [u8; 16],
    report: watch::Sender<ArchiveReport>,
    /// The served manifest's version, as this device last read or wrote it (`None`: none stored).
    served: Option<u64>,
    /// `served` was read at least once and nothing since says it moved.
    fresh: bool,
    /// The served copy must be written over (a revoked writer's, or below this device's floor).
    rewrite: bool,
    /// The core's pending chunk was looked at (once a start).
    recovered: bool,
    chunk: Option<Built>,
    /// Archiving stopped until the next start, with this code.
    stopped: Option<String>,
    cadence: Arc<Cadence>,
    /// Where [`Writer::since`] is kept ([`WRITER_FILE`]); `None` keeps it in memory only.
    since_path: Option<PathBuf>,
    /// When the first new entry after the previous upload was seen (Unix seconds); `None` until one is.
    since: Option<u64>,
    /// The orphan sweep is owed (at the start, and after a delete that failed).
    sweep: bool,
    /// This device's chunks were dropped for a `507` since its last upload landed: another `507` stops it.
    quota_dropped: bool,
    /// This device's daily slot, seconds into the UTC day ([`daily_slot`]): the only time the day trigger fires.
    slot: u64,
    /// The own devices answered already with an early upload, as the store keeps them ([`ANSWERED_KEY`]); `None` until
    /// read (at the first list noted).
    added: Option<BTreeSet<[u8; 16]>>,
    /// The kept cutoff ([`ANSWERED_KEY`]): a device added at or before it is never answered.
    cutoff: u64,
    /// The kept set could not be read: nothing is answered until the next start.
    added_unread: bool,
    /// Chunks an answer to a new own device may still drain, one a tick, while new entries wait ([`DRAIN`]).
    drain: u8,
}

/// Ruling R63: this device's daily slot, a fixed second of the UTC day derived locally from its device id (a hash, mod
/// a day). Never sent: the instance sees only that chunks of the day trigger go up at one second of the day.
pub fn daily_slot(device: &[u8; 16]) -> u64 {
    let mut input = b"dilla archive slot".to_vec();
    input.extend_from_slice(device);
    let h = sha256(&input);
    u64::from_be_bytes(h[..8].try_into().unwrap_or([0; 8])) % DAY
}

/// The first second at or after `t` that is `slot` seconds into a UTC day.
fn slot_at_or_after(t: u64, slot: u64) -> u64 {
    let candidate = t - t % DAY + slot;
    if candidate >= t {
        candidate
    } else {
        candidate + DAY
    }
}

/// The writer's clock and, under feature `testing`, its hooks: a skew a test adds to the wall clock, and a flush that
/// makes every tick with a new entry due.
#[derive(Debug, Default)]
pub struct Cadence {
    skew: std::sync::atomic::AtomicU64,
    flush: std::sync::atomic::AtomicBool,
    /// A test's fixed clock (Unix seconds); 0: the wall clock.
    fixed: std::sync::atomic::AtomicU64,
}

impl Cadence {
    /// Unix seconds: a test's fixed clock, else the wall clock with the test skew.
    pub fn now(&self) -> u64 {
        let fixed = self.fixed.load(std::sync::atomic::Ordering::Relaxed);
        if fixed != 0 {
            return fixed;
        }
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs())
            .saturating_add(self.skew.load(std::sync::atomic::Ordering::Relaxed))
    }

    /// Tests: the writer's clock reads `secs` from now on.
    #[cfg(test)]
    pub fn set_now(&self, secs: u64) {
        self.fixed.store(secs, std::sync::atomic::Ordering::Relaxed);
    }

    /// Tests: the writer's clock runs `secs` further ahead.
    #[cfg(any(test, feature = "testing"))]
    pub fn skip(&self, secs: u64) {
        self.skew
            .fetch_add(secs, std::sync::atomic::Ordering::Relaxed);
    }

    /// Tests: every tick with a new entry uploads a chunk (on) or follows the cadence (off, the default).
    #[cfg(any(test, feature = "testing"))]
    pub fn set_flush(&self, on: bool) {
        self.flush.store(on, std::sync::atomic::Ordering::Relaxed);
    }

    fn flush(&self) -> bool {
        self.flush.load(std::sync::atomic::Ordering::Relaxed)
    }
}

fn read_since(path: &Path) -> Option<u64> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

fn write_since(path: &Path, secs: u64) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, secs.to_string())?;
    std::fs::rename(&tmp, path)
}

/// [`ANSWERED_KEY`]'s value for `cutoff` and `ids`.
fn encode_answered(cutoff: u64, ids: &BTreeSet<[u8; 16]>) -> String {
    let mut v = format!("2:{cutoff}:");
    for id in ids {
        v.push_str(&crate::state::hex(id));
    }
    v
}

/// [`ANSWERED_KEY`]'s value read back, as `(cutoff, ids)`: `Err` for anything but `2:`, a decimal cutoff, `:` and whole
/// lower-case hex ids (or a development build's `1:` and ids, read with a cutoff of 0).
fn decode_answered(v: &str) -> Result<(u64, BTreeSet<[u8; 16]>), ()> {
    let (cutoff, hex) = if let Some(rest) = v.strip_prefix("2:") {
        let (cutoff, hex) = rest.split_once(':').ok_or(())?;
        if cutoff.is_empty() || !cutoff.bytes().all(|b| b.is_ascii_digit()) {
            return Err(());
        }
        (cutoff.parse().map_err(|_| ())?, hex)
    } else {
        (0, v.strip_prefix("1:").ok_or(())?)
    };
    if hex.len() % 32 != 0 || !hex.is_ascii() {
        return Err(());
    }
    let ids = (0..hex.len() / 32)
        .map(|i| crate::features::server_admin::unhex_id(&hex[i * 32..(i + 1) * 32]).ok_or(()))
        .collect::<Result<_, ()>>()?;
    Ok((cutoff, ids))
}

/// The store's value of `key` among its settings (`[[key, value]…]`), if any.
fn setting_of(raw: &[u8], key: &str) -> Result<Option<String>, value::DecodeError> {
    let v = value::decode(raw)?;
    let rows = v.as_array().ok_or(value::DecodeError("settings"))?;
    for row in rows {
        let kv = at_least(row, 2)?;
        if matches!(&kv[0], Value::Text(k) if k == key) {
            return match &kv[1] {
                Value::Text(v) => Ok(Some(v.clone())),
                _ => Err(value::DecodeError("a setting's value")),
            };
        }
    }
    Ok(None)
}

/// A core refusal that every later pass would meet again: the writer stops until the next start (reported once).
fn repeats(code: &str) -> bool {
    code == E_CORE_LIMIT || code == E_CORE_STATE
}

impl Writer {
    pub fn new(
        core: CoreHandle,
        port: Arc<dyn ArchivePort>,
        device: [u8; 16],
        report: watch::Sender<ArchiveReport>,
        cadence: Arc<Cadence>,
        data_dir: Option<&Path>,
    ) -> Self {
        let since_path = data_dir.map(|d| d.join(WRITER_FILE));
        let since = since_path.as_deref().and_then(read_since);
        Self {
            core,
            port,
            device,
            report,
            served: None,
            fresh: false,
            rewrite: false,
            recovered: false,
            chunk: None,
            stopped: None,
            cadence,
            since_path,
            since,
            sweep: true,
            quota_dropped: false,
            slot: daily_slot(&device),
            added: None,
            cutoff: 0,
            added_unread: false,
            drain: 0,
        }
    }

    /// The answered set, read from the store once a start. A value that does not read answers nothing until the next
    /// start.
    async fn load_added(&mut self) {
        if self.added.is_some() {
            return;
        }
        let kept = core(&self.core, |c| c.settings())
            .await
            .and_then(|raw| setting_of(&raw, ANSWERED_KEY).map_err(core_decode));
        let set = match kept {
            Ok(Some(v)) => decode_answered(&v),
            Ok(None) => Ok((0, BTreeSet::new())),
            Err(_) => Err(()),
        };
        if set.is_err() {
            log::warn!(
                "archive: the answered own devices were not read; none is answered until the next start"
            );
        }
        self.added_unread = set.is_err();
        let (cutoff, ids) = set.unwrap_or_default();
        self.cutoff = cutoff;
        self.added = Some(ids);
    }

    /// protocol/06 § Archive, "A new own device": `list` is the own device list this device accepted. Each unrevoked
    /// device other than this one, added (by the instance's clock) within [`NEW_DEVICE_WINDOW`], not before this
    /// device was, and not answered before, is answered: the next ticks drain the new entries, at most [`DRAIN`]
    /// chunks, and with none nothing goes up. It is kept as answered first, in the store ([`ANSWERED_KEY`]); when that
    /// fails, or the kept set could not be read, nothing is answered.
    pub async fn note_own_list(&mut self, list: &[OwnEntry]) {
        let Some(me) = list.iter().find(|e| e.device == self.device && !e.revoked) else {
            return;
        };
        let now = self
            .port
            .instance_now_s()
            .unwrap_or_else(|| self.cadence.now());
        let within = |e: &OwnEntry| {
            e.added_at >= me.added_at && now.saturating_sub(e.added_at) <= NEW_DEVICE_WINDOW
        };
        let candidates: Vec<&OwnEntry> = list
            .iter()
            .filter(|e| e.device != self.device && !e.revoked && within(e))
            .collect();
        if candidates.is_empty() {
            return;
        }
        self.load_added().await;
        if self.added_unread {
            return;
        }
        // The cutoff only rises: the kept one, or this moment less the window, whichever is later. A device added at or
        // before it is never answered, whatever the instance's clock says now.
        let floor = self.cutoff.max(now.saturating_sub(NEW_DEVICE_WINDOW));
        let added = self.added.get_or_insert_default();
        let new: Vec<[u8; 16]> = candidates
            .iter()
            .filter(|e| e.added_at > floor && !added.contains(&e.device))
            .map(|e| e.device)
            .collect();
        if new.is_empty() {
            return;
        }
        // Kept: the answered ids and the new ones, of the devices added after the cutoff (one at or before it is never
        // answered again anyway), the newest first.
        let mut keep: Vec<&OwnEntry> = list
            .iter()
            .filter(|e| {
                e.added_at > floor && (added.contains(&e.device) || new.contains(&e.device))
            })
            .collect();
        if keep.len() > ANSWERED_MAX {
            // More new devices in two days than the value holds: none is answered rather than one twice.
            log::warn!("archive: too many own devices added at once; no early upload");
            return;
        }
        keep.sort_by(|a, b| b.added_at.cmp(&a.added_at).then(a.device.cmp(&b.device)));
        let next: BTreeSet<[u8; 16]> = keep.iter().map(|e| e.device).collect();
        let v = encode_answered(floor, &next);
        if let Err(code) = core(&self.core, move |c| c.setting_put(ANSWERED_KEY, &v)).await {
            log::warn!("archive: the answered own devices were not kept ({code}); no early upload");
            return;
        }
        self.added = Some(next);
        self.cutoff = floor;
        // No count and no id: only that an answer is under way.
        log::debug!("archive: an own device was added; the new entries go up early");
        self.drain = DRAIN;
    }

    /// The own device list the core accepted, for [`Writer::note_own_list`]: read at every tick, so an answer goes at the
    /// first tick after a list that adds a device was accepted (a ready, op 13 kind 1, a trust pass, the Devices page).
    async fn note_accepted_list(&mut self) {
        let list = core(&self.core, |c| c.own_device_list())
            .await
            .and_then(|raw| {
                decode_own_entries(&raw)
                    .map(|(_, entries)| entries)
                    .map_err(core_decode)
            });
        match list {
            Ok(list) => self.note_own_list(&list).await,
            Err(code) => log::debug!("archive: the own device list was not read ({code})"),
        }
    }

    fn stop(&mut self, code: &str) {
        log::warn!("archive: stopped until the next start ({code})");
        self.stopped = Some(code.to_owned());
    }

    fn note_since(&mut self, secs: Option<u64>) {
        self.since = secs;
        let Some(path) = &self.since_path else {
            return;
        };
        let kept = match secs {
            Some(secs) => write_since(path, secs),
            None => match std::fs::remove_file(path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            },
        };
        if let Err(e) = kept {
            log::warn!("archive: the writer's time was not kept ({})", e.kind());
        }
    }

    /// Rulings R59, R62 and R63: a chunk is due once [`MAX_PLAIN`] of new entries waits, or at this device's daily
    /// slot ([`daily_slot`]), the first that comes at least [`DAY`] after the first new entry this writer saw since its
    /// previous upload.
    async fn due(&mut self) -> Result<bool, String> {
        let pending = core(&self.core, |c| c.archive_pending_bytes()).await?;
        if pending == 0 {
            // An answer to a new own device ends with the new entries (protocol/06 § Archive).
            self.drain = 0;
            return Ok(false);
        }
        let now = self.cadence.now();
        let since = match self.since {
            Some(s) => s,
            None => {
                self.note_since(Some(now));
                now
            }
        };
        // R63: the day trigger fires only at this device's slot, the first at least a day after the first new entry.
        Ok(self.cadence.flush()
            || self.drain > 0
            || pending >= MAX_PLAIN as u64
            || now >= slot_at_or_after(since.saturating_add(DAY), self.slot))
    }

    /// This device's stored chunks that the held manifest does not list and the writer does not have in hand, from
    /// `index`, deleted: answers the bytes freed. A delete that fails leaves the sweep owed.
    async fn sweep_orphans(&mut self, index: &[IndexRow]) -> Result<u64, String> {
        let listed: BTreeSet<u64> = held(&self.core)
            .await?
            .map(|(_, l)| {
                l.into_iter()
                    .filter(|c| c.0 == self.device)
                    .map(|c| c.1)
                    .collect()
            })
            .unwrap_or_default();
        let pending = core(&self.core, |c| c.archive_chunk_pending()).await?;
        let in_hand = self.chunk.as_ref().map(|b| b.seq);
        let orphans: Vec<IndexRow> = index
            .iter()
            .filter(|r| {
                r.kind == CHUNK
                    && r.device == self.device
                    && !listed.contains(&r.chunk_seq)
                    && Some(r.chunk_seq) != pending
                    && Some(r.chunk_seq) != in_hand
            })
            .copied()
            .collect();
        let (mut freed, mut failed, mut swept) = (0, false, 0);
        for row in orphans {
            match self.port.delete_chunk(&self.device, row.chunk_seq).await {
                Ok(()) => {
                    freed += row.size;
                    swept += 1;
                }
                Err(e) => {
                    log::warn!(
                        "archive: an orphaned chunk was not deleted ({})",
                        api_code(&e)
                    );
                    failed = true;
                }
            }
        }
        if swept > 0 {
            log::info!("archive: {swept} orphaned chunks deleted");
            self.report.send_modify(|r| r.swept += swept);
        }
        self.sweep = failed;
        Ok(freed)
    }

    /// The engine read the index: a manifest version other than the one known here is fetched and opened at the next
    /// tick, and the archive's size (every stored chunk and the manifest) is this account's usage.
    pub fn note_index(&mut self, rows: &[IndexRow]) {
        let version = rows.iter().find(|r| r.kind == MANIFEST).map(|r| r.version);
        if version != self.served {
            self.fresh = false;
        }
        let used: u64 = rows
            .iter()
            .filter(|r| r.kind == CHUNK || r.kind == MANIFEST)
            .map(|r| r.size)
            .sum();
        self.report.send_if_modified(|r| {
            let quota = r.usage.and_then(|u| u.quota);
            let next = Some(ArchiveUsage { used, quota });
            let changed = r.usage != next;
            r.usage = next;
            changed
        });
    }

    /// One pass: at most one chunk uploaded and listed, or a staged manifest uploaded. Only the tick calls it.
    pub async fn tick(&mut self) {
        let outcome = if self.stopped.is_some() {
            Ok(())
        } else {
            self.pass().await
        };
        if let Err(code) = &outcome {
            log::warn!("archive: the pass did not finish ({code})");
        }
        let stopped = self.stopped.clone();
        self.report.send_modify(|r| {
            r.passes += 1;
            r.failed = outcome.err();
            r.stopped = stopped;
        });
    }

    async fn refresh(&mut self) -> Result<(), String> {
        let (served, refused) = open_served(&self.core, self.port.as_ref()).await?;
        self.served = served;
        self.rewrite = refused.is_some();
        self.fresh = true;
        Ok(())
    }

    async fn pass(&mut self) -> Result<(), String> {
        if !self.fresh {
            self.refresh().await?;
        }
        if !self.recovered {
            self.recover().await?;
            self.recovered = true;
        }
        if self.sweep {
            let index = self.port.index().await.map_err(|e| api_code(&e))?;
            self.sweep_orphans(&index).await?;
        }
        self.note_accepted_list().await;
        if self.chunk.is_none() && self.due().await? {
            match core(&self.core, |c| c.archive_chunk_build(MAX_PLAIN)).await {
                Ok(None) => {}
                Ok(Some(raw)) => {
                    let (seq, stored) = version_and_bytes(&raw)?;
                    let blob = sha256(&stored);
                    self.chunk = Some(Built {
                        seq,
                        stored,
                        blob,
                        put: false,
                    });
                }
                Err(code) if code == E_CORE_LIMIT => {
                    // Once: the writer stops here until the next start, never building the same row again.
                    self.stop(&code);
                    return Ok(());
                }
                Err(code) => return Err(code),
            }
        }
        if let Some(b) = self.chunk.as_mut().filter(|b| !b.put) {
            match self.port.put_chunk(b.seq, &b.stored).await {
                Ok(()) => {
                    log::debug!("archive: chunk {} ({} bytes) stored", b.seq, b.stored.len());
                    b.put = true;
                }
                Err(e) if e.status == 507 => {
                    let incoming = b.stored.len() as u64;
                    self.over_quota(&e, incoming).await?;
                    return Err(E_STORAGE_FULL.to_owned());
                }
                Err(e) => return Err(api_code(&e)),
            }
        }
        let add = self.chunk.as_ref().map(|b| (b.seq, b.blob));
        let staged = core(&self.core, |c| c.archive_manifest_staged()).await?;
        if add.is_none() && staged.is_none() && !self.rewrite {
            return Ok(());
        }
        self.write_manifest(add).await
    }

    /// After a start: the core's pending chunk (built, its manifest not confirmed) is confirmed when the held manifest
    /// lists it, or listed when the instance stores it.
    async fn recover(&mut self) -> Result<(), String> {
        let Some(seq) = core(&self.core, |c| c.archive_chunk_pending()).await? else {
            return Ok(());
        };
        let listed = held(&self.core)
            .await?
            .is_some_and(|(_, list)| list.iter().any(|c| c.0 == self.device && c.1 == seq));
        if listed {
            // A failure is the pass's: `recovered` stays unset and the next tick tries again.
            return core(&self.core, move |c| c.archive_chunk_uploaded(seq)).await;
        }
        if let Some(stored) = self
            .port
            .get_chunk(&self.device, seq)
            .await
            .map_err(|e| api_code(&e))?
        {
            let blob = sha256(&stored);
            self.chunk = Some(Built {
                seq,
                stored,
                blob,
                put: true,
            });
        }
        Ok(())
    }

    /// The manifest to write at `version`: the held list with `add` sealed (restaged first over a copy this device
    /// cannot take, so the core's bound applies), or the staged copy (restaged over the served version when it is not
    /// `version`). `None`: nothing to write.
    async fn stage_for(
        &mut self,
        add: Option<(u64, [u8; 32])>,
        version: u64,
        below: bool,
        held: Option<(u64, Vec<ChunkRef>)>,
    ) -> Result<Option<Vec<u8>>, String> {
        let served = self.served.unwrap_or(0);
        if let Some((seq, blob)) = add {
            if self.rewrite && !below && held.is_some() {
                core(&self.core, move |c| c.archive_manifest_restage(served)).await?;
            }
            let mut list = held.map(|h| h.1).unwrap_or_default();
            list.push((self.device, seq, blob));
            let chunks = encode_chunks(&list);
            return core(&self.core, move |c| {
                c.archive_manifest_seal(&chunks, version)
            })
            .await
            .map(Some);
        }
        let staged = core(&self.core, |c| c.archive_manifest_staged()).await?;
        match staged.map(|raw| version_and_bytes(&raw)).transpose()? {
            Some((v, stored)) if v == version => Ok(Some(stored)),
            // Nothing held: there is no list to restage.
            _ if held.is_none() => Ok(None),
            _ => {
                let raw = core(&self.core, move |c| c.archive_manifest_restage(served)).await?;
                Ok(Some(version_and_bytes(&raw)?.1))
            }
        }
    }

    /// Writes the manifest: the held list with `add`, or the staged copy (restaged over the served version when it is
    /// not that version + 1), under compare-and-swap.
    async fn write_manifest(&mut self, add: Option<(u64, [u8; 32])>) -> Result<(), String> {
        let (mut lost, mut climbed) = (0, 0);
        loop {
            let held = held(&self.core).await?;
            let floor = held.as_ref().map(|h| h.0);
            let version = self.served.unwrap_or(0).saturating_add(1);
            let below = floor.is_some_and(|f| version <= f);
            if below && floor.unwrap_or(0) - self.served.unwrap_or(0) > MAX_ROLLBACK {
                self.stop(E_CORE_ROLLBACK);
                return Ok(());
            }
            let stored = match self.stage_for(add, version, below, held).await {
                Ok(Some(stored)) => stored,
                Ok(None) => return Ok(()),
                Err(code) if repeats(&code) => {
                    self.stop(&code);
                    return Ok(());
                }
                Err(code) => return Err(code),
            };
            match self.port.put_manifest(&stored, self.served).await {
                Ok(v) if v != version => {
                    log::warn!(
                        "archive: manifest v{version} was answered as v{v}; not taken as written"
                    );
                    self.fresh = false;
                    return Err(E_ARCHIVE_VERSION.to_owned());
                }
                Ok(v) => {
                    let digest = sha256(&stored);
                    core(&self.core, move |c| {
                        c.archive_manifest_staged_uploaded(v, &digest)
                    })
                    .await?;
                    self.served = Some(v);
                    log::debug!("archive: manifest v{v} ({} bytes) written", stored.len());
                    if below {
                        // Devices that took the newer copy refuse this one: write again until a copy lands above.
                        climbed += 1;
                        if climbed == CLIMB {
                            self.rewrite = true;
                            return Ok(());
                        }
                        continue;
                    }
                    self.rewrite = false;
                    if let Some((seq, _)) = add {
                        core(&self.core, move |c| c.archive_chunk_uploaded(seq)).await?;
                        self.chunk = None;
                        self.quota_dropped = false;
                        self.drain = self.drain.saturating_sub(1);
                        // R62: the next day counts from the next new entry, not from this upload.
                        self.note_since(None);
                        self.report.send_modify(|r| r.chunks += 1);
                    }
                    return Ok(());
                }
                Err(e) if e.status == 409 => {
                    log::debug!("archive: manifest v{version} lost a race");
                    self.report.send_modify(|r| r.conflicts += 1);
                    lost += 1;
                    self.refresh().await?;
                    if lost == ROUNDS {
                        return Err("E_BACKUP_CONFLICT".to_owned());
                    }
                }
                Err(e) if e.status == 507 => {
                    self.over_quota(&e, stored.len() as u64).await?;
                    return Err(E_STORAGE_FULL.to_owned());
                }
                Err(e) => return Err(api_code(&e)),
            }
        }
    }

    /// A `507 E_STORAGE_FULL` on an upload of `incoming` bytes (ruling R60): the instance's usage is recorded; this
    /// device's orphaned chunks are deleted, and as many of its oldest listed chunks as make room for the upload are
    /// dropped from the manifest in one write (so no manifest ever lists a deleted chunk), then deleted. The refused
    /// upload is tried once more on the next tick. A second `507` before an upload lands, no usage told, or too few
    /// chunks of its own to make room, stops the writer until the next start, with nothing dropped.
    async fn over_quota(&mut self, e: &ApiError, incoming: u64) -> Result<(), String> {
        let usage = e.storage_usage();
        if let Some((used, quota)) = usage {
            self.report.send_modify(|r| {
                r.usage = Some(ArchiveUsage {
                    used,
                    quota: Some(quota),
                });
            });
        }
        let Some((used, quota)) = usage.filter(|_| !self.quota_dropped) else {
            self.stop(E_STORAGE_FULL);
            return Ok(());
        };
        // The drop seals at the served version + 1, which only the restage and rollback bounds may allow: over a copy
        // this device cannot take, or one below its floor, nothing is dropped and the writer stops (as when it cannot
        // make room).
        let floor = held(&self.core).await?.map(|h| h.0);
        let version = self.served.unwrap_or(0).saturating_add(1);
        if self.rewrite || floor.is_some_and(|f| version <= f) {
            log::warn!(
                "archive: over the archive quota over a manifest this device cannot write over"
            );
            self.stop(E_STORAGE_FULL);
            return Ok(());
        }
        let index = self.port.index().await.map_err(|e| api_code(&e))?;
        let orphaned = self.sweep_orphans(&index).await?;
        let need = used
            .saturating_add(incoming)
            .saturating_sub(quota)
            .saturating_sub(orphaned);
        if need == 0 {
            // The orphans made the room: the upload is tried again on the next tick.
            self.quota_dropped = true;
            return Ok(());
        }
        let Some((_, list)) = held(&self.core).await? else {
            self.stop(E_STORAGE_FULL);
            return Ok(());
        };
        let size = |seq: u64| {
            index
                .iter()
                .find(|r| r.kind == CHUNK && r.device == self.device && r.chunk_seq == seq)
                .map_or(0, |r| r.size)
        };
        let mut own: Vec<ChunkRef> = list
            .iter()
            .filter(|c| c.0 == self.device)
            .copied()
            .collect();
        own.sort_by_key(|c| c.1);
        let (mut drop, mut freed) = (Vec::new(), 0u64);
        for c in own {
            if freed >= need {
                break;
            }
            freed = freed.saturating_add(size(c.1));
            drop.push(c);
        }
        if freed < need {
            log::warn!(
                "archive: over the archive quota, and this device's chunks do not make room ({} of them)",
                drop.len()
            );
            self.stop(E_STORAGE_FULL);
            return Ok(());
        }
        log::warn!(
            "archive: over the archive quota; this device's {} oldest chunks are dropped",
            drop.len()
        );
        let kept: Vec<ChunkRef> = list
            .into_iter()
            .filter(|c| !drop.iter().any(|d| (d.0, d.1) == (c.0, c.1)))
            .collect();
        let chunks = encode_chunks(&kept);
        let stored = match core(&self.core, move |c| {
            c.archive_manifest_seal(&chunks, version)
        })
        .await
        {
            Ok(stored) => stored,
            Err(code) if repeats(&code) => {
                self.stop(&code);
                return Ok(());
            }
            Err(code) => return Err(code),
        };
        match self.port.put_manifest(&stored, self.served).await {
            Ok(v) if v == version => {
                let digest = sha256(&stored);
                core(&self.core, move |c| {
                    c.archive_manifest_staged_uploaded(v, &digest)
                })
                .await?;
                self.served = Some(v);
            }
            Ok(_) => {
                self.fresh = false;
                return Err(E_ARCHIVE_VERSION.to_owned());
            }
            Err(e) if e.status == 409 => {
                // The next tick opens the newer copy and tries again.
                self.fresh = false;
                return Ok(());
            }
            Err(e) => return Err(api_code(&e)),
        }
        self.quota_dropped = true;
        let dropped = drop.len() as u64;
        for c in drop {
            if let Err(e) = self.port.delete_chunk(&c.0, c.1).await {
                // No manifest lists it now: the sweep deletes it on a later tick.
                log::warn!(
                    "archive: a dropped chunk was not deleted ({})",
                    api_code(&e)
                );
                self.sweep = true;
            }
        }
        self.report.send_modify(|r| r.dropped += dropped);
        Ok(())
    }
}

// ---- restore ------------------------------------------------------------------------------------------------------

/// The marker's format since the restore follows the manifest: this byte, then `[follow_until, whole, pending, tried]`.
/// An older version's marker is empty (the whole archive) or the waiting chunks alone ([`read_marker`]).
const MARKER_V2: u8 = 2;

/// What an owed restore still owes, as its marker keeps it (chunk references only, never their bytes).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Owing {
    /// No attempt at the whole archive finished yet.
    whole: bool,
    /// Until when (Unix seconds) the manifest is followed: a chunk a newer manifest lists is imported.
    follow_until: u64,
    /// Chunks that are tried again: imported with entries for a group this device did not hold yet, or whose download
    /// or import failed for now.
    pending: Vec<ChunkRef>,
    /// Chunks that are done with: imported with nothing waiting, a gap, or skipped.
    tried: Vec<ChunkRef>,
}

impl Owing {
    fn knows(&self, chunk: &ChunkRef) -> bool {
        self.tried.contains(chunk) || self.pending.contains(chunk)
    }
}

/// A recovery-key sign-in owes a restore: the marker is kept in the store (the whole archive, followed for [`FOLLOW`]
/// from now).
pub fn mark_restore_owed(core: &mut dilla_core::client::ClientCore) -> Result<(), ClientError> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    mark_restore_owed_until(core, now.saturating_add(FOLLOW))
}

/// [`mark_restore_owed`], following the manifest until `follow_until` (Unix seconds).
pub(crate) fn mark_restore_owed_until(
    core: &mut dilla_core::client::ClientCore,
    follow_until: u64,
) -> Result<(), ClientError> {
    core.archive_restore_marker_put(&marker_bytes(&Owing {
        whole: true,
        follow_until,
        ..Owing::default()
    }))
}

/// Moves an older version's plaintext marker file in `data_dir` ([`RESTORE_MARKER`]) into the store, as it is (the
/// store's marker is read by the same rules: an older layout owes the whole archive), then deletes the file. A marker
/// the store holds already stays; a file that cannot be read, or a store that does not take it, leaves the file for the
/// next start.
pub fn migrate_marker_file(core: &mut dilla_core::client::ClientCore, data_dir: &Path) {
    let path = data_dir.join(RESTORE_MARKER);
    let raw = match std::fs::read(&path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
        Err(e) => {
            log::warn!(
                "archive: the older restore marker file was not read ({})",
                e.kind()
            );
            return;
        }
    };
    let held = match core.archive_restore_marker() {
        Ok(held) => held,
        Err(e) => {
            log::warn!("archive: the restore marker was not read ({})", e.code);
            return;
        }
    };
    if held.is_none()
        && let Err(e) = core.archive_restore_marker_put(&raw)
    {
        log::warn!(
            "archive: the older restore marker was not moved ({})",
            e.code
        );
        return;
    }
    if let Err(e) = std::fs::remove_file(&path)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!(
            "archive: the older restore marker file was not removed ({})",
            e.kind()
        );
    }
}

fn chunks_value(list: &[ChunkRef]) -> Value {
    Value::Array(
        list.iter()
            .map(|(d, s, b)| {
                Value::Array(vec![
                    Value::Bytes(d.to_vec()),
                    Value::Uint(*s),
                    Value::Bytes(b.to_vec()),
                ])
            })
            .collect(),
    )
}

fn marker_bytes(owing: &Owing) -> Vec<u8> {
    let mut body = vec![MARKER_V2];
    body.extend(
        Value::Array(vec![
            Value::Uint(owing.follow_until),
            Value::Uint(u64::from(owing.whole)),
            chunks_value(&owing.pending),
            chunks_value(&owing.tried),
        ])
        .encode(),
    );
    body
}

fn decode_owing(raw: &[u8]) -> Result<Owing, value::DecodeError> {
    let v = value::decode(raw)?;
    let a = at_least(&v, 4)?;
    Ok(Owing {
        follow_until: uint(&a[0])?,
        whole: uint(&a[1])? != 0,
        pending: decode_chunks(&a[2])?,
        tried: decode_chunks(&a[3])?,
    })
}

/// What a kept marker says. A marker an older version wrote (empty, or the waiting chunks alone) owes the whole archive
/// again, which the import takes without repeats, and follows nothing, as that version did not; so does one that does
/// not decode.
fn owing_of(raw: &[u8]) -> Owing {
    let whole = Owing {
        whole: true,
        ..Owing::default()
    };
    match raw.split_first() {
        Some((&MARKER_V2, rest)) => decode_owing(rest).unwrap_or(whole),
        _ => whole,
    }
}

/// The store's marker: `None` no restore is owed (or the store could not be read, as a marker file that could not be
/// read was).
fn read_marker(core: &dilla_core::client::ClientCore) -> Option<Owing> {
    match core.archive_restore_marker() {
        Ok(raw) => raw.as_deref().map(owing_of),
        Err(e) => {
            log::warn!("archive: the restore marker was not read ({})", e.code);
            None
        }
    }
}

/// Whether the store owes a restore.
pub fn restore_owed(core: &dilla_core::client::ClientCore) -> bool {
    read_marker(core).is_some()
}

/// [`read_marker`] off the async workers.
async fn marker_of(c: &CoreHandle) -> Option<Owing> {
    try_core(c, |c| read_marker(c)).await.ok().flatten()
}

/// [`settle_marker`] off the async workers; a failure is logged (its code), and the next round writes it again.
async fn settle(c: &CoreHandle, owing: &Owing, following: bool) {
    let owing = owing.clone();
    if let Err(code) = core(c, move |c| settle_marker(c, &owing, following)).await {
        log::warn!("archive: the restore marker was not kept ({code})");
    }
}

/// What the restore needs of the client beside the core and the instance; the join pass's port too
/// ([`super::restore_join`]).
#[async_trait::async_trait]
pub trait RestoreSink: super::restore_join::JoinPort {
    /// The groups this device holds now.
    async fn groups(&self) -> BTreeSet<[u8; 16]>;
    /// Restored rows were stored: every timeline is read again.
    async fn restored(&self);
    /// The restore's state changed.
    fn publish(&self, state: RestoreState);
    /// An attempt at the whole archive ended, finished or failed (a test waits on it).
    fn ended(&self) {}
}

/// `[imported, skipped, unheld_group, gap, waiting]` (a core without `waiting` answers four: none waits then).
struct Imported {
    imported: u64,
    unheld: u64,
    gap: bool,
    /// The channels of the unheld entries, each with the newest `recv_ts` among them.
    waiting: Vec<([u8; 16], u64)>,
}

fn decode_import(raw: &[u8]) -> Result<Imported, String> {
    let v = value::decode(raw).map_err(core_decode)?;
    let a = at_least(&v, 4).map_err(core_decode)?;
    let waiting = match a.get(4) {
        None => Vec::new(),
        Some(w) => w
            .as_array()
            .ok_or(value::DecodeError("waiting"))
            .and_then(|rows| {
                rows.iter()
                    .map(|row| {
                        let r = at_least(row, 2)?;
                        Ok((value::bin16(&r[0])?, uint(&r[1])?))
                    })
                    .collect()
            })
            .map_err(core_decode)?,
    };
    Ok(Imported {
        imported: uint(&a[0]).map_err(core_decode)?,
        unheld: uint(&a[2]).map_err(core_decode)?,
        gap: !matches!(a[3], Value::Null),
        waiting,
    })
}

/// What one chunk's download and import came to.
enum Fate {
    Imported(Imported),
    /// Missing on the instance, or failing the core's checks: nothing of it was stored.
    Gap,
    /// The held manifest no longer lists it (a newer manifest dropped it): not history this device is owed.
    Skipped,
}

/// One chunk downloaded and imported; a network or core failure is the error, which ends the attempt.
async fn import_one(
    c: &CoreHandle,
    port: &dyn ArchivePort,
    chunk: &ChunkRef,
) -> Result<Fate, String> {
    let Some(stored) = port
        .get_chunk(&chunk.0, chunk.1)
        .await
        .map_err(|e| api_code(&e))?
    else {
        return Ok(Fate::Gap);
    };
    let blob = chunk.2;
    match core(c, move |c| c.archive_import(&stored, &blob)).await {
        Ok(raw) => {
            let out = decode_import(&raw)?;
            Ok(if out.gap {
                Fate::Gap
            } else {
                Fate::Imported(out)
            })
        }
        Err(code) if code == E_CORE_INPUT => Ok(Fate::Skipped),
        Err(code) => Err(code),
    }
}

/// Waits for a reason to try again: a group change (`true`), or the end of `timed` when given; `false` once the
/// nudges are gone (the client stopped).
async fn wait_for_retry(
    nudges: &mut mpsc::UnboundedReceiver<()>,
    timed: Option<std::time::Duration>,
) -> bool {
    let woke = if let Some(timed) = timed {
        tokio::select! {
            n = nudges.recv() => n.is_some(),
            () = tokio::time::sleep(timed) => true,
        }
    } else {
        nudges.recv().await.is_some()
    };
    while nudges.try_recv().is_ok() {}
    woke
}

/// How long the restore loop waits with nothing new: `None` after the follow window (only a group change wakes it),
/// else [`RESTORE_RETRY`] (the held manifest is looked at again), or sooner when the join pass's next pass is due
/// (`joining`, [`JoinPass::wait`]).
fn idle_wake(following: bool, joining: Option<std::time::Duration>) -> Option<std::time::Duration> {
    following.then(|| joining.map_or(RESTORE_RETRY, |j| j.min(RESTORE_RETRY)))
}

/// The restore a recovery-key sign-in owes (see the module documentation). `nudges`: a group appeared or changed on
/// this device. Returns when the restore is done, no chunk waits for a group and the follow window is over, or when the
/// client stopped. A failed attempt publishes `Idle`, keeps the marker and is made again ([`wait_for_retry`]). A restore
/// that is done removes the copied edits without a message, unless `leaving` says that the store is to be left alone;
/// answers whether that was done. `imports` knows while chunks come in, and not while the rest waits. `clock` says when
/// the follow window ends.
#[allow(clippy::too_many_arguments)]
pub async fn run_restore(
    c: CoreHandle,
    port: Arc<dyn ArchivePort>,
    sink: Arc<dyn RestoreSink>,
    mut nudges: mpsc::UnboundedReceiver<()>,
    report: watch::Sender<ArchiveReport>,
    imports: Ongoing,
    clock: Arc<Cadence>,
    leaving: impl Fn() -> bool,
) -> bool {
    // The channels the waiting entries name, joined after each round of imports (protocol/06 § Restore).
    let mut joins = JoinPass::default();
    // `seen`: the held manifest version whose list was gone through; `None` after a restart, so it is looked at once.
    let (mut owing, mut known, mut gaps, mut seen, restarted) = loop {
        let Some(owed) = marker_of(&c).await else {
            return false;
        };
        // Read before any import: a group joined while the chunks download is then a new one below.
        let known = sink.groups().await;
        if !owed.whole {
            // A restart: the chunks still waiting and the window; the state stays as it is.
            break (owed, known, Vec::new(), None, true);
        }
        let importing = imports.begin();
        let outcome = full_restore(
            &c,
            port.as_ref(),
            owed.follow_until,
            sink.as_ref(),
            &mut joins,
        )
        .await;
        drop(importing);
        sink.ended();
        match outcome {
            Ok((owing, gaps, version)) => break (owing, known, gaps, version, false),
            Err(code) => {
                log::warn!("archive: the restore did not finish ({code}); it is tried again");
                sink.publish(RestoreState::Idle);
                if !wait_for_retry(&mut nudges, Some(RESTORE_RETRY)).await {
                    return false;
                }
            }
        }
    };
    // A chunk whose download or import failed is tried again after RESTORE_RETRY, with no new group needed; after a
    // restart the waiting ones are tried once, since a group may have come meanwhile.
    let mut failed = restarted;
    // The join pass runs only while the restore follows the manifest (protocol/06 § Restore).
    if clock.now() < owing.follow_until && !owing.pending.is_empty() && joins.any() {
        joins.run(sink.as_ref()).await;
    }
    // Told once that nothing is still to join, when the joining ends with the follow window.
    let mut joins_ended = false;
    loop {
        let following = clock.now() < owing.follow_until;
        if !following && !joins_ended {
            joins.end(sink.as_ref());
            joins_ended = true;
        }
        if owing.pending.is_empty() && !following {
            break;
        }
        let now = sink.groups().await;
        let grew = !now.is_subset(&known);
        // The writer opens every newer manifest the instance serves, on its tick after the index said it moved: the
        // held list is the served one, read here without a request of its own.
        let held_now = if following {
            match held(&c).await {
                Ok(h) => h,
                Err(code) => {
                    log::warn!("archive: the held manifest was not read ({code})");
                    None
                }
            }
        } else {
            None
        };
        let moved = held_now.as_ref().is_some_and(|(v, _)| Some(*v) != seen);
        if !grew && !failed && !moved {
            // A join that failed in a way that may pass later is tried again once its backoff is over, and only while
            // following; a channel not known yet, or with no group, waits for a group change (a join is one too, which
            // the next round imports for).
            if following
                && !owing.pending.is_empty()
                && joins.due()
                && joins.run(sink.as_ref()).await
            {
                continue;
            }
            // While following, the held manifest is looked at again after RESTORE_RETRY, and the join pass's own next
            // pass (a cut pass's rest, a backoff) comes when it is due, if sooner.
            let joining = (!owing.pending.is_empty()).then(|| joins.wait()).flatten();
            if !wait_for_retry(&mut nudges, idle_wake(following, joining)).await {
                return false;
            }
            continue;
        }
        known = now;
        let retry = std::mem::take(&mut failed);
        let mut touched = false;
        let gaps_before = gaps.len();
        let importing = imports.begin();
        if grew || retry {
            let mut still = Vec::new();
            for chunk in std::mem::take(&mut owing.pending) {
                match import_one(&c, port.as_ref(), &chunk).await {
                    // Gone or refused since: nothing more can come of it.
                    Ok(Fate::Gap | Fate::Skipped) => owing.tried.push(chunk),
                    Ok(Fate::Imported(out)) => {
                        touched |= out.imported > 0;
                        joins.note(&out.waiting);
                        if out.unheld > 0 {
                            still.push(chunk);
                        } else {
                            owing.tried.push(chunk);
                        }
                    }
                    Err(code) => {
                        log::warn!("archive: a waiting chunk was not imported ({code})");
                        still.push(chunk);
                        failed = true;
                    }
                }
            }
            owing.pending = still;
        }
        if let Some((version, list)) = held_now.filter(|_| moved) {
            seen = Some(version);
            // What this device uploaded itself is in its store already: never downloaded.
            let own = port.device();
            let mut fresh: Vec<ChunkRef> = list
                .into_iter()
                .filter(|ch| ch.0 != own && !owing.knows(ch))
                .collect();
            // Newest first, as the whole restore.
            fresh.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
            let count = fresh.len();
            for chunk in fresh {
                match import_one(&c, port.as_ref(), &chunk).await {
                    Ok(Fate::Gap) => {
                        gaps.push((DeviceId(chunk.0), chunk.1));
                        owing.tried.push(chunk);
                    }
                    Ok(Fate::Skipped) => owing.tried.push(chunk),
                    Ok(Fate::Imported(out)) => {
                        touched |= out.imported > 0;
                        joins.note(&out.waiting);
                        if out.unheld > 0 {
                            owing.pending.push(chunk);
                        } else {
                            owing.tried.push(chunk);
                        }
                    }
                    // Kept with the waiting ones, never as tried: it is tried again.
                    Err(code) => {
                        log::warn!("archive: a later chunk was not imported ({code})");
                        owing.pending.push(chunk);
                        failed = true;
                    }
                }
            }
            if count > 0 {
                log::info!("archive: manifest v{version} listed {count} chunks more");
                // An account that had no archive has one now: its restore reads as done, with its gaps.
                sink.publish(RestoreState::Done { gaps: gaps.clone() });
            }
        }
        drop(importing);
        if touched {
            sink.restored().await;
        }
        if gaps.len() > gaps_before {
            sink.publish(RestoreState::Done { gaps: gaps.clone() });
        }
        settle(&c, &owing, following).await;
        // No chunk waits for a group any more (imported, or dropped by a newer manifest): nothing is left to join.
        if owing.pending.is_empty() && joins.any() {
            joins.clear(sink.as_ref());
        }
        // After each round of imports: the channels its waiting entries name (a join is a group change, which the
        // next round imports again for).
        if following && !owing.pending.is_empty() && joins.any() {
            joins.run(sink.as_ref()).await;
        }
        if failed && !wait_for_retry(&mut nudges, Some(RESTORE_RETRY)).await {
            return false;
        }
    }
    settle(&c, &owing, false).await;
    settle_edits(|| (!leaving()).then(|| c.clone()), &report).await
}

/// Removes the restored and shared edits whose message this device does not show, when a pass over them is owed
/// ([`dilla_core::client::ClientCore::drop_unlinked_step`]), a small step at a time with a pause after each, so the store
/// stays free. Only when no restore is owed: an edit's message may be in a chunk that is still to come.
///
/// `store` gives the store for a step, or `None` to stop before it. Answers whether nothing is owed any more; else the
/// next ready goes on where this stopped.
pub(super) async fn settle_edits(
    store: impl Fn() -> Option<CoreHandle>,
    report: &watch::Sender<ArchiveReport>,
) -> bool {
    let (mut dropped, mut kept) = (0, 0);
    loop {
        // Held only for a step: a client that is closed is not kept.
        let Some(c) = store() else {
            return false;
        };
        let step = core(&c, |c| c.drop_unlinked_step()).await;
        drop(c);
        match step {
            Ok(None) => return true,
            Ok(Some(step)) => {
                dropped += step.dropped;
                kept += step.kept;
                if !step.more {
                    break;
                }
            }
            Err(code) => {
                log::warn!("archive: the edits without a message were not removed ({code})");
                return false;
            }
        }
        tokio::time::sleep(super::STEP_PAUSE).await;
    }
    if dropped > 0 || kept > 0 {
        log::info!(
            "archive: {dropped} copied edits without a message removed, {kept} live ones kept"
        );
    }
    report.send_modify(|r| r.edit_passes += 1);
    true
}

/// One attempt at the whole archive: the manifest fetched and opened (a copy this device cannot take fails the
/// attempt), every chunk imported newest first, the marker written, `Done` published. Answers what is still owed, the
/// gaps, and the held manifest's version whose list was gone through.
async fn full_restore(
    c: &CoreHandle,
    port: &dyn ArchivePort,
    follow_until: u64,
    sink: &dyn RestoreSink,
    joins: &mut JoinPass,
) -> Result<(Owing, Vec<(DeviceId, u64)>, Option<u64>), String> {
    let mut owing = Owing {
        whole: false,
        follow_until,
        ..Owing::default()
    };
    let Some((version, mut list)) = full_list(c, port).await? else {
        settle(c, &owing, true).await;
        // No archive at all: said as such, never as a restore that is done.
        sink.publish(RestoreState::NoArchive);
        return Ok((owing, Vec::new(), None));
    };
    // Newest first: the highest chunk_seq of each device leads.
    list.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let total = u32::try_from(list.len()).unwrap_or(u32::MAX);
    sink.publish(RestoreState::Running { done: 0, total });
    let (mut gaps, mut touched) = (Vec::new(), false);
    for (i, chunk) in list.iter().enumerate() {
        match import_one(c, port, chunk).await {
            Ok(Fate::Gap) => {
                gaps.push((DeviceId(chunk.0), chunk.1));
                owing.tried.push(*chunk);
            }
            Ok(Fate::Skipped) => owing.tried.push(*chunk),
            Ok(Fate::Imported(out)) => {
                touched |= out.imported > 0;
                joins.note(&out.waiting);
                if out.unheld > 0 {
                    owing.pending.push(*chunk);
                } else {
                    owing.tried.push(*chunk);
                }
            }
            Err(code) => {
                log::warn!("archive: the restore stopped after {i} of {total} chunks ({code})");
                if touched {
                    sink.restored().await;
                }
                return Err(code);
            }
        }
        let done = u32::try_from(i + 1).unwrap_or(u32::MAX);
        sink.publish(RestoreState::Running { done, total });
    }
    if touched {
        sink.restored().await;
    }
    settle(c, &owing, true).await;
    log::info!(
        "archive: restored {total} chunks ({} gaps, {} waiting for a group)",
        gaps.len(),
        owing.pending.len()
    );
    sink.publish(RestoreState::Done { gaps: gaps.clone() });
    Ok((owing, gaps, Some(version)))
}

/// The marker after a round: removed when nothing waits and the window is over (`following` false), else written.
fn settle_marker(
    core: &mut dilla_core::client::ClientCore,
    owing: &Owing,
    following: bool,
) -> Result<(), ClientError> {
    if owing.pending.is_empty() && !following {
        core.archive_restore_marker_clear()
    } else {
        core.archive_restore_marker_put(&marker_bytes(owing))
    }
}

/// The served manifest opened, and the held version and chunk list this device then holds: `None` when the instance
/// stores none. A copy this device cannot take (its writer was revoked, or it is below the floor) is the error: the
/// restore fails closed rather than claim a list it could not check.
async fn full_list(
    c: &CoreHandle,
    port: &dyn ArchivePort,
) -> Result<Option<(u64, Vec<ChunkRef>)>, String> {
    let (served, refused) = open_served(c, port).await?;
    if let Some(code) = refused {
        return Err(code);
    }
    let Some(version) = served else {
        return Ok(None);
    };
    // Opened (or the very copy held already): the held list is what the instance serves.
    Ok(Some(held(c).await?.unwrap_or((version, Vec::new()))))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The core takes a chunk list ascending by `(device_id, chunk_seq)` with no repeats, whatever order it was built in.
    #[test]
    fn a_chunk_list_encodes_ascending_without_repeats() {
        let list = vec![
            ([2; 16], 1, [9; 32]),
            ([1; 16], 3, [8; 32]),
            ([1; 16], 2, [7; 32]),
            ([2; 16], 1, [9; 32]),
        ];
        let raw = encode_chunks(&list);
        let decoded = decode_chunks(&value::decode(&raw).unwrap()).unwrap();
        assert_eq!(
            decoded,
            vec![
                ([1; 16], 2, [7; 32]),
                ([1; 16], 3, [8; 32]),
                ([2; 16], 1, [9; 32])
            ]
        );
    }

    /// The marker of an owed restore: the whole archive and the window at first, then the chunks still waiting and
    /// those tried, and gone once none waits and the window is over. An older version's marker owes the whole archive.
    #[test]
    fn the_restore_marker_owes_the_whole_archive_then_the_waiting_chunks() {
        let (core, _conn, _) = ready();
        let mut c = core.lock().unwrap();
        assert_eq!(read_marker(&c), None);
        mark_restore_owed_until(&mut c, 77).unwrap();
        let whole = Owing {
            whole: true,
            follow_until: 77,
            ..Owing::default()
        };
        assert_eq!(read_marker(&c), Some(whole));
        let owing = Owing {
            whole: false,
            follow_until: 77,
            pending: vec![([3; 16], 4, [5; 32])],
            tried: vec![([3; 16], 5, [6; 32]), ([7; 16], 1, [8; 32])],
        };
        settle_marker(&mut c, &owing, false).unwrap();
        assert_eq!(read_marker(&c), Some(owing.clone()));
        let done = Owing {
            pending: Vec::new(),
            ..owing
        };
        settle_marker(&mut c, &done, true).unwrap();
        assert_eq!(read_marker(&c), Some(done.clone()));
        settle_marker(&mut c, &done, false).unwrap();
        assert_eq!(read_marker(&c), None);
        let old_whole = Owing {
            whole: true,
            ..Owing::default()
        };
        // An older layout, or a kept value that does not decode, owes the whole archive.
        for old in [
            Vec::new(),
            encode_chunks(&[([3; 16], 4, [5; 32])]),
            vec![2, 0xff],
        ] {
            c.archive_restore_marker_put(&old).unwrap();
            assert_eq!(read_marker(&c), Some(old_whole.clone()));
        }
        // The sign-in's marker follows for 72 hours.
        mark_restore_owed(&mut c).unwrap();
        let until = read_marker(&c).unwrap().follow_until;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        assert!((now + FOLLOW - 5..=now + FOLLOW + 5).contains(&until));
    }

    /// An older version's plaintext marker file, v1 (the waiting chunks alone, or empty) or v2, is moved into the store
    /// as it is and deleted: the store then says what the file said, and no marker file is left. A marker the store
    /// holds already is kept over the file's.
    #[test]
    fn an_older_marker_file_is_moved_into_the_store() {
        let v2 = Owing {
            whole: false,
            follow_until: 99,
            pending: vec![([3; 16], 4, [5; 32])],
            tried: vec![([7; 16], 1, [8; 32])],
        };
        let whole = Owing {
            whole: true,
            ..Owing::default()
        };
        for (file, said) in [
            (marker_bytes(&v2), v2.clone()),
            (encode_chunks(&[([3; 16], 4, [5; 32])]), whole.clone()),
            (Vec::new(), whole.clone()),
        ] {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join(RESTORE_MARKER), &file).unwrap();
            let (core, _conn, _) = ready();
            let mut c = core.lock().unwrap();
            migrate_marker_file(&mut c, dir.path());
            assert!(
                !dir.path().join(RESTORE_MARKER).exists(),
                "no marker file left"
            );
            assert_eq!(read_marker(&c), Some(said));
        }
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(RESTORE_MARKER), marker_bytes(&v2)).unwrap();
        let (core, _conn, _) = ready();
        let mut c = core.lock().unwrap();
        mark_restore_owed_until(&mut c, 5).unwrap();
        migrate_marker_file(&mut c, dir.path());
        assert!(!dir.path().join(RESTORE_MARKER).exists());
        assert_eq!(
            read_marker(&c).unwrap().follow_until,
            5,
            "the store's stays"
        );
    }

    // ---- the writer against an in-memory instance and a real core ----------------------------------------------

    const INSTANCE: [u8; 16] = [0x11; 16];
    const INSTANCE_SIGNER_PUB: [u8; 32] = [
        0xdb, 0x99, 0x5f, 0xe2, 0x51, 0x69, 0xd1, 0x41, 0xca, 0xb9, 0xbb, 0xba, 0x92, 0xba, 0xa0,
        0x1f, 0x9f, 0x2e, 0x1e, 0xce, 0x7d, 0xf4, 0xcb, 0x2a, 0xc0, 0x51, 0x90, 0xf3, 0x7f, 0xcc,
        0x1f, 0x9d,
    ];
    pub(crate) type Conn = Arc<std::sync::Mutex<rusqlite::Connection>>;
    pub(crate) const GROUP: [u8; 16] = [0x44; 16];
    const PEER: [u8; 16] = [0x55; 16];

    /// The instance's archive routes, in memory: one manifest under compare-and-swap, this device's chunks, an
    /// optional quota on chunk bytes (`507` with `[used, quota]`), and deletes that can be made to fail.
    pub(crate) struct Fake {
        device: [u8; 16],
        s: std::sync::Mutex<Server>,
        /// The device a restore takes itself for: another one than the chunks' writer, unless a test says so.
        restorer: std::sync::Mutex<[u8; 16]>,
    }

    #[derive(Default)]
    struct Server {
        manifest: Option<Versioned>,
        chunks: std::collections::BTreeMap<([u8; 16], u64), Vec<u8>>,
        quota: Option<u64>,
        fail_deletes: bool,
        /// The chunk numbers that cannot be read.
        fail_gets: BTreeSet<u64>,
        chunk_puts: u64,
        manifest_puts: u64,
        /// Every chunk asked for, by writer and number.
        gets: Vec<([u8; 16], u64)>,
    }

    impl Server {
        fn used(&self) -> u64 {
            let chunks: usize = self.chunks.values().map(Vec::len).sum();
            (chunks + self.manifest.as_ref().map_or(0, |m| m.object.len())) as u64
        }
    }

    impl Fake {
        pub(crate) fn new(device: [u8; 16]) -> Arc<Self> {
            Arc::new(Self {
                device,
                s: std::sync::Mutex::default(),
                restorer: std::sync::Mutex::new([0x99; 16]),
            })
        }
        fn s(&self) -> std::sync::MutexGuard<'_, Server> {
            self.s.lock().unwrap()
        }
    }

    #[async_trait::async_trait]
    impl ArchivePort for Fake {
        fn device(&self) -> [u8; 16] {
            *self.restorer.lock().unwrap()
        }
        async fn manifest(&self) -> Result<Option<Versioned>, ApiError> {
            Ok(self.s().manifest.as_ref().map(|m| Versioned {
                object: m.object.clone(),
                version: m.version,
            }))
        }
        async fn put_manifest(
            &self,
            object: &[u8],
            expected: Option<u64>,
        ) -> Result<u64, ApiError> {
            let mut s = self.s();
            if s.manifest.as_ref().map(|m| m.version) != expected {
                return Err(ApiError::local(409, "E_CONFLICT", ""));
            }
            let version = expected.unwrap_or(0) + 1;
            s.manifest = Some(Versioned {
                object: object.to_vec(),
                version,
            });
            s.manifest_puts += 1;
            Ok(version)
        }
        async fn put_chunk(&self, chunk_seq: u64, object: &[u8]) -> Result<(), ApiError> {
            let mut s = self.s();
            if let Some(quota) = s.quota
                && s.used() + object.len() as u64 > quota
            {
                let mut e = ApiError::local(507, E_STORAGE_FULL, "");
                e.extra = vec![Value::Uint(s.used()), Value::Uint(quota)];
                return Err(e);
            }
            s.chunks.insert((self.device, chunk_seq), object.to_vec());
            s.chunk_puts += 1;
            Ok(())
        }
        async fn get_chunk(
            &self,
            device: &[u8; 16],
            chunk_seq: u64,
        ) -> Result<Option<Vec<u8>>, ApiError> {
            let mut s = self.s();
            s.gets.push((*device, chunk_seq));
            if s.fail_gets.contains(&chunk_seq) {
                return Err(ApiError::local(503, "E_UNAVAILABLE", ""));
            }
            Ok(s.chunks.get(&(*device, chunk_seq)).cloned())
        }
        async fn delete_chunk(&self, device: &[u8; 16], chunk_seq: u64) -> Result<(), ApiError> {
            let mut s = self.s();
            if s.fail_deletes {
                return Err(ApiError::local(503, "E_UNAVAILABLE", ""));
            }
            s.chunks.remove(&(*device, chunk_seq));
            Ok(())
        }
        async fn index(&self) -> Result<Vec<IndexRow>, ApiError> {
            let s = self.s();
            let mut rows: Vec<IndexRow> = s
                .chunks
                .iter()
                .map(|((device, seq), b)| IndexRow {
                    kind: CHUNK,
                    device: *device,
                    chunk_seq: *seq,
                    size: b.len() as u64,
                    created: 0,
                    version: 0,
                })
                .collect();
            if let Some(m) = &s.manifest {
                rows.push(IndexRow {
                    kind: MANIFEST,
                    device: [0; 16],
                    chunk_seq: 0,
                    size: m.object.len() as u64,
                    created: 0,
                    version: m.version,
                });
            }
            Ok(rows)
        }
    }

    /// A signed-up device holding K_backup, with one text group, and its store's connection (to add rows).
    fn ready() -> (CoreHandle, Conn, [u8; 16]) {
        let conn = Arc::new(std::sync::Mutex::new(
            rusqlite::Connection::open_in_memory().unwrap(),
        ));
        let mut core = dilla_core::client::ClientCore::open(conn.clone()).unwrap();
        core.signup_begin(&INSTANCE).unwrap();
        core.signup_complete(&[0x42; 16], "alice", 1_790_000_000, &INSTANCE_SIGNER_PUB)
            .unwrap();
        core.device_list_published().unwrap();
        let identity = value::decode(&core.identity().unwrap()).unwrap();
        let device = value::bin16(&at_least(&identity, 6).unwrap()[3]).unwrap();
        conn.lock()
            .unwrap()
            .execute(
                "INSERT INTO app_groups (group_id, kind, target_id, state) VALUES (?1, 1, ?2, 1)",
                rusqlite::params![GROUP.as_slice(), [0x33u8; 16].as_slice()],
            )
            .unwrap();
        (Arc::new(std::sync::Mutex::new(core)), conn, device)
    }

    /// A stored message row at `seq` with an envelope of `len` bytes.
    pub(crate) fn add_row(conn: &Conn, seq: u64, len: usize) {
        conn.lock()
            .unwrap()
            .execute(
                "INSERT INTO app_messages (group_id, seq, epoch, recv_ts, status, sender_user, \
                 sender_device, msg_id, type, envelope, franking_tag) \
                 VALUES (?1, ?2, 3, ?3, 0, ?4, ?4, ?5, 0, ?6, x'00')",
                rusqlite::params![
                    GROUP.as_slice(),
                    seq as i64,
                    (1_000 + seq) as i64,
                    PEER.as_slice(),
                    [seq as u8; 16].as_slice(),
                    vec![seq as u8; len],
                ],
            )
            .unwrap();
    }

    struct Rig {
        writer: Writer,
        fake: Arc<Fake>,
        conn: Conn,
        core: CoreHandle,
        cadence: Arc<Cadence>,
        reports: watch::Receiver<ArchiveReport>,
    }

    fn rig() -> Rig {
        let (core, conn, device) = ready();
        let fake = Fake::new(device);
        let (tx, reports) = watch::channel(ArchiveReport::default());
        let cadence = Arc::new(Cadence::default());
        let writer = Writer::new(
            core.clone(),
            fake.clone(),
            device,
            tx,
            cadence.clone(),
            None,
        );
        Rig {
            writer,
            fake,
            conn,
            core,
            cadence,
            reports,
        }
    }

    impl Rig {
        async fn tick(&mut self) -> ArchiveReport {
            self.writer.tick().await;
            self.reports.borrow().clone()
        }
        fn own_listed(&self) -> Vec<u64> {
            let raw = self.core.lock().unwrap().archive_manifest_held().unwrap();
            let Some(raw) = raw else {
                return Vec::new();
            };
            let v = value::decode(&raw).unwrap();
            decode_chunks(&at_least(&v, 2).unwrap()[1])
                .unwrap()
                .into_iter()
                .filter(|c| c.0 == self.fake.device)
                .map(|c| c.1)
                .collect()
        }
    }

    /// Ruling R59: a few new rows wait; no chunk goes until a day passed since the writer first saw them, and the next
    /// rows then wait a day from that upload.
    #[tokio::test]
    async fn small_activity_waits_for_a_day_or_a_mebibyte() {
        let mut r = rig();
        let t0 = 20_000 * DAY + 7 * 3600;
        r.cadence.set_now(t0);
        add_row(&r.conn, 1, 200);
        add_row(&r.conn, 2, 200);
        let first = r.tick().await;
        assert_eq!((first.chunks, first.failed.clone()), (0, None), "{first:?}");
        r.cadence.set_now(t0 + DAY - 60);
        assert_eq!(r.tick().await.chunks, 0, "not yet a day");
        assert_eq!(r.fake.s().chunk_puts, 0, "nothing went up");
        let due = slot_due(t0, r.writer.slot);
        r.cadence.set_now(due);
        let report = r.tick().await;
        assert_eq!(
            (report.chunks, report.failed.clone()),
            (1, None),
            "{report:?}"
        );
        assert_eq!(r.own_listed(), vec![1]);
        // Ruling R62: after a long idle gap, one new entry still waits from when it was first seen, never from the last
        // upload (which would tell the instance when activity resumed).
        let t1 = due + 5 * DAY + 1_234;
        r.cadence.set_now(t1);
        assert_eq!(r.tick().await.chunks, 1, "idle: nothing waits");
        add_row(&r.conn, 3, 200);
        assert_eq!(r.tick().await.chunks, 1, "a day from the first new entry");
        let due = slot_due(t1, r.writer.slot);
        r.cadence.set_now(due - 1);
        assert_eq!(r.tick().await.chunks, 1);
        r.cadence.set_now(due);
        assert_eq!(r.tick().await.chunks, 2);
    }

    /// The first second of the day `slot` (seconds into the UTC day) at least a day after `first_seen`.
    fn slot_due(first_seen: u64, slot: u64) -> u64 {
        let after = first_seen + DAY;
        let candidate = after - after % DAY + slot;
        if candidate >= after {
            candidate
        } else {
            candidate + DAY
        }
    }

    /// Ruling R63: the day trigger fires only at this device's daily slot, so entries first seen at any time of day
    /// all go up at the same second of the day, never a day after their own time.
    #[tokio::test]
    async fn entries_seen_at_different_times_of_day_upload_at_the_same_slot_second() {
        // One device: each round's entry is first seen at another time of day, days after the last upload.
        let mut r = rig();
        let mut seconds = Vec::new();
        for (round, first_seen) in [3 * 3600, 13 * 3600 + 1_800, 23 * 3600 + 3_540, 0]
            .into_iter()
            .enumerate()
        {
            let before = round as u64;
            let t0 = (20_000 + 3 * before) * DAY + first_seen;
            r.cadence.set_now(t0);
            add_row(&r.conn, before + 1, 200);
            assert_eq!(r.tick().await.chunks, before);
            let due = slot_due(t0, r.writer.slot);
            assert!((DAY..2 * DAY).contains(&(due - t0)));
            for early in [t0 + DAY, due - 1] {
                if early < due {
                    r.cadence.set_now(early);
                    let n = r.tick().await.chunks;
                    assert_eq!(n, before, "not before the slot ({first_seen})");
                }
            }
            r.cadence.set_now(due);
            let n = r.tick().await.chunks;
            assert_eq!(n, before + 1, "at the slot ({first_seen})");
            seconds.push(due % DAY);
        }
        seconds.dedup();
        assert_eq!(seconds.len(), 1, "one slot second: {seconds:?}");
    }

    /// Ruling R59: a mebibyte of new entries goes on the next tick, without waiting for the day.
    #[tokio::test]
    async fn a_mebibyte_of_new_entries_uploads_at_once() {
        let mut r = rig();
        for seq in 1..=15 {
            add_row(&r.conn, seq, 60_000);
        }
        assert_eq!(r.tick().await.chunks, 0, "900 kB waits");
        for seq in 16..=18 {
            add_row(&r.conn, seq, 60_000);
        }
        let report = r.tick().await;
        assert_eq!(
            (report.chunks, report.failed.clone()),
            (1, None),
            "{report:?}"
        );
    }

    /// A chunk sealed over a copy this device cannot take is restaged first: a served version more than one rollback
    /// episode past the held one stops the writer once (`E_CORE_LIMIT`), never an error every tick, and nothing is
    /// written over the served copy.
    #[tokio::test]
    async fn a_chunk_over_a_copy_past_one_rollback_episode_stops_the_writer_once() {
        let mut r = rig();
        let stored = {
            let mut c = r.core.lock().unwrap();
            let stored = c.archive_manifest_seal(&encode_chunks(&[]), 1).unwrap();
            c.archive_manifest_staged_uploaded(1, &sha256(&stored))
                .unwrap();
            stored
        };
        r.fake.s().manifest = Some(Versioned {
            object: stored,
            version: 1 + MAX_ROLLBACK + 1,
        });
        // The served copy was refused (its writer revoked): the writer must write over it.
        r.writer.fresh = true;
        r.writer.recovered = true;
        r.writer.sweep = false;
        r.writer.served = Some(1 + MAX_ROLLBACK + 1);
        r.writer.rewrite = true;
        r.cadence.set_flush(true);
        add_row(&r.conn, 1, 100);
        let once = r.tick().await;
        assert_eq!(
            (once.stopped.as_deref(), once.failed.clone()),
            (Some(E_CORE_LIMIT), None),
            "{once:?}"
        );
        assert_eq!(
            r.fake.s().manifest_puts,
            0,
            "nothing written over the served copy"
        );
        let again = r.tick().await;
        assert_eq!((again.passes, again.failed), (2, None));
        assert_eq!(r.fake.s().chunk_puts, 1, "stopped: no further chunk");
    }

    /// A `507` while the served copy is one this device cannot take, or below its floor, stops the writer with nothing
    /// dropped: the quota path never seals at a served version the restage and rollback bounds would refuse.
    async fn a_507_over_an_unsafe_served_copy(refused: bool) {
        let mut r = rig();
        r.cadence.set_flush(true);
        add_row(&r.conn, 1, 100);
        assert_eq!(r.tick().await.chunks, 1);
        let served = if refused { 1 + MAX_ROLLBACK + 1 } else { 0 };
        {
            let mut s = r.fake.s();
            let object = s.manifest.as_ref().unwrap().object.clone();
            s.manifest = Some(Versioned {
                object,
                version: served,
            });
            s.quota = Some(s.used() + 10);
        }
        r.writer.served = Some(served);
        r.writer.rewrite = refused;
        r.writer.fresh = true;
        let puts = r.fake.s().manifest_puts;
        // A chunk the size of the first: dropping the first would make room.
        add_row(&r.conn, 2, 100);
        let full = r.tick().await;
        assert_eq!(
            (full.stopped.as_deref(), full.dropped),
            (Some(E_STORAGE_FULL), 0),
            "{full:?}"
        );
        assert_eq!(r.fake.s().manifest_puts, puts, "no manifest written");
        assert_eq!(r.own_listed(), vec![1], "no chunk dropped");
        let device = r.fake.device;
        assert!(r.fake.s().chunks.contains_key(&(device, 1)));
    }

    #[tokio::test]
    async fn a_507_over_a_copy_past_one_rollback_episode_drops_nothing() {
        a_507_over_an_unsafe_served_copy(true).await;
    }

    #[tokio::test]
    async fn a_507_over_a_copy_below_the_floor_drops_nothing() {
        a_507_over_an_unsafe_served_copy(false).await;
    }

    /// Ruling R60: with too few of this device's chunks to make room, the writer stops with nothing dropped; and a
    /// second `507` after a drop stops it too.
    #[tokio::test]
    async fn a_507_this_device_cannot_make_room_for_stops_without_wiping() {
        let mut r = rig();
        r.cadence.set_flush(true);
        add_row(&r.conn, 1, 100);
        assert_eq!(r.tick().await.chunks, 1);
        let used = r.fake.s().used();
        r.fake.s().quota = Some(used + 10);
        for seq in 2..=5 {
            add_row(&r.conn, seq, 60_000);
        }
        let full = r.tick().await;
        assert_eq!(
            (full.stopped.as_deref(), full.dropped),
            (Some(E_STORAGE_FULL), 0),
            "{full:?}"
        );
        assert_eq!(r.own_listed(), vec![1], "the history is kept");
        assert_eq!(full.usage.and_then(|u| u.quota), Some(used + 10));
    }

    #[tokio::test]
    async fn a_second_507_after_a_drop_stops_the_writer() {
        let mut r = rig();
        r.cadence.set_flush(true);
        for seq in 1..=2 {
            add_row(&r.conn, seq, 100);
            assert_eq!(r.tick().await.chunks, seq);
        }
        // Room for one more 64 KiB chunk once the oldest goes.
        let used = r.fake.s().used();
        r.fake.s().quota = Some(used + 10);
        add_row(&r.conn, 3, 100);
        let full = r.tick().await;
        assert_eq!(
            (full.failed.as_deref(), full.dropped, full.stopped.clone()),
            (Some(E_STORAGE_FULL), 1, None),
            "{full:?}"
        );
        assert_eq!(r.own_listed(), vec![2]);
        // The instance shrank the quota meanwhile: the retry is refused again.
        r.fake.s().quota = Some(10);
        let again = r.tick().await;
        assert_eq!(
            (again.stopped.as_deref(), again.dropped),
            (Some(E_STORAGE_FULL), 1),
            "{again:?}"
        );
        assert_eq!(r.own_listed(), vec![2], "never a tick-by-tick wipe");
    }

    /// A chunk of this device that no manifest lists (a crash's, or a drop whose delete failed) is deleted at the start;
    /// a delete that fails is tried on a later tick. Listed chunks stay.
    #[tokio::test]
    async fn an_orphan_whose_delete_failed_is_deleted_on_a_later_tick() {
        let mut r = rig();
        r.cadence.set_flush(true);
        add_row(&r.conn, 1, 100);
        assert_eq!(r.tick().await.chunks, 1);
        let device = r.fake.device;
        {
            let mut s = r.fake.s();
            s.chunks.insert((device, 77), vec![7; 100]);
            s.fail_deletes = true;
        }
        // A restart: the sweep is owed again.
        let (tx, reports) = watch::channel(ArchiveReport::default());
        r.writer = Writer::new(
            r.core.clone(),
            r.fake.clone(),
            device,
            tx,
            r.cadence.clone(),
            None,
        );
        r.reports = reports;
        let failed = r.tick().await;
        assert_eq!(failed.swept, 0);
        assert!(r.fake.s().chunks.contains_key(&(device, 77)));
        r.fake.s().fail_deletes = false;
        let swept = r.tick().await;
        assert_eq!(swept.swept, 1, "{swept:?}");
        let left: Vec<u64> = r.fake.s().chunks.keys().map(|k| k.1).collect();
        assert_eq!(left, vec![1], "the listed chunk stays");
    }

    // ---- a new own device (protocol/06 § Archive, "A new own device") --------------------------------------------

    /// The instance's clock in these tests, far from any daily slot's edge that matters (the slot rule needs a day).
    const ADD_NOW: u64 = 1_800_000_000;
    const NEW: [u8; 16] = [0x61; 16];
    const NEWER: [u8; 16] = [0x62; 16];

    fn entry(device: [u8; 16], added_at: u64, revoked: bool) -> OwnEntry {
        OwnEntry {
            device,
            added_at,
            revoked,
        }
    }

    /// The own list with this device (added a month ago) and `others`.
    fn own_list(r: &Rig, others: &[OwnEntry]) -> Vec<OwnEntry> {
        let mut list = vec![entry(r.fake.device, ADD_NOW - 30 * DAY, false)];
        list.extend_from_slice(others);
        list
    }

    /// A writer over `r`'s core and instance as a restart makes it, keeping its state in `dir`.
    fn restart(r: &mut Rig, dir: Option<&Path>) {
        let (tx, reports) = watch::channel(ArchiveReport::default());
        r.writer = Writer::new(
            r.core.clone(),
            r.fake.clone(),
            r.fake.device,
            tx,
            r.cadence.clone(),
            dir,
        );
        r.reports = reports;
    }

    /// An own device added an hour ago is answered at the next tick with the entries that wait (the slot is a day
    /// away), once: the same list again, and a later refresh of it, upload nothing more. Another device added later is
    /// answered on its own.
    #[tokio::test]
    async fn a_new_own_device_is_answered_once_with_an_upload_at_the_next_tick() {
        let mut r = rig();
        r.cadence.set_now(ADD_NOW);
        add_row(&r.conn, 1, 200);
        assert_eq!(r.tick().await.chunks, 0, "the slot is a day away");
        let list = own_list(&r, &[entry(NEW, ADD_NOW - 3600, false)]);
        r.writer.note_own_list(&list).await;
        let report = r.tick().await;
        assert_eq!(
            (report.chunks, report.failed.clone()),
            (1, None),
            "{report:?}"
        );
        assert_eq!(r.own_listed(), vec![1]);
        // Nothing new: the answer is over.
        assert_eq!(r.tick().await.chunks, 1);
        add_row(&r.conn, 2, 200);
        r.writer.note_own_list(&list).await;
        assert_eq!(r.tick().await.chunks, 1, "answered already");
        r.writer.note_own_list(&list).await;
        assert_eq!(r.tick().await.chunks, 1, "a replayed list answers nothing");
        let later = own_list(
            &r,
            &[
                entry(NEW, ADD_NOW - 3600, false),
                entry(NEWER, ADD_NOW - 60, false),
            ],
        );
        r.writer.note_own_list(&later).await;
        assert_eq!(r.tick().await.chunks, 2, "the next device is answered");
    }

    /// A list that only revokes answers nothing: a revoked device (even one added within the window) and the revocation
    /// of an old one.
    #[tokio::test]
    async fn a_list_that_only_revokes_answers_nothing() {
        let mut r = rig();
        r.cadence.set_now(ADD_NOW);
        add_row(&r.conn, 1, 200);
        r.writer
            .note_own_list(&own_list(
                &r,
                &[
                    entry(NEW, ADD_NOW - 3600, true),
                    entry(NEWER, ADD_NOW - 40 * DAY, true),
                ],
            ))
            .await;
        for _ in 0..3 {
            assert_eq!(r.tick().await.chunks, 0);
        }
        assert_eq!(r.fake.s().chunk_puts, 0, "nothing went up");
    }

    /// The store's value of [`ANSWERED_KEY`].
    fn answered_value(r: &Rig) -> Option<String> {
        let raw = r.core.lock().unwrap().settings().unwrap();
        setting_of(&raw, ANSWERED_KEY).unwrap()
    }

    /// The answered devices are kept in the store's encrypted settings, never in a plaintext file: after a restart the
    /// same list (a ready reads it again) uploads nothing.
    #[tokio::test]
    async fn an_answered_device_is_not_answered_again_after_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = rig();
        restart(&mut r, Some(dir.path()));
        r.cadence.set_now(ADD_NOW);
        add_row(&r.conn, 1, 200);
        let list = own_list(&r, &[entry(NEW, ADD_NOW - 3600, false)]);
        r.writer.note_own_list(&list).await;
        assert_eq!(r.tick().await.chunks, 1);
        assert_eq!(
            answered_value(&r),
            Some(format!(
                "2:{}:{}",
                ADD_NOW - NEW_DEVICE_WINDOW,
                crate::state::hex(&NEW)
            )),
            "kept in the store"
        );
        restart(&mut r, Some(dir.path()));
        add_row(&r.conn, 2, 200);
        r.writer.note_own_list(&list).await;
        for _ in 0..2 {
            assert_eq!(r.tick().await.chunks, 0, "not after a restart");
        }
        assert_eq!(r.fake.s().chunk_puts, 1);
    }

    /// PR #338 review: the answered set's cutoff only rises, so an instance that sets its clock back cannot make an
    /// answered device look new once the set no longer keeps it. B is answered; C, added 49 hours later, is answered
    /// then, and B (now past the window) leaves the set; the clock goes back to when B was new, and B is not answered
    /// again, nor after a restart.
    #[tokio::test]
    async fn a_clock_set_back_does_not_answer_a_device_twice() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = rig();
        restart(&mut r, Some(dir.path()));
        let b = entry(NEW, ADD_NOW - 3600, false);
        r.cadence.set_now(ADD_NOW);
        add_row(&r.conn, 1, 200);
        r.writer.note_own_list(&own_list(&r, &[b])).await;
        assert_eq!(r.tick().await.chunks, 1, "B answered");
        assert_eq!(r.tick().await.chunks, 1, "nothing new: the drain is over");
        let later = ADD_NOW + 49 * 3600;
        let c = entry(NEWER, later - 3600, false);
        r.cadence.set_now(later);
        add_row(&r.conn, 2, 200);
        r.writer.note_own_list(&own_list(&r, &[b, c])).await;
        assert_eq!(r.tick().await.chunks, 2, "C answered");
        assert_eq!(r.tick().await.chunks, 2, "nothing new: the drain is over");
        let kept = answered_value(&r).unwrap();
        assert!(
            !kept.contains(&crate::state::hex(&NEW)),
            "B left the set: {kept}"
        );
        for restarted in [false, true] {
            if restarted {
                restart(&mut r, Some(dir.path()));
            }
            // The instance's clock back to when B was an hour old: B looks new.
            r.cadence.set_now(ADD_NOW);
            add_row(&r.conn, if restarted { 4 } else { 3 }, 200);
            r.writer.note_own_list(&own_list(&r, &[b, c])).await;
            // The instance's count: a restart starts the writer's own report again.
            r.tick().await;
            assert_eq!(
                r.fake.s().chunk_puts,
                2,
                "B not answered again (restarted: {restarted})"
            );
        }
    }

    /// A kept value that does not read (empty, or not `1:` and hex ids) answers nothing.
    #[tokio::test]
    async fn an_unreadable_answered_value_answers_nothing() {
        for bad in ["", "1:abc", "2:", "garbage"] {
            let mut r = rig();
            r.core
                .lock()
                .unwrap()
                .setting_put(ANSWERED_KEY, bad)
                .unwrap();
            r.cadence.set_now(ADD_NOW);
            add_row(&r.conn, 1, 200);
            r.writer
                .note_own_list(&own_list(&r, &[entry(NEW, ADD_NOW - 3600, false)]))
                .await;
            assert_eq!(r.tick().await.chunks, 0, "{bad:?}");
        }
    }

    /// The first start of this release answers no device added before the 48-hour window (the answered set is empty
    /// then), nor one listed before this device was (this device's sign-in list did not add it).
    #[tokio::test]
    async fn the_first_start_answers_no_device_added_long_ago() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = rig();
        restart(&mut r, Some(dir.path()));
        r.cadence.set_now(ADD_NOW);
        add_row(&r.conn, 1, 200);
        r.writer
            .note_own_list(&own_list(
                &r,
                &[
                    entry(NEW, ADD_NOW - NEW_DEVICE_WINDOW - 1, false),
                    entry(NEWER, ADD_NOW - 3 * DAY, false),
                ],
            ))
            .await;
        assert_eq!(r.tick().await.chunks, 0, "older than 48 hours");
        // A device signed in an hour ago finds one added two hours ago: listed before it, so no list it took added it.
        let me = entry(r.fake.device, ADD_NOW - 3600, false);
        r.writer
            .note_own_list(&[me, entry(NEW, ADD_NOW - 7200, false)])
            .await;
        assert_eq!(r.tick().await.chunks, 0, "listed before this device");
        assert_eq!(r.fake.s().chunk_puts, 0);
    }

    /// The answer drains the new entries one chunk a tick, at most [`DRAIN`] chunks; then the slot rule applies again,
    /// from the next new entry.
    #[tokio::test]
    async fn the_answer_drains_at_most_eight_chunks_then_the_slot_rule_applies() {
        let mut r = rig();
        r.cadence.set_now(ADD_NOW);
        r.writer
            .note_own_list(&own_list(&r, &[entry(NEW, ADD_NOW - 3600, false)]))
            .await;
        for n in 1..=u64::from(DRAIN) {
            add_row(&r.conn, n, 200);
            let report = r.tick().await;
            assert_eq!(
                (report.chunks, report.failed.clone()),
                (n, None),
                "{report:?}"
            );
        }
        let last = u64::from(DRAIN) + 1;
        add_row(&r.conn, last, 200);
        assert_eq!(r.tick().await.chunks, u64::from(DRAIN), "the drain is over");
        r.cadence.set_now(slot_due(ADD_NOW, r.writer.slot) - 1);
        assert_eq!(r.tick().await.chunks, u64::from(DRAIN));
        r.cadence.set_now(slot_due(ADD_NOW, r.writer.slot));
        assert_eq!(r.tick().await.chunks, last, "at the slot");
    }

    /// A tick with nothing new ends the drain early: a later entry waits for the slot.
    #[tokio::test]
    async fn the_drain_ends_at_the_first_tick_with_nothing_new() {
        let mut r = rig();
        r.cadence.set_now(ADD_NOW);
        add_row(&r.conn, 1, 200);
        r.writer
            .note_own_list(&own_list(&r, &[entry(NEW, ADD_NOW - 3600, false)]))
            .await;
        assert_eq!(r.tick().await.chunks, 1);
        assert_eq!(r.tick().await.chunks, 1, "nothing new");
        add_row(&r.conn, 2, 200);
        assert_eq!(r.tick().await.chunks, 1, "the slot rule again");
    }

    /// With no new entries nothing is uploaded (no chunk, no manifest), and the device counts as answered: an entry
    /// written after it waits for the slot.
    #[tokio::test]
    async fn with_no_new_entries_nothing_is_uploaded_and_the_device_is_answered() {
        let mut r = rig();
        r.cadence.set_now(ADD_NOW);
        r.writer
            .note_own_list(&own_list(&r, &[entry(NEW, ADD_NOW - 3600, false)]))
            .await;
        assert_eq!(r.tick().await.chunks, 0);
        let puts = {
            let s = r.fake.s();
            (s.chunk_puts, s.manifest_puts)
        };
        assert_eq!(puts, (0, 0), "nothing went up");
        add_row(&r.conn, 1, 200);
        assert_eq!(r.tick().await.chunks, 0, "answered with nothing");
        assert_eq!(r.fake.s().chunk_puts, 0);
    }

    // ---- the restore, and the edits it leaves without a message ------------------------------------------------

    const OTHER: [u8; 16] = [0x45; 16];

    /// What the client tells the restore, and what the restore tells the client.
    struct Sink {
        /// Set: the join pass may join [`OTHER`]'s channel, which adds its group to this store.
        join_into: std::sync::Mutex<Option<Conn>>,
        /// The channels the join pass joined.
        joined: std::sync::Mutex<Vec<[u8; 16]>>,
        /// Every count still to join it was told.
        left: std::sync::Mutex<Vec<u32>>,
        groups: std::sync::Mutex<BTreeSet<[u8; 16]>>,
        /// How often the restore asked for the groups (once a round).
        asked: std::sync::atomic::AtomicU64,
        state: std::sync::Mutex<RestoreState>,
        ended: watch::Sender<u64>,
        imports: Ongoing,
    }

    #[async_trait::async_trait]
    impl super::super::restore_join::JoinPort for Sink {
        async fn target(&self, channel: [u8; 16]) -> super::super::restore_join::Target {
            use super::super::restore_join::Target;
            if self.join_into.lock().unwrap().is_some() && channel == OTHER {
                Target::Text
            } else {
                Target::Unknown
            }
        }
        async fn join(
            &self,
            channel: [u8; 16],
            _target: super::super::restore_join::Target,
        ) -> super::super::restore_join::Joined {
            self.joined.lock().unwrap().push(channel);
            if let Some(conn) = self.join_into.lock().unwrap().as_ref() {
                add_other(conn);
            }
            self.groups.lock().unwrap().insert(channel);
            super::super::restore_join::Joined::Joined
        }
        fn joining(&self, left: u32) {
            self.left.lock().unwrap().push(left);
        }
    }

    #[async_trait::async_trait]
    impl RestoreSink for Sink {
        async fn groups(&self) -> BTreeSet<[u8; 16]> {
            self.asked.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            self.groups.lock().unwrap().clone()
        }
        async fn restored(&self) {}
        fn publish(&self, state: RestoreState) {
            if matches!(state, RestoreState::Running { .. }) {
                assert!(self.imports.any(), "the search index waits");
            }
            *self.state.lock().unwrap() = state;
        }
        fn ended(&self) {
            self.ended.send_modify(|n| *n += 1);
        }
    }

    /// A device that owes a restore of an archive whose chunk 1 has a message, chunk 2 its edit, and chunk 3 a message
    /// of [`OTHER`], which the device does not hold. The store has none of them.
    struct Owed {
        core: CoreHandle,
        conn: Conn,
        fake: Arc<Fake>,
        sink: Arc<Sink>,
        dir: tempfile::TempDir,
        report: watch::Sender<ArchiveReport>,
        clock: Arc<Cadence>,
        /// Chunks the instance stores that no manifest lists yet ([`Owed::list_later`] lists them).
        later: Vec<ChunkRef>,
    }

    /// The restore's clock in these tests: 2026-12-30 12:00 UTC.
    const NOW: u64 = 1_798_632_000;

    fn add_other(conn: &Conn) {
        conn.lock()
            .unwrap()
            .execute(
                "INSERT INTO app_groups (group_id, kind, target_id, state) VALUES (?1, 1, ?1, 1)",
                [OTHER.as_slice()],
            )
            .unwrap();
    }

    /// The follow window is over: the restore ends as soon as nothing waits for a group.
    fn owed() -> Owed {
        owed_with(&[], 0)
    }

    /// [`owed`], and messages `later` in chunks of their own that the instance stores and no manifest lists yet; the
    /// restore follows the manifest until `follow_until`.
    fn owed_with(later: &[([u8; 16], u8)], follow_until: u64) -> Owed {
        use dilla_core::envelope::{Envelope, EnvelopeType};
        use dilla_core::ids::MsgId;
        let (core, conn, device) = ready();
        add_other(&conn);
        let fake = Fake::new(device);
        let mut rows = vec![
            (GROUP, 1u8, EnvelopeType::Message, None),
            (GROUP, 2, EnvelopeType::Edit, Some(1u8)),
            (OTHER, 3, EnvelopeType::Message, None),
        ];
        rows.extend(
            later
                .iter()
                .map(|&(group, id)| (group, id, EnvelopeType::Message, None)),
        );
        let mut list = Vec::new();
        for (group, id, kind, reply_to) in rows {
            let reply_to = reply_to.map(|id| MsgId::from_bytes([id; 16]));
            let envelope = Envelope {
                msg_id: MsgId::from_bytes([id; 16]),
                reply_to,
                v: 1,
                kind,
                thread_id: None,
                body: "comet".to_owned(),
                attachments: Vec::new(),
                previews: Vec::new(),
                k_f: [6; 32],
            };
            conn.lock()
                .unwrap()
                .execute(
                    "INSERT INTO app_messages (group_id, seq, epoch, recv_ts, status, sender_user, sender_device, \
                     msg_id, reply_to, type, body, envelope, franking_tag) \
                     VALUES (?1, ?2, 3, 1000, 0, ?3, ?3, ?4, ?5, ?6, 'comet', ?7, x'00')",
                    rusqlite::params![
                        group.as_slice(),
                        id,
                        PEER.as_slice(),
                        [id; 16].as_slice(),
                        reply_to.as_ref().map(|id| id.as_bytes().as_slice()),
                        kind.as_u8(),
                        envelope.encode().unwrap(),
                    ],
                )
                .unwrap();
            let mut c = core.lock().unwrap();
            let raw = c.archive_chunk_build(MAX_PLAIN).unwrap().unwrap();
            let (seq, stored) = version_and_bytes(&raw).unwrap();
            c.archive_chunk_uploaded(seq).unwrap();
            assert_eq!(seq, u64::from(id));
            list.push((device, seq, sha256(&stored)));
            fake.s().chunks.insert((device, seq), stored);
        }
        let later = list.split_off(3);
        {
            let mut c = core.lock().unwrap();
            let object = c.archive_manifest_seal(&encode_chunks(&list), 1).unwrap();
            c.archive_manifest_staged_uploaded(1, &sha256(&object))
                .unwrap();
            fake.s().manifest = Some(Versioned { object, version: 1 });
        }
        conn.lock()
            .unwrap()
            .execute_batch(
                "DELETE FROM app_messages; DELETE FROM app_groups WHERE target_id = group_id",
            )
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        mark_restore_owed_until(&mut core.lock().unwrap(), follow_until).unwrap();
        let clock = Arc::new(Cadence::default());
        clock.set_now(NOW);
        Owed {
            core,
            conn,
            fake,
            sink: Arc::new(Sink {
                join_into: std::sync::Mutex::default(),
                joined: std::sync::Mutex::default(),
                left: std::sync::Mutex::default(),
                groups: std::sync::Mutex::new(BTreeSet::from([GROUP])),
                asked: std::sync::atomic::AtomicU64::new(0),
                state: std::sync::Mutex::default(),
                ended: watch::channel(0).0,
                imports: Ongoing::default(),
            }),
            dir,
            report: watch::channel(ArchiveReport::default()).0,
            clock,
            later,
        }
    }

    impl Owed {
        /// Takes chunk `seq` out of the archive, which a newer manifest does not list either.
        fn without(&self, seq: u64) {
            let mut c = self.core.lock().unwrap();
            let raw = value::decode(&c.archive_manifest_held().unwrap().unwrap()).unwrap();
            let mut list = decode_chunks(&at_least(&raw, 2).unwrap()[1]).unwrap();
            list.retain(|chunk| chunk.1 != seq);
            let object = c.archive_manifest_seal(&encode_chunks(&list), 2).unwrap();
            c.archive_manifest_staged_uploaded(2, &sha256(&object))
                .unwrap();
            self.fake.s().manifest = Some(Versioned { object, version: 2 });
        }

        /// A newer manifest lists the later chunks too, as the writer leaves it held after the next tick.
        fn list_later(&self) {
            let mut c = self.core.lock().unwrap();
            let raw = value::decode(&c.archive_manifest_held().unwrap().unwrap()).unwrap();
            let version = uint(&at_least(&raw, 2).unwrap()[0]).unwrap() + 1;
            let mut list = decode_chunks(&at_least(&raw, 2).unwrap()[1]).unwrap();
            list.extend(self.later.iter().copied());
            let object = c
                .archive_manifest_seal(&encode_chunks(&list), version)
                .unwrap();
            c.archive_manifest_staged_uploaded(version, &sha256(&object))
                .unwrap();
            self.fake.s().manifest = Some(Versioned { object, version });
        }

        /// The readable message `seq`s of `group` in the store.
        fn messages(&self, group: [u8; 16]) -> Vec<i64> {
            let conn = self.conn.lock().unwrap();
            let mut q = conn
                .prepare(
                    "SELECT seq FROM app_messages WHERE group_id = ?1 AND type = 0 AND status = 0 \
                     AND body = 'comet' ORDER BY seq",
                )
                .unwrap();
            let rows = q.query_map([group.as_slice()], |r| r.get(0)).unwrap();
            rows.collect::<Result<_, _>>().unwrap()
        }

        /// Waits until `seq` of `group` is stored and no import runs.
        async fn imported(&self, group: [u8; 16], seq: i64) {
            let wait = async {
                while !self.messages(group).contains(&seq) || self.sink.imports.any() {
                    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                }
            };
            tokio::time::timeout(std::time::Duration::from_secs(20), wait)
                .await
                .expect("imported");
        }

        fn run(&self) -> (mpsc::UnboundedSender<()>, tokio::task::JoinHandle<bool>) {
            let (nudge, nudges) = mpsc::unbounded_channel();
            let run = run_restore(
                self.core.clone(),
                self.fake.clone(),
                self.sink.clone(),
                nudges,
                self.report.clone(),
                self.sink.imports.clone(),
                self.clock.clone(),
                || false,
            );
            (nudge, tokio::spawn(run))
        }

        async fn attempt_ended(&self) {
            let mut ended = self.sink.ended.subscribe();
            let wait = ended.wait_for(|n| *n > 0);
            tokio::time::timeout(std::time::Duration::from_secs(20), wait)
                .await
                .expect("the attempt ends")
                .unwrap();
        }

        async fn finished(run: tokio::task::JoinHandle<bool>) -> bool {
            tokio::time::timeout(std::time::Duration::from_secs(20), run)
                .await
                .expect("the restore ends")
                .unwrap()
        }

        fn state(&self) -> RestoreState {
            self.sink.state.lock().unwrap().clone()
        }

        fn edit_passes(&self) -> u64 {
            self.report.borrow().edit_passes
        }

        /// The seqs of the edits in the store.
        fn edits(&self) -> Vec<i64> {
            let conn = self.conn.lock().unwrap();
            let mut q = conn
                .prepare("SELECT seq FROM app_messages WHERE type = 1 ORDER BY seq")
                .unwrap();
            let rows = q.query_map([], |r| r.get(0)).unwrap();
            rows.collect::<Result<_, _>>().unwrap()
        }
    }

    /// protocol/06 § Restore, "Joining for waiting entries": chunk 3's message waits for [`OTHER`], which this device does
    /// not hold. After the round of imports the join pass joins that channel (and no other), and the next round imports
    /// the chunk again: the message is stored and the restore ends.
    #[tokio::test]
    async fn the_restore_joins_the_channel_its_waiting_entries_name() {
        let o = owed_with(&[], NOW + FOLLOW);
        *o.sink.join_into.lock().unwrap() = Some(o.conn.clone());
        let (_nudge, run) = o.run();
        o.imported(OTHER, 3).await;
        assert_eq!(*o.sink.joined.lock().unwrap(), vec![OTHER]);
        // Nothing is still to join: the phones' card gives way to Done.
        assert_eq!(o.sink.left.lock().unwrap().last(), Some(&0));
        run.abort();
    }

    /// Re-review 2: the restore loop wakes for the join pass's own next pass: a pass cut at its cap is followed
    /// [`super::super::restore_join::PAUSE`] later, not at [`RESTORE_RETRY`]; a backoff longer than that waits for the
    /// manifest's look; after the window nothing times.
    #[tokio::test(start_paused = true)]
    async fn the_loop_wakes_for_a_cut_join_pass() {
        use super::super::restore_join::{JoinPort, Joined, PAUSE, Target};
        struct Refusing;
        #[async_trait::async_trait]
        impl JoinPort for Refusing {
            async fn target(&self, _channel: [u8; 16]) -> Target {
                Target::Text
            }
            async fn join(&self, _channel: [u8; 16], _target: Target) -> Joined {
                Joined::Dropped
            }
        }
        let mut joins = JoinPass::default();
        let waiting: Vec<([u8; 16], u64)> = (0..45u8).map(|n| ([n; 16], 1)).collect();
        joins.note(&waiting);
        joins.run(&Refusing).await;
        assert_eq!(
            idle_wake(true, joins.wait()),
            Some(PAUSE),
            "the rest, 2 s on"
        );
        assert_eq!(idle_wake(true, None), Some(RESTORE_RETRY));
        assert_eq!(
            idle_wake(true, Some(RESTORE_RETRY * 10)),
            Some(RESTORE_RETRY)
        );
        assert_eq!(idle_wake(false, joins.wait()), None, "after the window");
    }

    /// I1: after the follow window the join pass does not run at all: the chunk that waits for [`OTHER`] stays pending,
    /// for a group change, and nothing is joined.
    #[tokio::test]
    async fn after_the_follow_window_nothing_is_joined() {
        let o = owed();
        *o.sink.join_into.lock().unwrap() = Some(o.conn.clone());
        let (_nudge, run) = o.run();
        o.attempt_ended().await;
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert!(
            o.sink.joined.lock().unwrap().is_empty(),
            "no join after the window"
        );
        assert_eq!(
            *o.sink.left.lock().unwrap(),
            vec![0],
            "the window over: nothing is still to join"
        );
        assert!(!o.messages(OTHER).contains(&3));
        assert!(!run.is_finished(), "the chunk still waits for its group");
        run.abort();
    }

    /// The message's chunk is missing: its edit is restored, and goes when the restore is over.
    #[tokio::test]
    async fn a_finished_restore_settles_the_edits() {
        let r = owed();
        r.without(3);
        r.fake.s().chunks.remove(&(r.fake.device, 1));
        let (_nudge, run) = r.run();
        assert!(Owed::finished(run).await, "settled");
        let gaps = vec![(DeviceId(r.fake.device), 1)];
        assert_eq!(r.state(), RestoreState::Done { gaps });
        assert_eq!(r.edits(), [0; 0]);
        assert_eq!(r.edit_passes(), 1);
    }

    /// A chunk waits for a group, so its rows are still to come: no edit goes until it is read.
    #[tokio::test]
    async fn a_restore_that_waits_for_a_group_settles_nothing() {
        let r = owed();
        r.fake.s().chunks.remove(&(r.fake.device, 1));
        let (nudge, run) = r.run();
        r.attempt_ended().await;
        assert!(restore_owed(&r.core.lock().unwrap()), "chunk 3 waits");
        assert_eq!(r.edit_passes(), 0);
        assert_eq!(r.edits(), [2]);
        add_other(&r.conn);
        r.sink.groups.lock().unwrap().insert(OTHER);
        nudge.send(()).unwrap();
        assert!(Owed::finished(run).await, "settled");
        assert!(!restore_owed(&r.core.lock().unwrap()));
        assert_eq!(r.edits(), [0; 0]);
        assert_eq!(r.edit_passes(), 1);
    }

    /// The message's chunk could not be read, and may be at the next attempt.
    #[tokio::test]
    async fn a_failed_restore_settles_nothing() {
        let r = owed();
        r.without(3);
        r.fake.s().fail_gets.insert(1);
        let (nudge, run) = r.run();
        r.attempt_ended().await;
        drop(nudge);
        assert!(!Owed::finished(run).await, "nothing settled");
        assert_eq!(r.state(), RestoreState::Idle);
        assert!(restore_owed(&r.core.lock().unwrap()));
        assert_eq!(r.edits(), [2]);
        assert_eq!(r.edit_passes(), 0);
    }

    // ---- following the manifest after the restore (plan-new-device-history T4) ------------------------------------

    /// A chunk another device lists after this one's restore was done is imported, as long as the device follows.
    #[tokio::test]
    async fn a_chunk_listed_after_the_restore_is_imported_while_following() {
        let r = owed_with(&[(GROUP, 4)], NOW + FOLLOW);
        r.without(3);
        let (nudge, run) = r.run();
        r.attempt_ended().await;
        r.imported(GROUP, 1).await;
        assert_eq!(r.messages(GROUP), [1]);
        assert_eq!(r.state(), RestoreState::Done { gaps: Vec::new() });
        // Still owed: the device follows the manifest.
        assert!(restore_owed(&r.core.lock().unwrap()));
        assert!(!run.is_finished());
        r.list_later();
        nudge.send(()).unwrap();
        r.imported(GROUP, 4).await;
        assert_eq!(r.messages(GROUP), [1, 4]);
        // The edits wait while it follows: a later chunk may hold their message.
        assert_eq!(r.edit_passes(), 0);
        // The window ends: the marker goes and the edits are settled.
        r.clock.set_now(NOW + FOLLOW);
        nudge.send(()).unwrap();
        assert!(Owed::finished(run).await, "settled");
        assert!(!restore_owed(&r.core.lock().unwrap()));
        assert_eq!(r.edit_passes(), 1);
    }

    /// 72 hours after the sign-in nothing more is followed.
    #[tokio::test]
    async fn after_the_window_a_later_chunk_is_not_followed() {
        let r = owed_with(&[(GROUP, 4)], NOW + FOLLOW);
        r.without(3);
        let (nudge, run) = r.run();
        r.attempt_ended().await;
        r.imported(GROUP, 1).await;
        // Stopped, and started again once the window is over and another device listed a chunk.
        drop(nudge);
        assert!(!Owed::finished(run).await);
        r.clock.set_now(NOW + FOLLOW + 1);
        r.list_later();
        let (_nudge, run) = r.run();
        assert!(Owed::finished(run).await, "settled");
        assert_eq!(r.messages(GROUP), [1]);
        assert!(!restore_owed(&r.core.lock().unwrap()));
    }

    /// A later chunk for a group this device does not hold yet waits (it is not marked tried), also across a restart,
    /// and is imported once the group comes.
    #[tokio::test]
    async fn a_later_chunk_for_a_group_not_held_yet_is_retried() {
        let r = owed_with(&[(OTHER, 4)], NOW + FOLLOW);
        r.without(3);
        let (nudge, run) = r.run();
        r.attempt_ended().await;
        r.list_later();
        nudge.send(()).unwrap();
        // The round that tried it ends; then the device restarts.
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        while r.sink.imports.any() {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        drop(nudge);
        assert!(!Owed::finished(run).await);
        assert_eq!(r.messages(OTHER), [0; 0]);
        let (nudge, run) = r.run();
        add_other(&r.conn);
        r.sink.groups.lock().unwrap().insert(OTHER);
        nudge.send(()).unwrap();
        r.imported(OTHER, 4).await;
        assert_eq!(r.messages(OTHER), [4]);
        run.abort();
    }

    /// A chunk listed later that names a message this device holds as removed: the removal wins (R54).
    #[tokio::test]
    async fn a_later_chunk_does_not_bring_back_a_removed_message() {
        let r = owed_with(&[(GROUP, 4), (GROUP, 5)], NOW + FOLLOW);
        r.without(3);
        r.conn
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO app_removal_tombstones (group_id, seq, revision) VALUES (?1, 4, 1)",
                [GROUP.as_slice()],
            )
            .unwrap();
        let (nudge, run) = r.run();
        r.attempt_ended().await;
        r.list_later();
        nudge.send(()).unwrap();
        r.imported(GROUP, 5).await;
        assert_eq!(r.messages(GROUP), [1, 5]);
        run.abort();
    }

    /// A marker an older version wrote, which names chunks that waited, owes the whole archive again: the import skips
    /// what is there, so nothing comes twice, and what was missing comes.
    #[tokio::test]
    async fn an_old_marker_owes_the_whole_archive_and_nothing_comes_twice() {
        let r = owed();
        r.without(3);
        let (_nudge, run) = r.run();
        assert!(Owed::finished(run).await);
        assert_eq!(r.messages(GROUP), [1]);
        let count = || -> i64 {
            r.conn
                .lock()
                .unwrap()
                .query_row("SELECT count(*) FROM app_messages", [], |q| q.get(0))
                .unwrap()
        };
        let before = count();
        // The old format: the chunk list alone, naming chunk 2 only.
        let raw = value::decode(
            &r.core
                .lock()
                .unwrap()
                .archive_manifest_held()
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        let list = decode_chunks(&at_least(&raw, 2).unwrap()[1]).unwrap();
        let two: Vec<_> = list.iter().filter(|c| c.1 == 2).copied().collect();
        // As an older version left it, in a plaintext file: the start moves it into the store.
        std::fs::write(r.dir.path().join(RESTORE_MARKER), encode_chunks(&two)).unwrap();
        migrate_marker_file(&mut r.core.lock().unwrap(), r.dir.path());
        assert!(!r.dir.path().join(RESTORE_MARKER).exists());
        r.conn
            .lock()
            .unwrap()
            .execute("DELETE FROM app_messages WHERE seq = 1", [])
            .unwrap();
        let (_nudge, run) = r.run();
        assert!(Owed::finished(run).await);
        // Chunk 1, which the old marker did not name, came back; nothing is there twice.
        assert_eq!(r.messages(GROUP), [1]);
        assert_eq!(count(), before);
    }

    /// A restart resumes from the marker the store keeps: the chunk that waits for [`OTHER`] is kept pending there (no
    /// whole restore owed any more), and the next run, once the group is held, imports it and ends.
    #[tokio::test]
    async fn a_restart_resumes_from_the_stored_marker() {
        let r = owed();
        let (_nudge, run) = r.run();
        r.attempt_ended().await;
        r.imported(GROUP, 1).await;
        run.abort();
        let kept = read_marker(&r.core.lock().unwrap()).expect("still owed");
        assert!(!kept.whole, "the whole archive was gone through");
        assert_eq!(kept.pending.len(), 1, "the chunk for OTHER waits");
        assert!(!r.dir.path().join(RESTORE_MARKER).exists(), "never a file");
        add_other(&r.conn);
        r.sink.groups.lock().unwrap().insert(OTHER);
        let (_nudge, run) = r.run();
        r.imported(OTHER, 3).await;
        assert!(Owed::finished(run).await);
        assert_eq!(
            read_marker(&r.core.lock().unwrap()),
            None,
            "done: the marker is gone"
        );
    }

    /// While following, a chunk this device uploaded itself is not downloaded: its entries are in the store already.
    #[tokio::test]
    async fn a_later_chunk_this_device_wrote_is_not_downloaded() {
        use std::sync::atomic::Ordering;
        let r = owed_with(&[(GROUP, 4)], NOW + FOLLOW);
        r.without(3);
        let (nudge, run) = r.run();
        r.attempt_ended().await;
        r.imported(GROUP, 1).await;
        // The later chunk is the restoring device's own (in this rig the core is the only writer).
        *r.fake.restorer.lock().unwrap() = r.fake.device;
        r.list_later();
        let asked = r.sink.asked.load(Ordering::Acquire);
        nudge.send(()).unwrap();
        // The round that saw the newer manifest is over once the next one asks for the groups.
        let wait = async {
            while r.sink.asked.load(Ordering::Acquire) < asked + 2 {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(std::time::Duration::from_secs(20), wait)
            .await
            .expect("a round");
        assert!(
            !r.fake.s().gets.iter().any(|g| g.1 == 4),
            "its own chunk was fetched"
        );
        run.abort();
    }

    /// An account with no history archive says so: not `Done`, which would claim a restore.
    #[tokio::test]
    async fn an_account_without_an_archive_reads_no_archive() {
        let r = owed();
        r.fake.s().manifest = None;
        let (_nudge, run) = r.run();
        assert!(Owed::finished(run).await);
        assert_eq!(r.state(), RestoreState::NoArchive);
    }
}
