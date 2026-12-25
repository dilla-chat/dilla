//! The store file: its key and header, the lock beside it, and the copy from the desktop's header to a readable one.

use crate::M0Error;
use dilla_core::mls::ConnHandle;
use dilla_core::native_store::{self, KEY_LEN, KeyError};
use rusqlite::backup::{Backup, StepResult};
use rusqlite::config::DbConfig;
use rusqlite::{Connection, ErrorCode, OpenFlags};
use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const SALT_LEN: usize = 16;
/// How much of page 1 a readable store leaves plain: SQLite's magic, page size and format, the counters.
const PLAIN_HEADER: usize = 32;
/// The desktop's (`dilla-client/src/store.rs`).
const BUSY_TIMEOUT: Duration = Duration::from_secs(2);

/// What the first bytes of the file look like.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum HeaderMode {
    /// As the desktop writes it: 16 bytes of salt, 8 plain bytes (page size and format), and the rest encrypted.
    Encrypted,
    /// The first 32 bytes are plain, so iOS sees that the file is SQLite's. The caller gives a salt, which
    /// with a raw key takes no part in the encryption (`a_readable_store_opens_whatever_salt_is_given`).
    Readable,
}

/// Whether one process at a time has the store.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum LockMode {
    None,
    /// `<path>.lock` is held for as long as the store is open.
    Held,
}

/// 32 secret bytes, wiped when dropped.
pub(crate) struct Key(pub [u8; KEY_LEN]);

