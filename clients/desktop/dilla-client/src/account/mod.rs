//! The account's upkeep: key packages and backups (Task 2: ports of `account/keypackages.ts` and of `ensureBackups` and
//! `repairBackupState` in `account/enrol.ts`), run where `worker/controller.ts` runs them: on every ready of the
//! gateway (`onReady`), the key packages topped up from the ready's count (the server's own count after a reconnect),
//! then the backups ensured, the own device list refreshed, and (for a device it still names) the stored state object
//! repaired.
//!
//! Like the controller, a failure here never stops the client: a key-package publish that fails is recorded and
//! retried with a backoff (5 s doubling to 5 min, the server's count read first), a backup failure waits for the next
//! ready, and a root mismatch is kept for the UI ([`Upkeep::root_mismatch`]) instead of being dropped.

pub mod archive;
pub mod backups;
pub mod keypackages;
pub mod restore_join;
pub mod search_index;
pub mod sync;

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use tokio::task::AbortHandle;

use crate::client::Inner;
use crate::state::account::{SyncReport, SyncStatus};
use crate::state::restore::ArchiveReport;
use crate::sync::api::{Api, CoreHandle, try_core};

use backups::{AfterReady, BackupError, Live};
use keypackages::Limits;
use sync::{SyncEngine, SyncSink};

/// controller.ts `DiagnosticsState['keyPackages']`: what Diagnostics shows of the last publish.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyPackageStatus {
    /// The directory's ordinary count after the last attempt that succeeded (`None`: not known yet).
    pub count: Option<u32>,
    /// Unix seconds of the last publish attempt.
    pub last_attempt: Option<u64>,
    /// The code of the last failed attempt, cleared by a success.
    pub last_error: Option<String>,
}

/// The last ready's backup pass (controller.ts records the root mismatch on the account; every other failure is kept
/// here so it is shown, not swallowed).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BackupStatus {
    /// Unix seconds of the last pass.
    pub last_pass: Option<u64>,
    /// `ensure_backups`' failure (`E_ROOT_MISMATCH` included), if it failed.
    pub ensure_error: Option<String>,
    /// The own-list refresh's or the repair's failure, if one failed (the repair is skipped when the refresh fails).
    pub refresh_error: Option<String>,
}

#[derive(Default)]
struct KeyPackages {
    /// One attempt at a time (controller.ts `keyPackagesBusy`).
    busy: bool,
    delay_ms: u64,
    /// A pending retry (controller.ts `keyPackagesRetry`): a ready meanwhile neither publishes nor cancels it.
    retry: Option<AbortHandle>,
    limits: Option<Limits>,
    status: KeyPackageStatus,
}

/// Told the key package status after each attempt (Task 24's diagnostics: `Diagnostics::set_key_packages`).
pub(crate) type KeyPackageObserver = Arc<dyn Fn(&KeyPackageStatus) + Send + Sync>;

/// One client's account upkeep. Held by the client (`Inner`) and its publisher.
pub(crate) struct Upkeep {
    kp_observer: Mutex<Option<KeyPackageObserver>>,
    core: CoreHandle,
    api: Arc<Api>,
    runtime: tokio::runtime::Handle,
    me: Weak<Upkeep>,
    stopped: AtomicBool,
    kp: Mutex<KeyPackages>,
    /// enrol.ts `confirmedRoots`.
    confirmed_root: Mutex<Option<Vec<u8>>>,
    root_mismatch: AtomicBool,
    /// The last ready's backup pass, as the UI reads it.
    backups_status: Mutex<BackupStatus>,
    user: [u8; 16],
    device: [u8; 16],
    #[cfg(test)]
    panic_next: AtomicBool,
    /// How often [`Upkeep::sync_fetch`] was asked for.
    #[cfg(test)]
    fetches: Arc<AtomicUsize>,
    /// A ready was seen: a later one is a reconnect, whose key-package count is read from the server (controller.ts
    /// `keyPackagesRecheck`).
    seen_ready: AtomicBool,
    /// The sign-outs that are under way, or done ([`Upkeep::signing_out`]).
    sign_outs: Ongoing,
    search: search_index::SearchIndex,
    /// A ready asked for the store to be tidied.
    tidy: AtomicBool,
    /// The task that removes copied edits without a message ([`Upkeep::tidy_store`]).
    tidying: Mutex<Option<AbortHandle>>,
    /// The account record's sync engine (Part C wave 2), started by the first ready pass of a device that holds
    /// K_backup; `None` on a device without it (sync off).
    sync: Mutex<Option<SyncEngine>>,
    /// The engine's status and counters, kept across engines (a stop, a later start).
    sync_report: tokio::sync::watch::Sender<SyncReport>,
    /// The history archive writer's counters and the archive's usage (Part C wave 3).
    archive_report: tokio::sync::watch::Sender<ArchiveReport>,
    /// The restore under way: its nudge (a group changed) and its task.
    restore: Mutex<Option<(tokio::sync::mpsc::UnboundedSender<()>, AbortHandle)>>,
    /// The instance's data directory, where an owed restore's marker lives (`None`: a client's own tests).
    data_dir: Mutex<Option<std::path::PathBuf>>,
    /// The wall clock (and its test hooks) of every archive writer that this upkeep starts, and of the search index.
    archive_cadence: Arc<archive::Cadence>,
    /// Attempts at a whole restore that ended, finished or failed (tests wait on it).
    restore_runs: tokio::sync::watch::Sender<u64>,
    /// One read of the own device list at a time for [`Upkeep::own_list_changed`].
    own_refresh: Arc<tokio::sync::Mutex<()>>,
    /// The last version [`Upkeep::own_list_changed`] read the own list for, and the read succeeded: the same version
    /// named again is not read again, whatever the served list came back at.
    own_asked: AtomicU64,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn now_s() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The pause between two steps of [`Upkeep::tidy_store`]: the index of a large store is done within a minute.
const STEP_PAUSE: Duration = Duration::from_millis(250);

/// How many of something are under way.
#[derive(Clone, Default)]
pub struct Ongoing(Arc<AtomicUsize>);

/// One of them, until it is dropped, by a panic too.
pub struct OngoingOne(Arc<AtomicUsize>);

impl Ongoing {
    pub fn begin(&self) -> OngoingOne {
        self.0.fetch_add(1, Ordering::AcqRel);
        OngoingOne(self.0.clone())
    }

