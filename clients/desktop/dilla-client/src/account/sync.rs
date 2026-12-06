//! The account record's sync engine (Part C wave 2, protocol/06 § Account record, protocol/09 § Backups): this
//! device's settings, read positions, blocks and verifications follow the account through the four account sections,
//! backup kinds 4 to 7, which every device of the account seals under K_backup and stores with compare-and-swap.
//!
//! It drives two things, one at a time, on one task:
//!
//! - **Fetch**, when it starts (on a ready), on every later ready, and on every op 13 `account_changed` nudge: the index
//!   (`GET /v1/backups/index`) names each section's version; each section newer than the one this device last took is
//!   fetched and handed to the core's `account_section_apply`, the one unit that opens it, checks its writer, signature
//!   and clock, merges it and raises the floor. What changed goes to the [`SyncSink`]. A refusal that a fresher own
//!   device list could change gets one more try (once per served version) after this device reads that list again
//!   (its writer may have enrolled since).
//! - **Upload**, only on the fixed tick ([`SYNC_TICK`], aligned to the engine's start, so a run of changes within one
//!   tick is one PUT): each section the core calls dirty is sealed at `served + 1` and written with
//!   `If-Match: "<served>"` (`If-None-Match: *` when none is stored). On a 409 the newer copy is fetched and applied,
//!   then the section is sealed again and retried, at most [`ROUNDS`] times per tick; the rest waits for the next tick.
//! - **Sync now** ([`SyncEngine::sync_now`]): a fetch, then an upload pass, at once.
//!
//! After a rollback of the instance (a restored database: a served copy below this kind's floor, which the core refuses
//! as `E_CORE_ROLLBACK` and never merges), the kind is written until a copy lands above the floor: the versions at or
//! below it carry an empty body (no device that took the newer copy applies them, and an empty body changes nothing on
//! one that did not), at most [`CLIMB`] a tick; the first above it carries this device's state. The changes made
//! meanwhile stay dirty, and the status is [`SyncStatus::Failed`] (`E_CORE_ROLLBACK`) until then. A rollback deeper
//! than [`MAX_ROLLBACK`] versions is not climbed (an instance replaying a very old copy, or a hostile one): the kind
//! stays failed. A write the instance answers with any other version than the one sealed is not taken as uploaded
//! (`E_SYNC_VERSION`).
//!
//! What it never does:
//!
//! - write over a copy it could not open: a newer section `account_section_apply` refuses (a clock beyond the skew
//!   bound, a writer this device does not list) leaves that kind unwritten and the status [`SyncStatus::Failed`] with the
//!   core's code, until a later tick or nudge opens it (compare-and-swap names only the version this device applied).
//!   The one exception is a copy signed by a writer this device's accepted own device list revokes
//!   (`E_CORE_WRITER_REVOKED`): no listed device will ever open it, so this device rewrites the kind from its own
//!   state at `served + 1` on the next tick, under the usual compare-and-swap;
//! - retry a section the instance rate-limited (`429 E_RATE_LIMITED`, the sections' own daily budget) before its
//!   `retry_after_ms`: the section stays dirty (the status `Syncing`, not failed) and the other kinds go on;
//! - pass a cached time: every seal and apply takes the wall clock as it is then;
//! - log a body, a key, a setting, a user, a group or a name: only kind numbers, versions, sizes and codes.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, MissedTickBehavior};
use zeroize::Zeroizing;

use crate::state::account::{SyncReport, SyncStatus};
use crate::sync::api::{ApiError, CoreHandle, try_core};

use super::archive::Writer;
use super::backups::ReadyPort;

/// How often dirty sections are uploaded: every 60 s from the engine's start.
pub const SYNC_TICK: Duration = Duration::from_secs(60);
/// Compare-and-swap rounds one section gets per tick.
pub const ROUNDS: usize = 3;
/// The account sections: settings, read markers, blocks, verifications (protocol/06 § Account record).
pub const SECTION_KINDS: [u8; 4] = [4, 5, 6, 7];
/// The read-marker section.
pub const READ: u8 = 5;
/// Writes one section gets per tick to climb back above its floor after a rollback of the instance.
pub const CLIMB: usize = 32;
/// The deepest rollback (versions between the served copy and this kind's floor) this device climbs over.
pub const MAX_ROLLBACK: u64 = 1024;
/// The instance answered a write with another version than the one sealed.
const E_SYNC_VERSION: &str = "E_SYNC_VERSION";
/// How long a 429 without a `retry_after_ms` holds its section back.
const DEFAULT_RETRY_AFTER: Duration = SYNC_TICK;