impl Key {
    /// Takes the bytes that came over the boundary and wipes them, whatever their length.
    pub fn take(mut bytes: Vec<u8>) -> Result<Self, M0Error> {
        let key = <[u8; KEY_LEN]>::try_from(bytes.as_slice()).map(Self);
        wipe(&mut bytes);
        key.map_err(|_| M0Error::new("E_INPUT"))
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

/// Best effort: `black_box` keeps the write from being optimised away in practice. The product uses `zeroize`.
fn wipe(bytes: &mut [u8]) {
    bytes.fill(0);
    std::hint::black_box(bytes);
}

pub(crate) fn salt(bytes: Option<Vec<u8>>) -> Result<Option<[u8; SALT_LEN]>, M0Error> {
    bytes
        .map(|b| <[u8; SALT_LEN]>::try_from(b.as_slice()).map_err(|_| M0Error::new("E_INPUT")))
        .transpose()
}

/// Opens the store, or makes an empty one, proves the key with a read and puts it in WAL mode.
/// `Readable` needs a salt and `Encrypted` takes none (`E_INPUT`).
pub fn open_connection(
    path: &str,
    key: &[u8; KEY_LEN],
    salt: Option<&[u8; SALT_LEN]>,
    header: HeaderMode,
) -> Result<ConnHandle, M0Error> {
    let path = Path::new(path);
    private_file().create(true).open(path).map_err(not_opened)?;
    let conn = connect(path, key, salt, header)?;
    native_store::use_wal(&conn).map_err(key_error)?;
    conn.execute_batch("PRAGMA synchronous = FULL")
        .map_err(|e| sql_error(&e))?;
    Ok(Arc::new(Mutex::new(conn)))
}

/// Opens and keys an existing file, and leaves its journal mode alone.
fn connect(
    path: &Path,
    key: &[u8; KEY_LEN],
    salt: Option<&[u8; SALT_LEN]>,
    header: HeaderMode,
) -> Result<Connection, M0Error> {
    // M0: without the desktop's SQLITE_OPEN_NOFOLLOW, with which SQLite refuses a link anywhere in the path. Question
    // for Tasks 3 and 4, on a phone: is the app's folder behind a link (/var on iOS, /data/user/0 on Android)?
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_FULL_MUTEX;
    match (header, salt) {
        (HeaderMode::Encrypted, None) => {
            native_store::open_keyed(path, flags, key, |c| c.busy_timeout(BUSY_TIMEOUT))
                .map(|keyed| keyed.conn)
                .map_err(key_error)
        }
        (HeaderMode::Readable, Some(salt)) => connect_readable(path, flags, key, salt),
        _ => Err(M0Error::new("E_INPUT")),
    }
}

/// `native_store::open_keyed` for a readable header. The order is `attempt`'s in `core/dilla-core/src/native_store.rs`,
/// with the size of the plain header between the cipher and the key.
fn connect_readable(
    path: &Path,
    flags: OpenFlags,
    key: &[u8; KEY_LEN],
    salt: &[u8; SALT_LEN],
) -> Result<Connection, M0Error> {
    if key.iter().all(|b| *b == 0) {
        return Err(M0Error::new("E_STORE_KEY"));
    }
    let conn = Connection::open_with_flags(path, flags).map_err(not_opened)?;
    conn.busy_timeout(BUSY_TIMEOUT).map_err(not_opened)?;
    // Until the key is proven, closing must not copy a WAL into the file.
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
        .map_err(|e| sql_error(&e))?;
    // Any other SQLite ignores this pragma and would write the store in plain text.
    let secure: rusqlite::Result<String> =
        conn.query_row("PRAGMA memory_security = fill", [], |r| r.get(0));
    if secure.ok().as_deref() != Some("1") {
        return Err(M0Error::new("E_STORE_CIPHER"));
    }
    conn.execute_batch(&format!(
        "PRAGMA temp_store = MEMORY; PRAGMA cipher = 'chacha20'; PRAGMA plaintext_header_size = {PLAIN_HEADER};"
    ))
    .map_err(|e| sql_error(&e))?;
    let statement = key_statement(key, salt);
    let keyed = conn.execute_batch(&statement);
    wipe(&mut statement.into_bytes());
    keyed.map_err(|e| sql_error(&e))?;
    // The key is accepted whatever it is; only a read proves it.
    conn.query_row("SELECT count(*) FROM sqlite_schema", [], |r| {
        r.get::<_, i64>(0)
    })
    .map_err(|e| sql_error(&e))?;
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, false)
        .map_err(|e| sql_error(&e))?;
    Ok(conn)
}

/// Built in one buffer of the exact size, so no copy of the key is left behind by a reallocation.
fn key_statement(key: &[u8; KEY_LEN], salt: &[u8; SALT_LEN]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let (head, tail) = ("PRAGMA key = 'raw:", "';");
    let mut s = String::with_capacity(head.len() + 2 * (KEY_LEN + SALT_LEN) + tail.len());
    s.push_str(head);
    for b in key.iter().chain(salt) {
        s.push(char::from(HEX[usize::from(b >> 4)]));
        s.push(char::from(HEX[usize::from(b & 0x0f)]));
    }
    s.push_str(tail);
    s
}

/// The lock file, held by this process until it is dropped. The file stays: deleting it while another process waits
/// would let two hold different files.
pub(crate) struct Lock(#[allow(dead_code)] File);

impl Lock {
    pub fn take(path: &str) -> Result<Self, M0Error> {
        // LOCK_EX | LOCK_NB, the same numbers on Linux, Android and Apple's systems. Declared here because std may not
        // offer file locks on Android, and libc is not among this crate's dependencies.
        const EXCLUSIVE_NOW: i32 = 2 | 4;
        unsafe extern "C" {
            safe fn flock(fd: i32, operation: i32) -> i32;
        }
        let file = private_file()
            .create(true)
            .open(beside(Path::new(path), ".lock"))
            .map_err(not_opened)?;
        if flock(file.as_raw_fd(), EXCLUSIVE_NOW) == 0 {
            return Ok(Self(file));
        }
        let held = std::io::Error::last_os_error().kind() == std::io::ErrorKind::WouldBlock;
        Err(M0Error::new(if held {
            "E_STORE_LOCKED"
        } else {
            "E_STORE_OPEN"
        }))
    }
}

/// Copies a store with the desktop's header into a new one with a readable header, page by page through SQLite's
/// backup call. The copy is made under another name and renamed when it is whole, so `to` is never half a store.
pub(crate) fn convert(
    from: &str,
    from_key: &Key,
    to: &str,
    key: &Key,
    salt: &[u8; SALT_LEN],
) -> Result<(), M0Error> {
    let to = Path::new(to);
    if to.try_exists().map_err(not_opened)? {
        return Err(M0Error::new("E_STORE_EXISTS"));
    }
    // What the open app would still write would not be in the copy.
    let _lock = Lock::take(from)?;
    let stage = beside(to, ".part");
    let copied = copy(Path::new(from), from_key, &stage, key, salt)
        .and_then(|()| std::fs::rename(&stage, to).map_err(not_opened));
    if copied.is_err() {
        for suffix in ["", "-journal", "-wal", "-shm"] {
            let _ = std::fs::remove_file(beside(&stage, suffix));
        }
    }
    copied
}

fn copy(
    from: &Path,
    from_key: &Key,
    stage: &Path,
    key: &Key,
    salt: &[u8; SALT_LEN],
) -> Result<(), M0Error> {
    let source = connect(from, &from_key.0, None, HeaderMode::Encrypted)?;
    let file = private_file()
        .create(true)
        .truncate(true)
        .open(stage)
        .map_err(not_opened)?;
    let mut target = connect(stage, &key.0, Some(salt), HeaderMode::Readable)?;
    let step = Backup::new(&source, &mut target)
        .and_then(|backup| backup.step(-1))
        .map_err(|e| sql_error(&e))?;
    if step != StepResult::Done {
        return Err(M0Error::new("E_STORE_BUSY"));
    }
    // One whole file, without a WAL beside it, before it is renamed.
    target
        .query_row("PRAGMA journal_mode = DELETE", [], |_| Ok(()))
        .map_err(|e| sql_error(&e))?;
    target.close().map_err(|(_, e)| sql_error(&e))?;
    file.sync_all().map_err(not_opened)
}

/// Read and write for this user only, as the desktop makes its store.
fn private_file() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.read(true).write(true).mode(0o600);
    options
}

fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

/// Any failure to open or make a file; its text would hold the path.
fn not_opened<E>(_: E) -> M0Error {
    M0Error::new("E_STORE_OPEN")
}

fn key_error(e: KeyError) -> M0Error {
    match e {
        KeyError::WrongKey | KeyError::InvalidKey => M0Error::new("E_STORE_KEY"),
        KeyError::NotEncrypted => M0Error::new("E_STORE_CIPHER"),
        KeyError::Open(_) => M0Error::new("E_STORE_OPEN"),
        KeyError::Database(code) => code_error(code),
        KeyError::LegacyHotJournal => M0Error::new("E_STORE_SQL"),
    }
}

pub(crate) fn sql_error(e: &rusqlite::Error) -> M0Error {
    code_error(e.sqlite_error_code())
}

fn code_error(code: Option<ErrorCode>) -> M0Error {
    M0Error::new(match code {
        // The only evidence of a key that does not decrypt the file.
        Some(ErrorCode::NotADatabase) => "E_STORE_KEY",
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => "E_STORE_BUSY",
        _ => "E_STORE_SQL",
    })
}
