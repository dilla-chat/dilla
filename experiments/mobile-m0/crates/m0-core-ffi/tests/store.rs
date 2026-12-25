//! The store file as a phone keeps it: its header, its key and salt, its lock, and a copy that loses nothing.

use dilla_core::client::ClientCore;
use dilla_core::native_store::KEY_LEN;
use m0_core_ffi::{HeaderMode, LockMode, M0Core, M0Error, convert_store, open_connection};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

#[path = "../../../../../core/dilla-core/tests/client_support/mod.rs"]
mod client_support;
use client_support::{Core, GROUP, INSTANCE, INSTANCE_SIGNER_PUB, Instance, NOW, Relay};

const KEY: [u8; KEY_LEN] = [0x5a; KEY_LEN];
const SALT: [u8; 16] = [0xc3; 16];
const MARKER: &str = "marker-7f3a91-in-a-message";
const CHILD_STORE: &str = "M0_TEST_CHILD_STORE";

/// A closed store in a folder of its own, deleted with it.
struct Store {
    dir: PathBuf,
    path: PathBuf,
    header: HeaderMode,
}

impl Drop for Store {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn empty(header: HeaderMode) -> Store {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("m0-core-ffi-{}-{n}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    Store {
        path: dir.join("store.db"),
        dir,
        header,
    }
}

fn salt(header: HeaderMode) -> Option<[u8; 16]> {
    match header {
        HeaderMode::Encrypted => None,
        HeaderMode::Readable => Some(SALT),
    }
}

fn text(path: &Path) -> String {
    path.to_str().unwrap().to_owned()
}

fn flags() -> OpenFlags {
    OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_FULL_MUTEX
}

/// Signed up, one group, one message with MARKER in it; closed, so the file holds everything.
fn store(header: HeaderMode) -> Store {
    let s = empty(header);
    let conn = open_connection(&text(&s.path), &KEY, salt(header).as_ref(), header).unwrap();
    let mut core = ClientCore::open(Arc::clone(&conn)).unwrap();
    core.signup_begin(&INSTANCE).unwrap();
    core.signup_complete(&[1; 16], "alice", NOW, &INSTANCE_SIGNER_PUB)
        .unwrap();
    let mut alice = Core {
        core,
        probe: conn,
        user: [1; 16],
        // The relay only copies it into the rows it hands out, and none is read here.
        device: [2; 16],
    };
    let mut relay = Relay::new(GROUP);
    alice.create_and_register(&mut relay, &Instance::generate());
    alice.send(&mut relay, &GROUP, MARKER, NOW);
    drop(alice);
    assert!(
        !s.dir.join("store.db-wal").exists(),
        "the last close left a WAL"
    );
    s
}

fn try_open(
    path: &Path,
    key: &[u8],
    salt: Option<[u8; 16]>,
    header: HeaderMode,
    lock: LockMode,
) -> Result<Arc<M0Core>, M0Error> {
    M0Core::open(
        text(path),
        key.to_vec(),
        salt.map(|s| s.to_vec()),
        header,
        lock,
    )
}

fn open(s: &Store, lock: LockMode) -> Arc<M0Core> {
    try_open(&s.path, &KEY, salt(s.header), s.header, lock).unwrap()
}

fn code_of<T>(result: Result<T, M0Error>) -> String {
    match result {
        Ok(_) => "ok".to_owned(),
        Err(M0Error::Core { code }) => code,
    }
}

fn open_err(path: &Path, key: &[u8], salt: Option<[u8; 16]>, header: HeaderMode) -> String {
    code_of(try_open(path, key, salt, header, LockMode::None))
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

/// What another process gets when it opens the store with the lock.
fn child_opens(s: &Store) -> String {
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["the_child_opens", "--exact", "--ignored", "--nocapture"])
        .env(CHILD_STORE, &s.path)
        .output()
        .unwrap();
    let out = String::from_utf8(out.stdout).unwrap();
    let (_, rest) = out.split_once("child: ").expect("the child's line");
    rest.split_whitespace().next().unwrap().to_owned()
}

fn converted(old: &Store) -> Store {
    let new = empty(HeaderMode::Readable);
    convert_store(
        text(&old.path),
        KEY.to_vec(),
        text(&new.path),
        KEY.to_vec(),
        SALT.to_vec(),
    )
    .unwrap();
    new
}

/// The schema and every row of every table that holds data, in order, each value with its type.
fn all_rows(s: &Store) -> Vec<(String, Vec<Vec<u8>>)> {
    let conn = open_connection(&text(&s.path), &KEY, salt(s.header).as_ref(), s.header).unwrap();
    let conn = conn.lock().unwrap();
    // A virtual table keeps its rows in shadow tables, which are listed too.
    let mut tables: Vec<String> = conn
        .prepare(
            "SELECT name FROM sqlite_schema WHERE type = 'table' \
             AND sql NOT LIKE 'CREATE VIRTUAL%' ORDER BY name",
        )
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    tables.push("sqlite_schema".to_owned());
    tables
        .into_iter()
        .map(|table| {
            let mut stmt = conn.prepare(&format!("SELECT * FROM \"{table}\"")).unwrap();
            let columns = stmt.column_count();
            let mut rows = stmt.query([]).unwrap();
            let mut out = Vec::new();
            while let Some(row) = rows.next().unwrap() {
                let mut bytes = Vec::new();
                for i in 0..columns {
                    let (tag, value) = match row.get_ref(i).unwrap() {
                        ValueRef::Null => (0, Vec::new()),
                        ValueRef::Integer(v) => (1, v.to_be_bytes().to_vec()),
                        ValueRef::Real(v) => (2, v.to_be_bytes().to_vec()),
                        ValueRef::Text(v) => (3, v.to_vec()),
                        ValueRef::Blob(v) => (4, v.to_vec()),
                    };
                    bytes.push(tag);
                    bytes.extend((value.len() as u64).to_be_bytes());
                    bytes.extend(value);
                }
                out.push(bytes);
            }
            out.sort();
            (table, out)
        })
        .collect()
}

#[test]
fn a_readable_header_shows_sqlite_and_nothing_else() {
    let s = store(HeaderMode::Readable);
    let bytes = std::fs::read(&s.path).unwrap();
    assert_eq!(&bytes[..16], b"SQLite format 3\0");
    assert!(!contains(&bytes, MARKER.as_bytes()));
    assert!(!contains(&bytes[32..], b"CREATE TABLE"));

    // The marker is in the store all the same: it was encrypted, not lost.
    let core = open(&s, LockMode::None);
    let rows = core.timeline(GROUP.to_vec(), 0, 50).unwrap();
    assert!(rows.iter().any(|r| r.body == MARKER));
}

#[test]
fn an_encrypted_header_stays_as_the_desktop_writes_it() {
    let s = store(HeaderMode::Encrypted);
    assert_ne!(&std::fs::read(&s.path).unwrap()[..16], b"SQLite format 3\0");
    assert!(dilla_core::native_store::open_keyed(&s.path, flags(), &KEY, |_| Ok(())).is_ok());
}

#[test]
fn a_wrong_key_is_refused() {
    for header in [HeaderMode::Readable, HeaderMode::Encrypted] {
        let s = store(header);
        assert_eq!(
            open_err(&s.path, &[9; KEY_LEN], salt(header), header),
            "E_STORE_KEY"
        );
    }
}

/// With a raw key the salt takes no part in the encryption: losing it loses nothing.
#[test]
fn a_readable_store_opens_whatever_salt_is_given() {
    let s = store(HeaderMode::Readable);
    let count = "SELECT count(*) FROM written";
    {
        let other = open_connection(&text(&s.path), &KEY, Some(&[9; 16]), s.header).unwrap();
        let other = other.lock().unwrap();
        other
            .execute_batch("CREATE TABLE written (x); INSERT INTO written VALUES (1)")
            .unwrap();
    }
    // Written under another salt, read under the first one, beside what the first one wrote.
    let core = open(&s, LockMode::None);
    let rows = core.timeline(GROUP.to_vec(), 0, 50).unwrap();
    assert!(rows.iter().any(|r| r.body == MARKER));
    core.shut().unwrap();
    {
        let first = open_connection(&text(&s.path), &KEY, Some(&SALT), s.header).unwrap();
        let first = first.lock().unwrap();
        assert_eq!(first.query_row(count, [], |r| r.get::<_, i64>(0)), Ok(1));
    }
    // And without any: `open` asks for one in this mode, so the library is asked itself.
    let none = Connection::open(&s.path).unwrap();
    let hex: String = KEY.iter().map(|b| format!("{b:02x}")).collect();
    none.execute_batch(&format!(
        "PRAGMA cipher = 'chacha20'; PRAGMA plaintext_header_size = 32; PRAGMA key = 'raw:{hex}';"
    ))
    .unwrap();
    assert_eq!(none.query_row(count, [], |r| r.get::<_, i64>(0)), Ok(1));
}

#[test]
fn a_second_process_is_refused_while_the_store_is_open() {
    let s = store(HeaderMode::Readable);
    let first = open(&s, LockMode::Held);
    assert_eq!(child_opens(&s), "E_STORE_LOCKED");
    first.shut().unwrap();
    assert_eq!(child_opens(&s), "ok");
}

#[test]
#[ignore = "a_second_process_is_refused_while_the_store_is_open runs it as a process of its own"]
fn the_child_opens() {
    let path = PathBuf::from(std::env::var_os(CHILD_STORE).expect("run by its parent only"));
    let header = HeaderMode::Readable;
    let result = try_open(&path, &KEY, salt(header), header, LockMode::Held);
    println!("child: {}", code_of(result));
}

#[test]
fn converting_keeps_every_row() {
    let old = store(HeaderMode::Encrypted);
    let new = converted(&old);
    let (before, after) = (all_rows(&old), all_rows(&new));
    let messages = before.iter().find(|(name, _)| name == "app_messages");
    assert!(messages.is_some_and(|(_, rows)| !rows.is_empty()));
    // Not assert_eq!: a failure would print the rows.
    assert!(before == after, "the copy differs");
    assert_eq!(
        &std::fs::read(&new.path).unwrap()[..16],
        b"SQLite format 3\0"
    );
}