/// Who is told what a fetched section changed on this device.
pub trait SyncSink: Send + Sync {
    /// A section of `kind` was applied. `changed` is `account_section_apply`'s answer: for settings (kind 4) the keys
    /// whose value changed, `[[key, value|null]…]`; an empty array for the other kinds, whose effect is already in the
    /// store (a read marker moved, a block or a verification taken).
    fn applied(&self, kind: u8, changed: &[u8]);

    /// Seeds the synced preferences this device holds into `core`, before the engine first starts on this device
    /// (once per store: the core keeps the mark). Answers a stable code on a failure. Nothing by default.
    fn seed(&self, _core: &mut dilla_core::client::ClientCore) -> Result<(), String> {
        Ok(())
    }
}

/// A sink that is told nothing (a test's, or before the client wires its own).
pub struct NoSink;

impl SyncSink for NoSink {
    fn applied(&self, _kind: u8, _changed: &[u8]) {}
}

enum Cmd {
    Fetch,
    Tick,
    /// A fetch, then an upload pass (the person's "Sync now").
    Now,
}

/// The engine of one device. Dropping it (or [`SyncEngine::stop`]) ends its task.
pub struct SyncEngine {
    cmds: mpsc::UnboundedSender<Cmd>,
    report: watch::Sender<SyncReport>,
    /// Set by [`SyncEngine::stop`] before it reports `Off`: a pass that ends after it writes nothing.
    stopped: Arc<AtomicBool>,
    /// Test hook ([`SyncEngine::hold_nudges`]): fetches asked while set wait until it is cleared.
    #[cfg(any(test, feature = "testing"))]
    held: std::sync::Mutex<Hold>,
    task: tokio::task::AbortHandle,
}

/// Nudges held back by [`SyncEngine::hold_nudges`].
#[cfg(any(test, feature = "testing"))]
#[derive(Default)]
struct Hold {
    on: bool,
    fetch_waiting: bool,
}

impl Drop for SyncEngine {
    fn drop(&mut self) {
        self.stop();
    }
}

impl SyncEngine {
    /// Starts the engine on the current runtime: a fetch at once, then an upload pass every [`SYNC_TICK`] from now.
    /// `core` must hold K_backup (else every pass fails with the core's `E_CORE_STATE`).
    pub fn start(core: CoreHandle, port: Arc<dyn ReadyPort>, sink: Arc<dyn SyncSink>) -> Self {
        let (report, _) = watch::channel(SyncReport::default());
        Self::start_reporting(core, port, sink, report, None)
    }

    /// [`SyncEngine::start`], reporting through `report` (the client's, which outlives one engine). `archive`: the
    /// history archive's writer, run on the same tick after the sections (Part C wave 3).
    pub(crate) fn start_reporting(
        core: CoreHandle,
        port: Arc<dyn ReadyPort>,
        sink: Arc<dyn SyncSink>,
        report: watch::Sender<SyncReport>,
        archive: Option<Writer>,
    ) -> Self {
        report.send_modify(|r| r.status = SyncStatus::Syncing);
        let (cmds, rx) = mpsc::unbounded_channel();
        let stopped = Arc::new(AtomicBool::new(false));
        let mut ticks = tokio::time::interval_at(Instant::now() + SYNC_TICK, SYNC_TICK);
        // A tick missed while a pass ran is skipped, never bunched: the next one stays on the start's grid.
        ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let worker = Worker {
            core,
            port,
            sink,
            report: report.clone(),
            stopped: stopped.clone(),
            kinds: BTreeMap::new(),
            index_failed: None,
            dirty_failed: None,
            synced_at: SystemTime::now(),
            archive,
        };
        let task = tokio::spawn(worker.run(rx, ticks)).abort_handle();
        Self {
            cmds,
            report,
            stopped,
            #[cfg(any(test, feature = "testing"))]
            held: std::sync::Mutex::default(),
            task,
        }
    }

    /// Reads the index and applies every section newer than this device's (a ready, an op 13 nudge).
    pub fn fetch(&self) {
        #[cfg(any(test, feature = "testing"))]
        {
            let mut held = self
                .held
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if held.on {
                held.fetch_waiting = true;
                return;
            }
        }
        let _ = self.cmds.send(Cmd::Fetch);
    }

