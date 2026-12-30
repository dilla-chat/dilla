//! Who has an instance: one owner, the engine's slot, and one mutex. Each instance a sign-in, a start or a client uses has an
//! entry here, which keeps the instance's hold (`Instances::hold`) for as long as anything of it may have its store open:
//!
//! ```text
//! (none) ─sign_in─▶ SigningIn ─end─▶ Stopping
//! (none) ─start──▶ Starting ─in time─▶ Running ─stop, drop, Revoked─▶ Stopping
//!                           ─timed out─▶ Starting{abandoned} ─the late start ends─▶ Stopping
//! Stopping ─store closed─▶ (Erasing, when revoked) ─▶ (none)
//! ```
//!
//! Every way out of `Stopping` goes through [`Slot::settle`], in this one place: it waits for the store to close, and an
//! instance whose device was removed goes through the erase before its hold may go. No thread of the slot's own lets a hold
//! go.
//!
//! **The erase owed is durable.** The moment the engine learns that a device was removed, it writes a marker beside the
//! instance's folder (`instances/<n>.erase-owed`: the server and this enrolment's nonce, no content), under the
//! instance's hold, before anything else. The erase runs whenever the instance is closed (a settle after a stop, a late
//! start, a drop) and at every `Engine.open` and `instances()`; the marker goes only after the store and its key are gone.
//! Until then the instance is not listed and never started or signed into (fail closed). The nonce (`phone-enrolment` in
//! the folder, made with the marker if it is missing) binds the marker to this enrolment: a folder with another one is a
//! newer enrolment, which the marker never erases.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use dilla_client::StoreProbe;
use dilla_client::instances::{InstanceError, InstanceGuard, Instances};
use dilla_client::seams::{InstanceConfig, InstanceId};

use crate::engine::lock;
use crate::{EngineError, Keys, refused};

/// How long a step that closes a store waits for it.
pub(crate) const STOP_LIMIT: Duration = Duration::from_secs(5);

pub(crate) enum Held {
    /// A sign-in flow has the store open.
    SigningIn,
    /// `Client::start` runs on its thread; `abandoned` once the caller stopped waiting for it.
    Starting { abandoned: bool },
    /// A client runs.
    Running,
    /// The store is closing: `None` when nothing can have it open any more.
    Stopping(Option<StoreProbe>),
}

pub(crate) struct Entry {
    cfg: InstanceConfig,
    /// Which owner this is: a later owner of the same instance has another, so an old one never touches its entry.
    token: u64,
    held: Held,
    /// Kept for the entry's whole life, dropped last.
    _hold: InstanceGuard,
}

pub(crate) struct Slot {
    root: PathBuf,
    keys: Arc<Keys>,
    entries: Mutex<HashMap<InstanceId, Entry>>,
    tokens: std::sync::atomic::AtomicU64,
    /// Tests: every store reads as still open while this is set (a client that drains).
    held_open: AtomicBool,
    /// Tests: the app ends after an erase is owed and before it runs.
    crash: AtomicBool,
}

pub(crate) type Entries<'a> = MutexGuard<'a, HashMap<InstanceId, Entry>>;

fn instance_error(e: InstanceError) -> EngineError {
    match e {
        InstanceError::InUse => refused("E_RUNNING"),
        InstanceError::Keychain => refused("E_KEYSTORE"),
        InstanceError::Changed | InstanceError::Store(_) => refused("E_STORE"),
    }
}

/// The marker of an erase owed, beside the instance's folder.
fn marker(cfg: &InstanceConfig) -> PathBuf {
    let mut name = cfg.data_dir.file_name().unwrap_or_default().to_os_string();
    name.push(".erase-owed");
    cfg.data_dir.with_file_name(name)
}

const ENROLMENT: &str = "phone-enrolment";

/// Whether an erase is owed for `cfg`'s instance.
pub(crate) fn owes(cfg: &InstanceConfig) -> bool {
    marker(cfg).exists()
}

fn nonce_of(cfg: &InstanceConfig) -> Option<String> {
    std::fs::read_to_string(cfg.data_dir.join(ENROLMENT))
        .ok()
        .map(|n| n.trim().to_owned())
}

/// 32 hex digits no other enrolment has (the process's random hash keys and the time).
fn new_nonce() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut out = String::new();
    for round in 0u8..2 {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u8(round);
        h.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos()),
        );
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out
}

fn write_file(path: &Path, body: &str) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(body.as_bytes())?;
    f.sync_all()?;
    std::fs::rename(&tmp, path)
}

/// Writes the marker of an erase owed for `cfg`'s instance, bound to its enrolment (the nonce, made now if the folder has
/// none). For a caller that has the instance's hold.
fn mark(cfg: &InstanceConfig) -> Result<(), EngineError> {
    let nonce = if cfg.data_dir.is_dir() {
        match nonce_of(cfg) {
            Some(n) => Some(n),
            None => {
                let n = new_nonce();
                write_file(&cfg.data_dir.join(ENROLMENT), &n).map_err(|_| refused("E_STORE"))?;
                Some(n)
            }
        }
    } else {
        None
    };
    let body = format!("{}\n{}\n", cfg.server, nonce.as_deref().unwrap_or("-"));
    write_file(&marker(cfg), &body).map_err(|_| refused("E_STORE"))
}

