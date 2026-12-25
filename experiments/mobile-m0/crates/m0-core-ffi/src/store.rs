//! The store file: its key and header, the lock beside it, and the copy from the desktop's header to a readable one.

use crate::M0Error;
use dilla_core::mls::ConnHandle;
use dilla_core::native_store::{self, KEY_LEN, KeyError};
use rusqlite::backup::{Backup, StepResult};
use rusqlite::config::DbConfig;
use rusqlite::{Connection, ErrorCode, OpenFlags};
#[cfg(not(target_os = "android"))]
use std::ffi::{CStr, CString, c_char, c_int, c_uint};
use std::fs::{File, OpenOptions, Permissions};
use std::io::ErrorKind;
use std::os::fd::AsRawFd;
#[cfg(not(target_os = "android"))]
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const SALT_LEN: usize = 16;
/// How much of page 1 a readable store leaves plain: SQLite's magic, page size and format, the counters.
const PLAIN_HEADER: usize = 32;
/// Read and write for this user only.
const PRIVATE: u32 = 0o600;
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
    /// Takes the bytes that came over the boundary and wipes them, whatever their length. UniFFI's buffer they were
    /// copied from, and the caller's own copy, are not wiped: a finding for the product.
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
pub(crate) fn wipe(bytes: &mut [u8]) {
    bytes.fill(0);
    std::hint::black_box(bytes);
}

pub(crate) fn salt(bytes: Option<Vec<u8>>) -> Result<Option<[u8; SALT_LEN]>, M0Error> {
    bytes
        .map(|b| <[u8; SALT_LEN]>::try_from(b.as_slice()).map_err(|_| M0Error::new("E_INPUT")))
        .transpose()
}

/// Opens the store, or makes an empty one, proves the key with a read and puts it in WAL mode.
/// `Readable` needs a salt and `Encrypted` takes none (`E_INPUT`, and no file is made).
///
/// SQLite makes the file itself. Code beside it must never open the database file: closing any descriptor of a file
/// drops all of the process's POSIX locks on it, those of another open connection too.
pub fn open_connection(
    path: &str,
    key: &[u8; KEY_LEN],
    salt: Option<&[u8; SALT_LEN]>,
    header: HeaderMode,
) -> Result<ConnHandle, M0Error> {
    let conn = connect(&located(path)?, key, salt, header, true)?;
    native_store::use_wal(&conn).map_err(key_error)?;
    conn.execute_batch("PRAGMA synchronous = FULL")
        .map_err(|e| sql_error(&e))?;
    Ok(Arc::new(Mutex::new(conn)))
}

/// The path with every link in its folder followed, so that one store has one name, and one lock.
pub(crate) fn located(path: &str) -> Result<PathBuf, M0Error> {
    let path = Path::new(path);
    let name = path.file_name().ok_or_else(|| M0Error::new("E_INPUT"))?;
    let folder = match path.parent() {
        Some(folder) if folder != Path::new("") => folder,
        _ => Path::new("."),
    };
    // M0: an app's own folder may be behind a link (/var on iOS, /data/user/0 on Android). Tasks 3 and 4 confirm on a
    // phone that the folder can be resolved and the store then opens under SQLITE_OPEN_NOFOLLOW.
    Ok(folder.canonicalize().map_err(not_opened)?.join(name))
}

