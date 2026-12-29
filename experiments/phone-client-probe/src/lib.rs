//! `dilla-client` behind UniFFI, with the smallest state that Home and one channel need. Throwaway (shared-client.md).
//!
//! Everything is synchronous: the caller blocks a thread of its own. The state is pulled, never pushed: `next_state` waits
//! for a change and answers Home and the open channel as records, so the desktop's whole snapshot never crosses.

#[cfg(feature = "wide")]
mod wide;

pub mod ledger;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use dilla_client::Client;
use dilla_client::instances::Instances;
use dilla_client::seams::{Keychain, KeychainError};
use dilla_client::state::{AppState, ChannelId, ConnectionStatus, TimelineItemState};
use tokio::sync::watch;
use zeroize::Zeroizing;

uniffi::setup_scaffolding!();

/// A code and nothing else.
#[derive(Clone, Debug, uniffi::Error)]
pub enum ProbeError {
    Refused { code: String },
}

impl std::fmt::Display for ProbeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self::Refused { code } = self;
        f.write_str(code)
    }
}

impl std::error::Error for ProbeError {}

fn refused(code: impl Into<String>) -> ProbeError {
    ProbeError::Refused { code: code.into() }
}

/// The phone's key store (Android Keystore, iOS Keychain), written in Kotlin or Swift.
#[uniffi::export(with_foreign)]
pub trait KeyStore: Send + Sync {
    fn read(&self, name: String) -> Result<Option<Vec<u8>>, ProbeError>;
    fn write(&self, name: String, secret: Vec<u8>) -> Result<(), ProbeError>;
    fn remove(&self, name: String) -> Result<(), ProbeError>;
}

struct Keys(Arc<dyn KeyStore>);

