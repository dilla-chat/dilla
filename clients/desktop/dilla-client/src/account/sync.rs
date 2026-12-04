//! The account record's sync engine (Part C wave 2, protocol/06 § Account record, protocol/09 § Backups): this
//! device's settings, read positions, blocks and verifications follow the account through the four account sections,
//! backup kinds 4 to 7, which every device of the account seals under K_backup and stores with compare-and-swap.
//!
//! It drives two things, one at a time, on one task:
//!
//! - **Fetch**, when it starts (on a ready), on every later ready, and on every op 13 `account_changed` nudge: the index
//!   (`GET /v1/backups/index`) names each section's version; each section newer than the one this device last took is
//!   fetched and handed to the core's `account_section_apply`, the one unit that opens it, checks its writer, signature
//!   and clock, merges it and raises the floor. What changed goes to the [`SyncSink`]. A section the core refuses gets
//!   one more try after this device reads its own device list again (its writer may have enrolled since).
//! - **Upload**, only on the fixed tick ([`SYNC_TICK`], aligned to the engine's start, so a run of changes within one
//!   tick is one PUT): each section the core calls dirty is sealed at `served + 1` and written with
//!   `If-Match: "<served>"` (`If-None-Match: *` when none is stored). On a 409 the newer copy is fetched and applied,
//!   then the section is sealed again and retried, at most [`ROUNDS`] times per tick; the rest waits for the next tick.
//!
//! What it never does:
//!
//! - write over a copy it could not open: a newer section `account_section_apply` refuses (a clock beyond the skew
//!   bound, a writer this device does not list) leaves that kind unwritten and the status [`SyncStatus::Failed`] with the
//!   core's code, until a later tick or nudge opens it (compare-and-swap names only the version this device applied);
//! - retry a section the instance rate-limited (`429 E_RATE_LIMITED`, the sections' own daily budget) before its
//!   `retry_after_ms`: the section stays dirty and the other kinds go on;
//! - pass a cached time: every seal and apply takes the wall clock as it is then;
//! - log a body, a key, a setting, a user, a group or a name: only kind numbers, versions, sizes and codes.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, MissedTickBehavior};
use zeroize::Zeroizing;

use crate::state::account::{SyncReport, SyncStatus};
use crate::sync::api::{ApiError, CoreHandle, try_core};

use super::backups::ReadyPort;

/// How often dirty sections are uploaded: every 60 s from the engine's start.
pub const SYNC_TICK: Duration = Duration::from_secs(60);
/// Compare-and-swap rounds one section gets per tick.
pub const ROUNDS: usize = 3;
/// The account sections: settings, read markers, blocks, verifications (protocol/06 § Account record).
pub const SECTION_KINDS: [u8; 4] = [4, 5, 6, 7];
/// The read-marker section.
pub const READ: u8 = 5;
/// How long a 429 without a `retry_after_ms` holds its section back.
const DEFAULT_RETRY_AFTER: Duration = SYNC_TICK;

/// Who is told what a fetched section changed on this device.
pub trait SyncSink: Send + Sync {
    /// A section of `kind` was applied. `changed` is `account_section_apply`'s answer: for settings (kind 4) the keys
    /// whose value changed, `[[key, value|null]…]`; an empty array for the other kinds, whose effect is already in the
    /// store (a read marker moved, a block or a verification taken).
    fn applied(&self, kind: u8, changed: &[u8]);
}

/// A sink that is told nothing (a test's, or before the client wires its own).
pub struct NoSink;

impl SyncSink for NoSink {
    fn applied(&self, _kind: u8, _changed: &[u8]) {}
}

enum Cmd {
    Fetch,
    Tick,
}

/// The engine of one device. Dropping it (or [`SyncEngine::stop`]) ends its task.
pub struct SyncEngine {
    cmds: mpsc::UnboundedSender<Cmd>,
    report: watch::Receiver<SyncReport>,
    task: tokio::task::AbortHandle,
}

impl Drop for SyncEngine {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl SyncEngine {
    /// Starts the engine on the current runtime: a fetch at once, then an upload pass every [`SYNC_TICK`] from now.
    /// `core` must hold K_backup (else every pass fails with the core's `E_CORE_STATE`).
    pub fn start(core: CoreHandle, port: Arc<dyn ReadyPort>, sink: Arc<dyn SyncSink>) -> Self {
        let (report, _) = watch::channel(SyncReport::default());
        Self::start_reporting(core, port, sink, report)
    }