    /// Feature `testing`: while `on`, fetches (op 13 nudges, readies) wait; clearing it runs one if any was asked. A
    /// test makes a device write over a copy it has not fetched yet, so the instance's compare-and-swap refuses it.
    #[cfg(any(test, feature = "testing"))]
    pub fn hold_nudges(&self, on: bool) {
        let waiting = {
            let mut held = self
                .held
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            held.on = on;
            !on && std::mem::take(&mut held.fetch_waiting)
        };
        if waiting {
            self.fetch();
        }
    }

    /// Runs an upload pass now, as the tick would (the next tick stays where it was).
    pub fn tick_now(&self) {
        let _ = self.cmds.send(Cmd::Tick);
    }

    /// The person's "Sync now": checks for other devices' changes (a fetch), then uploads this device's (an upload
    /// pass), at once; the next tick stays where it was.
    pub fn sync_now(&self) {
        let _ = self.cmds.send(Cmd::Now);
    }

    pub fn status(&self) -> SyncStatus {
        self.report.borrow().status.clone()
    }

    /// The status and the count of finished passes, as they change.
    pub fn report(&self) -> watch::Receiver<SyncReport> {
        self.report.subscribe()
    }

    /// Ends the engine's task and reports [`SyncStatus::Off`]; a pass under way stops at its next await, and one that
    /// ends meanwhile does not write over the `Off`.
    pub fn stop(&self) {
        // Set before `Off` is written, and read by the worker under the report's lock: whichever of the two writes
        // comes last, the report says `Off`.
        self.stopped.store(true, Ordering::Release);
        self.task.abort();
        self.report.send_modify(|r| r.status = SyncStatus::Off);
    }
}

/// What the engine knows of one section kind.
#[derive(Default)]
struct KindState {
    /// The version of the instance's copy this device last applied (or wrote, or found written by a revoked device):
    /// the compare-and-swap precondition. `None`: no copy is stored, as far as this device knows.
    applied: Option<u64>,
    /// A newer copy the core refused to open, at this version, with the core's code: never written over until it
    /// opens. Waiting does not clear it, so the status is `Failed`.
    stalled: Option<(u64, Undone)>,
    /// The version for which this device already read its own device list again after a refusal.
    list_read_for: Option<u64>,
    /// The copy at `applied` was written by a device since revoked: no listed device will open it, so this device
    /// writes its own section over it on the next tick, changed here or not.
    rewrite: bool,
    /// The instance served a copy below this kind's floor (it rolled back): this device writes the kind until a copy
    /// lands above the floor, changed here or not. Failed, not pending, while it lasts.
    rollback: bool,
    /// A 429 holds this kind back until then (pending, not failed).
    retry_at: Option<Instant>,
    /// Every round of the last tick was lost to other devices (pending).
    contended: bool,
    /// The last attempt's failure (a network or core error), cleared by the next success.
    failed: Option<Undone>,
}

impl KindState {
    fn pending(&self) -> bool {
        self.retry_at.is_some() || self.contended || self.rewrite
    }
}

/// A step that left its section undone: the stable code for the status.
type Undone = String;

struct Worker {
    core: CoreHandle,
    port: Arc<dyn ReadyPort>,
    sink: Arc<dyn SyncSink>,
    report: watch::Sender<SyncReport>,
    stopped: Arc<AtomicBool>,
    kinds: BTreeMap<u8, KindState>,
    /// The last index read failed (cleared by the next that succeeds).
    index_failed: Option<Undone>,
    /// The last read of the dirty kinds failed (cleared by the next that succeeds).
    dirty_failed: Option<Undone>,
    /// When an upload pass last left nothing of this device's waiting (the engine's start before one): the `Idle`
    /// status's time, never restamped while a change made here waits.
    synced_at: SystemTime,
    /// The history archive's writer (Part C wave 3): told every index read, run at the end of every upload pass.
    archive: Option<Writer>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn api_code(e: &ApiError) -> Undone {
    if e.code.is_empty() {
        "E_HTTP".to_owned()
    } else {
        e.code.clone()
    }
}

/// A refusal that a fresher own device list could change: an unlisted writer (one enrolled since) is `E_CORE_INPUT`,
/// which also covers a stamp out of bounds or a bad signature; a revoked one is told apart.
fn list_related(code: &str) -> bool {
    code == E_CORE_INPUT || code == E_CORE_WRITER_REVOKED
}

const E_CORE_INPUT: &str = "E_CORE_INPUT";
/// The core's refusal of a section its writer signed but the accepted own device list revokes (protocol/06).
const E_CORE_WRITER_REVOKED: &str = "E_CORE_WRITER_REVOKED";
/// The core's refusal of a section below this kind's floor: the instance serves an older copy than one this device
/// took (protocol/06).
const E_CORE_ROLLBACK: &str = "E_CORE_ROLLBACK";

/// The section body that carries no entry: what a write below the floor carries while the kind climbs back above it.
fn empty_body(kind: u8) -> &'static [u8] {
    // READ is `[[groups…], [threads…]]`; the others are one array.
    if kind == READ {
        &[0x82, 0x80, 0x80]
    } else {
        &[0x80]
    }
}