    fn any(&self) -> bool {
        self.0.load(Ordering::Acquire) > 0
    }
}

impl Drop for OngoingOne {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

impl Upkeep {
    pub(crate) fn new(
        core: CoreHandle,
        api: Arc<Api>,
        runtime: tokio::runtime::Handle,
        user: [u8; 16],
        device: [u8; 16],
    ) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            kp_observer: Mutex::default(),
            user,
            device,
            backups_status: Mutex::default(),
            core,
            api,
            runtime,
            me: me.clone(),
            stopped: AtomicBool::new(false),
            kp: Mutex::default(),
            confirmed_root: Mutex::default(),
            root_mismatch: AtomicBool::new(false),
            #[cfg(test)]
            fetches: Arc::default(),
            seen_ready: AtomicBool::new(false),
            sign_outs: Default::default(),
            search: Default::default(),
            tidy: AtomicBool::new(false),
            tidying: Mutex::default(),
            sync: Mutex::default(),
            sync_report: tokio::sync::watch::channel(SyncReport::default()).0,
            archive_report: tokio::sync::watch::channel(ArchiveReport::default()).0,
            restore: Mutex::default(),
            data_dir: Mutex::default(),
            archive_cadence: Arc::default(),
            restore_runs: tokio::sync::watch::channel(0).0,
            own_refresh: Arc::default(),
            own_asked: AtomicU64::new(0),
            #[cfg(test)]
            panic_next: AtomicBool::new(false),
        })
    }

    /// Who is told the key package status after each attempt.
    pub(crate) fn set_key_package_observer(&self, observer: Option<KeyPackageObserver>) {
        *lock(&self.kp_observer) = observer;
    }

    /// The session ended (revoked, failed, stopped): no retry runs again.
    pub(crate) fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        if let Some(t) = lock(&self.kp).retry.take() {
            t.abort();
        }
        if let Some(engine) = lock(&self.sync).take() {
            // Reports `Off`; a pass that ends after it writes nothing.
            engine.stop();
        }
        if let Some((_, task)) = lock(&self.restore).take() {
            task.abort();
        }
    }

    /// Where this instance's data lives. An older version's plaintext restore marker there is moved into the store
    /// now, and the file deleted ([`archive::migrate_marker_file`]); the marker lives in the store from then on.
    pub(crate) fn set_data_dir(&self, dir: std::path::PathBuf) {
        if let Ok(mut core) = self.core.lock() {
            archive::migrate_marker_file(&mut core, &dir);
        }
        *lock(&self.data_dir) = Some(dir);
    }

    /// Whether the store owes a restore; `true` without a data directory (a client's own tests), so nothing is settled
    /// as if none were owed.
    async fn owes_restore(&self) -> bool {
        if lock(&self.data_dir).is_none() {
            return true;
        }
        try_core(&self.core, |c| archive::restore_owed(c))
            .await
            .unwrap_or(true)
    }

    /// The archive writer this device's sync engine runs on its tick.
    fn archive_writer(&self) -> archive::Writer {
        archive::Writer::new(
            self.core.clone(),
            Arc::new(self.live()),
            self.device,
            self.archive_report.clone(),
            self.archive_cadence.clone(),
            lock(&self.data_dir).as_deref(),
        )
    }

    /// The archive writer's clock and its test hooks.
    #[cfg(feature = "testing")]
    pub(crate) fn archive_cadence(&self) -> &archive::Cadence {
        &self.archive_cadence
    }

    /// An attempt at a whole restore ended.
    pub(crate) fn restore_ran(&self) {
        self.restore_runs.send_modify(|n| *n += 1);
    }

    /// Attempts at a whole restore that ended, as they do.
    #[cfg(feature = "testing")]
    pub(crate) fn restore_runs(&self) -> tokio::sync::watch::Receiver<u64> {
        self.restore_runs.subscribe()
    }

    /// Whether this device still owes a restore (its marker is in the store).
    #[cfg(feature = "testing")]
    pub(crate) fn restore_owed(&self) -> bool {
        lock(&self.data_dir).is_some()
            && self
                .core
                .lock()
                .is_ok_and(|core| archive::restore_owed(&core))
    }

    /// The archive writer's counters and the archive's usage, as they change.
    pub(crate) fn archive_reports(&self) -> tokio::sync::watch::Receiver<ArchiveReport> {
        self.archive_report.subscribe()
    }

    /// A group changed on this device: a restore whose chunks wait for a group looks again.
    pub(crate) fn restore_nudge(&self) {
        if let Some((nudge, _)) = lock(&self.restore).as_ref() {
            let _ = nudge.send(());
        }
    }

    /// Fetches and opens the archive manifest before this device revokes another ([`archive::open_before_revoke`]).
    pub(crate) async fn archive_open_before_revoke(&self) {
        archive::open_before_revoke(&self.core, &self.live()).await;
    }

    /// Starts the restore a recovery-key sign-in owes, once a ready found this device listed and holding K_backup; one at
    /// a time. A run that ends early leaves the marker, and the next ready starts it again.
    async fn restore_after_ready(&self, sink: Arc<dyn archive::RestoreSink>) {
        if lock(&self.data_dir).is_none() || self.stopped() {
            return;
        }
        let owed = try_core(&self.core, |c| archive::restore_owed(c))
            .await
            .unwrap_or(false);
        if !owed {
            return;
        }
        let mut slot = lock(&self.restore);
        if slot.as_ref().is_some_and(|(_, task)| !task.is_finished()) {
            return;
        }
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let me = self.me.clone();
        let run = archive::run_restore(
            self.core.clone(),
            Arc::new(self.live()),
            sink,
            rx,
            self.archive_report.clone(),
            self.imports().clone(),
            self.archive_cadence.clone(),
            move || me.upgrade().is_none_or(|upkeep| upkeep.leaving()),
        );
        // What it leaves of the edits is done at the next ready.
        let task = self.runtime.spawn(run);
        *slot = Some((tx, task.abort_handle()));
    }

    fn stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire) || self.core.is_poisoned()
    }

    /// controller.ts `onReady`'s backup steps ([`backups::after_ready`]: ensure, refresh the own device list, repair
    /// only a listed device). A root mismatch is recorded (a later success clears it), and every failure is kept in
    /// [`BackupStatus`] for the UI, never dropped; the next ready tries again.
    async fn ready_pass(
        &self,
        sink: Arc<dyn SyncSink>,
        restore: Arc<dyn archive::RestoreSink>,
    ) -> Result<AfterReady, BackupError> {
        if self.stopped() {
            return Err(BackupError::Core("E_SYNC_STOPPED".into()));
        }
        let port = self.live();
        let pass = backups::after_ready(&port, &self.confirmed_root).await;
        if matches!(pass.outcome, Ok(AfterReady::Listed { .. })) {
            // A device that does not sync can hold shared copies too.
            self.tidy_store();
            self.sync_after_ready(sink).await;
            if lock(&self.sync).is_some() {
                self.restore_after_ready(restore).await;
            }
            // Counted only once this ready decided whether the device syncs: a ready whose own-list refresh failed
            // decided nothing, and must not read as "sync is off" (the prompt to turn it on).
            self.sync_report.send_modify(|r| r.readies += 1);
        }
        match &pass.ensured {
            Ok(()) => self.root_mismatch.store(false, Ordering::Release),
            Err(BackupError::RootMismatch) => self.root_mismatch.store(true, Ordering::Release),
            Err(_) => {}
        }
        *lock(&self.backups_status) = BackupStatus {
            last_pass: Some(now_s()),
            ensure_error: pass.ensured.as_ref().err().map(ToString::to_string),
            refresh_error: pass.outcome.as_ref().err().map(ToString::to_string),
        };
        pass.outcome
    }

    /// Removes, in the background, what an older version or an import left in the store: the copied edits without a
    /// message, when the core says that a pass over them is owed, and the words of deleted messages in the search index
    /// ([`search_index`]). Both go a small step at a time, with a pause after each, so the store stays free, and the core
    /// knows where the last step stopped: what fails, or is cut off, goes on at the next ready, or once a sign-out was
    /// refused. Neither keeps the other from being done.
    ///
    /// The edits wait while a restore runs or is owed, since their messages may still come; its end removes them. The
    /// words wait only while its chunks come in: a restore that waits for a group this device never holds again is owed
    /// for good.
    fn tidy_store(&self) {
        self.tidy.store(true, Ordering::Release);
        self.keep_search_index();
        let mut tidying = lock(&self.tidying);
        if self.leaving() || tidying.as_ref().is_some_and(|task| !task.is_finished()) {
            return;
        }
        let restoring = lock(&self.restore)
            .as_ref()
            .is_some_and(|(_, task)| !task.is_finished());
        let me = self.me.clone();
        let report = self.archive_report.clone();
        let task = self.runtime.spawn(async move {
            // Held only for a step: a client that is closed is not kept.
            let store = || {
                let upkeep = me.upgrade().filter(|upkeep| !upkeep.leaving())?;
                Some(upkeep.core.clone())
            };
            let owed = match me.upgrade() {
                Some(upkeep) => upkeep.owes_restore().await,
                None => true,
            };
            if !restoring && !owed {
                archive::settle_edits(store, &report).await;
            }
        });
        *tidying = Some(task.abort_handle());
    }

    /// Runs a sign-out of this device. The store is not tidied meanwhile, nor after one that succeeds: it is to be wiped.
    /// After one that is refused the tidying goes on.
    pub(crate) async fn signing_out<T, E>(
        self: Arc<Self>,
        work: impl Future<Output = Result<T, E>>,
    ) -> Result<T, E> {
        let hold = self.sign_outs.begin();
        let out = work.await;
        if out.is_ok() {
            // Never lifted.
            std::mem::forget(hold);
            return out;
        }
        drop(hold);
        if self.tidy.load(Ordering::Acquire) {
            // A task that is just ending for the sign-out must not count as one under way.
            for task in [&self.tidying, &self.search.task] {
                if let Some(task) = lock(task).take() {
                    task.abort();
                }
            }
            self.tidy_store();
        }
        out
    }

    /// A sign-out is under way or done, or the client stops: the store is left as it is.
    fn leaving(&self) -> bool {
        self.sign_outs.any() || self.stopped()
    }

    fn live(&self) -> Live {
        Live {
            core: self.core.clone(),
            api: self.api.clone(),
            user: self.user,
            device: self.device,
        }
    }

    /// The account record's sync after a ready pass that found this device listed: started on its first, nudged to
    /// fetch on every later one. Only a device that holds K_backup syncs; any other stays [`SyncStatus::Off`]. Before
    /// the engine first starts, the sink seeds the synced preferences this device holds, once per store
    /// ([`SyncSink::seed`]): a device that kept K_backup at signup or recovery never went through turning sync on.
    async fn sync_after_ready(&self, sink: Arc<dyn SyncSink>) {
        if let Some(engine) = lock(&self.sync).as_ref() {
            engine.fetch();
            return;
        }
        let held = matches!(
            try_core(&self.core, |c| c.k_backup_held()).await,
            Ok(Ok(true))
        );
        if !held {
            return;
        }
        // Before the engine's first fetch, so the account's entries never shadow what this device held.
        let seeding = sink.clone();
        if let Err(code) = try_core(&self.core, move |c| seeding.seed(c))
            .await
            .unwrap_or_else(|_| Err("E_CORE_POISONED".to_owned()))
        {
            log::warn!("sync: the device's settings were not all seeded: {code}");
        }
        let mut slot = lock(&self.sync);
        // Checked under the slot's lock: `stop` marks the upkeep stopped before it takes the slot, so an engine is
        // either never started or taken and stopped.
        if slot.is_none() && !self.stopped() {
            *slot = Some(SyncEngine::start_reporting(
                self.core.clone(),
                Arc::new(self.live()),
                sink,
                self.sync_report.clone(),
                Some(self.archive_writer()),
            ));
        }
    }

    /// Sync was turned on with the recovery key (this device holds K_backup now): the engine starts, and its start
    /// fetches the account's record at once. An engine already running fetches instead.
    pub(crate) fn sync_turned_on(&self, sink: Arc<dyn SyncSink>) {
        let mut slot = lock(&self.sync);
        if let Some(engine) = slot.as_ref() {
            engine.fetch();
        } else if !self.stopped() {
            *slot = Some(SyncEngine::start_reporting(
                self.core.clone(),
                Arc::new(self.live()),
                sink,
                self.sync_report.clone(),
                Some(self.archive_writer()),
            ));
        }
    }

    /// The account record's sync status ([`SyncStatus::Off`] until a device that holds K_backup starts it).
    pub(crate) fn sync_status(&self) -> SyncStatus {
        self.sync_report.borrow().status.clone()
    }

    /// The engine's status and counters, as they change.
    pub(crate) fn sync_reports(&self) -> tokio::sync::watch::Receiver<SyncReport> {
        self.sync_report.subscribe()
    }

    #[cfg(test)]
    pub(crate) fn count_fetches(&self) -> Arc<AtomicUsize> {
        self.fetches.clone()
    }

    /// op 13 `account_changed`: another device of the account wrote a section; the engine fetches.
    pub(crate) fn sync_fetch(&self) {
        #[cfg(test)]
        self.fetches.fetch_add(1, Ordering::SeqCst);
        if let Some(engine) = lock(&self.sync).as_ref() {
            engine.fetch();
        }
    }

    /// The account's own device list changed: op 13 kind 1 at `version` (then `fetch`: the backup index is read after
    /// it, protocol/02 § Control), or a trust pass cached an own list at `version`, newer than the accepted one (an
    /// instance that sends no kind 1). The list is read again and adopted ([`backups::ReadyPort::refresh_own_list`]),
    /// once per version: when the accepted list is at `version` already, nothing is done (no read, no fetch). The
    /// archive writer's next tick answers a device it adds (protocol/06 § Archive, "A new own device").
    pub(crate) fn own_list_changed(&self, version: u64, fetch: bool) {
        let Some(me) = self.me.upgrade() else {
            return;
        };
        if self.stopped() {
            return;
        }
        self.runtime.spawn(async move {
            {
                let _one = me.own_refresh.lock().await;
                let device = me.device;
                let held = try_core(&me.core, |c| c.own_device_list())
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .and_then(|raw| backups::decode_own_list(&raw, &device).ok())
                    .map(|l| l.version);
                // Once per version the instance names, even one the served list never reaches: a nudge that names
                // `u64::MAX` again and again is read once, and a later honest version is still read. Only a read that
                // succeeded counts: after a failed one the same version is read again at its next nudge (another op
                // 13, or the trust pass, whose leaves wait their own backoff).
                let asked = me.own_asked.load(Ordering::Acquire);
                if me.stopped() || held.is_some_and(|held| held >= version) || asked == version {
                    return;
                }
                use backups::ReadyPort as _;
                match me.live().refresh_own_list().await {
                    Ok(_) => me.own_asked.store(version, Ordering::Release),
                    Err(e) => log::warn!(
                        "account: the own device list was not read again ({})",
                        backups::code_of(&e)
                    ),
                }
            }
            if fetch {
                me.sync_fetch();
            }
        });
    }

    /// The person's "Sync now": a fetch, then an upload pass, at once (nothing when sync is off).
    pub(crate) fn sync_now(&self) {
        if let Some(engine) = lock(&self.sync).as_ref() {
            engine.sync_now();
        }
    }

    /// Feature `testing`: an upload pass now, as the tick would run it (nothing when sync is off).
    #[cfg(feature = "testing")]
    pub(crate) fn sync_tick_now(&self) {
        if let Some(engine) = lock(&self.sync).as_ref() {
            engine.tick_now();
        }
    }

    /// Feature `testing`: holds the engine's fetches back while `on` ([`SyncEngine::hold_nudges`]).
    #[cfg(feature = "testing")]
    pub(crate) fn sync_hold_nudges(&self, on: bool) {
        if let Some(engine) = lock(&self.sync).as_ref() {
            engine.hold_nudges(on);
        }
    }

    pub(crate) fn backup_status(&self) -> BackupStatus {
        lock(&self.backups_status).clone()
    }

    /// enrol.ts `E_ROOT_MISMATCH`, as the account slice's `rootMismatch`: the instance holds a backup root this device
    /// did not seal (BACKUPS-RECOVERY-04); the UI alerts.
    pub(crate) fn root_mismatch(&self) -> bool {
        self.root_mismatch.load(Ordering::Acquire)
    }

    pub(crate) fn key_package_status(&self) -> KeyPackageStatus {
        lock(&self.kp).status.clone()
    }

    /// controller.ts `topUpKeyPackages`: one attempt at a time and none while a retry waits; a failure is recorded and
    /// retried after the backoff, the retry reading the server's count first (a publish whose answer was lost is not
    /// published again).
    pub(crate) fn refill(&self, remaining: u32, recheck: bool) {
        let Some(me) = self.me.upgrade() else { return };
        {
            let mut kp = lock(&self.kp);
            if self.stopped() || kp.busy || kp.retry.is_some() {
                return;
            }
            kp.busy = true;
        }
        self.runtime.spawn(async move {
            use futures_util::FutureExt;
            // A panic in the attempt is a failed attempt (recorded, retried with the backoff), never a `busy` left set
            // that would stop every later publish.
            let outcome = std::panic::AssertUnwindSafe(me.refill_once(remaining, recheck))
                .catch_unwind()
                .await
                .unwrap_or_else(|_| Err("E_PANICKED".to_owned()));
            let mut kp = lock(&me.kp);
            kp.busy = false;
            match outcome {
                Ok((known, published)) => {
                    kp.delay_ms = 0;
                    kp.status = KeyPackageStatus {
                        count: Some(known.saturating_add(published)),
                        last_attempt: if published > 0 {
                            Some(now_s())
                        } else {
                            kp.status.last_attempt
                        },
                        last_error: None,
                    };
                }
                Err(code) => {
                    kp.delay_ms = keypackages::next_delay_ms(kp.delay_ms);
                    kp.status.last_attempt = Some(now_s());
                    kp.status.last_error = Some(code);
                    if me.stopped() {
                        return;
                    }
                    let wait = Duration::from_millis(kp.delay_ms);
                    let again = Arc::clone(&me);
                    let handle = me.runtime.spawn(async move {
                        tokio::time::sleep(wait).await;
                        lock(&again.kp).retry = None;
                        again.refill(remaining, true);
                    });
                    kp.retry = Some(handle.abort_handle());
                }
            }
            // Outside the lock: the observer publishes.
            let status = kp.status.clone();
            drop(kp);
            let observer = lock(&me.kp_observer).clone();
            if let Some(observer) = observer {
                observer(&status);
            }
        });
    }

    async fn refill_once(&self, remaining: u32, recheck: bool) -> Result<(u32, u32), String> {
        #[cfg(test)]
        if self.panic_next.swap(false, Ordering::AcqRel) {
            panic!("an injected panic in the refill");
        }
        let cached = lock(&self.kp).limits;
        let limits = match cached {
            Some(l) => l,
            None => {
                let l = keypackages::get_limits(&self.api)
                    .await
                    .map_err(|e| e.code)?;
                lock(&self.kp).limits = Some(l);
                l
            }
        };
        // After a reconnect (or on a retry) the server's own count is asked for; an older server without the route
        // leaves the ready's count.
        let known = if recheck {
            keypackages::get_count(&self.api)
                .await
                .ok()
                .flatten()
                .unwrap_or(remaining)
        } else {
            remaining
        };
        let published = keypackages::refill(&self.core, &self.api, known, limits)
            .await
            .map_err(|e| e.code)?;
        Ok((known, published))
    }
}

