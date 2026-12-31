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
    /// The device was removed: shared with the owner, set the moment it sees `Revoked` (a status read, a stop, a drop,
    /// a start refused), never cleared until the erase is done. Every settle reads it after the store has closed.
    revoked: Arc<AtomicBool>,
    /// Kept for the entry's whole life, dropped last.
    _hold: InstanceGuard,
}

pub(crate) struct Slot {
    root: PathBuf,
    keys: Arc<Keys>,
    entries: Mutex<HashMap<InstanceId, Entry>>,
    tokens: std::sync::atomic::AtomicU64,
    /// Tests: every store reads as still open while this is set (a client that drains). Not in the shipped library.
    #[cfg(any(test, feature = "testing"))]
    held_open: AtomicBool,
    /// Tests: the app ends after an erase is owed and before it runs. Not in the shipped library.
    #[cfg(any(test, feature = "testing"))]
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

/// What the marker of `cfg`'s instance says. Only a marker that is not there owes nothing: one that cannot be read (any
/// other error) is owed, and blocks the instance until it reads.
enum Marker {
    Absent,
    Owed {
        server: String,
        nonce: Option<String>,
    },
    Unreadable,
}

fn marker_state(cfg: &InstanceConfig) -> Marker {
    let path = marker(cfg);
    match std::fs::symlink_metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Marker::Absent,
        Err(_) => return Marker::Unreadable,
        Ok(_) => {}
    }
    match std::fs::read_to_string(&path) {
        Ok(raw) => {
            let mut lines = raw.lines();
            let server = lines.next().unwrap_or_default().to_owned();
            let nonce = lines.next().filter(|n| *n != "-").map(str::to_owned);
            Marker::Owed { server, nonce }
        }
        Err(_) => Marker::Unreadable,
    }
}

/// Whether an erase is owed for `cfg`'s instance (a marker that cannot be read is).
pub(crate) fn owes(cfg: &InstanceConfig) -> bool {
    !matches!(marker_state(cfg), Marker::Absent)
}

/// The folder's own canonical path, which its nonce file names: a nonce file in another folder (a copy) is none.
fn folder_name(cfg: &InstanceConfig) -> Option<String> {
    std::fs::canonicalize(&cfg.data_dir)
        .ok()
        .map(|p| p.to_string_lossy().into_owned())
}

/// This folder's enrolment nonce: `None` without one, or with one that names another folder.
fn nonce_of(cfg: &InstanceConfig) -> Option<String> {
    let raw = std::fs::read_to_string(cfg.data_dir.join(ENROLMENT)).ok()?;
    let mut lines = raw.lines();
    let (nonce, dir) = (lines.next()?.trim(), lines.next()?);
    (Some(dir.to_owned()) == folder_name(cfg)).then(|| nonce.to_owned())
}

/// What [`Slot::erase_owned`] came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Owned {
    /// The instance is erased (no marker, not listed for its server).
    Erased,
    /// The folder has another enrolment's nonce, read as such, and no erase is owed: the owner's own is gone.
    NewerEnrolment,
    /// Not known to be gone: not erased. Tried again, or said as an error.
    Unknown,
}

/// The folder's nonce file as read: only a nonce read and naming this folder is one.
enum Nonce {
    Read(String),
    Missing,
    Unreadable,
}

fn read_nonce(cfg: &InstanceConfig) -> Nonce {
    match std::fs::read_to_string(cfg.data_dir.join(ENROLMENT)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Nonce::Missing,
        Err(_) => Nonce::Unreadable,
        Ok(raw) => {
            let mut lines = raw.lines();
            match (lines.next(), lines.next()) {
                (Some(n), Some(dir)) if Some(dir.to_owned()) == folder_name(cfg) => {
                    Nonce::Read(n.trim().to_owned())
                }
                _ => Nonce::Unreadable,
            }
        }
    }
}

/// This folder's enrolment nonce, made now if it has none: what an owner keeps to know its own enrolment later.
pub(crate) fn enrolment(cfg: &InstanceConfig) -> Option<String> {
    nonce_of(cfg).or_else(|| new_enrolment(cfg).ok().flatten())
}

