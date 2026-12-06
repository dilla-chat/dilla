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
//! 2. At most one chunk a tick: `archive_chunk_build` (at most [`MAX_PLAIN`] of entries), `PUT /v1/backups/2/{seq}`.
//! 3. The manifest with the chunk added (the held list, every other device's entries as held), sealed at the served
//!    version + 1 and written under compare-and-swap. On a `409` the newer copy is fetched and opened, then the list is
//!    sealed again over it, at most [`ROUNDS`] times a tick. Only once the instance accepted a manifest listing the chunk
//!    is `archive_chunk_uploaded` called (ruling R46). After a rollback of the instance the device keeps writing at the
//!    served version + 1 ([`CLIMB`] writes a tick) until a write lands above its floor; only then is the chunk confirmed.
//! 4. A manifest a revocation staged (`device_list_revoke`, or an earlier pass that did not finish) is uploaded the same
//!    way, restaged over the served version when it is not that version + 1.
//!
//! A chunk or manifest PUT answered `507 E_STORAGE_FULL` records the instance's `[used, quota]`, drops this device's
//! oldest listed chunk from the manifest (a smaller manifest, which the quota never refuses), then deletes that chunk,
//! and the refused upload is tried again on the next tick (each further `507` drops one more of this device's chunks:
//! the archive keeps the newest history). With no chunk of its own left to drop, the writer stops until the next start.
//! A message too large for any chunk bucket (`E_CORE_LIMIT`) also stops it until the next start, reported once.
//!
//! After a crash between a chunk's PUT and its manifest, the next start finds the core's pending chunk: one the held
//! manifest lists is confirmed; one the instance stores is read back and listed; any other is built again (its rows may
//! then go twice, which a restore merges).
//!
//! **Restore** ([`run_restore`]), owed after a recovery-key sign-in ([`mark_restore_owed`]: a marker file in the data
//! directory, so a restore cut short by a quit runs again at the next start), started by the first ready pass of a device
//! that holds K_backup: the manifest is fetched and opened, every chunk it lists downloaded newest first and handed to
//! `archive_import`, and [`RestoreState`] published as it goes. Live sync runs beside it. A chunk that is missing, or
//! that the core reports as a gap, is listed in [`RestoreState::Done`]; nothing of it is stored. A network failure ends
//! the run with nothing claimed: the next ready runs it again (imports are idempotent).
//!
//! **Chunks for groups this device does not hold yet** (`unheld_group > 0`): a new device holds none of the account's
//! groups until it joins them (a Welcome, or opening the channel), so most of a restore's entries are unheld at first.
//! Such a chunk is kept (its device, `chunk_seq` and `blob_id`, never its bytes) in a pending list, written to the marker
//! file, so it survives a restart. While the list is not empty, every group change the engine reports nudges the
//! restore; it reads this device's groups and, when one appeared since its last import, downloads the pending chunks
//! again and imports them (the core takes what it now holds and skips what it took already). A chunk leaves the list
//! once an import finds no unheld entry in it; the marker goes with the last. A chunk whose groups this device never
//! joins stays pending, and costs nothing until a group appears.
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

use super::backups::{IndexRow, Live, Versioned};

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
/// The marker of an owed restore, in the instance's data directory.
pub const RESTORE_MARKER: &str = "archive-restore";

const E_CORE_LIMIT: &str = "E_CORE_LIMIT";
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
}