/// A core call: its code on a refusal, `E_CORE_POISONED` when the core cannot be used.
async fn core<T: Send + 'static>(
    core: &CoreHandle,
    f: impl FnOnce(&mut dilla_core::client::ClientCore) -> Result<T, dilla_core::client::ClientError>
    + Send
    + 'static,
) -> Result<T, Undone> {
    match try_core(core, f).await {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => Err(e.code.to_owned()),
        Err(_) => Err("E_CORE_POISONED".to_owned()),
    }
}

impl Worker {
    async fn run(
        mut self,
        mut cmds: mpsc::UnboundedReceiver<Cmd>,
        mut ticks: tokio::time::Interval,
    ) {
        self.pass(false).await;
        loop {
            let (mut fetch, mut upload) = tokio::select! {
                biased;
                cmd = cmds.recv() => match cmd {
                    None => return,
                    Some(Cmd::Fetch) => (true, false),
                    Some(Cmd::Tick) => (false, true),
                    Some(Cmd::Now) => (true, true),
                },
                _ = ticks.tick() => (false, true),
            };
            // Nudges that queued meanwhile are one fetch; a queued forced tick still runs. A fetch runs first.
            while let Ok(cmd) = cmds.try_recv() {
                match cmd {
                    Cmd::Fetch => fetch = true,
                    Cmd::Tick => upload = true,
                    Cmd::Now => (fetch, upload) = (true, true),
                }
            }
            if fetch {
                self.pass(false).await;
            }
            if upload {
                self.pass(true).await;
            }
        }
    }

    /// One pass, fetch or upload, then the status of the whole engine (not of this pass alone). An upload pass shows
    /// `Syncing` only once it has something to write, so a tick with nothing to do changes nothing on screen.
    async fn pass(&mut self, upload: bool) {
        if upload {
            self.publish(|r| r.uploads_started += 1);
            self.upload_pending().await;
            if let Some(archive) = self.archive.as_mut() {
                archive.tick().await;
            }
        } else {
            self.publish(|r| r.status = SyncStatus::Syncing);
            self.fetch().await;
        }
        let status = self.status();
        self.publish(|r| {
            r.status = status;
            r.passes += 1;
            if upload {
                r.uploads += 1;
            }
        });
    }

    /// Writes the report unless the engine was stopped (its `Off` stands).
    fn publish(&self, f: impl FnOnce(&mut SyncReport)) {
        self.report.send_if_modified(|r| {
            if self.stopped.load(Ordering::Acquire) {
                return false;
            }
            f(r);
            true
        });
    }

    /// `Failed` while something will not clear by waiting (a copy this device cannot open, a failed read or write, a
    /// rollback of the instance not yet climbed back over); `Syncing` while a kind waits (a 429's `retry_after_ms`, a
    /// lost race, a rewrite due); else `Idle` since an upload pass last left nothing waiting.
    fn status(&self) -> SyncStatus {
        let failure = self
            .index_failed
            .clone()
            .or_else(|| self.dirty_failed.clone())
            .or_else(|| {
                self.kinds.values().find_map(|k| {
                    k.stalled
                        .as_ref()
                        .map(|(_, code)| code.clone())
                        .or_else(|| k.failed.clone())
                        .or_else(|| k.rollback.then(|| E_CORE_ROLLBACK.to_owned()))
                })
            });
        if let Some(code) = failure {
            SyncStatus::Failed(code)
        } else if self.kinds.values().any(KindState::pending) {
            SyncStatus::Syncing
        } else {
            SyncStatus::Idle {
                last: self.synced_at,
            }
        }
    }