/// controller.ts `topUpKeyPackages` for a device's first batch, before its first ready (`keyPackagesOwed`): the
/// instance's own count is read first, so only a directory below the refill threshold is topped up. Answers how many
/// were published; a refusal is the caller's to leave to the ready's refill.
pub(crate) async fn top_up_key_packages(core: &CoreHandle, api: &Api) -> Result<u32, String> {
    let limits = keypackages::get_limits(api).await.map_err(|e| e.code)?;
    let Some(known) = keypackages::get_count(api).await.map_err(|e| e.code)? else {
        // An older instance without the count route: the ready's count decides instead.
        return Ok(0);
    };
    keypackages::refill(core, api, known, limits)
        .await
        .map_err(|e| e.code)
}

/// The screens plan's entry point (Task 2), run on every ready: publishes key packages up to the instance's target
/// when `remaining` (the ready's count; after a reconnect the server's own count is read first) is below its refill
/// threshold.
pub(crate) fn refill_key_packages(inner: &Inner, remaining: u32) {
    let upkeep = inner.upkeep();
    let recheck = upkeep.seen_ready.swap(true, Ordering::AcqRel);
    upkeep.refill(remaining, recheck);
}

/// The screens plan's backup entry point (Task 2), run on every ready in controller.ts' order: `ensure_backups`, then the
/// own device list refreshed, then `repair_backup_state` only for a device the list still names. Answers
/// [`AfterReady::Unlisted`] for a device the newest own list leaves out (the caller signs it out); a failed refresh is
/// the error, and nothing was repaired. A listed device that holds K_backup then starts (or nudges) the account record's
/// sync ([`sync::SyncEngine`]). Whatever the pass answers, a root mismatch that began or ended with it is published
/// ([`publish_root_mismatch`]).
pub(crate) async fn backups_after_ready(inner: &Arc<Inner>) -> Result<AfterReady, BackupError> {
    let sink = Arc::new(crate::client::AccountSyncSink::new(inner));
    let restore = Arc::new(crate::client::RestoreTo::new(inner));
    let outcome = inner.upkeep().ready_pass(sink, restore).await;
    publish_root_mismatch(inner);
    outcome
}