fn hex16(b: &[u8; 16]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn decode_err(e: value::DecodeError) -> ApiError {
    ApiError::local(0, "E_DECODE", e.0)
}

#[async_trait::async_trait]
impl ArchivePort for Live {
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
                &[&chunk_seq.to_string(), &hex16(device)],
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
                &[&chunk_seq.to_string(), &hex16(device)],
                NoBody,
                true,
            )
            .await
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
    Value::Array(
        sorted
            .into_iter()
            .map(|(d, s, b)| {
                Value::Array(vec![
                    Value::Bytes(d.to_vec()),
                    Value::Uint(s),
                    Value::Bytes(b.to_vec()),
                ])
            })
            .collect(),
    )
    .encode()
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
/// element whether it must be written over (its writer was revoked, or it is below this device's floor).
async fn open_served(
    c: &CoreHandle,
    port: &dyn ArchivePort,
) -> Result<(Option<u64>, bool), String> {
    let Some(served) = port.manifest().await.map_err(|e| api_code(&e))? else {
        return Ok((None, false));
    };
    let version = served.version;
    let object = served.object;
    match core(c, move |c| c.archive_manifest_open(&object, version)).await {
        Ok(_) => Ok((Some(version), false)),
        Err(code) if code == E_CORE_WRITER_REVOKED || code == E_CORE_ROLLBACK => {
            log::info!("archive: manifest v{version} is not taken ({code}); it is written over");
            Ok((Some(version), true))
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
}

impl Writer {
    pub fn new(
        core: CoreHandle,
        port: Arc<dyn ArchivePort>,
        device: [u8; 16],
        report: watch::Sender<ArchiveReport>,
    ) -> Self {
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
        }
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
        let (served, rewrite) = open_served(&self.core, self.port.as_ref()).await?;
        self.served = served;
        self.rewrite = rewrite;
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
        if self.chunk.is_none() {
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
                    log::warn!("archive: stopped until the next start ({code})");
                    self.stopped = Some(code);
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
                    self.over_quota(&e).await?;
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
            return match core(&self.core, move |c| c.archive_chunk_uploaded(seq)).await {
                Ok(()) | Err(_) => Ok(()),
            };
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
                return Err(E_CORE_ROLLBACK.to_owned());
            }
            let stored = if let Some((seq, blob)) = add {
                let mut list = held.map(|h| h.1).unwrap_or_default();
                list.push((self.device, seq, blob));
                let chunks = encode_chunks(&list);
                core(&self.core, move |c| {
                    c.archive_manifest_seal(&chunks, version)
                })
                .await?
            } else {
                let staged = core(&self.core, |c| c.archive_manifest_staged()).await?;
                match staged.map(|raw| version_and_bytes(&raw)).transpose()? {
                    Some((v, stored)) if v == version => stored,
                    // Nothing held: there is no list to restage.
                    _ if floor.is_none() => return Ok(()),
                    _ => {
                        let served = self.served.unwrap_or(0);
                        let raw =
                            core(&self.core, move |c| c.archive_manifest_restage(served)).await?;
                        version_and_bytes(&raw)?.1
                    }
                }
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
                    self.over_quota(&e).await?;
                    return Err(E_STORAGE_FULL.to_owned());
                }
                Err(e) => return Err(api_code(&e)),
            }
        }
    }

    /// A `507 E_STORAGE_FULL`: the instance's usage is recorded, and this device's oldest listed chunk is dropped from
    /// the manifest (written first, so no manifest ever lists a deleted chunk), then deleted. The refused upload is
    /// tried again on the next tick. With no chunk of its own to drop, the writer stops until the next start.
    async fn over_quota(&mut self, e: &ApiError) -> Result<(), String> {
        if let Some((used, quota)) = e.storage_usage() {
            self.report.send_modify(|r| {
                r.usage = Some(ArchiveUsage {
                    used,
                    quota: Some(quota),
                });
            });
        }
        log::warn!("archive: over the archive quota; this device's oldest chunk is dropped");
        let Some((_, list)) = held(&self.core).await? else {
            self.stopped = Some(E_STORAGE_FULL.to_owned());
            return Ok(());
        };
        let Some(oldest) = list
            .iter()
            .filter(|c| c.0 == self.device)
            .min_by_key(|c| c.1)
            .copied()
        else {
            self.stopped = Some(E_STORAGE_FULL.to_owned());
            return Ok(());
        };
        let kept: Vec<ChunkRef> = list
            .into_iter()
            .filter(|c| (c.0, c.1) != (oldest.0, oldest.1))
            .collect();
        let chunks = encode_chunks(&kept);
        let version = self.served.unwrap_or(0).saturating_add(1);
        let stored = core(&self.core, move |c| {
            c.archive_manifest_seal(&chunks, version)
        })
        .await?;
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
        self.port
            .delete_chunk(&oldest.0, oldest.1)
            .await
            .map_err(|e| api_code(&e))?;
        self.report.send_modify(|r| r.dropped += 1);
        Ok(())
    }
}

// ---- restore ------------------------------------------------------------------------------------------------------