impl Keychain for Keys {
    fn get(&self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, KeychainError> {
        let read = self.0.read(account.to_owned());
        read.map(|s| s.map(Zeroizing::new))
            .map_err(|_| KeychainError::Unavailable)
    }
    fn set(&self, account: &str, secret: &[u8]) -> Result<(), KeychainError> {
        self.0
            .write(account.to_owned(), secret.to_vec())
            .map_err(|_| KeychainError::Unavailable)
    }
    fn delete(&self, account: &str) -> Result<(), KeychainError> {
        self.0
            .remove(account.to_owned())
            .map_err(|_| KeychainError::Unavailable)
    }
}

#[derive(uniffi::Record)]
pub struct HomeRow {
    pub id: Vec<u8>,
    /// The server's name; empty for a direct message.
    pub server: String,
    pub name: String,
    pub last: String,
    pub unread: u32,
    pub mentions: u32,
}

#[derive(uniffi::Record)]
pub struct MessageRow {
    pub key: String,
    /// 0 there, 1 on its way, 2 failed, 3 cannot be read, 4 deleted.
    pub state: u8,
    pub sender: String,
    pub body: String,
    pub at: u64,
    pub mine: bool,
}

#[derive(uniffi::Record)]
pub struct PhoneState {
    /// 0 offline, 1 connecting, 2 online.
    pub connection: u8,
    /// The server's list was read at least once.
    pub listed: bool,
    pub home: Vec<HomeRow>,
    pub open: Vec<MessageRow>,
    pub has_earlier: bool,
}

fn phone_state(s: &AppState, open: Option<ChannelId>) -> PhoneState {
    let row = |id: ChannelId, server: String, name: String| {
        let last = s.timelines.get(&id).and_then(|t| t.items.last());
        let badge = s.unread.get(&id);
        HomeRow {
            id: id.0.to_vec(),
            server,
            name,
            last: last.map(|i| i.body.clone()).unwrap_or_default(),
            unread: badge.map_or(0, |b| b.unread),
            mentions: badge.map_or(0, |b| b.mentions),
        }
    };
    let server = |c: &dilla_client::state::Channel| {
        let of = s.communities.iter().find(|x| x.id == c.community_id);
        of.map(|x| x.name.clone()).unwrap_or_default()
    };
    let channels = s
        .channels
        .iter()
        .map(|c| row(c.id, server(c), c.name.clone()));
    let direct = s.dms.all().iter();
    let direct = direct.map(|d| row(d.id, String::new(), d.name.clone()));
    let timeline = open.and_then(|id| s.timelines.get(&id));
    let community = open.and_then(|id| s.channel(id)).map(|c| c.community_id);
    let members = community.and_then(|c| s.members.get(&c));
    let own = s.account.user_id;
    let items = timeline.iter().flat_map(|t| &t.items).map(|i| MessageRow {
        key: i.key.clone(),
        state: match i.state {
            TimelineItemState::Ok => 0,
            TimelineItemState::Pending => 1,
            TimelineItemState::Failed => 2,
            TimelineItemState::CannotRead => 3,
            TimelineItemState::Deleted => 4,
        },
        sender: members
            .and_then(|m| m.iter().find(|m| Some(m.user_id) == i.sender_user))
            .map(|m| dilla_client::features::members::member_name(m).to_owned())
            .unwrap_or_default(),
        body: i.body.clone(),
        at: i.ts,
        mine: i.mine(own),
    });
    PhoneState {
        connection: match s.connection.status {
            ConnectionStatus::Offline => 0,
            ConnectionStatus::Connecting => 1,
            ConnectionStatus::Online => 2,
        },
        listed: s.communities_loaded,
        home: channels.chain(direct).collect(),
        open: items.collect(),
        has_earlier: timeline.is_some_and(|t| t.has_earlier),
    }
}

struct Running {
    client: Client,
    data_dir: PathBuf,
}

#[derive(uniffi::Object)]
pub struct PhoneClient {
    running: Mutex<Option<Running>>,
    states: Mutex<watch::Receiver<Arc<AppState>>>,
    open: Mutex<Option<ChannelId>>,
    /// For the waits only; the client has a runtime of its own.
    waits: tokio::runtime::Runtime,
}

fn channel(id: Vec<u8>) -> Result<ChannelId, ProbeError> {
    let id: [u8; 16] = id.try_into().map_err(|_| refused("E_INPUT"))?;
    Ok(ChannelId(id))
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl PhoneClient {
    fn with<T>(&self, f: impl FnOnce(&Client) -> T) -> Result<T, ProbeError> {
        let running = lock(&self.running);
        let running = running.as_ref().ok_or_else(|| refused("E_STOPPED"))?;
        Ok(f(&running.client))
    }

    fn answered<T>(
        &self,
        answer: tokio::sync::oneshot::Receiver<Result<T, dilla_client::ClientError>>,
    ) -> Result<T, ProbeError> {
        let wait = async { tokio::time::timeout(Duration::from_secs(30), answer).await };
        match self.waits.block_on(wait) {
            Ok(Ok(done)) => done.map_err(|e| refused(e.code())),
            Ok(Err(_)) => Err(refused("E_STOPPED")),
            Err(_) => Err(refused("E_WAITED")),
        }
    }
}

#[uniffi::export]
impl PhoneClient {
    /// Starts the first account in `root`. Blocks for the session and the instance document: without a connection it fails.
    #[uniffi::constructor]
    pub fn start(root: String, keys: Arc<dyn KeyStore>) -> Result<Arc<Self>, ProbeError> {
        let list = Instances::load(Path::new(&root)).map_err(|_| refused("E_LIST"))?;
        let cfg = list
            .list()
            .first()
            .cloned()
            .ok_or_else(|| refused("E_NO_ACCOUNT"))?;
        let waits = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .map_err(|_| refused("E_RUNTIME"))?;
        let data_dir = cfg.data_dir.clone();
        let client = Client::start(cfg, Arc::new(Keys(keys))).map_err(|e| refused(e.code()))?;
        client.dms().start();
        Ok(Arc::new(Self {
            states: Mutex::new(client.state()),
            running: Mutex::new(Some(Running { client, data_dir })),
            open: Mutex::new(None),
            waits,
        }))
    }

    pub fn state(&self) -> PhoneState {
        let open = *lock(&self.open);
        let s = lock(&self.states).borrow_and_update().clone();
        phone_state(&s, open)
    }

    /// Waits at most `wait_ms` for a change since the last answer; none is `None`.
    pub fn next_state(&self, wait_ms: u64) -> Option<PhoneState> {
        let mut states = lock(&self.states);
        let wait = Duration::from_millis(wait_ms);
        let changed = self
            .waits
            .block_on(async { tokio::time::timeout(wait, states.changed()).await });
        let s = matches!(changed, Ok(Ok(()))).then(|| states.borrow_and_update().clone())?;
        drop(states);
        let open = *lock(&self.open);
        Some(phone_state(&s, open))
    }

    pub fn open_channel(&self, id: Vec<u8>) -> Result<(), ProbeError> {
        let id = channel(id)?;
        let last = lock(&self.open).replace(id);
        let answer = self.with(|c| {
            if let Some(last) = last {
                c.close_page(last);
            }
            c.open_page(id);
            c.open_channel(id)
        })?;
        self.answered(answer)
    }

    pub fn send_text(&self, id: Vec<u8>, text: String) -> Result<Vec<u8>, ProbeError> {
        let id = channel(id)?;
        let answer = self.with(|c| c.send_text(id, text))?;
        Ok(self.answered(answer)?.0.to_vec())
    }

    pub fn mark_read(&self, id: Vec<u8>) -> Result<(), ProbeError> {
        let id = channel(id)?;
        let answer = self.with(|c| c.mark_read(id))?;
        self.answered(answer)
    }

    /// Stops the client and waits until no connection to the store is open any more, by what the system lists as open
    /// files. Answers the milliseconds, or `E_STILL_OPEN` after 30 s.
    pub fn stop(&self) -> Result<f64, ProbeError> {
        let running = lock(&self.running).take();
        let Running { client, data_dir } = running.ok_or_else(|| refused("E_STOPPED"))?;
        let begun = Instant::now();
        let core = client.store_probe();
        client.stop();
        while !core.is_closed() || open_files(&data_dir) > 0 {
            if begun.elapsed() > Duration::from_secs(30) {
                return Err(refused("E_STILL_OPEN"));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(begun.elapsed().as_secs_f64() * 1000.0)
    }
}

/// How many files under `dir` this process holds open.
fn open_files(dir: &Path) -> usize {
    let dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_owned());
    open_paths().filter(|to| to.starts_with(&dir)).count()
}

/// The path of each open file, as the system lists them.
#[cfg(not(target_vendor = "apple"))]
fn open_paths() -> impl Iterator<Item = PathBuf> {
    let list = std::fs::read_dir("/proc/self/fd").into_iter().flatten();
    list.flatten()
        .filter_map(|e| std::fs::read_link(e.path()).ok())
}

/// The path of each open file. Apple's systems have no list of them, so every descriptor that this process may have is asked.
#[cfg(target_vendor = "apple")]
fn open_paths() -> impl Iterator<Item = PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    // SAFETY: only reads a limit of this process.
    let most = unsafe { libc::getdtablesize() };
    (0..most).filter_map(|fd| {
        let mut path = [0u8; libc::PATH_MAX as usize];
        // SAFETY: `F_GETPATH` writes a text of at most `PATH_MAX` bytes with its end into `path`, which is as long. A number
        // that is no open file is answered with an error.
        let answer = unsafe { libc::fcntl(fd, libc::F_GETPATH, path.as_mut_ptr()) };
        if answer == -1 {
            return None; // not open, or no file: a socket, a pipe
        }
        let text = std::ffi::CStr::from_bytes_until_nul(&path).ok()?;
        Some(PathBuf::from(std::ffi::OsStr::from_bytes(text.to_bytes())))
    })
}

/// The system's certificates that the gateway and the link previews find with `rustls-native-certs`.
#[uniffi::export]
pub fn native_roots() -> u32 {
    rustls_native_certs::load_native_certs().certs.len() as u32
}

/// Asks the instance at `server` for its document through `dilla-client`'s own HTTP, and answers the code it got.
#[uniffi::export]
pub fn https_answer(server: String) -> Result<String, ProbeError> {
    let server = url::Url::parse(&server).map_err(|_| refused("E_INPUT"))?;
    let http =
        dilla_client::http::ReqwestHttp::new(server, dilla_client::auth::AuthToken::anonymous())
            .map_err(|e| refused(format!("build: {e}")))?;
    let run = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| refused("E_RUNTIME"))?;
    let asked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run.block_on(async {
            use dilla_client::seams::Http;
            http.call::<dilla_client::http::routes::GetInstance>(
                &[],
                dilla_client::http::routes::NoBody,
            )
            .await
            .map(drop)
        })
    }));
    Ok(match asked {
        Ok(Ok(())) => "answered".to_owned(),
        Ok(Err(e)) => format!("{e:?}"),
        Err(p) => format!(
            "panicked: {}",
            p.downcast_ref::<String>()
                .cloned()
                .or_else(|| p.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                .unwrap_or_default()
        ),
    })
}

/// The certificates the phone's system trusts, in DER. Before the first start.
#[uniffi::export]
pub fn trust(der: Vec<Vec<u8>>) {
    #[cfg(target_os = "android")]
    dilla_client::tls::set_roots(der);
    #[cfg(not(target_os = "android"))]
    drop(der);
}

#[cfg(test)]
mod tests {
    use super::open_files;

    /// `stop` waits for this to be nothing: a count that sees no open file would let it pass at once.
    #[test]
    fn an_open_file_is_seen_until_it_is_closed() {
        let dir = std::env::temp_dir().join(format!("probe-open-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("in")).unwrap();
        assert_eq!(open_files(&dir), 0);
        let one = std::fs::File::create(dir.join("one")).unwrap();
        let two = std::fs::File::create(dir.join("in/two")).unwrap();
        // Beside the folder, with a name that begins alike.
        let beside = dir.with_extension("beside");
        let other = std::fs::File::create(&beside).unwrap();
        assert_eq!(open_files(&dir), 2);
        drop(one);
        assert_eq!(open_files(&dir), 1);
        drop(two);
        assert_eq!(open_files(&dir), 0);
        drop(other);
        std::fs::remove_file(beside).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }
}
