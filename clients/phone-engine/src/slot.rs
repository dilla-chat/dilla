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
//! instance whose device was removed goes through the erase before its hold may go. An erase that fails keeps the entry and
//! its hold (fail closed): the instance is no longer listed for the phone, and the next `remove`, `start` or `signIn` of it
//! tries the erase again. No thread of the slot's own lets a hold go.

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
    /// The device was removed: the hold goes only through the erase.
    revoked: bool,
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
}

pub(crate) type Entries<'a> = MutexGuard<'a, HashMap<InstanceId, Entry>>;

fn instance_error(e: InstanceError) -> EngineError {
    match e {
        InstanceError::InUse => refused("E_RUNNING"),
        InstanceError::Keychain => refused("E_KEYSTORE"),
        InstanceError::Changed | InstanceError::Store(_) => refused("E_STORE"),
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
        })
    }

    pub(crate) fn entries(&self) -> Entries<'_> {
        lock(&self.entries)
    }

    pub(crate) fn hold_open(&self, on: bool) {
        self.held_open.store(on, Ordering::Release);
    }

    fn closed(&self, probe: Option<&StoreProbe>) -> bool {
        !self.held_open.load(Ordering::Acquire) && probe.is_none_or(StoreProbe::is_closed)
    }

    /// Instances whose device was removed and whose erase is still owed: not listed for the phone.
    pub(crate) fn owed(&self, entries: &Entries<'_>) -> Vec<InstanceId> {
        entries
            .iter()
            .filter(|(_, e)| e.revoked)
            .map(|(id, _)| *id)
            .collect()
    }

    /// The only way out of `Stopping`: waits (at most [`STOP_LIMIT`]) for the store to close, then erases a removed
    /// device's instance, and only then lets the hold go. `E_STILL_OPEN`, or the erase's code, keeps the entry held.
    /// Nothing for an instance without an entry (or, with `token`, without this owner's); `E_RUNNING` for one in use.
    pub(crate) fn settle(
        &self,
        entries: &mut Entries<'_>,
        id: InstanceId,
        token: Option<u64>,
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
        if entry.revoked {
            erase_held(&self.root, &entry.cfg, &self.keys)?;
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
        self.settle(entries, cfg.id, None)
            .map_err(|_| refused("E_RUNNING"))?;
        let list = Instances::load(&self.root).map_err(|_| refused("E_STORE"))?;
        let hold = list.hold(cfg.id).map_err(instance_error)?;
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
                revoked: false,
                _hold: hold,
            },
        );
        Ok(token)
    }

    fn own<'e>(entries: &'e mut Entries<'_>, id: InstanceId, token: u64) -> Option<&'e mut Entry> {
        entries.get_mut(&id).filter(|e| e.token == token)
    }

    /// This owner's entry of `id` is now `held`; `revoked` is kept once set. Nothing when it has none any more.
    pub(crate) fn to(
        entries: &mut Entries<'_>,
        id: InstanceId,
        token: u64,
        held: Held,
        revoked: bool,
    ) {
        if let Some(entry) = Self::own(entries, id, token) {
            entry.held = held;
            entry.revoked |= revoked;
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
        list.remove_erasing(cfg.id, &cfg.server, self.keys.as_ref())
            .map(drop)
            .map_err(instance_error)
    }
}
