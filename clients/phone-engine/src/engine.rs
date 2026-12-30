//! The app's engine over its folder: the instances on this phone, adding this phone to an account, and starting a client.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use dilla_client::instances::{InstanceError, InstanceGuard, Instances};
use dilla_client::seams::InstanceConfig;
use dilla_client::signin::{self, SignIn, SignInError};

use crate::client::PhoneClient;
use crate::{CALL_LIMIT, EngineError, KeyStore, Keys, refused};

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct InstanceRow {
    pub id: String,
    pub address: String,
    pub host: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum Owed {
    Nothing,
    Code,
    Passkey,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum Enrolled {
    Ready,
    /// The enrolment is written and a later step failed with this code: the start finishes it.
    FinishAtStart {
        code: String,
    },
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A runtime for the engine's own waits; the client has one of its own. With a worker of its own: callers on several threads
/// each block on their own wait, and a timer fires whoever else is waiting.
pub(crate) fn runtime() -> Result<tokio::runtime::Runtime, EngineError> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .thread_name("phone-engine-waits")
        .enable_all()
        .build()
        .map_err(|_| refused("E_RUNTIME"))
}

/// A sign-in's error as its code, with the seconds to wait where the instance said them.
fn signed(e: &SignInError) -> EngineError {
    let seconds = match e {
        SignInError::TooMany(Some(ms)) => u32::try_from(ms.div_ceil(1000)).ok(),
        _ => None,
    };
    EngineError::Refused {
        code: crate::client_code(&e.code()),
        seconds,
    }
}

fn instance_error(e: InstanceError) -> EngineError {
    match e {
        InstanceError::InUse => refused("E_RUNNING"),
        InstanceError::Keychain => refused("E_KEYSTORE"),
        InstanceError::Changed | InstanceError::Store(_) => refused("E_STORE"),
    }
}

/// Erases instance `cfg` under the hold its caller has (a client's, from its start): the two halves of
/// `Instances::remove_erasing` (the database key first, so nothing that stays can be read, then the folder and the entry)
/// without taking the hold again. The hold is what binds the erase to this enrolment: no other start or sign-in of the
/// instance can have run while it was held. For a store that has closed.
pub(crate) fn erase_held(
    root: &Path,
    cfg: &InstanceConfig,
    keys: &Keys,
) -> Result<(), EngineError> {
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

#[derive(uniffi::Object)]
pub struct Engine {
    root: PathBuf,
    keys: Arc<Keys>,
    allow_loopback: bool,
    /// The client that runs, if one does: there is one at a time.
    running: Mutex<Weak<PhoneClient>>,
}

impl Engine {
    fn list(&self) -> Result<Instances, EngineError> {
        Instances::load(&self.root).map_err(|_| refused("E_STORE"))
    }

    /// The instance's hold (`Instances::hold`), for a client, a sign-in or nothing else: `E_RUNNING` while another has it.
    fn hold(&self, cfg: &InstanceConfig) -> Result<InstanceGuard, EngineError> {
        self.list()?.hold(cfg.id).map_err(instance_error)
    }

    fn config(&self, instance_id: &str) -> Result<InstanceConfig, EngineError> {
        let list = self.list()?;
        let found = list
            .list()
            .iter()
            .find(|c| c.id.0.to_string() == instance_id);
        found.cloned().ok_or_else(|| refused("E_NO_INSTANCE"))
    }
}

#[uniffi::export]
impl Engine {
    /// The engine over `root`, the app's own folder (Android `noBackupFilesDir/dilla`, iPhone Application Support `dilla`).
    #[uniffi::constructor]
    pub fn open(
        root: String,
        keys: Arc<dyn KeyStore>,
        allow_loopback: bool,
    ) -> Result<Arc<Self>, EngineError> {
        let engine = Self {
            // The store opens only by a path without links (SQLite's NOFOLLOW), and a phone's own folder runs through one:
            // Android's /data/user/0 is a link to /data/data. As the desktop does for its root, the real path is kept.
            root: dilla_client::instances::real_root(PathBuf::from(root)),
            keys: Arc::new(Keys(keys)),
            allow_loopback,
            running: Mutex::new(Weak::new()),
        };
        engine.list()?;
        Ok(Arc::new(engine))
    }

    pub fn instances(&self) -> Result<Vec<InstanceRow>, EngineError> {
        let list = self.list()?;
        Ok(list
            .list()
            .iter()
            .map(|c| InstanceRow {
                id: c.id.0.to_string(),
                address: c.server.to_string(),
                host: c.server.host_str().unwrap_or_default().to_owned(),
            })
            .collect())
    }

    /// Begins adding this phone to an account at `address`, which is added to the list if it is new.
    pub fn sign_in(&self, address: String) -> Result<Arc<SignInFlow>, EngineError> {
        let url =
            dilla_client::instances::address::canonical_instance(&address, self.allow_loopback)
                .map_err(|_| refused("E_ADDRESS"))?;
        let mut list = self.list()?;
        let cfg = match list.find(&url) {
            Some(found) => found.clone(),
            None => list.add(url).map_err(|_| refused("E_STORE"))?,
        };
        // Held while the flow lives: its store is open, and no start or removal of the instance runs meanwhile.
        let hold = self.hold(&cfg)?;
        let flow = SignIn::new(cfg.clone(), self.keys.clone()).map_err(|e| signed(&e))?;
        Ok(Arc::new(SignInFlow {
            cfg,
            flow: Mutex::new(Some(flow)),
            hold: Mutex::new(Some(hold)),
            waits: runtime()?,
        }))
    }

    /// Starts the client of `instance_id`; fails with `E_RUNNING` while another one runs. A device the instance removed
    /// (`E_REVOKED`) is erased before the answer, as a revocation while it runs is.
    pub fn start(&self, instance_id: String) -> Result<Arc<PhoneClient>, EngineError> {
        let mut running = lock(&self.running);
        if running.upgrade().is_some_and(|c| c.is_running()) {
            return Err(refused("E_RUNNING"));
        }
        let cfg = self.config(&instance_id)?;
        let hold = self.hold(&cfg)?;
        // Read again under the hold: a removal that ran just before has taken it from the list.
        let cfg = self.config(&instance_id)?;
        match PhoneClient::start(cfg.clone(), self.keys.clone(), self.root.clone(), hold) {
            Ok(client) => {
                *running = Arc::downgrade(&client);
                Ok(client)
            }
            Err((EngineError::Refused { code, .. }, Some(hold))) if code == "E_REVOKED" => {
                erase_held(&self.root, &cfg, &self.keys)?;
                drop(hold);
                Err(refused("E_REVOKED"))
            }
            Err((e, _)) => Err(e),
        }
    }

    /// Removes the instance by hand (Settings): its store and its key are erased, and it is no longer listed. Not while its
    /// client runs (`E_RUNNING`: `stop` it first).
    pub fn remove(&self, instance_id: String) -> Result<(), EngineError> {
        let cfg = self.config(&instance_id)?;
        let mut list = self.list()?;
        list.remove_erasing(cfg.id, &cfg.server, self.keys.as_ref())
            .map(drop)
            .map_err(instance_error)
    }
}

/// Adding this phone to an account: name and password, then a code if the account owes one, then the recovery key.
#[derive(uniffi::Object)]
pub struct SignInFlow {
    cfg: InstanceConfig,
    flow: Mutex<Option<SignIn>>,
    /// The instance's hold, let go after the flow (fields drop in this order).
    hold: Mutex<Option<InstanceGuard>>,
    waits: tokio::runtime::Runtime,
}

impl SignInFlow {
    /// Runs one step of the sign-in within the engine's limit.
    fn step<T>(
        &self,
        f: impl AsyncFnOnce(&mut SignIn) -> Result<T, SignInError>,
    ) -> Result<T, EngineError> {
        let mut held = lock(&self.flow);
        let flow = held.as_mut().ok_or_else(|| refused("E_STOPPED"))?;
        let answer = self
            .waits
            .block_on(async { tokio::time::timeout(CALL_LIMIT, f(flow)).await });
        match answer {
            Ok(done) => done.map_err(|e| signed(&e)),
            Err(_) => Err(refused("E_TIMEOUT")),
        }
    }
}

fn enrolled(e: signin::Enrolled) -> Enrolled {
    match e {
        signin::Enrolled::Ready => Enrolled::Ready,
        signin::Enrolled::FinishAtStart(code) => Enrolled::FinishAtStart { code },
    }
}

#[uniffi::export]
impl SignInFlow {
    pub fn instance_id(&self) -> String {
        self.cfg.id.0.to_string()
    }

    pub fn address(&self) -> String {
        self.cfg.server.to_string()
    }

    pub fn login(&self, username: String, password: String) -> Result<Owed, EngineError> {
        let password = zeroize::Zeroizing::new(password);
        let owed = self.step(async |f| f.login(&username, &password).await)?;
        Ok(match owed {
            signin::Owed::Nothing => Owed::Nothing,
            signin::Owed::Code => Owed::Code,
            signin::Owed::Passkey => Owed::Passkey,
        })
    }

    pub fn code(&self, code: String) -> Result<(), EngineError> {
        let code = zeroize::Zeroizing::new(code);
        self.step(async |f| f.code(&code).await)
    }

    pub fn add_device(&self, recovery_key: String) -> Result<Enrolled, EngineError> {
        let key = zeroize::Zeroizing::new(recovery_key);
        self.step(async |f| f.add_device(&key).await).map(enrolled)
    }

    pub fn add_device_with_backup_code(
        &self,
        backup_code: String,
        recovery_key: String,
    ) -> Result<Enrolled, EngineError> {
        let (code, key) = (
            zeroize::Zeroizing::new(backup_code),
            zeroize::Zeroizing::new(recovery_key),
        );
        self.step(async |f| f.add_device_with_backup(&code, &key).await)
            .map(enrolled)
    }

    /// Ends the flow; nothing of it is kept but the instance in the list. Not `close`: that is the name of every Kotlin
    /// object's own end (`AutoCloseable`), which frees the object.
    pub fn end(&self) {
        lock(&self.flow).take();
        lock(&self.hold).take();
    }
}