    /// The index, then every section newer than the one applied here.
    async fn fetch(&mut self) {
        let rows = match self.port.index().await {
            Ok(rows) => {
                self.index_failed = None;
                if let Some(archive) = self.archive.as_mut() {
                    archive.note_index(&rows);
                }
                rows
            }
            Err(e) => {
                log::warn!("account sync: the index read failed ({})", api_code(&e));
                self.index_failed = Some(api_code(&e));
                return;
            }
        };
        for kind in SECTION_KINDS {
            let served = rows
                .iter()
                .filter(|r| r.kind == kind && r.chunk_seq == 0)
                .map(|r| r.version)
                .max();
            let state = self.kinds.entry(kind).or_default();
            match served {
                // Nothing stored (or no longer): the next write creates it.
                None => {
                    state.applied = None;
                    state.stalled = None;
                    state.rewrite = false;
                }
                // An older version than the one applied here is fetched too: the instance rolled back, which the core
                // tells apart.
                Some(v) if state.applied == Some(v) => {}
                Some(_) => {
                    let _ = self.pull(kind).await;
                }
            }
        }
    }

    /// Fetches section `kind` and applies it at this moment's time.
    ///
    /// A refusal that a fresher own device list could change is tried once more after reading that list (once per
    /// served version). A copy signed by a writer this device's accepted own device list revokes is taken as known:
    /// this device rewrites it from its own state at the next tick. A copy below this kind's floor (the instance rolled
    /// back) is taken as known too, never merged: this device writes the kind until a copy lands above the floor. Any
    /// other refused copy stalls the kind (never written over); a missing one is forgotten.
    async fn pull(&mut self, kind: u8) -> Result<(), Undone> {
        let served = match self.port.get_versioned(kind).await {
            Ok(served) => served,
            Err(e) => {
                log::warn!("account sync: kind {kind} read failed ({})", api_code(&e));
                self.kinds.entry(kind).or_default().failed = Some(api_code(&e));
                return Err(api_code(&e));
            }
        };
        let Some(served) = served else {
            let state = self.kinds.entry(kind).or_default();
            state.applied = None;
            state.stalled = None;
            state.rewrite = false;
            state.failed = None;
            return Ok(());
        };
        let version = served.version;
        let size = served.object.len();
        let object = Arc::new(served.object);
        let mut applied = self.apply(kind, &object, version).await;
        if let Err(code) = &applied
            && list_related(code)
            && self.kinds.entry(kind).or_default().list_read_for != Some(version)
        {
            self.kinds.entry(kind).or_default().list_read_for = Some(version);
            if self.port.refresh_own_list().await.is_ok() {
                applied = self.apply(kind, &object, version).await;
            }
        }
        let state = self.kinds.entry(kind).or_default();
        match applied {
            Ok(changed) => {
                state.applied = Some(version);
                state.stalled = None;
                state.rewrite = false;
                state.rollback = false;
                state.failed = None;
                log::debug!("account sync: kind {kind} v{version} ({size} bytes) applied");
                // `None`: exactly at this kind's floor (this device's own upload, or a copy it took already).
                if let Some(changed) = changed {
                    self.sink.applied(kind, &Zeroizing::new(changed));
                }
                Ok(())
            }
            Err(code) if code == E_CORE_ROLLBACK => {
                state.applied = Some(version);
                state.stalled = None;
                state.rollback = true;
                state.failed = None;
                log::warn!(
                    "account sync: kind {kind} v{version} is older than a copy this device took; it is written again above it"
                );
                Ok(())
            }
            Err(code) if code == E_CORE_WRITER_REVOKED => {
                state.applied = Some(version);
                state.stalled = None;
                state.rewrite = true;
                state.failed = None;
                log::info!(
                    "account sync: kind {kind} v{version} was written by a revoked device; it is rewritten"
                );
                Ok(())
            }
            Err(code) => {
                state.stalled = Some((version, code.clone()));
                log::warn!("account sync: kind {kind} v{version} ({size} bytes) refused ({code})");
                Err(code)
            }
        }
    }

    /// `account_section_apply` at this moment's time: the one unit that opens, checks, merges and raises the floor.
    async fn apply(
        &self,
        kind: u8,
        object: &Arc<Vec<u8>>,
        version: u64,
    ) -> Result<Option<Vec<u8>>, Undone> {
        let object = object.clone();
        core(&self.core, move |c| {
            c.account_section_apply(kind, &object, version, now_ms())
        })
        .await
    }