/// Gives the folder a nonce of its own, a new one: at every new enrolment, and when a marker needs one. Nothing for a
/// folder that is not there.
pub(crate) fn new_enrolment(cfg: &InstanceConfig) -> Result<Option<String>, EngineError> {
    let Some(dir) = folder_name(cfg) else {
        return Ok(None);
    };
    let nonce = new_nonce();
    let path = cfg.data_dir.join(ENROLMENT);
    // The old one goes first: a write that fails then leaves no nonce, never the earlier enrolment's.
    match std::fs::remove_file(&path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(refused("E_STORE")),
        _ => {}
    }
    write_file(&path, &format!("{nonce}\n{dir}\n")).map_err(|_| refused("E_STORE"))?;
    Ok(Some(nonce))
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
    let nonce = match nonce_of(cfg) {
        Some(n) => Some(n),
        None => new_enrolment(cfg)?,
    };
    let body = format!("{}\n{}\n", cfg.server, nonce.as_deref().unwrap_or("-"));
    write_file(&marker(cfg), &body).map_err(|_| refused("E_STORE"))
}

/// Does the erase a marker owes, under the hold the caller has, and only then removes the marker. A marker whose instance
/// is gone, or listed for another server, or whose folder has another enrolment's nonce, owes nothing more.
/// A marker that cannot be read is `E_STORE`: nothing is erased and nothing removed, and the instance stays blocked.
fn finish(root: &Path, cfg: &InstanceConfig, keys: &Keys) -> Result<(), EngineError> {
    let (server, nonce) = match marker_state(cfg) {
        Marker::Absent => return Ok(()),
        Marker::Unreadable => return Err(refused("E_STORE")),
        Marker::Owed { server, nonce } => (server, nonce),
    };
    let list = Instances::load(root).map_err(|_| refused("E_STORE"))?;
    let same = list
        .get(cfg.id)
        .is_some_and(|c| c.server.as_str() == server);
    let newer = matches!((&nonce, nonce_of(cfg)), (Some(m), Some(here)) if *m != here);
    if same && !newer {
        erase_held(root, cfg, keys)?;
    }
    unmark(cfg)
}