/// A recovery-key sign-in owes a restore: the marker is written (empty: the whole archive) in `data_dir`.
pub fn mark_restore_owed(data_dir: &Path) -> std::io::Result<()> {
    write_marker(&data_dir.join(RESTORE_MARKER), &[])
}

fn write_marker(path: &Path, pending: &[ChunkRef]) -> std::io::Result<()> {
    let body = if pending.is_empty() {
        Vec::new()
    } else {
        encode_chunks(pending)
    };
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, body)?;
    std::fs::rename(&tmp, path)
}

/// What the marker says: `None` no restore is owed; `Some(empty)` the whole archive; else the chunks still pending.
fn read_marker(path: &Path) -> Option<Vec<ChunkRef>> {
    let raw = std::fs::read(path).ok()?;
    if raw.is_empty() {
        return Some(Vec::new());
    }
    // A marker that does not decode owes the whole restore again (imports are idempotent).
    Some(
        value::decode(&raw)
            .ok()
            .and_then(|v| decode_chunks(&v).ok())
            .unwrap_or_default(),
    )
}

/// Whether `data_dir` owes a restore.
pub fn restore_owed(data_dir: &Path) -> bool {
    data_dir.join(RESTORE_MARKER).exists()
}

/// What the restore needs of the client beside the core and the instance.
#[async_trait::async_trait]
pub trait RestoreSink: Send + Sync {
    /// The groups this device holds now.
    async fn groups(&self) -> BTreeSet<[u8; 16]>;
    /// Restored rows were stored: every timeline is read again.
    async fn restored(&self);
    /// The restore's state changed.
    fn publish(&self, state: RestoreState);
}

/// `[imported, skipped, unheld_group, gap]`.
struct Imported {
    imported: u64,
    unheld: u64,
    gap: bool,
}

fn decode_import(raw: &[u8]) -> Result<Imported, String> {
    let v = value::decode(raw).map_err(core_decode)?;
    let a = at_least(&v, 4).map_err(core_decode)?;
    Ok(Imported {
        imported: uint(&a[0]).map_err(core_decode)?,
        unheld: uint(&a[2]).map_err(core_decode)?,
        gap: !matches!(a[3], Value::Null),
    })
}

/// One chunk downloaded and imported: `Ok(None)` a gap (missing, or failing the core's checks); a network or core
/// failure is the error, which ends the run.
async fn import_one(
    c: &CoreHandle,
    port: &dyn ArchivePort,
    chunk: &ChunkRef,
) -> Result<Option<Imported>, String> {
    let Some(stored) = port
        .get_chunk(&chunk.0, chunk.1)
        .await
        .map_err(|e| api_code(&e))?
    else {
        return Ok(None);
    };
    let blob = chunk.2;
    match core(c, move |c| c.archive_import(&stored, &blob)).await {
        Ok(raw) => {
            let out = decode_import(&raw)?;
            Ok((!out.gap).then_some(out))
        }
        // The held manifest no longer lists it (a newer manifest dropped it): nothing of it is restored.
        Err(code) if code == E_CORE_INPUT => Ok(None),
        Err(code) => Err(code),
    }
}

