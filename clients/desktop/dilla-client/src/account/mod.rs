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
pub mod sync;

use std::sync::atomic::{AtomicBool, Ordering};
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
    /// A ready was seen: a later one is a reconnect, whose key-package count is read from the server (controller.ts
    /// `keyPackagesRecheck`).
    seen_ready: AtomicBool,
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
    /// The archive writer's clock (and its test hooks), shared by every writer this upkeep starts.
    archive_cadence: Arc<archive::Cadence>,
    /// Attempts at a whole restore that ended, finished or failed (tests wait on it).
    restore_runs: tokio::sync::watch::Sender<u64>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn now_s() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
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
            seen_ready: AtomicBool::new(false),
            sync: Mutex::default(),
            sync_report: tokio::sync::watch::channel(SyncReport::default()).0,
            archive_report: tokio::sync::watch::channel(ArchiveReport::default()).0,
            restore: Mutex::default(),
            data_dir: Mutex::default(),
            archive_cadence: Arc::default(),
            restore_runs: tokio::sync::watch::channel(0).0,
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

    /// Where this instance's data lives: an owed restore's marker ([`archive::mark_restore_owed`]) is read there.
    pub(crate) fn set_data_dir(&self, dir: std::path::PathBuf) {
        *lock(&self.data_dir) = Some(dir);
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

    /// Whether this device still owes a restore (its marker is in the data directory).
    #[cfg(feature = "testing")]
    pub(crate) fn restore_owed(&self) -> bool {
        lock(&self.data_dir)
            .as_deref()
            .is_some_and(archive::restore_owed)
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
    fn restore_after_ready(&self, sink: Arc<dyn archive::RestoreSink>) {
        let Some(dir) = lock(&self.data_dir).clone() else {
            return;
        };
        if !archive::restore_owed(&dir) || self.stopped() {
            return;
        }
        let mut slot = lock(&self.restore);
        if slot.as_ref().is_some_and(|(_, task)| !task.is_finished()) {
            return;
        }
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let task = self.runtime.spawn(archive::run_restore(
            self.core.clone(),
            Arc::new(self.live()),
            dir,
            sink,
            rx,
        ));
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
            self.sync_after_ready(sink).await;
            if lock(&self.sync).is_some() {
                self.restore_after_ready(restore);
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

    /// op 13 `account_changed`: another device of the account wrote a section; the engine fetches.
    pub(crate) fn sync_fetch(&self) {
        if let Some(engine) = lock(&self.sync).as_ref() {
            engine.fetch();
        }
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

    /// A panic inside a refill attempt resets `busy` (and is recorded and retried), so later publishes still run.
    #[tokio::test]
    async fn a_panicking_refill_resets_busy() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        let core: CoreHandle = Arc::new(Mutex::new(
            dilla_core::client::ClientCore::open(Arc::new(Mutex::new(conn))).unwrap(),
        ));
        let auth = crate::auth::AuthToken::new("token");
        let http = crate::http::ReqwestHttp::new(
            url::Url::parse("http://127.0.0.1:9").unwrap(),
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
        let upkeep = Upkeep::new(
            core,
            api,
            tokio::runtime::Handle::current(),
            [1; 16],
            [2; 16],
        );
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