/// Removes the marker, if there is one.
fn unmark(cfg: &InstanceConfig) -> Result<(), EngineError> {
    match std::fs::remove_file(marker(cfg)) {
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
        // The nonce first: after a partial erase, no old marker can match what this folder becomes.
        match std::fs::remove_file(cfg.data_dir.join(ENROLMENT)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(refused("E_STORE")),
            _ => {}
        }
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
            #[cfg(any(test, feature = "testing"))]
            held_open: AtomicBool::new(false),
            #[cfg(any(test, feature = "testing"))]
            crash: AtomicBool::new(false),
        })
    }

    pub(crate) fn entries(&self) -> Entries<'_> {
        lock(&self.entries)
    }

    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn crash_before_erase(&self, on: bool) {
        self.crash.store(on, Ordering::Release);
    }

    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn hold_open(&self, on: bool) {
        self.held_open.store(on, Ordering::Release);
    }

    fn closed(&self, probe: Option<&StoreProbe>) -> bool {
        #[cfg(any(test, feature = "testing"))]
        if self.held_open.load(Ordering::Acquire) {
            return false;
        }
        probe.is_none_or(StoreProbe::is_closed)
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
        let in_memory = Self::owed_in_memory(entries);
        for cfg in list
            .list()
            .iter()
            .filter(|c| in_memory.contains(&c.id) || owes(c))
        {
            // Held here: settled, which does the erase once its store has closed (not while its client runs). Else under a
            // hold of its own.
            let done = if entries.contains_key(&cfg.id) {
                self.settle(entries, cfg.id, None).is_ok()
            } else {
                list.hold(cfg.id)
                    .is_ok_and(|_hold| finish(&self.root, cfg, &self.keys).is_ok())
            };
            if !done {
                owed.push(cfg.id);
            }
        }
        Ok(owed)
    }

    /// The only way out of `Stopping`, in this order:
    /// 1. while the entry's removal flag is set and no marker is there, the marker is written, for a crash (a failed
    ///    write is ignored: the erase never rests on it), before the wait and again when the wait times out;
    /// 2. the wait for the store to close (at most [`STOP_LIMIT`], else `E_STILL_OPEN`, the entry kept held and owed);
    /// 3. then, read now: the flag, or a marker read as owed. If owed, the erase under the hold, then the marker removed;
    ///    a marker that cannot be read, without the flag, is `E_STORE` and erases nothing;
    /// 4. only then the entry and its hold go. An erase that fails keeps the entry held, with the code.
    ///
    /// Answers whether this call erased the instance (`false`: nothing was owed, or there was no entry); `E_RUNNING` for
    /// one in use.
    pub(crate) fn settle(
        &self,
        entries: &mut Entries<'_>,
        id: InstanceId,
        token: Option<u64>,
    ) -> Result<bool, EngineError> {
        let Some(entry) = entries
            .get_mut(&id)
            .filter(|e| token.is_none_or(|t| t == e.token))
        else {
            return Ok(false);
        };
        let Held::Stopping(probe) = &entry.held else {
            return Err(refused("E_RUNNING"));
        };
        let probe = probe.clone();
        let remember = |entry: &Entry| {
            if entry.revoked.load(Ordering::Acquire) && !owes(&entry.cfg) {
                let _ = mark(&entry.cfg);
            }
        };
        remember(entry);
        let begun = Instant::now();
        while !self.closed(probe.as_ref()) {
            if begun.elapsed() > STOP_LIMIT {
                // A removal heard during the close is recorded too; the flag stays with the entry for the next settle.
                remember(entry);
                return Err(refused("E_STILL_OPEN"));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        remember(entry);
        // What the erase rests on: the removal flag, or a marker read as owed. A marker that cannot be read, without the
        // flag, erases nothing: the entry stays held, as `finish` answers.
        match (
            entry.revoked.load(Ordering::Acquire),
            marker_state(&entry.cfg),
        ) {
            (true, _) | (false, Marker::Owed { .. }) => {}
            (false, Marker::Unreadable) => return Err(refused("E_STORE")),
            (false, Marker::Absent) => {
                entries.remove(&id);
                return Ok(false);
            }
        }
        #[cfg(any(test, feature = "testing"))]
        if self.crash.load(Ordering::Acquire) {
            return Err(refused("E_TEST_CRASH"));
        }
        erase_held(&self.root, &entry.cfg, &self.keys)?;
        unmark(&entry.cfg)?;
        entries.remove(&id);
        Ok(true)
    }

    /// The erase of a removed device whose owner's entry is gone (it went without an erase), under a hold of its own:
    /// - a marker there is finished first ([`finish`], which keeps its own nonce check);
    /// - the folder's nonce read as the owner's own (`nonce`): the marker (best effort), then the erase;
    /// - a different nonce positively read, and no erase owed: a newer enrolment, left alone;
    /// - otherwise (no nonce, an unreadable one, the owner without one, a marker that stays): `Unknown`, not erased.
    ///
    /// `E_RUNNING` while another owner has the instance.
    pub(crate) fn erase_owned(
        &self,
        cfg: &InstanceConfig,
        nonce: Option<&str>,
    ) -> Result<Owned, EngineError> {
        let entries = self.entries();
        if entries.contains_key(&cfg.id) {
            return Err(refused("E_RUNNING"));
        }
        if self.erased(cfg) {
            return Ok(Owned::Erased);
        }
        let list = Instances::load(&self.root).map_err(|_| refused("E_STORE"))?;
        let _hold = list.hold(cfg.id).map_err(instance_error)?;
        if owes(cfg) {
            finish(&self.root, cfg, &self.keys)?;
            if self.erased(cfg) {
                return Ok(Owned::Erased);
            }
        }
        let listed = Instances::load(&self.root)
            .map_err(|_| refused("E_STORE"))?
            .get(cfg.id)
            .is_some_and(|c| c.server == cfg.server);
        Ok(match (read_nonce(cfg), nonce) {
            (Nonce::Read(here), Some(ours)) if listed && here == ours => {
                let _ = mark(cfg);
                erase_held(&self.root, cfg, &self.keys)?;
                unmark(cfg)?;
                if self.erased(cfg) {
                    Owned::Erased
                } else {
                    Owned::Unknown
                }
            }
            (Nonce::Read(_), Some(_)) if !owes(cfg) => Owned::NewerEnrolment,
            _ => Owned::Unknown,
        })
    }

    /// The removal flag of this owner's entry, to set when it sees `Revoked`.
    pub(crate) fn flag(entries: &mut Entries<'_>, id: InstanceId, token: u64) -> Arc<AtomicBool> {
        Self::own(entries, id, token)
            .map_or_else(|| Arc::new(AtomicBool::new(false)), |e| e.revoked.clone())
    }

    /// Whether `cfg`'s instance is erased: no erase owed, and no longer listed for its server.
    pub(crate) fn erased(&self, cfg: &InstanceConfig) -> bool {
        !owes(cfg)
            && Instances::load(&self.root)
                .is_ok_and(|l| l.get(cfg.id).is_none_or(|c| c.server != cfg.server))
    }

    /// The entries that owe an erase in memory (their marker may not have been written).
    fn owed_in_memory(entries: &Entries<'_>) -> Vec<InstanceId> {
        entries
            .iter()
            .filter(|(_, e)| e.revoked.load(Ordering::Acquire))
            .map(|(id, _)| *id)
            .collect()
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
        self.settle(entries, cfg.id, None)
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
                revoked: Arc::new(AtomicBool::new(false)),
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
        self.settle(&mut entries, cfg.id, None)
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

#[cfg(test)]
mod tests {
    use std::collections::HashMap as Map;

    use super::*;
    use crate::{KeyStore, KeyStoreError};

    #[derive(Default)]
    struct Memory(Mutex<Map<String, Vec<u8>>>);

    impl KeyStore for Memory {
        fn get(&self, account: String) -> Result<Option<Vec<u8>>, KeyStoreError> {
            Ok(lock(&self.0).get(&account).cloned())
        }
        fn set(&self, account: String, secret: Vec<u8>) -> Result<(), KeyStoreError> {
            lock(&self.0).insert(account, secret);
            Ok(())
        }
        fn delete(&self, account: String) -> Result<(), KeyStoreError> {
            lock(&self.0).remove(&account);
            Ok(())
        }
    }

    /// An engine folder with one instance whose folder holds a store file, and its slot.
    fn one(tag: &str) -> (PathBuf, InstanceConfig, Arc<Slot>) {
        let root = std::env::temp_dir().join(format!("phone-slot-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let root = dilla_client::instances::real_root(root);
        let mut list = Instances::load(&root).unwrap();
        let cfg = list
            .add(url::Url::parse("https://dilla.example/").unwrap())
            .unwrap();
        std::fs::create_dir_all(&cfg.data_dir).unwrap();
        std::fs::write(cfg.data_dir.join("store.db"), b"stand-in").unwrap();
        let keys = Arc::new(Keys(Arc::new(Memory::default())));
        (root.clone(), cfg, Slot::new(root, keys))
    }

    fn listed(root: &Path, cfg: &InstanceConfig) -> bool {
        Instances::load(root).unwrap().get(cfg.id).is_some()
    }

    /// A removal heard while the store is still closing, then a settle that times out: it is recorded, and the next
    /// settle (any caller's) erases.
    #[test]
    fn a_removal_heard_during_a_close_that_times_out_is_kept() {
        let (root, cfg, slot) = one("closing");
        let mut entries = slot.entries();
        let token = slot.begin(&mut entries, &cfg, Held::Running).unwrap();
        Slot::to(&mut entries, cfg.id, token, Held::Stopping(None));
        slot.hold_open(true);
        // Not removed when the stop was sampled; removed by the time the store closes.
        assert_eq!(
            {
                // Not removed when the stop came; removed by the time it times out.
                let flag = Slot::flag(&mut entries, cfg.id, token);
                let heard = flag.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(500));
                    heard.store(true, Ordering::Release);
                });
                slot.settle(&mut entries, cfg.id, Some(token))
                    .unwrap_err()
                    .to_string()
            },
            "E_STILL_OPEN"
        );
        slot.hold_open(false);
        // A later caller (a listing) knows nothing of the removal itself.
        let owed = slot.finish_owed(&mut entries).unwrap();
        assert!(owed.is_empty(), "{owed:?}");
        assert!(
            !listed(&root, &cfg),
            "a removal heard during the close was lost"
        );
        assert!(!cfg.data_dir.exists());
        drop(entries);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The owner's entry went without an erase, and its device was removed: the owner erases its own enrolment, and only
    /// its own.
    #[test]
    fn an_owner_whose_entry_went_without_an_erase_erases_its_own_enrolment_only() {
        let (root, cfg, slot) = one("gone");
        let nonce = {
            let mut entries = slot.entries();
            let token = slot.begin(&mut entries, &cfg, Held::Running).unwrap();
            let nonce = enrolment(&cfg);
            Slot::to(&mut entries, cfg.id, token, Held::Stopping(None));
            // Released: nothing owed then.
            assert!(!slot.settle(&mut entries, cfg.id, Some(token)).unwrap());
            nonce
        };
        assert!(listed(&root, &cfg));
        // Another enrolment's folder (a newer nonce) is left alone.
        new_enrolment(&cfg).unwrap();
        assert_eq!(
            slot.erase_owned(&cfg, nonce.as_deref()).unwrap(),
            Owned::NewerEnrolment
        );
        assert!(listed(&root, &cfg) && cfg.data_dir.join("store.db").exists());
        // Its own is erased.
        let ours = nonce_of(&cfg);
        assert_eq!(
            slot.erase_owned(&cfg, ours.as_deref()).unwrap(),
            Owned::Erased
        );
        assert!(!listed(&root, &cfg));
        assert!(!cfg.data_dir.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A folder whose nonce is missing or cannot be read is not proof that the owner's enrolment is gone: nothing is
    /// erased and nothing counts as done.
    #[test]
    fn a_missing_or_unreadable_nonce_is_no_proof_of_an_erase() {
        use std::os::unix::fs::PermissionsExt;
        let (root, cfg, slot) = one("nononce");
        let ours = enrolment(&cfg);
        std::fs::remove_file(cfg.data_dir.join(ENROLMENT)).unwrap();
        assert_eq!(
            slot.erase_owned(&cfg, ours.as_deref()).unwrap(),
            Owned::Unknown
        );
        assert!(listed(&root, &cfg) && cfg.data_dir.join("store.db").exists());
        write_file(&cfg.data_dir.join(ENROLMENT), "x").unwrap();
        std::fs::set_permissions(
            cfg.data_dir.join(ENROLMENT),
            std::fs::Permissions::from_mode(0o000),
        )
        .unwrap();
        assert_eq!(
            slot.erase_owned(&cfg, ours.as_deref()).unwrap(),
            Owned::Unknown
        );
        assert!(listed(&root, &cfg));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A marker that cannot be read, on an instance whose device was not removed, erases nothing at its stop: the entry
    /// stays held and the answer is `E_STORE`, as `finish` answers.
    #[test]
    fn an_unreadable_marker_never_erases_a_live_instance() {
        use std::os::unix::fs::PermissionsExt;
        let (root, cfg, slot) = one("livemark");
        let mut entries = slot.entries();
        let token = slot.begin(&mut entries, &cfg, Held::Running).unwrap();
        write_file(&marker(&cfg), "x").unwrap();
        std::fs::set_permissions(marker(&cfg), std::fs::Permissions::from_mode(0o000)).unwrap();
        Slot::to(&mut entries, cfg.id, token, Held::Stopping(None));
        assert_eq!(
            slot.settle(&mut entries, cfg.id, Some(token))
                .unwrap_err()
                .to_string(),
            "E_STORE"
        );
        assert!(
            listed(&root, &cfg) && cfg.data_dir.join("store.db").exists(),
            "erased"
        );
        assert!(Slot::has(&mut entries, cfg.id, token), "let go");
        drop(entries);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A new nonce that cannot be written leaves no old one behind.
    #[test]
    fn a_failed_new_nonce_leaves_no_old_one() {
        let (root, cfg, _slot) = one("nonce");
        assert!(new_enrolment(&cfg).unwrap().is_some());
        std::fs::create_dir(cfg.data_dir.join(ENROLMENT).with_extension("tmp")).unwrap();
        assert!(new_enrolment(&cfg).is_err());
        assert!(
            !cfg.data_dir.join(ENROLMENT).exists(),
            "the old nonce stayed"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