/// The restore a recovery-key sign-in owes (see the module documentation). `nudges`: a group appeared or changed on
/// this device. Answers when the restore is done and no chunk waits for a group, or when a failure ended the run (the
/// marker stays, and the next ready starts it again).
pub async fn run_restore(
    c: CoreHandle,
    port: Arc<dyn ArchivePort>,
    data_dir: PathBuf,
    sink: Arc<dyn RestoreSink>,
    mut nudges: mpsc::UnboundedReceiver<()>,
) {
    let marker = data_dir.join(RESTORE_MARKER);
    let Some(owed) = read_marker(&marker) else {
        return;
    };
    // Read before any import: a group joined while the chunks download is then a new one below.
    let mut known = sink.groups().await;
    let mut pending = if owed.is_empty() {
        sink.publish(RestoreState::Running { done: 0, total: 0 });
        let list = match full_list(&c, port.as_ref()).await {
            Ok(list) => list,
            Err(code) => {
                log::warn!("archive: the restore did not start ({code})");
                sink.publish(RestoreState::Idle);
                return;
            }
        };
        let Some(mut list) = list else {
            let _ = std::fs::remove_file(&marker);
            sink.publish(RestoreState::Done { gaps: Vec::new() });
            return;
        };
        // Newest first: the highest chunk_seq of each device leads.
        list.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        let total = u32::try_from(list.len()).unwrap_or(u32::MAX);
        let (mut gaps, mut unheld, mut touched) = (Vec::new(), Vec::new(), false);
        for (i, chunk) in list.iter().enumerate() {
            match import_one(&c, port.as_ref(), chunk).await {
                Ok(None) => gaps.push((DeviceId(chunk.0), chunk.1)),
                Ok(Some(out)) => {
                    touched |= out.imported > 0;
                    if out.unheld > 0 {
                        unheld.push(*chunk);
                    }
                }
                Err(code) => {
                    log::warn!("archive: the restore stopped after {i} of {total} chunks ({code})");
                    if touched {
                        sink.restored().await;
                    }
                    sink.publish(RestoreState::Idle);
                    return;
                }
            }
            let done = u32::try_from(i + 1).unwrap_or(u32::MAX);
            sink.publish(RestoreState::Running { done, total });
        }
        if touched {
            sink.restored().await;
        }
        if let Err(e) = settle_marker(&marker, &unheld) {
            log::warn!("archive: the restore marker was not written ({})", e.kind());
        }
        log::info!(
            "archive: restored {total} chunks ({} gaps, {} waiting for a group)",
            gaps.len(),
            unheld.len()
        );
        sink.publish(RestoreState::Done { gaps });
        unheld
    } else {
        // A restart: only the chunks still waiting for a group; the state stays as it is.
        owed
    };
    while !pending.is_empty() {
        let now = sink.groups().await;
        if now.is_subset(&known) {
            if nudges.recv().await.is_none() {
                return;
            }
            while nudges.try_recv().is_ok() {}
            continue;
        }
        known = now;
        let mut still = Vec::new();
        let mut touched = false;
        for chunk in &pending {
            match import_one(&c, port.as_ref(), chunk).await {
                // Gone or refused since: nothing more can come of it.
                Ok(None) => {}
                Ok(Some(out)) => {
                    touched |= out.imported > 0;
                    if out.unheld > 0 {
                        still.push(*chunk);
                    }
                }
                Err(code) => {
                    log::warn!("archive: a waiting chunk was not imported ({code})");
                    still.push(*chunk);
                }
            }
        }
        if touched {
            sink.restored().await;
        }
        pending = still;
        if let Err(e) = settle_marker(&marker, &pending) {
            log::warn!("archive: the restore marker was not written ({})", e.kind());
        }
    }
}

/// The marker after a round: removed when nothing waits, else the waiting chunks.
fn settle_marker(marker: &Path, pending: &[ChunkRef]) -> std::io::Result<()> {
    if pending.is_empty() {
        match std::fs::remove_file(marker) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    } else {
        write_marker(marker, pending)
    }
}

/// The served manifest opened, and the chunk list this device then holds: `None` when the instance stores none.
async fn full_list(
    c: &CoreHandle,
    port: &dyn ArchivePort,
) -> Result<Option<Vec<ChunkRef>>, String> {
    let (served, _) = open_served(c, port).await?;
    if served.is_none() {
        return Ok(None);
    }
    // Opened (or the very copy held already): the held list is what the instance serves.
    Ok(Some(held(c).await?.map(|h| h.1).unwrap_or_default()))
}

#[cfg(test)]
mod tests {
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

    /// The marker of an owed restore: written empty (the whole archive), then with the chunks still waiting for a
    /// group, and gone once none waits.
    #[test]
    fn the_restore_marker_owes_the_whole_archive_then_the_waiting_chunks() {
        let dir = std::env::temp_dir().join(format!("dilla-archive-marker-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let marker = dir.join(RESTORE_MARKER);
        assert_eq!(read_marker(&marker), None);
        mark_restore_owed(&dir).unwrap();
        assert_eq!(read_marker(&marker), Some(Vec::new()));
        settle_marker(&marker, &[([3; 16], 4, [5; 32])]).unwrap();
        assert_eq!(read_marker(&marker), Some(vec![([3; 16], 4, [5; 32])]));
        settle_marker(&marker, &[]).unwrap();
        assert_eq!(read_marker(&marker), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