    /// [`SyncEngine::start`], reporting through `report` (the client's, which outlives one engine).
    pub(crate) fn start_reporting(
        core: CoreHandle,
        port: Arc<dyn ReadyPort>,
        sink: Arc<dyn SyncSink>,
        report: watch::Sender<SyncReport>,
    ) -> Self {
        report.send_modify(|r| r.status = SyncStatus::Syncing);
        let (cmds, rx) = mpsc::unbounded_channel();
        let receiver = report.subscribe();
        let mut ticks = tokio::time::interval_at(Instant::now() + SYNC_TICK, SYNC_TICK);
        // A tick missed while a pass ran is skipped, never bunched: the next one stays on the start's grid.
        ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let worker = Worker {
            core,
            port,
            sink,
            report,
            kinds: BTreeMap::new(),
        };
        let task = tokio::spawn(worker.run(rx, ticks)).abort_handle();
        Self {
            cmds,
            report: receiver,
            task,
        }
    }

    /// Reads the index and applies every section newer than this device's (a ready, an op 13 nudge).
    pub fn fetch(&self) {
        let _ = self.cmds.send(Cmd::Fetch);
    }

    /// Runs an upload pass now, as the tick would (the next tick stays where it was).
    pub fn tick_now(&self) {
        let _ = self.cmds.send(Cmd::Tick);
    }

    pub fn status(&self) -> SyncStatus {
        self.report.borrow().status.clone()
    }

    /// The status and the count of finished passes, as they change.
    pub fn report(&self) -> watch::Receiver<SyncReport> {
        self.report.clone()
    }

    /// Ends the engine's task; a pass under way stops at its next await.
    pub fn stop(&self) {
        self.task.abort();
    }
}

/// What the engine knows of one section kind.
#[derive(Default)]
struct KindState {
    /// The version of the instance's copy this device last applied (or wrote): the compare-and-swap precondition.
    /// `None`: no copy is stored, as far as this device knows.
    applied: Option<u64>,
    /// A newer copy the core refused to open, at this version: never written over until it opens.
    refused: Option<u64>,
    /// A 429 holds this kind back until then.
    retry_at: Option<Instant>,
}

/// A step that left its section undone: the stable code for the status.
type Undone = String;

struct Worker {
    core: CoreHandle,
    port: Arc<dyn ReadyPort>,
    sink: Arc<dyn SyncSink>,
    report: watch::Sender<SyncReport>,
    kinds: BTreeMap<u8, KindState>,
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
            let tick = tokio::select! {
                biased;
                cmd = cmds.recv() => match cmd {
                    None => return,
                    Some(Cmd::Fetch) => false,
                    Some(Cmd::Tick) => true,
                },
                _ = ticks.tick() => true,
            };
            // Nudges that queued meanwhile are one fetch; a queued forced tick still runs.
            let mut fetch = !tick;
            let mut upload = tick;
            while let Ok(cmd) = cmds.try_recv() {
                match cmd {
                    Cmd::Fetch => fetch = true,
                    Cmd::Tick => upload = true,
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

    /// One pass, fetch or upload, reported: `Syncing` while it runs, then `Idle` or the first failure's code.
    async fn pass(&mut self, upload: bool) {
        self.report.send_modify(|r| r.status = SyncStatus::Syncing);
        let failures = if upload {
            self.upload_dirty().await
        } else {
            self.fetch().await
        };
        let status = match failures.into_iter().next() {
            None => SyncStatus::Idle {
                last: SystemTime::now(),
            },
            Some(code) => SyncStatus::Failed(code),
        };
        self.report.send_modify(|r| {
            r.status = status;
            r.passes += 1;
        });
    }

    /// The index, then every section newer than the one applied here.
    async fn fetch(&mut self) -> Vec<Undone> {
        let rows = match self.port.index().await {
            Ok(rows) => rows,
            Err(e) => {
                log::warn!("account sync: the index read failed ({})", api_code(&e));
                return vec![api_code(&e)];
            }
        };
        let mut failures = Vec::new();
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
                    state.refused = None;
                }
                Some(v) if state.applied.is_some_and(|a| a >= v) => {}
                Some(_) => {
                    if let Err(code) = self.pull(kind).await {
                        failures.push(code);
                    }
                }
            }
        }
        failures
    }

