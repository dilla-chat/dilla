//! The app's engine over its folder: the instances on this phone, adding this phone to an account, and starting a client.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use dilla_client::instances::Instances;
use dilla_client::seams::InstanceConfig;
use dilla_client::signin::{self, SignIn, SignInError};

use crate::client::PhoneClient;
use crate::slot::{Held, Slot};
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

#[derive(uniffi::Object)]
pub struct Engine {
    root: PathBuf,
    keys: Arc<Keys>,
    allow_loopback: bool,
    /// Who has which instance (a sign-in, a start, a client), with its hold: the one owner of every instance in use.
    slot: Arc<Slot>,
}

impl Engine {
    fn list(&self) -> Result<Instances, EngineError> {
        Instances::load(&self.root).map_err(|_| refused("E_STORE"))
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

impl Engine {
    /// Tests (the live ones): from now on the app "ends" after an erase is owed and before it runs.
    #[doc(hidden)]
    pub fn crash_before_erase(&self, on: bool) {
        self.slot.crash_before_erase(on);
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
        // The store opens only by a path without links (SQLite's NOFOLLOW), and a phone's own folder runs through one:
        // Android's /data/user/0 is a link to /data/data. As the desktop does for its root, the real path is kept.
        let root = dilla_client::instances::real_root(PathBuf::from(root));
        let keys = Arc::new(Keys(keys));
        let engine = Self {
            slot: Slot::new(root.clone(), keys.clone()),
            root,
            keys,
            allow_loopback,
        };
        engine.list()?;
        // What an earlier run of the app owed and could not finish (it ended, or the keystore refused) is done first.
        engine.slot.finish_owed(&mut engine.slot.entries())?;
        Ok(Arc::new(engine))
    }

    /// The instances on this phone; one whose device was removed and whose erase is still owed is not among them.
    pub fn instances(&self) -> Result<Vec<InstanceRow>, EngineError> {
        // Every erase owed is tried again here; an instance that still owes one is not listed (the phone shows Start).
        let owed = self.slot.finish_owed(&mut self.slot.entries())?;
        let list = self.list()?;
        Ok(list
            .list()
            .iter()
            .filter(|c| !owed.contains(&c.id))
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
        let mut entries = self.slot.entries();
        // Erases owed come first, and so does the end of a marker left over: never before an id is given out.
        self.slot.finish_owed(&mut entries)?;
        let mut list = self.list()?;
        let cfg = match list.find(&url) {
            Some(found) => found.clone(),
            None => list.add(url).map_err(|_| refused("E_STORE"))?,
        };
        // Held while the flow lives: its store is open, and no start or removal of the instance runs meanwhile. `begin`
        // checks under the hold that the instance is still listed for this server.
        let token = self.slot.begin(&mut entries, &cfg, Held::SigningIn)?;
        let made = runtime().and_then(|waits| {
            SignIn::new(cfg.clone(), self.keys.clone())
                .map(|flow| (flow, waits))
                .map_err(|e| signed(&e))
        });
        match made {
            Ok((flow, waits)) => Ok(Arc::new(SignInFlow {
                cfg,
                flow: Mutex::new(Some(flow)),
                slot: self.slot.clone(),
                token,
                waits,
            })),
            Err(e) => {
                Slot::to(&mut entries, cfg.id, token, Held::Stopping(None));
                self.slot
                    .settle(&mut entries, cfg.id, Some(token), &|| false)?;
                Err(e)
            }
        }
    }

    /// Starts the client of `instance_id`; fails with `E_RUNNING` while another one runs. A device the instance removed
    /// (`E_REVOKED`) is erased before the answer, as a revocation while it runs is.
    pub fn start(&self, instance_id: String) -> Result<Arc<PhoneClient>, EngineError> {
        let cfg = self.config(&instance_id)?;
        let token = {
            let mut entries = self.slot.entries();
            if Slot::busy(&entries) {
                return Err(refused("E_RUNNING"));
            }
            self.slot
                .begin(&mut entries, &cfg, Held::Starting { abandoned: false })?
        };
        PhoneClient::start(cfg, self.keys.clone(), self.slot.clone(), token)
    }

    /// Removes the instance by hand (Settings): its store and its key are erased, and it is no longer listed. Not while its
    /// client runs (`E_RUNNING`: `stop` it first).
    pub fn remove(&self, instance_id: String) -> Result<(), EngineError> {
        let cfg = self.config(&instance_id)?;
        self.slot.remove(&cfg)
    }
}

/// Adding this phone to an account: name and password, then a code if the account owes one, then the recovery key.
#[derive(uniffi::Object)]
pub struct SignInFlow {
    cfg: InstanceConfig,
    flow: Mutex<Option<SignIn>>,
    /// The instance's owner; this flow is the entry of `token` there until it ends.
    slot: Arc<Slot>,
    token: u64,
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
        let flow = lock(&self.flow).take();
        if let Some(flow) = flow {
            // The flow's store closes as it drops; then the instance is free.
            drop(flow);
            let mut entries = self.slot.entries();
            Slot::to(&mut entries, self.cfg.id, self.token, Held::Stopping(None));
            // A sign-in's store is closed as its flow drops: this settle cannot wait for it, and owes no erase.
            let _ = self
                .slot
                .settle(&mut entries, self.cfg.id, Some(self.token), &|| false);
        }
    }
}

impl Drop for SignInFlow {
    fn drop(&mut self) {
        self.end();
    }
}