/// Opens and keys a file, makes it first if `create`, and leaves its journal mode alone.
fn connect(
    path: &Path,
    key: &[u8; KEY_LEN],
    salt: Option<&[u8; SALT_LEN]>,
    header: HeaderMode,
    create: bool,
) -> Result<Connection, M0Error> {
    // NOFOLLOW refuses a link anywhere in the path: `located` has followed those of the folder.
    let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_NOFOLLOW
        | OpenFlags::SQLITE_OPEN_FULL_MUTEX;
    flags.set(OpenFlags::SQLITE_OPEN_CREATE, create);
    let prepare = |conn: &Connection| {
        // For this user only, as the desktop makes its store. By name, not through a descriptor, and before anything is
        // written; SQLite gives the files beside it the same mode.
        std::fs::set_permissions(path, Permissions::from_mode(PRIVATE))
            .map_err(|_| rusqlite::Error::InvalidPath(PathBuf::new()))?;
        conn.busy_timeout(BUSY_TIMEOUT)
    };
    match (header, salt) {
        (HeaderMode::Encrypted, None) => native_store::open_keyed(path, flags, key, prepare)
            .map(|keyed| keyed.conn)
            .map_err(key_error),
        (HeaderMode::Readable, Some(salt)) => connect_readable(path, flags, key, salt, prepare),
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
    prepare: impl Fn(&Connection) -> rusqlite::Result<()>,
) -> Result<Connection, M0Error> {
    if key.iter().all(|b| *b == 0) {
        return Err(M0Error::new("E_STORE_KEY"));
    }
    let conn = Connection::open_with_flags(path, flags).map_err(not_opened)?;
    prepare(&conn).map_err(not_opened)?;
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

/// The lock file, held by this open of the store until it is dropped: another one is refused, in this process too. The file stays: deleting it while another process waits
/// would let two hold different files.
pub(crate) struct Lock(#[allow(dead_code)] File);

impl Lock {
    /// `path` as [`located`] gives it.
    pub fn take(path: &Path) -> Result<Self, M0Error> {
        // LOCK_EX | LOCK_NB, the same numbers on Linux, Android and Apple's systems. Declared here because std may not
        // offer file locks on Android, and libc is not among this crate's dependencies.
        const EXCLUSIVE_NOW: i32 = 2 | 4;
        unsafe extern "C" {
            safe fn flock(fd: i32, operation: i32) -> i32;
        }
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(PRIVATE)
            .open(beside(path, ".lock"))
            .map_err(not_opened)?;
        if flock(file.as_raw_fd(), EXCLUSIVE_NOW) == 0 {
            return Ok(Self(file));
        }
        let held = std::io::Error::last_os_error().kind() == ErrorKind::WouldBlock;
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
    let (from, to) = (located(from)?, located(to)?);
    // What the open app would still write would not be in the copy, and a store that is open is not replaced.
    let _from_lock = Lock::take(&from)?;
    let _to_lock = Lock::take(&to)?;
    // SQLite would play a leftover log or journal into the new store.
    for suffix in ["", "-wal", "-journal"] {
        if exists(&beside(&to, suffix))? {
            return Err(M0Error::new("E_STORE_EXISTS"));
        }
    }
    let stage = beside(&to, ".part");
    remove(&stage);
    let copied = copy(&from, from_key, &stage, key, salt).and_then(|()| rename_to_new(&stage, &to));
    if copied.is_err() {
        remove(&stage);
        return copied;
    }
    // The caller may delete the source next, so the new name must be on the disk.
    let synced = to.parent().map_or(Ok(()), |folder| {
        File::open(folder).and_then(|f| f.sync_all())
    });
    synced.map_err(|e| {
        remove(&to);
        not_opened(e)
    })
}

/// Without following a link: one that points nowhere is there too.
fn exists(path: &Path) -> Result<bool, M0Error> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(not_opened(e)),
    }
}

/// Removes a copy of this process that is not in use, with what SQLite leaves beside it.
fn remove(path: &Path) {
    for suffix in ["", "-journal", "-wal", "-shm"] {
        let _ = std::fs::remove_file(beside(path, suffix));
    }
}

/// Renames, and answers `E_STORE_EXISTS` instead of replacing a file.
#[cfg(not(target_os = "android"))]
fn rename_to_new(from: &Path, to: &Path) -> Result<(), M0Error> {
    let c_text = |p: &Path| CString::new(p.as_os_str().as_bytes()).map_err(not_opened);
    if rename_exclusive(&c_text(from)?, &c_text(to)?) == 0 {
        return Ok(());
    }
    Err(match std::io::Error::last_os_error().kind() {
        ErrorKind::AlreadyExists => M0Error::new("E_STORE_EXISTS"),
        _ => not_opened(()),
    })
}

#[cfg(target_vendor = "apple")]
fn rename_exclusive(from: &CStr, to: &CStr) -> c_int {
    const RENAME_EXCL: c_uint = 4;
    unsafe extern "C" {
        fn renamex_np(from: *const c_char, to: *const c_char, flags: c_uint) -> c_int;
    }
    // SAFETY: both strings end in NUL and outlive the call, which keeps neither.
    unsafe { renamex_np(from.as_ptr(), to.as_ptr(), RENAME_EXCL) }
}

#[cfg(target_os = "linux")]
fn rename_exclusive(from: &CStr, to: &CStr) -> c_int {
    const AT_FDCWD: c_int = -100;
    const RENAME_NOREPLACE: c_uint = 1;
    unsafe extern "C" {
        fn renameat2(
            from_dir: c_int,
            from: *const c_char,
            to_dir: c_int,
            to: *const c_char,
            flags: c_uint,
        ) -> c_int;
    }
    // SAFETY: both strings end in NUL and outlive the call, which keeps neither.
    unsafe {
        renameat2(
            AT_FDCWD,
            from.as_ptr(),
            AT_FDCWD,
            to.as_ptr(),
            RENAME_NOREPLACE,
        )
    }
}

/// M0: Android's C library has `renameat2` from API 30 only, and the app starts at 28. So here only the lock on `to`
/// keeps a file from being replaced; a store opened with `LockMode::None` between these two lines is not safe.
#[cfg(target_os = "android")]
fn rename_to_new(from: &Path, to: &Path) -> Result<(), M0Error> {
    if exists(to)? {
        return Err(M0Error::new("E_STORE_EXISTS"));
    }
    std::fs::rename(from, to).map_err(not_opened)
}

fn copy(
    from: &Path,
    from_key: &Key,
    stage: &Path,
    key: &Key,
    salt: &[u8; SALT_LEN],
) -> Result<(), M0Error> {
    let source = connect(from, &from_key.0, None, HeaderMode::Encrypted, false)?;
    let mut target = connect(stage, &key.0, Some(salt), HeaderMode::Readable, true)?;
    let step = Backup::new(&source, &mut target)
        .and_then(|backup| backup.step(-1))
        .map_err(|e| sql_error(&e))?;
    if step != StepResult::Done {
        return Err(M0Error::new("E_STORE_BUSY"));
    }
    // One whole file, without a WAL beside it, before it is renamed.
    let mode: String = target
        .query_row("PRAGMA journal_mode = DELETE", [], |r| r.get(0))
        .map_err(|e| sql_error(&e))?;
    if mode != "delete" {
        return Err(M0Error::new("E_STORE_SQL"));
    }
    target.close().map_err(|(_, e)| sql_error(&e))?;
    // No connection is left on the copy, so opening it here drops no lock.
    File::open(stage)
        .and_then(|f| f.sync_all())
        .map_err(not_opened)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rename_replaces_nothing() {
        let dir = std::env::temp_dir().join(format!("m0-rename-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let (from, to) = (dir.join("from"), dir.join("to"));
        std::fs::write(&from, "new").unwrap();
        std::fs::write(&to, "old").unwrap();
        assert_eq!(
            rename_to_new(&from, &to),
            Err(M0Error::new("E_STORE_EXISTS"))
        );
        assert_eq!(std::fs::read(&to).unwrap(), b"old");
        std::fs::remove_file(&to).unwrap();
        assert_eq!(rename_to_new(&from, &to), Ok(()));
        assert_eq!(std::fs::read(&to).unwrap(), b"new");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
