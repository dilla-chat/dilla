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
use client_support::{
    COMMUNITY, Core, GROUP, INSTANCE, INSTANCE_SIGNER_PUB, Instance, NOW, OTHER_CHANNEL,
    OTHER_GROUP, RawPeer, Relay, ingest_list_body, text_binding,
};

const KEY: [u8; KEY_LEN] = [0x5a; KEY_LEN];
const SALT: [u8; 16] = [0xc3; 16];
/// The key of a converted store, another than the source's.
const NEW_KEY: [u8; KEY_LEN] = [0x6b; KEY_LEN];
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

/// `store`, and Bob, who joined the group and sent one message this device has not read.
fn store_with_bob() -> (Store, u64) {
    let s = store(HeaderMode::Readable);
    let conn = open_connection(&text(&s.path), &KEY, Some(&SALT), s.header).unwrap();
    let mut alice = Core {
        core: ClientCore::open(Arc::clone(&conn)).unwrap(),
        probe: conn,
        user: [1; 16],
        device: [2; 16],
    };
    // A second group, because the first one's relay is gone.
    let mut relay = Relay::new(OTHER_GROUP);
    alice.create_and_register_in(
        &mut relay,
        &Instance::generate(),
        Some(&COMMUNITY),
        &OTHER_CHANNEL,
    );
    let mut bob = RawPeer::new(7, 8);
    bob.join_external_as(&mut relay, &text_binding(OTHER_CHANNEL));
    alice.sync(&relay);
    ingest_list_body(
        &mut alice,
        &relay,
        bob.user,
        bob.device,
        &bob.device_list_body(),
    );
    let seq = bob.send(&mut relay, "hello");
    alice.sync(&relay);
    (s, seq)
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

fn convert(old: &Store, from_key: &[u8], new: &Store, key: &[u8]) -> Result<(), M0Error> {
    convert_store(
        text(&old.path),
        from_key.to_vec(),
        text(&new.path),
        key.to_vec(),
        SALT.to_vec(),
    )
}

fn converted(old: &Store) -> Store {
    let new = empty(HeaderMode::Readable);
    convert(old, &KEY, &new, &NEW_KEY).unwrap();
    new
}

/// The names in the store's folder, in order.
fn files(s: &Store) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(&s.dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// The first 32 bytes after `sql` ran under `salt` and the store was closed again, and whether page 1 was rewritten.
fn head_after(s: &Store, salt: Option<[u8; 16]>, sql: &str) -> (Vec<u8>, bool) {
    let page = |s: &Store| std::fs::read(&s.path).map_or(Vec::new(), |b| b[..4096].to_vec());
    let before = page(s);
    let conn = open_connection(&text(&s.path), &KEY, salt.as_ref(), s.header).unwrap();
    conn.lock().unwrap().execute_batch(sql).unwrap();
    drop(conn);
    let after = page(s);
    (after[..32].to_vec(), before != after)
}

/// The schema and every row of every table that holds data, in order, each value with its type.
fn all_rows(s: &Store, key: &[u8; KEY_LEN]) -> Vec<(String, Vec<Vec<u8>>)> {
    let conn = open_connection(&text(&s.path), key, salt(s.header).as_ref(), s.header).unwrap();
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
    // Not unwrap: the error would hold the statement.
    let keyed = none.execute_batch(&format!(
        "PRAGMA cipher = 'chacha20'; PRAGMA plaintext_header_size = 32; PRAGMA key = 'raw:{hex}';"
    ));
    assert!(keyed.is_ok());
    assert_eq!(none.query_row(count, [], |r| r.get::<_, i64>(0)), Ok(1));
}

#[test]
fn a_second_process_is_refused_while_the_store_is_open() {
    let s = store(HeaderMode::Readable);
    let first = open(&s, LockMode::Held);
    assert_eq!(child_opens(&s), "E_STORE_LOCKED");
    first.shut().unwrap();
    assert_eq!(child_opens(&s), "ok");

    // This process is refused as well, and a handle that is dropped without `shut` frees the lock.
    let second = open(&s, LockMode::Held);
    let again = try_open(&s.path, &KEY, salt(s.header), s.header, LockMode::Held);
    assert_eq!(code_of(again), "E_STORE_LOCKED");
    drop(second);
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
    assert_eq!(
        open_err(&new.path, &KEY, Some(SALT), HeaderMode::Readable),
        "E_STORE_KEY",
        "the copy opens with the source's key"
    );
    let (before, after) = (all_rows(&old, &KEY), all_rows(&new, &NEW_KEY));
    let messages = before.iter().find(|(name, _)| name == "app_messages");
    assert!(messages.is_some_and(|(_, rows)| !rows.is_empty()));
    // Not assert_eq!: a failure would print the rows.
    assert!(before == after, "the copy differs");
    assert_eq!(
        &std::fs::read(&new.path).unwrap()[..16],
        b"SQLite format 3\0"
    );
}

#[test]
fn a_failed_conversion_leaves_no_target_and_an_untouched_source() {
    let old = store(HeaderMode::Encrypted);
    let source = std::fs::read(&old.path).unwrap();
    let new = empty(HeaderMode::Readable);
    // The first fails before a copy is begun, the second (no key is all zero) after its file is made.
    for (from_key, key) in [(NEW_KEY, NEW_KEY), (KEY, [0; KEY_LEN])] {
        assert_eq!(code_of(convert(&old, &from_key, &new, &key)), "E_STORE_KEY");
        assert_eq!(files(&new), ["store.db.lock"]);
        assert!(std::fs::read(&old.path).unwrap() == source);
    }
}

#[test]
fn converting_never_replaces_a_file() {
    let old = store(HeaderMode::Encrypted);
    for name in ["store.db", "store.db-wal", "store.db-journal"] {
        let new = empty(HeaderMode::Readable);
        std::fs::write(new.dir.join(name), "someone else's").unwrap();
        assert_eq!(
            code_of(convert(&old, &KEY, &new, &NEW_KEY)),
            "E_STORE_EXISTS",
            "{name}"
        );
        assert_eq!(
            std::fs::read(new.dir.join(name)).unwrap(),
            b"someone else's"
        );
        assert_eq!(files(&new), [name, "store.db.lock"]);
    }
}

#[test]
fn a_store_that_is_open_is_neither_converted_nor_a_target() {
    let old = store(HeaderMode::Encrypted);
    let new = empty(HeaderMode::Readable);
    let held = open(&old, LockMode::Held);
    assert_eq!(
        code_of(convert(&old, &KEY, &new, &NEW_KEY)),
        "E_STORE_LOCKED"
    );
    held.shut().unwrap();
    let held = open(&new, LockMode::Held);
    assert_eq!(
        code_of(convert(&old, &KEY, &new, &NEW_KEY)),
        "E_STORE_LOCKED"
    );
    held.shut().unwrap();
}

/// Closing any descriptor of a file drops all of a process's POSIX locks on it. SQLite knows; code beside it must
/// not open the database file.
#[cfg(target_os = "linux")]
#[test]
fn opening_again_keeps_the_locks_of_the_first_connection() {
    use std::os::unix::fs::MetadataExt;
    let s = store(HeaderMode::Readable);
    let open = || open_connection(&text(&s.path), &KEY, Some(&SALT), s.header).unwrap();
    let locks = || {
        let file = format!(":{} ", std::fs::metadata(&s.path).unwrap().ino());
        let all = std::fs::read_to_string("/proc/locks").unwrap();
        all.lines().filter(|l| l.contains(&file)).count()
    };
    let _first = open();
    assert_eq!(locks(), 1);
    // Kept: when it closes, SQLite happens to take a lost lock again.
    let _second = open();
    assert_eq!(locks(), 1);
}

#[test]
fn a_store_is_private_and_a_refused_open_makes_none() {
    use std::os::unix::fs::PermissionsExt;
    let s = empty(HeaderMode::Readable);
    assert_eq!(
        open_err(&s.path, &KEY, None, HeaderMode::Readable),
        "E_INPUT"
    );
    assert!(files(&s).is_empty());
    let core = open(&s, LockMode::Held);
    for name in files(&s) {
        let mode = std::fs::metadata(s.dir.join(&name))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, "{name}");
    }
    assert_eq!(
        files(&s).len(),
        4,
        "the store, its WAL, its index, its lock"
    );
    core.shut().unwrap();
}

#[test]
fn a_linked_folder_opens_and_a_linked_store_does_not() {
    let s = store(HeaderMode::Readable);
    let around = empty(HeaderMode::Readable);
    let folder = around.dir.join("folder");
    std::os::unix::fs::symlink(&s.dir, &folder).unwrap();
    std::os::unix::fs::symlink(&s.path, &around.path).unwrap();
    let by_folder = |lock| {
        let path = folder.join("store.db");
        try_open(&path, &KEY, Some(SALT), HeaderMode::Readable, lock)
    };
    assert_eq!(code_of(by_folder(LockMode::None)), "ok");
    // Both spellings of the path have one lock.
    let held = open(&s, LockMode::Held);
    assert_eq!(code_of(by_folder(LockMode::Held)), "E_STORE_LOCKED");
    held.shut().unwrap();
    assert_eq!(
        open_err(&around.path, &KEY, Some(SALT), HeaderMode::Readable),
        "E_STORE_OPEN"
    );
}

#[test]
fn the_other_header_mode_is_refused_and_changes_nothing() {
    for (made, asked, code) in [
        (HeaderMode::Encrypted, HeaderMode::Readable, "E_STORE_KEY"),
        (HeaderMode::Readable, HeaderMode::Encrypted, "E_STORE_SQL"),
    ] {
        let s = store(made);
        let before = std::fs::read(&s.path).unwrap();
        assert_eq!(open_err(&s.path, &KEY, salt(asked), asked), code);
        assert!(std::fs::read(&s.path).unwrap() == before);
    }
}

#[test]
fn an_encrypted_header_begins_with_its_salt() {
    let make = "CREATE TABLE t (x)";
    let (a, b) = (empty(HeaderMode::Encrypted), empty(HeaderMode::Encrypted));
    let (first, _) = head_after(&a, None, make);
    let (other, _) = head_after(&b, None, make);
    assert_ne!(first[..16], other[..16], "a random salt for each store");
    // Page size 4096, WAL twice, 32 reserved bytes, SQLite's three fixed fractions: plain, the same in every store.
    assert_eq!(first[16..24], [0x10, 0, 2, 2, 32, 64, 32, 32]);
    assert_eq!(other[16..24], first[16..24]);
    let conn = open_connection(&text(&a.path), &KEY, None, a.header).unwrap();
    let salt: String = conn
        .lock()
        .unwrap()
        .query_row("PRAGMA cipher_salt", [], |r| r.get(0))
        .unwrap();
    let hex: String = first[..16].iter().map(|b| format!("{b:02x}")).collect();
    assert!(salt.eq_ignore_ascii_case(&hex), "not the salt");
    drop(conn);
    let (later, rewritten) = head_after(&a, None, "CREATE TABLE u (x)");
    assert!(rewritten);
    assert_eq!(later[..16], first[..16]);
}

#[test]
fn a_readable_header_is_the_same_under_another_salt() {
    let steps = [
        "CREATE TABLE t (x); INSERT INTO t VALUES (1)",
        "CREATE TABLE u (x)",
    ];
    let run = |second: [u8; 16]| {
        let s = empty(HeaderMode::Readable);
        steps
            .iter()
            .zip([SALT, second])
            .map(|(sql, salt)| {
                let (head, rewritten) = head_after(&s, Some(salt), sql);
                assert!(rewritten, "page 1 was not written: nothing is compared");
                head
            })
            .collect::<Vec<_>>()
    };
    let same = run(SALT);
    assert_eq!(same, run([9; 16]));
    assert_eq!(&same[1][..16], b"SQLite format 3\0");
    assert_ne!(same[0], same[1], "the counters in the header move");
}

#[test]
fn groups_are_decoded() {
    let (s, seq) = store_with_bob();
    let groups = open(&s, LockMode::None).groups().unwrap();
    assert_eq!(groups.len(), 2);
    let g = groups.iter().find(|g| g.group_id == OTHER_GROUP).unwrap();
    assert!(g.target_id == OTHER_CHANNEL);
    assert!(g.community_id.as_deref() == Some(COMMUNITY.as_slice()));
    // A text group, active, in the epoch Bob's join began.
    assert_eq!((g.kind, g.state, g.epoch), (0, 2, 1));
    assert_eq!(g.next_seq, seq + 1);
    assert_eq!((g.proposals_pending, g.pending_commit), (0, 0));
}

#[test]
fn activity_is_decoded() {
    let (s, seq) = store_with_bob();
    let core = open(&s, LockMode::None);
    let rows = core.timeline(OTHER_GROUP.to_vec(), 0, 50).unwrap();
    let hello = rows.iter().find(|r| r.seq == seq).unwrap();
    let activity = core.activity().unwrap();
    let a = activity.iter().find(|a| a.group_id == OTHER_GROUP).unwrap();
    assert_eq!((a.unread, a.mentions, a.last_read_seq), (1, 0, 0));
    assert_eq!((a.last_seq, a.last_ts), (seq, hello.recv_ts));
}

#[test]
fn identity_is_decoded() {
    let s = store(HeaderMode::Readable);
    let i = open(&s, LockMode::None).identity().unwrap();
    assert_eq!(i.phase, 2);
    assert!(i.instance_id.as_deref() == Some(INSTANCE.as_slice()));
    assert!(i.user_id == Some(vec![1; 16]));
    assert_eq!(i.device_id.map(|d| d.len()), Some(16));
    assert_eq!(i.username, "alice");
    assert!(!i.list_published);
}