/// Puts the upkeep's root mismatch in the app state (`ProfileState::root_mismatch`), which the shell's banner and
/// Settings -> Devices draw. Published only when it changed; the value is read as the change is applied, so of two
/// passes that overlap the later finding stands.
fn publish_root_mismatch(inner: &Arc<Inner>) {
    if inner.snapshot().profile.root_mismatch == inner.upkeep().root_mismatch() {
        return;
    }
    let upkeep = inner.upkeep().clone();
    inner.publish(move |s| s.profile.root_mismatch = upkeep.root_mismatch());
}

/// Ruling R22: hands `publish` what the app state carries of the sync engine's report ([`SyncState::of`]) now and on
/// every change of it (a report that moves only a counter is not one), until the upkeep's report ends.
pub(crate) async fn publish_sync(
    mut reports: tokio::sync::watch::Receiver<SyncReport>,
    publish: impl Fn(crate::state::account::SyncState),
) {
    let mut last = None;
    loop {
        let now = crate::state::account::SyncState::of(&reports.borrow_and_update());
        if last.as_ref() != Some(&now) {
            last = Some(now.clone());
            publish(now);
        }
        if reports.changed().await.is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ruling R22: every change of the sync engine's report that changes what the app state carries is published (the
    /// section and the banner draw from the state, never by polling); a report that changes only a counter is not, and
    /// the forwarding ends with the upkeep's report.
    #[tokio::test]
    async fn the_sync_status_is_published_on_every_change() {
        use crate::state::account::SyncState;
        let (tx, rx) = tokio::sync::watch::channel(SyncReport::default());
        let (out_tx, mut out) = tokio::sync::mpsc::unbounded_channel();
        let task = tokio::spawn(publish_sync(rx, move |s: SyncState| {
            let _ = out_tx.send(s);
        }));
        let slice = |status: SyncStatus, checked: bool| Some(SyncState { status, checked });
        assert_eq!(out.recv().await, slice(SyncStatus::Off, false));
        tx.send_modify(|r| r.readies += 1);
        assert_eq!(out.recv().await, slice(SyncStatus::Off, true));
        tx.send_modify(|r| r.passes += 1);
        tx.send_modify(|r| r.status = SyncStatus::Syncing);
        assert_eq!(
            out.recv().await,
            slice(SyncStatus::Syncing, true),
            "a counter alone publishes nothing"
        );
        tx.send_modify(|r| r.status = SyncStatus::Failed("E_NETWORK".into()));
        assert_eq!(
            out.recv().await,
            slice(SyncStatus::Failed("E_NETWORK".into()), true)
        );
        drop(tx);
        task.await.unwrap();
        assert_eq!(out.recv().await, None, "nothing after the report ends");
    }

    /// An upkeep over an empty store (and that store), for an instance that does not answer.
    fn upkeep() -> (Arc<Upkeep>, dilla_core::mls::ConnHandle) {
        let conn = Arc::new(Mutex::new(rusqlite::Connection::open_in_memory().unwrap()));
        let core: CoreHandle = Arc::new(Mutex::new(
            dilla_core::client::ClientCore::open(conn.clone()).unwrap(),
        ));
        (upkeep_of(core), conn)
    }

    fn upkeep_of(core: CoreHandle) -> Arc<Upkeep> {
        let auth = crate::auth::AuthToken::new("token");
        let http = crate::http::ReqwestHttp::new(
            url::Url::parse(crate::http::UNREACHABLE).unwrap(),
            auth.clone(),
        )
        .unwrap();
        let api = Arc::new(Api::new(
            http,
            crate::sync::requests::SocketRequests::new(),
            auth,
            core.clone(),
            Arc::new(|_: &str| {}),
        ));
        let runtime = tokio::runtime::Handle::current();
        Upkeep::new(core, api, runtime, [1; 16], [2; 16])
    }

    /// A store of an older version: the search index has a deleted word, and there is a copied edit without its message.
    pub(super) struct Older {
        pub(super) upkeep: Arc<Upkeep>,
        conn: dilla_core::mls::ConnHandle,
        dir: tempfile::TempDir,
    }

    impl Older {
        pub(super) fn new() -> Self {
            let (upkeep, conn) = upkeep();
            let dir = tempfile::tempdir().unwrap();
            upkeep.set_data_dir(dir.path().to_owned());
            lock(&conn)
                .execute_batch(
                    "INSERT INTO app_search(app_search,rank) VALUES('secure-delete',0);
                     DELETE FROM app_meta WHERE k='search_owed';
                     INSERT INTO app_search_rows(group_id,seq,user_id,device_id,body,terms) VALUES
                       (zeroblob(16),1,zeroblob(16),zeroblob(16),'lantern',' lantern'),
                       (zeroblob(16),2,zeroblob(16),zeroblob(16),'comet',' comet');
                     DELETE FROM app_search_rows WHERE seq=1;
                     INSERT INTO app_groups(group_id,kind,target_id,state) VALUES(zeroblob(16),1,zeroblob(16),1);
                     INSERT INTO app_messages(group_id,seq,epoch,recv_ts,status,sender_user,sender_device,msg_id,
                         reply_to,type,body,envelope,franking_tag,provenance)
                       VALUES(zeroblob(16),3,1,1,0,zeroblob(16),zeroblob(16),x'03030303030303030303030303030303',
                         x'09090909090909090909090909090909',1,'comet',x'00',x'00',1);",
                )
                .unwrap();
            Self { upkeep, conn, dir }
        }

        /// `more` other copied edits without their message.
        fn with_edits(self, more: i64) -> Self {
            lock(&self.conn)
                .execute(
                    "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<?1)
                     INSERT INTO app_messages(group_id,seq,epoch,recv_ts,status,sender_user,sender_device,msg_id,
                         reply_to,type,body,envelope,franking_tag,provenance)
                       SELECT zeroblob(16),100+i,1,1,0,zeroblob(16),zeroblob(16),randomblob(16),randomblob(16),1,'comet',
                         x'00',x'00',1 FROM n",
                    [more],
                )
                .unwrap();
            self
        }

        pub(super) fn sql(&self, sql: &str) {
            lock(&self.conn).execute_batch(sql).unwrap();
        }

        fn count(&self, sql: &str) -> i64 {
            lock(&self.conn).query_row(sql, [], |r| r.get(0)).unwrap()
        }

        pub(super) fn word(&self) -> bool {
            self.count(
                "SELECT count(*) FROM app_search_data WHERE instr(block,CAST('lantern' AS BLOB))",
            ) > 0
        }

        fn edits(&self) -> i64 {
            self.count("SELECT count(*) FROM app_messages WHERE type=1")
        }

        fn edit_passes(&self) -> u64 {
            self.upkeep.archive_report.borrow().edit_passes
        }

        /// Nothing was done, and nothing is under way.
        fn untouched(&self) {
            assert_eq!(self.edits(), 1);
            assert_eq!(self.edit_passes(), 0);
            assert!(self.word() && !self.is_cleaned());
            assert!(!self.cleaning());
        }

        fn cleaning(&self) -> bool {
            [&self.upkeep.tidying, &self.upkeep.search.task]
                .into_iter()
                .any(|task| lock(task).as_ref().is_some_and(|task| !task.is_finished()))
        }

        fn is_cleaned(&self) -> bool {
            self.count("SELECT count(*) FROM app_meta WHERE k='search_owed' AND v=x'00'") == 1
        }

        /// The cleaning under way ends, done or not; that of the index then waits for the next time.
        async fn cleaning_ends(&self) {
            tokio::time::timeout(Duration::from_secs(120), async {
                while self.cleaning() && !(self.is_cleaned() && self.edits_are_done()) {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .expect("the cleaning ends");
        }

        fn edits_are_done(&self) -> bool {
            lock(&self.upkeep.tidying)
                .as_ref()
                .is_none_or(|task| task.is_finished())
        }

        async fn cleaned(&self) {
            self.cleaning_ends().await;
            assert!(self.is_cleaned());
            assert!(!self.word(), "the word is gone");
        }
    }

    impl Drop for Older {
        fn drop(&mut self) {
            self.upkeep.stop();
        }
    }

    /// Both passes over a store of an older version run once a start.
    #[tokio::test]
    async fn a_store_is_tidied_once_a_start() {
        let o = Older::new();
        o.upkeep.tidy_store();
        assert!(o.cleaning() && !o.is_cleaned(), "it is under way");
        assert_eq!((o.edits(), o.edit_passes()), (1, 0), "no ready waits");
        o.cleaned().await;
        assert_eq!((o.edits(), o.edit_passes()), (0, 1));
        o.upkeep.tidy_store();
        o.cleaning_ends().await;
        assert_eq!(o.edit_passes(), 1);
    }

    /// The store remembers that no pass is owed: the next start does none.
    #[tokio::test]
    async fn a_second_start_does_not_look_at_the_edits() {
        let o = Older::new();
        o.upkeep.tidy_store();
        o.cleaned().await;
        let core = dilla_core::client::ClientCore::open(o.conn.clone()).unwrap();
        let again = upkeep_of(Arc::new(Mutex::new(core)));
        again.set_data_dir(o.dir.path().to_owned());
        again.tidy_store();
        tokio::time::timeout(Duration::from_secs(20), async {
            while !lock(&again.tidying).as_ref().unwrap().is_finished() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the second start's look at the store ends");
        assert_eq!(again.archive_report.borrow().edit_passes, 0);
        again.stop();
    }

    /// A pass over many edits is made in steps. A sign-out ends it between two; when it fails, the pass goes on by itself.
    #[tokio::test(start_paused = true)]
    async fn a_sign_out_stops_the_pass_over_the_edits_and_one_that_fails_lets_it_go_on() {
        let o = Older::new().with_edits(200);
        o.upkeep.tidy_store();
        let refused = o.upkeep.clone().signing_out(async {
            tokio::time::sleep(Duration::from_secs(90)).await;
            assert!(o.edits_are_done());
            let left = o.edits();
            assert!(0 < left && left < 201, "{left} edits are left");
            assert_eq!(o.edit_passes(), 0);
            // A ready meanwhile changes nothing.
            o.upkeep.tidy_store();
            assert!(o.edits_are_done());
            Err::<(), ()>(())
        });
        tokio::time::timeout(Duration::from_secs(20), async {
            while o.edits() == 201 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("a step");
        refused.await.unwrap_err();
        o.cleaned().await;
        assert_eq!((o.edits(), o.edit_passes()), (0, 1));
    }

    /// A restore can wait for a group that this device never holds again. The edits wait with it, because their messages
    /// may still come; the words of deleted messages do not.
    #[tokio::test]
    async fn the_index_is_cleaned_while_a_restore_waits_for_a_group() {
        let o = Older::new();
        let waiting = archive::encode_chunks(&[([3; 16], 4, [5; 32])]);
        o.upkeep
            .core
            .lock()
            .unwrap()
            .archive_restore_marker_put(&waiting)
            .unwrap();
        o.upkeep.tidy_store();
        o.cleaned().await;
        assert_eq!((o.edits(), o.edit_passes()), (1, 0), "the edit waits");
        o.upkeep
            .core
            .lock()
            .unwrap()
            .archive_restore_marker_clear()
            .unwrap();
        o.upkeep.tidy_store();
        o.cleaning_ends().await;
        assert_eq!((o.edits(), o.edit_passes()), (0, 1));
    }

    /// The same while the restore runs. Its end removes the edits itself, and no ready does it again.
    #[tokio::test]
    async fn the_index_is_cleaned_while_a_restore_runs() {
        let o = Older::new();
        let run = o.upkeep.runtime.spawn(std::future::pending::<()>());
        let (nudge, _nudges) = tokio::sync::mpsc::unbounded_channel();
        *lock(&o.upkeep.restore) = Some((nudge, run.abort_handle()));
        o.upkeep.tidy_store();
        o.cleaned().await;
        assert_eq!((o.edits(), o.edit_passes()), (1, 0));
        // As the restore's task does at its end.
        assert!(
            archive::settle_edits(|| Some(o.upkeep.core.clone()), &o.upkeep.archive_report).await
        );
        assert_eq!((o.edits(), o.edit_passes()), (0, 1));
        run.abort();
        let _ = run.await;
        o.upkeep.tidy_store();
        o.cleaning_ends().await;
        assert_eq!(o.edit_passes(), 1, "the restore did it");
    }

    /// A sign-out stops the cleaning between two steps. After one that fails it goes on by itself.
    #[tokio::test(start_paused = true)]
    async fn a_sign_out_stops_the_cleaning_and_one_that_fails_lets_it_go_on() {
        let o = Older::new();
        o.upkeep.tidy_store();
        let upkeep = o.upkeep.clone();
        let refused = upkeep.signing_out(async {
            tokio::time::sleep(Duration::from_secs(150)).await;
            assert!(o.word() && !o.is_cleaned(), "the cleaning was not done");
            Err::<(), ()>(())
        });
        refused.await.unwrap_err();
        o.cleaned().await;
        o.cleaning_ends().await;
        assert_eq!(o.edits(), 0);
    }

    /// Of two sign-outs the one that fails lets nothing go on while the other runs. One that panics does not keep the
    /// store untidied.
    #[tokio::test]
    async fn the_store_waits_for_every_sign_out_and_for_none_that_panicked() {
        let o = Older::new();
        let first = o.upkeep.clone().signing_out(async {
            let second = o.upkeep.clone().signing_out(async { Err::<(), ()>(()) });
            second.await.unwrap_err();
            assert!(o.upkeep.leaving());
            Err::<(), ()>(())
        });
        first.await.unwrap_err();
        assert!(!o.upkeep.leaving());
        assert!(!o.cleaning(), "no ready asked for it yet");
        let work = async { panic!("a sign-out") };
        let panicked = tokio::spawn(o.upkeep.clone().signing_out::<(), ()>(work));
        assert!(panicked.await.is_err());
        assert!(!o.upkeep.leaving());
    }

    /// A sign-out that is done, and a client that stops, leave the store as it is; and a ready that did not find the device listed may end in one.
    #[tokio::test]
    async fn a_store_is_left_alone_when_a_sign_out_is_under_way() {
        struct NoRestore;
        impl restore_join::JoinPort for NoRestore {}
        #[async_trait::async_trait]
        impl archive::RestoreSink for NoRestore {
            async fn groups(&self) -> std::collections::BTreeSet<[u8; 16]> {
                Default::default()
            }
            async fn restored(&self) {}
            fn publish(&self, _state: crate::state::restore::RestoreState) {}
        }
        let o = Older::new();
        let ready = o
            .upkeep
            .ready_pass(Arc::new(sync::NoSink), Arc::new(NoRestore));
        assert!(ready.await.is_err(), "the instance does not answer");
        o.untouched();
        let signed_out = o.upkeep.clone().signing_out(async { Ok::<(), ()>(()) });
        signed_out.await.unwrap();
        o.upkeep.tidy_store();
        o.untouched();
        o.upkeep.sign_outs.0.store(0, Ordering::Release);
        o.upkeep.stop();
        o.upkeep.tidy_store();
        o.untouched();
    }

    /// The edits' pass fails: the index is cleaned all the same, and the next ready tries the edits again.
    #[tokio::test]
    async fn a_failed_pass_holds_up_nothing_and_is_tried_at_the_next_ready() {
        let o = Older::new();
        lock(&o.conn)
            .execute_batch(
                "CREATE TRIGGER fail BEFORE DELETE ON app_messages BEGIN SELECT RAISE(ABORT,'no'); END",
            )
            .unwrap();
        o.upkeep.tidy_store();
        o.cleaned().await;
        assert_eq!((o.edits(), o.edit_passes()), (1, 0));
        lock(&o.conn).execute_batch("DROP TRIGGER fail").unwrap();
        o.upkeep.tidy_store();
        o.cleaning_ends().await;
        assert_eq!((o.edits(), o.edit_passes()), (0, 1));
    }

    /// The index is tried again an hour later, with a ready or without.
    #[tokio::test(start_paused = true)]
    async fn a_failed_cleaning_of_the_index_is_tried_again_an_hour_later() {
        let o = Older::new();
        lock(&o.conn)
            .execute_batch(
                "CREATE TRIGGER fail BEFORE INSERT ON app_meta WHEN new.k='search_owed' BEGIN SELECT RAISE(ABORT,'no'); END",
            )
            .unwrap();
        o.upkeep.tidy_store();
        tokio::time::sleep(Duration::from_secs(59 * 60)).await;
        assert!(o.word() && !o.is_cleaned());
        lock(&o.conn).execute_batch("DROP TRIGGER fail").unwrap();
        tokio::time::sleep(Duration::from_secs(3 * 60)).await;
        assert!(o.is_cleaned() && !o.word());
        assert_eq!(o.edit_passes(), 1);
    }

    /// A panic inside a refill attempt resets `busy` (and is recorded and retried), so later publishes still run.
    #[tokio::test]
    async fn a_panicking_refill_resets_busy() {
        let (upkeep, _) = upkeep();
        upkeep.panic_next.store(true, Ordering::Release);
        upkeep.refill(0, false);
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if !lock(&upkeep.kp).busy && upkeep.key_package_status().last_error.is_some() {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the attempt ended");
        let kp = lock(&upkeep.kp);
        assert!(!kp.busy, "busy is reset");
        assert_eq!(kp.status.last_error.as_deref(), Some("E_PANICKED"));
        assert!(kp.retry.is_some(), "a retry is armed");
        drop(kp);
        upkeep.stop();
    }
}