    /// Fetches section `kind` and applies it at this moment's time. A copy the core refuses is remembered as refused
    /// (and never written over); a missing one is forgotten.
    async fn pull(&mut self, kind: u8) -> Result<(), Undone> {
        let served = self.port.get_versioned(kind).await.map_err(|e| {
            log::warn!("account sync: kind {kind} read failed ({})", api_code(&e));
            api_code(&e)
        })?;
        let state = self.kinds.entry(kind).or_default();
        let Some(served) = served else {
            state.applied = None;
            state.refused = None;
            return Ok(());
        };
        let version = served.version;
        let size = served.object.len();
        let object = Arc::new(served.object);
        let mut applied = self.apply(kind, &object, version).await;
        if applied.is_err() && self.port.refresh_own_list().await.is_ok() {
            // A writer enrolled since this device last read its own device list is not listed here yet: with the list
            // read again, the section gets one more try.
            applied = self.apply(kind, &object, version).await;
        }
        let state = self.kinds.entry(kind).or_default();
        match applied {
            Ok(changed) => {
                state.applied = Some(version);
                state.refused = None;
                log::debug!("account sync: kind {kind} v{version} ({size} bytes) applied");
                // `None`: at or below this kind's floor (this device's own upload, or an older copy).
                if let Some(changed) = changed {
                    self.sink.applied(kind, &Zeroizing::new(changed));
                }
                Ok(())
            }
            Err(code) => {
                state.refused = Some(version);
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

    /// Every dirty section, sealed and written; each one's failure is its own.
    async fn upload_dirty(&mut self) -> Vec<Undone> {
        let dirty = match core(&self.core, |c| c.account_section_dirty()).await {
            Ok(d) => d,
            Err(code) => return vec![code],
        };
        let mut failures = Vec::new();
        for kind in dirty.into_iter().filter(|k| SECTION_KINDS.contains(k)) {
            if let Err(code) = self.upload(kind).await {
                failures.push(code);
            }
        }
        failures
    }

    async fn upload(&mut self, kind: u8) -> Result<(), Undone> {
        let state = self.kinds.entry(kind).or_default();
        if state.retry_at.is_some_and(|at| Instant::now() < at) {
            return Err("E_RATE_LIMITED".to_owned());
        }
        state.retry_at = None;
        // A newer copy this device could not open is never written over: open it first, or wait.
        if state.refused.is_some() {
            self.pull(kind).await?;
        }
        for _ in 0..ROUNDS {
            let expected = self.kinds.entry(kind).or_default().applied;
            let version = expected.unwrap_or(0).saturating_add(1);
            let stored = core(&self.core, move |c| {
                let body = Zeroizing::new(c.account_section_body(kind)?);
                c.account_section_seal(kind, version, &body, now_ms())
            })
            .await?;
            match self.port.put_cas(kind, &stored, expected).await {
                Ok(stored_version) => {
                    log::debug!(
                        "account sync: kind {kind} v{stored_version} ({} bytes) written",
                        stored.len()
                    );
                    self.kinds.entry(kind).or_default().applied = Some(stored_version);
                    return core(&self.core, move |c| {
                        c.account_section_uploaded(kind, version)
                    })
                    .await;
                }
                Err(e) if e.status == 409 => {
                    // Another device wrote first: take its copy, then seal again over it.
                    log::debug!("account sync: kind {kind} v{version} lost a race");
                    self.pull(kind).await?;
                }
                Err(e) if e.status == 429 => {
                    let wait = e
                        .retry_after_ms
                        .map_or(DEFAULT_RETRY_AFTER, Duration::from_millis);
                    log::warn!(
                        "account sync: kind {kind} rate limited for {} ms",
                        wait.as_millis()
                    );
                    self.kinds.entry(kind).or_default().retry_at = Some(Instant::now() + wait);
                    return Err("E_RATE_LIMITED".to_owned());
                }
                Err(e) => {
                    log::warn!("account sync: kind {kind} write failed ({})", api_code(&e));
                    return Err(api_code(&e));
                }
            }
        }
        // Lost every round to other devices this tick: still dirty, the next tick tries again.
        Ok(())
    }
}