/// Does the erase a marker owes, under the hold the caller has, and only then removes the marker. A marker whose instance
/// is gone, or listed for another server, or whose folder has another enrolment's nonce, owes nothing more.
fn finish(root: &Path, cfg: &InstanceConfig, keys: &Keys) -> Result<(), EngineError> {
    let path = marker(cfg);
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return Ok(());
    };
    let mut lines = raw.lines();
    let (server, nonce) = (lines.next().unwrap_or_default(), lines.next());
    let list = Instances::load(root).map_err(|_| refused("E_STORE"))?;
    let same = list
        .get(cfg.id)
        .is_some_and(|c| c.server.as_str() == server);
    let newer = matches!((nonce, nonce_of(cfg)), (Some(m), Some(here)) if m != "-" && m != here);
    if same && !newer {
        erase_held(root, cfg, keys)?;
    }
    match std::fs::remove_file(&path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(refused("E_STORE")),
        _ => Ok(()),
    }
}

/// The two halves of `Instances::remove_erasing` (the database key first, so nothing that stays can be read, then the
/// folder and the entry), under the hold the caller's entry has: no other start or sign-in of the instance can have run
/// while it was held, which binds the erase to this enrolment.
fn erase_held(root: &Path, cfg: &InstanceConfig, keys: &Keys) -> Result<(), EngineError> {
    let mut list = Instances::load(root).map_err(|_| refused("E_STORE"))?;
    if list
        .erase_key(cfg.id, &cfg.server, Some(keys), false)
        .map_err(instance_error)?
        .is_some()
    {
        list.remove_verified(cfg.id, &cfg.server, false)
            .map_err(instance_error)?;
    }
    Ok(())
}

impl Slot {
    pub(crate) fn new(root: PathBuf, keys: Arc<Keys>) -> Arc<Self> {
        Arc::new(Self {
            root,
            keys,
            entries: Mutex::new(HashMap::new()),
            tokens: std::sync::atomic::AtomicU64::new(1),
            held_open: AtomicBool::new(false),
            crash: AtomicBool::new(false),
        })
    }