    /// Every dirty section, and every one due a rewrite, sealed and written.
    async fn upload_pending(&mut self) {
        let dirty = match core(&self.core, |c| c.account_section_dirty()).await {
            Ok(d) => {
                self.dirty_failed = None;
                d
            }
            Err(code) => {
                self.dirty_failed = Some(code);
                return;
            }
        };
        let work: Vec<u8> = SECTION_KINDS
            .into_iter()
            .filter(|kind| {
                dirty.contains(kind)
                    || self
                        .kinds
                        .get(kind)
                        .is_some_and(|k| k.rewrite || k.rollback)
            })
            .collect();
        if !work.is_empty() {
            self.publish(|r| r.status = SyncStatus::Syncing);
            for kind in work {
                self.upload(kind, dirty.contains(&kind)).await;
            }
            let left = core(&self.core, |c| c.account_section_dirty()).await;
            let due = self.kinds.values().any(|k| k.rewrite || k.rollback);
            if due || !left.is_ok_and(|d| d.is_empty()) {
                return;
            }
        }
        // Everything this device changed is on the instance: synced as of now.
        self.synced_at = SystemTime::now();
    }

    /// Seals and writes `kind`; `dirty`: this device changed it (else it is only due a rewrite, or a climb back above
    /// its floor after a rollback).
    async fn upload(&mut self, kind: u8, dirty: bool) {
        let state = self.kinds.entry(kind).or_default();
        if state.retry_at.is_some_and(|at| Instant::now() < at) {
            return;
        }
        state.retry_at = None;
        state.contended = false;
        // A newer copy this device could not open is never written over: open it first, or wait.
        if state.stalled.is_some() && self.pull(kind).await.is_err() {
            return;
        }
        let (mut lost, mut climbed) = (0, 0);
        while lost < ROUNDS {
            let floor = match core(&self.core, move |c| c.account_section_floor(kind)).await {
                Ok(floor) => floor,
                Err(code) => {
                    self.kinds.entry(kind).or_default().failed = Some(code);
                    return;
                }
            };
            let expected = self.kinds.entry(kind).or_default().applied;
            let version = expected.unwrap_or(0).saturating_add(1);
            // At or below the floor the instance rolled back: no device that took the newer copy applies this one.
            let below = floor.is_some_and(|f| version <= f);
            if below
                && (climbed == CLIMB || floor.unwrap_or(0) - expected.unwrap_or(0) > MAX_ROLLBACK)
            {
                // The next tick climbs on; a rollback too deep to climb stays failed.
                self.kinds.entry(kind).or_default().rollback = true;
                return;
            }
            let sealed = core(&self.core, move |c| {
                let body = if below {
                    Zeroizing::new(empty_body(kind).to_vec())
                } else {
                    Zeroizing::new(c.account_section_body(kind)?)
                };
                c.account_section_seal(kind, version, &body, now_ms())
            })
            .await;
            let stored = match sealed {
                Ok(stored) => stored,
                Err(code) => {
                    self.kinds.entry(kind).or_default().failed = Some(code);
                    return;
                }
            };
            match self.port.put_cas(kind, &stored, expected).await {
                Ok(stored_version) if stored_version != version => {
                    // Compare-and-swap stores at the version after the one named: any other answer is not this
                    // device's copy where it sealed it. Not taken as uploaded; the kind stays dirty.
                    log::warn!(
                        "account sync: kind {kind} v{version} was answered as v{stored_version}; not taken as written"
                    );
                    self.kinds.entry(kind).or_default().failed = Some(E_SYNC_VERSION.to_owned());
                    return;
                }
                Ok(stored_version) => {
                    log::debug!(
                        "account sync: kind {kind} v{stored_version} ({} bytes) written",
                        stored.len()
                    );
                    let done = core(&self.core, move |c| {
                        c.account_section_uploaded(kind, version)
                    })
                    .await;
                    let state = self.kinds.entry(kind).or_default();
                    state.applied = Some(stored_version);
                    state.failed = done.err();
                    if below {
                        state.rollback = true;
                        climbed += 1;
                        continue;
                    }
                    state.rewrite = false;
                    state.rollback = false;
                    return;
                }
                Err(e) if e.status == 409 => {
                    // Another device wrote first: take its copy (or find it written by a revoked device), then seal
                    // again over it.
                    log::debug!("account sync: kind {kind} v{version} lost a race");
                    if self.pull(kind).await.is_err() {
                        return;
                    }
                    // A kind sent only to rewrite a revoked writer's copy, or to climb above its floor: another device has
                    // written over it already.
                    let state = self.kinds.entry(kind).or_default();
                    if !dirty && !state.rewrite && !state.rollback {
                        return;
                    }
                    lost += 1;
                }
                Err(e) if e.status == 429 => {
                    let wait = e
                        .retry_after_ms
                        .map_or(DEFAULT_RETRY_AFTER, Duration::from_millis);
                    log::warn!(
                        "account sync: kind {kind} rate limited for {} ms",
                        wait.as_millis()
                    );
                    let state = self.kinds.entry(kind).or_default();
                    state.retry_at = Some(Instant::now() + wait);
                    // Waiting, not failed: an earlier write failure no longer describes this kind.
                    state.failed = None;
                    return;
                }
                Err(e) => {
                    log::warn!("account sync: kind {kind} write failed ({})", api_code(&e));
                    self.kinds.entry(kind).or_default().failed = Some(api_code(&e));
                    return;
                }
            }
        }
        // Lost every round to other devices this tick: still dirty, the next tick tries again.
        self.kinds.entry(kind).or_default().contended = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account::backups::{BackupError, BackupPort, IndexRow, OwnList, Sealed, Versioned};

    /// A port whose index read never answers, so the engine's first pass stays under way.
    struct Stuck;

    #[async_trait::async_trait]
    impl BackupPort for Stuck {
        async fn list(&self) -> Result<Vec<u8>, ApiError> {
            unreachable!()
        }
        async fn get(&self, _: u8) -> Result<Option<Vec<u8>>, ApiError> {
            unreachable!()
        }
        async fn put(&self, _: u8, _: &[u8]) -> Result<(), ApiError> {
            unreachable!()
        }
        async fn sealed(&self) -> Result<Sealed, BackupError> {
            unreachable!()
        }
        async fn state_current(&self) -> Result<bool, BackupError> {
            unreachable!()
        }
        async fn mark_uploaded(&self) -> Result<(), BackupError> {
            unreachable!()
        }
        async fn index(&self) -> Result<Vec<IndexRow>, ApiError> {
            std::future::pending().await
        }
        async fn get_versioned(&self, _: u8) -> Result<Option<Versioned>, ApiError> {
            unreachable!()
        }
        async fn put_cas(&self, _: u8, _: &[u8], _: Option<u64>) -> Result<u64, ApiError> {
            unreachable!()
        }
    }

    #[async_trait::async_trait]
    impl ReadyPort for Stuck {
        async fn refresh_own_list(&self) -> Result<OwnList, BackupError> {
            unreachable!()
        }
        async fn identity_ready(&self) -> bool {
            true
        }
    }

    fn memory_core() -> CoreHandle {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        Arc::new(std::sync::Mutex::new(
            dilla_core::client::ClientCore::open(Arc::new(std::sync::Mutex::new(conn))).unwrap(),
        ))
    }

    /// Review round 2: a failed read of the dirty kinds is the engine's, not kind 4's, and the next read that succeeds
    /// clears it.
    #[tokio::test]
    async fn a_failed_dirty_read_clears_on_the_next_tick() {
        let (report, _) = watch::channel(SyncReport::default());
        let mut worker = Worker {
            core: memory_core(),
            port: Arc::new(Stuck),
            sink: Arc::new(NoSink),
            report,
            stopped: Arc::new(AtomicBool::new(false)),
            kinds: BTreeMap::new(),
            index_failed: None,
            dirty_failed: Some("E_CORE_STORAGE".into()),
            synced_at: SystemTime::now(),
            archive: None,
        };
        assert_eq!(worker.status(), SyncStatus::Failed("E_CORE_STORAGE".into()));
        worker.upload_pending().await;
        assert_eq!(worker.dirty_failed, None);
        assert!(
            matches!(worker.status(), SyncStatus::Idle { .. }),
            "{:?}",
            worker.status()
        );
        assert!(worker.kinds.values().all(|k| k.failed.is_none()));
    }

    /// A port that holds no section and counts its index reads.
    #[derive(Default)]
    struct Empty {
        indexes: std::sync::atomic::AtomicUsize,
    }

    #[async_trait::async_trait]
    impl BackupPort for Empty {
        async fn list(&self) -> Result<Vec<u8>, ApiError> {
            unreachable!()
        }
        async fn get(&self, _: u8) -> Result<Option<Vec<u8>>, ApiError> {
            unreachable!()
        }
        async fn put(&self, _: u8, _: &[u8]) -> Result<(), ApiError> {
            unreachable!()
        }
        async fn sealed(&self) -> Result<Sealed, BackupError> {
            unreachable!()
        }
        async fn state_current(&self) -> Result<bool, BackupError> {
            unreachable!()
        }
        async fn mark_uploaded(&self) -> Result<(), BackupError> {
            unreachable!()
        }
        async fn index(&self) -> Result<Vec<IndexRow>, ApiError> {
            self.indexes.fetch_add(1, Ordering::AcqRel);
            Ok(Vec::new())
        }
        async fn get_versioned(&self, _: u8) -> Result<Option<Versioned>, ApiError> {
            unreachable!("nothing is stored")
        }
        async fn put_cas(&self, _: u8, _: &[u8], _: Option<u64>) -> Result<u64, ApiError> {
            unreachable!("nothing is dirty")
        }
    }

    #[async_trait::async_trait]
    impl ReadyPort for Empty {
        async fn refresh_own_list(&self) -> Result<OwnList, BackupError> {
            unreachable!()
        }
        async fn identity_ready(&self) -> bool {
            true
        }
    }

    /// Ruling R27: "Sync now" checks for other devices' changes (a fetch: the index is read) as well as uploading (an
    /// upload pass), at once, off the tick.
    #[tokio::test]
    async fn sync_now_fetches_and_uploads() {
        let port = Arc::new(Empty::default());
        let engine = SyncEngine::start(memory_core(), port.clone(), Arc::new(NoSink));
        let mut reports = engine.report();
        reports.wait_for(|r| r.passes >= 1).await.unwrap();
        assert_eq!(port.indexes.load(Ordering::Acquire), 1, "the start's fetch");

        engine.sync_now();
        let report = reports.wait_for(|r| r.passes >= 3).await.unwrap().clone();
        assert_eq!(report.uploads, 1, "an upload pass");
        assert_eq!(
            port.indexes.load(Ordering::Acquire),
            2,
            "and a fetch, before the tick"
        );
        assert!(
            matches!(report.status, SyncStatus::Idle { .. }),
            "{report:?}"
        );
    }

    /// Final review Minor 5: the `Idle` time moves when an upload pass leaves nothing of this device's waiting, and not
    /// while a change made here waits.
    #[tokio::test]
    async fn the_idle_time_moves_only_when_nothing_here_waits() {
        let core = memory_core();
        let (report, _) = watch::channel(SyncReport::default());
        let mut worker = Worker {
            core: core.clone(),
            port: Arc::new(Empty::default()),
            sink: Arc::new(NoSink),
            report,
            stopped: Arc::new(AtomicBool::new(false)),
            kinds: BTreeMap::new(),
            index_failed: None,
            dirty_failed: None,
            synced_at: SystemTime::UNIX_EPOCH,
            archive: None,
        };
        worker.upload_pending().await;
        let synced = worker.synced_at;
        assert!(synced > SystemTime::UNIX_EPOCH, "nothing waits: synced now");

        core.lock()
            .unwrap()
            .sync_setting_record("density", Some("compact"), now_ms())
            .unwrap();
        // This store holds no identity, so the seal fails and the change stays waiting.
        worker.upload_pending().await;
        assert_eq!(worker.synced_at, synced, "a change made here waits");
    }

    /// Review Minor 3: stopping reports `Off`, and a pass that ends after the stop (its last write races the abort)
    /// writes nothing over it.
    #[tokio::test]
    async fn a_stopped_engine_reports_off_and_a_late_pass_does_not_undo_it() {
        let core = memory_core();
        let engine = SyncEngine::start(core.clone(), Arc::new(Stuck), Arc::new(NoSink));
        assert_eq!(engine.status(), SyncStatus::Syncing);
        engine.stop();
        assert_eq!(engine.status(), SyncStatus::Off);

        let late = Worker {
            core,
            port: Arc::new(Stuck),
            sink: Arc::new(NoSink),
            report: engine.report.clone(),
            stopped: engine.stopped.clone(),
            kinds: BTreeMap::new(),
            index_failed: None,
            dirty_failed: None,
            synced_at: SystemTime::now(),
            archive: None,
        };
        late.publish(|r| {
            r.status = SyncStatus::Idle {
                last: SystemTime::now(),
            };
            r.passes += 1;
        });
        assert_eq!(engine.status(), SyncStatus::Off);
        assert_eq!(engine.report().borrow().passes, 0);
    }
}