    pub(crate) fn entries(&self) -> Entries<'_> {
        lock(&self.entries)
    }

    pub(crate) fn crash_before_erase(&self, on: bool) {
        self.crash.store(on, Ordering::Release);
    }

    pub(crate) fn hold_open(&self, on: bool) {
        self.held_open.store(on, Ordering::Release);
    }

    fn closed(&self, probe: Option<&StoreProbe>) -> bool {
        !self.held_open.load(Ordering::Acquire) && probe.is_none_or(StoreProbe::is_closed)
    }

    /// Every erase owed is tried now (at `Engine.open`, every `instances()` and before a sign-in), unless its client still
    /// runs; one that cannot be done stays owed. Answers the instances that still owe one: not listed for the phone.
    pub(crate) fn finish_owed(
        &self,
        entries: &mut Entries<'_>,
    ) -> Result<Vec<InstanceId>, EngineError> {
        let list = Instances::load(&self.root).map_err(|_| refused("E_STORE"))?;
        // A marker whose instance is no longer listed is one whose erase was done (the app ended before the marker went):
        // it goes now, before an id is ever given out again.
        let markers: Vec<PathBuf> = list.list().iter().map(marker).collect();
        if let Ok(found) = std::fs::read_dir(self.root.join("instances")) {
            for file in found.flatten() {
                let path = file.path();
                let orphan =
                    path.extension().is_some_and(|e| e == "erase-owed") && !markers.contains(&path);
                if orphan {
                    std::fs::remove_file(&path).map_err(|_| refused("E_STORE"))?;
                }
            }
        }
        let mut owed = Vec::new();
        for cfg in list.list().iter().filter(|c| owes(c)) {
            // Held here: settled, which does the erase once its store has closed (not while its client runs). Else under a
            // hold of its own.
            let done = if entries.contains_key(&cfg.id) {
                self.settle(entries, cfg.id, None, &|| false).is_ok()
            } else {
                list.hold(cfg.id)
                    .is_ok_and(|_hold| finish(&self.root, cfg, &self.keys).is_ok())
            };
            if !done && owes(cfg) {
                owed.push(cfg.id);
            }
        }
        Ok(owed)
    }

    /// The device of this owner's entry was removed: the erase owed is written down before anything else.
    pub(crate) fn mark(
        entries: &mut Entries<'_>,
        id: InstanceId,
        token: u64,
    ) -> Result<(), EngineError> {
        match Self::own(entries, id, token) {
            Some(entry) => mark(&entry.cfg),
            None => Ok(()),
        }
    }

    /// The only way out of `Stopping`: waits (at most [`STOP_LIMIT`]) for the store to close, then (`revoked`, read only
    /// now, may add one) does the erase owed, and only then lets the hold go. `E_STILL_OPEN`, or the erase's code, keeps
    /// the entry held. Nothing for an instance without an entry (or, with `token`, without this owner's); `E_RUNNING` for
    /// one in use.
    pub(crate) fn settle(
        &self,
        entries: &mut Entries<'_>,
        id: InstanceId,
        token: Option<u64>,
        revoked: &dyn Fn() -> bool,
    ) -> Result<(), EngineError> {
        let Some(entry) = entries
            .get(&id)
            .filter(|e| token.is_none_or(|t| t == e.token))
        else {
            return Ok(());
        };
        let Held::Stopping(probe) = &entry.held else {
            return Err(refused("E_RUNNING"));
        };
        let begun = Instant::now();
        while !self.closed(probe.as_ref()) {
            if begun.elapsed() > STOP_LIMIT {
                return Err(refused("E_STILL_OPEN"));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        if revoked() {
            mark(&entry.cfg)?;
        }
        if owes(&entry.cfg) {
            if self.crash.load(Ordering::Acquire) {
                return Err(refused("E_TEST_CRASH"));
            }
            finish(&self.root, &entry.cfg, &self.keys)?;
        }
        entries.remove(&id);
        Ok(())
    }

    /// A new owner of `cfg`'s instance (a sign-in or a start): what a stopped one left is settled first; then the hold is
    /// taken, and the instance must still be listed for the same server under it. `E_RUNNING` while it is in use.
    /// Answers the new owner's token.
    pub(crate) fn begin(
        &self,
        entries: &mut Entries<'_>,
        cfg: &InstanceConfig,
        held: Held,
    ) -> Result<u64, EngineError> {
        self.settle(entries, cfg.id, None, &|| false)
            .map_err(|_| refused("E_RUNNING"))?;
        let list = Instances::load(&self.root).map_err(|_| refused("E_STORE"))?;
        let hold = list.hold(cfg.id).map_err(instance_error)?;
        // An erase owed is done first; until it is, the instance is never opened again.
        if owes(cfg) {
            finish(&self.root, cfg, &self.keys)?;
        }
        // Under the hold: a removal or a reuse of the id just before is seen here.
        let list = Instances::load(&self.root).map_err(|_| refused("E_STORE"))?;
        if list.get(cfg.id).is_none_or(|c| c.server != cfg.server) {
            return Err(refused("E_NO_INSTANCE"));
        }
        let token = self.tokens.fetch_add(1, Ordering::AcqRel);
        entries.insert(
            cfg.id,
            Entry {
                cfg: cfg.clone(),
                token,
                held,
                _hold: hold,
            },
        );
        Ok(token)
    }

    fn own<'e>(entries: &'e mut Entries<'_>, id: InstanceId, token: u64) -> Option<&'e mut Entry> {
        entries.get_mut(&id).filter(|e| e.token == token)
    }

    /// This owner's entry of `id` is now `held`. Nothing when it has none any more.
    pub(crate) fn to(entries: &mut Entries<'_>, id: InstanceId, token: u64, held: Held) {
        if let Some(entry) = Self::own(entries, id, token) {
            entry.held = held;
        }
    }

    /// Whether this owner still has an entry of `id`.
    pub(crate) fn has(entries: &mut Entries<'_>, id: InstanceId, token: u64) -> bool {
        Self::own(entries, id, token).is_some()
    }

    /// Whether this owner's entry of `id` is a start the caller gave up on.
    pub(crate) fn abandoned(entries: &mut Entries<'_>, id: InstanceId, token: u64) -> bool {
        Self::own(entries, id, token)
            .is_some_and(|e| matches!(e.held, Held::Starting { abandoned: true }))
    }

    /// Whether a client runs or starts, of any instance: there is one at a time.
    pub(crate) fn busy(entries: &Entries<'_>) -> bool {
        entries
            .values()
            .any(|e| matches!(e.held, Held::Running | Held::Starting { .. }))
    }

    /// Removes `cfg`'s instance by hand: what a stopped owner left is settled (an owed erase is done there), then, if it is
    /// still listed, `Instances::remove_erasing`.
    pub(crate) fn remove(&self, cfg: &InstanceConfig) -> Result<(), EngineError> {
        let mut entries = self.entries();
        self.settle(&mut entries, cfg.id, None, &|| false)
            .map_err(|e| match e {
                EngineError::Refused { code, .. } if code == "E_STILL_OPEN" => refused("E_RUNNING"),
                other => other,
            })?;
        let mut list = Instances::load(&self.root).map_err(|_| refused("E_STORE"))?;
        if list.get(cfg.id).is_none_or(|c| c.server != cfg.server) {
            return Ok(());
        }
        if owes(cfg) {
            let _hold = list.hold(cfg.id).map_err(instance_error)?;
            return finish(&self.root, cfg, &self.keys);
        }
        list.remove_erasing(cfg.id, &cfg.server, self.keys.as_ref())
            .map(drop)
            .map_err(instance_error)
    }
}
