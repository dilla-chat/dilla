//! What the person wrote and has not sent: the draft of a channel (`drafts.<channel>`), of a thread
//! (`threads.draft.<root>`), and a message no outbox holds yet (`sending.<channel>.<id>`, [`super::sending`]). It is
//! message text, so it lives in the instance's encrypted store, in a table of its own: a setting of the core holds 1 KiB
//! at most, and writing one waits for the core, which a catch-up can keep busy for long.
//!
//! The texts are read once and kept in memory, where the UI reads and changes them at once. A thread of their own writes
//! what changed, always one [`Drafts::change`] whole or together with later ones, never a part of it. A write that fails
//! is tried again.
//!
//! Until alpha.50 these texts stood unencrypted in the instance's `prefs.json`. [`Kept::open`] moves them over.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use rusqlite::{Connection, params};

use crate::prefs::Prefs;
use crate::seams::{InstanceConfig, Keychain};
use crate::state::{ChannelId, MessageId};
use crate::store::{StoreError, open_side_connection};

/// The second table has what was moved from an older app's file, as it stood there, until the file let go of it.
const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS unsent_texts (key TEXT PRIMARY KEY, text TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS moved_texts (key TEXT PRIMARY KEY, text TEXT NOT NULL)";

pub(super) const CHANNEL: &str = "drafts.";
const THREAD: &str = "threads.draft.";
/// Before the key of a draft from an older app's file, until [`join_older`]: the draft's own key is the field's, which
/// writes it with each letter.
const OLDER: &str = "older.";

/// How long after a failed write the next try comes.
const RETRY: Duration = Duration::from_secs(1);

/// How long [`Drafts::flush`] waits at most: it can be called on the UI thread.
const FLUSH: Duration = Duration::from_secs(3);

type Texts = BTreeMap<String, String>;

/// Whether `key` is one of this area, in the table and in an old `prefs.json`.
pub(crate) fn is_own(key: &str) -> bool {
    [CHANNEL, THREAD, super::sending::PREFIX]
        .iter()
        .any(|prefix| key.starts_with(prefix))
}

pub(crate) fn channel_key(channel: ChannelId) -> String {
    format!("{CHANNEL}{}", channel.hex())
}

pub(crate) fn thread_key(root: MessageId) -> String {
    format!("{THREAD}{}", root.hex())
}

/// What the key of a draft names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place<'a> {
    /// A channel, in hex.
    Channel(&'a str),
    /// The message a thread hangs on, in hex.
    Thread(&'a str),
}

/// Whose draft `key` is; `None` for a message that waits.
pub fn place(key: &str) -> Option<Place<'_>> {
    let key = key.strip_prefix(OLDER).unwrap_or(key);
    let channel = key.strip_prefix(CHANNEL).map(Place::Channel);
    channel.or_else(|| key.strip_prefix(THREAD).map(Place::Thread))
}

#[derive(Default)]
struct State {
    texts: Texts,
    /// The keys whose text on the disk is not the one in `texts`.
    unwritten: BTreeSet<String>,
    /// How many changes were made, and how many of them a write has tried.
    changes: u64,
    tried: u64,
    /// Whether the store takes changes. Not for texts in memory only, nor after the client let go.
    writes: bool,
    /// The app quits: no [`Drafts::flush`] waits longer than this.
    ends: Option<Instant>,
    /// Whether the writer's thread runs: after the client let go it still ends what is under way.
    runs: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    /// Something changed, or the client let go.
    wake: Condvar,
    /// A write ended.
    tried: Condvar,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// The texts of one client. Clones share them, and do not keep the store open.
#[derive(Clone, Default)]
pub struct Drafts(Arc<Shared>);

/// Counts the texts and prints none.
impl std::fmt::Debug for Drafts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Drafts")
            .field(&self.0.state().texts.len())
            .finish()
    }
}

/// The client's hold on its texts: the store takes them until this drops.
#[derive(Default)]
pub(crate) struct Kept {
    pub drafts: Drafts,
    /// Dead once the writer let go of the store.
    pub open: Weak<()>,
}

impl Drop for Kept {
    fn drop(&mut self) {
        self.drafts.flush();
        self.drafts.0.state().writes = false;
        self.drafts.0.wake.notify_all();
    }
}

impl Kept {
    /// The texts of `cfg`'s instance, whose store is open, with those that `prefs` still holds moved over, and what an
    /// earlier client could not queue as drafts.
    pub fn open(
        cfg: &InstanceConfig,
        kc: &dyn Keychain,
        prefs: &Prefs,
    ) -> Result<Self, StoreError> {
        Self::over(open_side_connection(cfg, kc)?, prefs).map_err(|_| StoreError::Database)
    }

    fn over(mut conn: Connection, prefs: &Prefs) -> rusqlite::Result<Self> {
        conn.execute_batch(SCHEMA)?;
        let (_, gone) = move_over(&mut conn, prefs)?;
        let old = (!gone).then(|| OldFile::new(prefs));
        let drafts = Drafts::default();
        {
            let mut state = drafts.0.state();
            state.texts = read(&conn)?;
            state.writes = true;
            state.runs = true;
        }
        let hold = Arc::new(());
        let open = Arc::downgrade(&hold);
        let shared = drafts.0.clone();
        std::thread::Builder::new()
            .name("dilla-drafts".into())
            .spawn(move || {
                write_changes(&shared, conn, old);
                shared.state().runs = false;
                shared.tried.notify_all();
                drop(hold);
            })
            .expect("a thread starts");
        join_older(&drafts);
        super::sending::restore(&drafts);
        Ok(Self { drafts, open })
    }
}

impl Drafts {
    /// Every kept text of `cfg`'s instance, for a screen that shows no client: what the store has, and what an older app
    /// left in `prefs.json`. A store that does not open has none to offer.
    pub fn stored(cfg: &InstanceConfig, kc: &dyn Keychain) -> Vec<(String, String)> {
        let there = cfg.data_dir.join(crate::store::DB_FILE).exists();
        let texts = there.then(|| open_side_connection(cfg, kc).ok()).flatten();
        let read = |conn: Connection| Some((read(&conn).ok()?, moved(&conn).unwrap_or_default()));
        let (mut texts, moved) = texts.and_then(read).unwrap_or_default();
        for (key, text) in left_in(&Prefs::instance(&cfg.data_dir)) {
            if moved.get(&key) != Some(&text) {
                texts.entry(key).or_insert(text);
            }
        }
        texts.into_iter().collect()
    }

    /// What is kept under `key`.
    pub(crate) fn get(&self, key: &str) -> Option<String> {
        self.0.state().texts.get(key).cloned()
    }

    /// Every kept text, with its key.
    pub fn all(&self) -> Vec<(String, String)> {
        let state = self.0.state();
        let texts = state.texts.iter();
        texts.map(|(k, t)| (k.clone(), t.clone())).collect()
    }

    /// The draft of `channel`, empty when there is none.
    pub fn channel(&self, channel: ChannelId) -> String {
        self.get(&channel_key(channel)).unwrap_or_default()
    }

    /// Keeps `text` as the draft of `channel`; an empty one removes it.
    pub fn set_channel(&self, channel: ChannelId, text: &str) {
        self.set(channel_key(channel), text);
    }

    pub(crate) fn set(&self, key: String, text: &str) {
        self.change(|texts| {
            if text.is_empty() {
                texts.remove(&key);
            } else {
                texts.insert(key, text.to_owned());
            }
        });
    }

    /// Changes the texts: at once here, and on the disk in one write.
    pub(crate) fn change(&self, f: impl FnOnce(&mut Texts)) {
        let mut state = self.0.state();
        let before = state.texts.clone();
        f(&mut state.texts);
        let State {
            texts, unwritten, ..
        } = &mut *state;
        let keys = before.keys().chain(texts.keys());
        unwritten.extend(keys.filter(|k| before.get(*k) != texts.get(*k)).cloned());
        state.changes += 1;
        self.0.wake.notify_all();
    }

    /// How many changes were made: each is on the disk whole or not at all.
    #[cfg(test)]
    pub(super) fn changes(&self) -> u64 {
        self.0.state().changes
    }

    /// Waits until a write has tried all that the store does not have, [`FLUSH`] at most. Whether the store has it now:
    /// not while a write is still under way, which has taken its texts out of `unwritten`.
    pub fn flush(&self) -> bool {
        self.flush_by(Instant::now() + FLUSH)
    }

    /// [`Drafts::flush`] for all the app's stores at the same time, with one wait for them together. Whether every one has
    /// all now ([`Drafts::kept`] says which).
    pub fn flush_all(all: &[Self]) -> bool {
        Self::flush_all_by(all, Instant::now() + FLUSH)
    }

    /// Whether the store has all that was typed, without a wait.
    pub fn kept(&self) -> bool {
        let state = self.0.state();
        state.tried >= state.changes && state.unwritten.is_empty()
    }

    /// The app quits: all its stores write at the same time, and have until `by`, together and for good. Whether every one
    /// has all now.
    pub fn flush_last(all: &[Self], by: Instant) -> bool {
        for drafts in all {
            drafts.0.state().ends = Some(by);
        }
        Self::flush_all_by(all, by)
    }

    fn flush_all_by(all: &[Self], by: Instant) -> bool {
        for drafts in all {
            drafts.ask();
        }
        // Each has its time, also after one that did not make it.
        let mut kept = true;
        for drafts in all {
            kept &= drafts.flush_by(by);
        }
        kept
    }

    /// Asks for a write of all that the store does not have; answers the change it has to reach.
    fn ask(&self) -> u64 {
        let mut state = self.0.state();
        if !state.unwritten.is_empty() {
            // Also what a write has failed on: it is tried again now.
            state.changes += 1;
            self.0.wake.notify_all();
        }
        state.changes
    }

    fn flush_by(&self, by: Instant) -> bool {
        let changes = self.ask();
        let state = self.0.state();
        let by = state.ends.map_or(by, |ends| ends.min(by));
        let wait = by.saturating_duration_since(Instant::now());
        let (state, _) = self
            .0
            .tried
            .wait_timeout_while(state, wait, |s| s.runs && s.tried < changes)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.tried >= changes && state.unwritten.is_empty()
    }
}

/// The file of an older app that could not be read or rewritten yet.
struct OldFile {
    prefs: Prefs,
    pause: Duration,
    next: Instant,
}

impl OldFile {
    fn new(prefs: &Prefs) -> Self {
        log::warn!(
            "drafts: the preferences file of an older app is not free of unsent text yet; it is tried again"
        );
        Self {
            prefs: prefs.clone(),
            pause: RETRY,
            next: Instant::now() + RETRY,
        }
    }

    /// Tries again, each time after twice the pause. `None` when it is done. What is found only now is in its field at the
    /// next start: the one that is open may be written in.
    fn again(mut self, conn: &mut Connection, shared: &Shared) -> Option<Self> {
        let (found, gone) = move_over(conn, &self.prefs).unwrap_or_default();
        shared.state().texts.extend(found);
        if gone {
            log::info!("drafts: the preferences file has no unsent text any more");
            return None;
        }
        self.pause *= 2;
        self.next = Instant::now() + self.pause;
        Some(self)
    }
}

/// The writer's thread: writes what changed until the client lets go. Then it tries once more what is left.
fn write_changes(shared: &Shared, mut conn: Connection, mut old: Option<OldFile>) {
    let mut failing = false;
    let mut state = shared.state();
    loop {
        if let Some(file) = old.take_if(|f| f.next <= Instant::now()) {
            drop(state);
            old = file.again(&mut conn, shared);
            state = shared.state();
        }
        if state.unwritten.is_empty() {
            state.tried = state.changes;
            shared.tried.notify_all();
            if !state.writes {
                return;
            }
            state = match &old {
                Some(file) => {
                    let pause = file.next.saturating_duration_since(Instant::now());
                    let waited = shared.wake.wait_timeout(state, pause);
                    waited.unwrap_or_else(std::sync::PoisonError::into_inner).0
                }
                None => {
                    (shared.wake.wait(state)).unwrap_or_else(std::sync::PoisonError::into_inner)
                }
            };
            continue;
        }
        let (keys, changes) = (std::mem::take(&mut state.unwritten), state.changes);
        let texts: Vec<_> = keys
            .iter()
            .map(|key| (key.clone(), state.texts.get(key).cloned()))
            .collect();
        drop(state);
        let written = write(&mut conn, &texts);
        state = shared.state();
        state.tried = changes;
        shared.tried.notify_all();
        if written.is_ok() && failing {
            log::info!("drafts: the store takes unsent text again");
        }
        let before = std::mem::replace(&mut failing, written.is_err());
        if failing {
            if !before {
                log::warn!("drafts: unsent text could not be written to the store");
            }
            state.unwritten.extend(keys);
            if !state.writes {
                return;
            }
            let (again, _) = shared
                .wake
                .wait_timeout_while(state, RETRY, |s| s.writes && s.changes == changes)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state = again;
        }
    }
}

fn write(conn: &mut Connection, texts: &[(String, Option<String>)]) -> rusqlite::Result<()> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    put(&tx, texts)?;
    tx.commit()
}

fn put(tx: &Connection, texts: &[(String, Option<String>)]) -> rusqlite::Result<()> {
    for (key, text) in texts {
        match text {
            Some(text) => tx.execute(
                "INSERT OR REPLACE INTO unsent_texts (key, text) VALUES (?1, ?2)",
                params![key, text],
            )?,
            None => tx.execute("DELETE FROM unsent_texts WHERE key = ?1", [key])?,
        };
    }
    Ok(())
}

fn read(conn: &Connection) -> rusqlite::Result<Texts> {
    texts_of(conn, "SELECT key, text FROM unsent_texts")
}

/// What was moved from an older app's file that did not let go of it yet.
fn moved(conn: &Connection) -> rusqlite::Result<Texts> {
    texts_of(conn, "SELECT key, text FROM moved_texts")
}

fn texts_of(conn: &Connection, query: &str) -> rusqlite::Result<Texts> {
    let mut rows = conn.prepare(query)?;
    let rows = rows.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    rows.collect()
}

/// The texts of this area that an older app left in `prefs`.
fn left_in(prefs: &Prefs) -> Vec<(String, String)> {
    let mut texts = prefs.text_values();
    texts.retain(|(key, text)| is_own(key) && !text.trim().is_empty());
    texts
}

/// Moves the texts of an older app from the file of `prefs` to the store: the store first, with a note of each, then the
/// file. Answers what was moved now, and whether the file has none any more.
fn move_over(conn: &mut Connection, prefs: &Prefs) -> rusqlite::Result<(Texts, bool)> {
    if prefs.reload().is_err() {
        return Ok((Texts::new(), false));
    }
    let found = adopt(conn, prefs)?;
    Ok((found, let_go(conn, prefs)))
}

/// Takes what `prefs` has into the store, and notes it there: while the file still has it, a later start knows it and does
/// not bring back what was sent or changed since.
fn adopt(conn: &mut Connection, prefs: &Prefs) -> rusqlite::Result<Texts> {
    let notes = moved(conn)?;
    let mut old = left_in(prefs);
    old.retain(|(key, text)| notes.get(key) != Some(text));
    let mut found = Texts::new();
    if old.is_empty() {
        return Ok(found);
    }
    let texts = read(conn)?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    for (key, text) in old {
        tx.execute(
            "INSERT OR REPLACE INTO moved_texts (key, text) VALUES (?1, ?2)",
            params![key, text],
        )?;
        let key = match place(&key) {
            Some(_) => format!("{OLDER}{key}"),
            None => key,
        };
        let whole = joined(texts.get(&key), text);
        put(&tx, &[(key.clone(), Some(whole.clone()))])?;
        found.insert(key, whole);
    }
    tx.commit()?;
    Ok(found)
}

/// Takes out of the file what is noted as moved, and nothing else. When it has no text any more the notes go too: what an
/// older app puts there later is new.
fn let_go(conn: &Connection, prefs: &Prefs) -> bool {
    let Ok(notes) = moved(conn) else {
        return false;
    };
    let is_moved = |key: &str, text: &str| {
        is_own(key) && (text.trim().is_empty() || notes.get(key).is_some_and(|n| n == text))
    };
    prefs.forget(is_moved).is_ok()
        && prefs.reload().is_ok()
        && left_in(prefs).is_empty()
        && (notes.is_empty() || conn.execute("DELETE FROM moved_texts", []).is_ok())
}

/// The texts of an older app become drafts, at a start, before a field shows one. There can be another draft for a key:
/// somebody went back to the older app for a while, or wrote before the file could be read. Both are kept then.
fn join_older(drafts: &Drafts) {
    let is_older = |key: &String| key.starts_with(OLDER);
    if !drafts.0.state().texts.keys().any(is_older) {
        return;
    }
    drafts.change(|texts| {
        let older: Vec<_> = texts.extract_if(.., |key, _| is_older(key)).collect();
        for (key, text) in older {
            let key = &key[OLDER.len()..];
            let whole = joined(texts.get(key), text);
            texts.insert(key.to_owned(), whole);
        }
    });
}

/// `text` after what is `there`, once if they are the same.
fn joined(there: Option<&String>, text: String) -> String {
    match there {
        Some(there) if *there != text => super::sending::before(there, &text),
        _ => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Store {
        dir: tempfile::TempDir,
        prefs: Prefs,
    }

    impl Store {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let prefs = Prefs::instance(dir.path());
            Self { dir, prefs }
        }

        fn conn(&self) -> Connection {
            Connection::open(self.dir.path().join("texts.db")).unwrap()
        }

        fn open(&self) -> Kept {
            Kept::over(self.conn(), &Prefs::instance(self.dir.path())).unwrap()
        }

        fn older_app_keeps(&self, key: &str, text: &str) {
            let put = |file: &mut serde_json::Map<_, _>| file.insert(key.into(), text.into());
            self.prefs.update(|file| drop(put(file))).unwrap();
        }

        fn file(&self) -> String {
            std::fs::read_to_string(self.prefs.path()).unwrap_or_default()
        }
    }

    const A: ChannelId = ChannelId([0xa1; 16]);

    /// The client lets go, and so does the store: the next one starts only then.
    fn close(kept: Kept) {
        let open = kept.open.clone();
        drop(kept);
        let deadline = Instant::now() + FLUSH;
        while open.strong_count() > 0 {
            assert!(Instant::now() < deadline, "the store is let go");
            std::thread::yield_now();
        }
    }

    fn told(drafts: &Drafts) -> Vec<String> {
        drafts.all().into_iter().map(|(_, text)| text).collect()
    }

    #[test]
    fn what_is_written_is_there_at_the_next_start() {
        let store = Store::new();
        let kept = store.open();
        let root = MessageId([0xb2; 16]);
        kept.drafts.set_channel(A, "half a thought");
        kept.drafts.set(thread_key(root), "a reply");
        assert!(kept.drafts.flush());
        // Whoever still has the texts does not hold the store.
        let late = kept.drafts.clone();
        kept.drafts.set_channel(A, "a thought");
        close(kept);
        late.set_channel(A, "too late");
        assert!(!late.flush(), "said, and not waited for");

        let next = store.open().drafts.clone();
        assert_eq!(next.channel(A), "a thought");
        assert_eq!(next.get(&thread_key(root)).as_deref(), Some("a reply"));
        assert_eq!(store.file(), "", "nothing beside the store");
        assert_eq!(place(&channel_key(A)), Some(Place::Channel(&A.hex())));
        assert_eq!(place(&thread_key(root)), Some(Place::Thread(&root.hex())));
        assert!(!format!("{next:?}").contains("thought"));
    }

    /// Another channel's field does not show it, and emptying that one leaves it.
    #[test]
    fn a_draft_belongs_to_one_channel() {
        let store = Store::new();
        let kept = store.open();
        let other = ChannelId([0xb1; 16]);
        kept.drafts.set_channel(A, "half a thought");
        assert_eq!(kept.drafts.channel(other), "");
        kept.drafts.set_channel(other, "");
        assert_eq!(kept.drafts.channel(A), "half a thought");
    }

    /// The texts of an older app are moved once, and nothing else of its file is touched. A stop after the store had them
    /// and before the file let go doubles nothing.
    #[test]
    fn the_texts_of_an_older_app_are_moved() {
        let store = Store::new();
        let (draft, thread) = (channel_key(A), thread_key(MessageId([0xb2; 16])));
        let waits = format!("{}{}.0a", super::super::sending::PREFIX, A.hex());
        let old = || {
            store.older_app_keeps(&draft, "typed");
            store.older_app_keeps(&thread, "a reply");
            store.older_app_keeps(&waits, "on its way");
        };
        old();
        store.prefs.set("layout.sidebarWidth", &240).unwrap();
        let mut conn = store.conn();
        conn.execute_batch(SCHEMA).unwrap();
        store.prefs.reload().unwrap();
        adopt(&mut conn, &store.prefs).unwrap();
        // As if the app had stopped before the file was written, with a write of it under way.
        old();
        let leftover = store.prefs.path().with_extension("json.tmp");
        std::fs::write(&leftover, "typed").unwrap();

        for _ in 0..2 {
            let kept = store.open();
            assert_eq!(kept.drafts.channel(A), "on its way\n\ntyped");
            assert_eq!(told(&kept.drafts).len(), 2);
            let file = store.file();
            assert!(!file.contains("typed") && !file.contains("a reply"));
            assert!(!file.contains("on its way") && file.contains("240"));
            assert!(!leftover.exists());
        }
    }

    /// Somebody went back to the older app, wrote there, and updated again: both texts are there, and what is changed then
    /// stays changed.
    #[test]
    fn text_from_the_older_app_is_joined_even_when_the_draft_contains_it() {
        let store = Store::new();
        store.open().drafts.set_channel(A, "see you at 8");
        store.older_app_keeps(&channel_key(A), "at 8");
        for _ in 0..2 {
            assert_eq!(store.open().drafts.channel(A), "see you at 8\n\nat 8");
        }
        store.open().drafts.set_channel(A, "see you");
        assert_eq!(store.open().drafts.channel(A), "see you");
    }

    /// The old file cannot be written, as when another program has it open: what was sent or changed since does not come
    /// back at a later start, and the file lets go of the texts as soon as it can be written.
    #[test]
    fn a_file_that_cannot_be_rewritten_brings_nothing_back() {
        let store = Store::new();
        store.older_app_keeps(&channel_key(A), "typed");
        let in_the_way = store.prefs.path().with_extension("json.tmp");
        std::fs::create_dir(&in_the_way).unwrap();
        let kept = store.open();
        assert_eq!(kept.drafts.channel(A), "typed");
        kept.drafts.set_channel(A, "");
        close(kept);
        assert!(store.file().contains("typed"), "it could not be written");

        let kept = store.open();
        assert_eq!(kept.drafts.channel(A), "", "it was sent");
        kept.drafts.set_channel(A, "newer");
        close(kept);
        let kept = store.open();
        assert_eq!(kept.drafts.channel(A), "newer");

        std::fs::remove_dir(&in_the_way).unwrap();
        let deadline = Instant::now() + 10 * RETRY;
        while store.file().contains("typed") {
            assert!(Instant::now() < deadline, "it is tried again");
            std::thread::yield_now();
        }
        close(kept);

        // What the older app writes after that is new, also when it is the same.
        store.older_app_keeps(&channel_key(A), "typed");
        assert_eq!(store.open().drafts.channel(A), "newer\n\ntyped");
    }

    /// Another program has the old file open at the start, so that it cannot be read, and is done a moment later: every
    /// text is there at the next start, with what was typed since, also when a preference was written in between.
    #[test]
    fn a_file_that_cannot_be_read_at_the_start_loses_nothing() {
        for other_write in [false, true] {
            let store = Store::new();
            let root = MessageId([0xb2; 16]);
            let old = serde_json::json!({
                channel_key(A): "typed",
                thread_key(root): "a reply",
                "layout.asideWidth": 340,
            });
            // Nothing can read or replace a folder as a file.
            std::fs::create_dir(store.prefs.path()).unwrap();
            let settings = Prefs::instance(store.dir.path());
            let kept = store.open();
            assert!(settings.set("layout.sidebarWidth", &240).is_err());

            std::fs::remove_dir(store.prefs.path()).unwrap();
            std::fs::write(store.prefs.path(), old.to_string()).unwrap();
            if other_write {
                settings.set("layout.sidebarWidth", &240).unwrap();
            }
            let deadline = Instant::now() + 10 * RETRY;
            // They can be copied at once, should the client end.
            while store.file().contains("typed") || told(&kept.drafts).len() < 2 {
                assert!(Instant::now() < deadline, "it is tried again");
                std::thread::yield_now();
            }
            assert!(
                kept.drafts
                    .all()
                    .iter()
                    .all(|(key, _)| place(key).is_some())
            );
            // The field was open and empty all the time.
            kept.drafts.set_channel(A, "since");
            close(kept);

            let kept = store.open();
            assert_eq!(kept.drafts.channel(A), "since\n\ntyped");
            let reply = kept.drafts.get(&thread_key(root));
            assert_eq!(reply.as_deref(), Some("a reply"));
            assert_eq!(kept.drafts.all().len(), 2);
            let now = Prefs::instance(store.dir.path());
            assert_eq!(now.get::<u32>("layout.asideWidth"), Some(340));
            let written = now.get::<u32>("layout.sidebarWidth");
            assert_eq!(written, other_write.then_some(240));
        }
    }

    /// The file lets go of a text only when it is the one that the store noted.
    #[test]
    fn only_what_was_moved_leaves_the_file() {
        let store = Store::new();
        let mut conn = store.conn();
        conn.execute_batch(SCHEMA).unwrap();
        let thread = thread_key(MessageId([0xb2; 16]));
        store.older_app_keeps(&channel_key(A), "typed");
        adopt(&mut conn, &store.prefs).unwrap();
        store.older_app_keeps(&channel_key(A), "typed later");
        store.older_app_keeps(&thread, "a reply");
        assert!(!let_go(&conn, &store.prefs));
        assert!(store.file().contains("typed later") && store.file().contains("a reply"));

        let (_, gone) = move_over(&mut conn, &store.prefs).unwrap();
        assert!(gone && !store.file().contains("typed") && !store.file().contains("a reply"));
        drop(conn);
        let kept = store.open();
        assert_eq!(kept.drafts.channel(A), "typed\n\ntyped later");
        assert_eq!(kept.drafts.get(&thread).as_deref(), Some("a reply"));
    }

    /// The store did not take the texts: the file keeps them.
    #[test]
    fn the_file_keeps_what_the_store_did_not_take() {
        let store = Store::new();
        store.older_app_keeps(&channel_key(A), "typed");
        let conn = store.conn();
        conn.execute_batch("CREATE TABLE unsent_texts (key TEXT PRIMARY KEY)")
            .unwrap();
        assert!(Kept::over(conn, &store.prefs).is_err());
        assert!(store.file().contains("typed"));
    }

    /// A write that is still under way when the wait ends is not said to be done, also when it is the last one of a client
    /// that has let go; that one is waited for all the same.
    #[test]
    fn a_write_that_takes_too_long_is_not_said_to_be_done() {
        const SHORT: Duration = Duration::from_millis(150);
        let store = Store::new();
        let kept = store.open();
        let other = store.conn();
        for (text, lets_go) in [("typed", false), ("typed more", true)] {
            other.execute_batch("BEGIN IMMEDIATE").unwrap();
            kept.drafts.set_channel(A, text);
            assert!(
                !kept.drafts.flush_by(Instant::now() + SHORT),
                "{text}: it is held"
            );
            if lets_go {
                kept.drafts.0.state().writes = false;
                kept.drafts.0.wake.notify_all();
                assert!(
                    !kept.drafts.flush_by(Instant::now() + SHORT),
                    "the last one is held"
                );
            }
            assert_ne!(
                read(&other)
                    .unwrap()
                    .get(&channel_key(A))
                    .unwrap_or(&String::new()),
                text
            );
            other.execute_batch("COMMIT").unwrap();
            assert!(kept.drafts.flush());
            assert_eq!(read(&other).unwrap()[&channel_key(A)], text);
        }
    }

    /// At a quit three stores that are held cost one wait, not three, and none is waited for again. One that is free has
    /// its text.
    #[test]
    fn at_a_quit_all_stores_share_one_wait() {
        const WAIT: Duration = Duration::from_millis(700);
        let stores: Vec<_> = (0..4).map(|_| Store::new()).collect();
        let kept: Vec<_> = stores.iter().map(Store::open).collect();
        let held: Vec<_> = stores[..3].iter().map(Store::conn).collect();
        for other in &held {
            other.execute_batch("BEGIN IMMEDIATE").unwrap();
        }
        let drafts: Vec<_> = kept.iter().map(|k| k.drafts.clone()).collect();
        for d in &drafts {
            d.set_channel(A, "typed");
        }
        let start = Instant::now();
        assert!(!Drafts::flush_last(&drafts, start + WAIT));
        assert!(drafts[3].flush(), "the free one");
        assert!(drafts[..3].iter().all(|d| !d.flush()));
        let took = start.elapsed();
        assert!(took >= WAIT && took < WAIT * 2, "{took:?}");
        for other in &held {
            other.execute_batch("COMMIT").unwrap();
        }
    }

    /// The question before a quit costs one wait too, and is not the quit: a text typed after it is kept.
    #[test]
    fn before_a_quit_all_stores_share_one_wait() {
        let stores: Vec<_> = (0..4).map(|_| Store::new()).collect();
        let kept: Vec<_> = stores.iter().map(Store::open).collect();
        let held: Vec<_> = stores[..3].iter().map(Store::conn).collect();
        for other in &held {
            other.execute_batch("BEGIN IMMEDIATE").unwrap();
        }
        let drafts: Vec<_> = kept.iter().map(|k| k.drafts.clone()).collect();
        for d in &drafts {
            d.set_channel(A, "typed");
        }
        let start = Instant::now();
        assert!(!Drafts::flush_all(&drafts));
        assert_eq!(
            drafts.iter().map(Drafts::kept).collect::<Vec<_>>(),
            [false, false, false, true]
        );
        let took = start.elapsed();
        // One after the other they take 5 s: the first its whole wait, the next until their own writes give up.
        assert!(
            took >= FLUSH && took < FLUSH + Duration::from_millis(1500),
            "{took:?}"
        );
        for other in &held {
            other.execute_batch("COMMIT").unwrap();
        }
        drafts[0].set_channel(A, "typed on");
        assert!(Drafts::flush_all(&drafts));
        assert!(drafts.iter().all(Drafts::kept));
    }

    /// A write that fails is tried again, and is not said to be kept until it went through.
    #[test]
    fn a_failed_write_is_tried_again() {
        let store = Store::new();
        let kept = store.open();
        let other = store.conn();
        other
            .execute_batch("ALTER TABLE unsent_texts RENAME TO away")
            .unwrap();
        kept.drafts.set_channel(A, "typed");
        assert!(!kept.drafts.flush());
        assert_eq!(kept.drafts.channel(A), "typed");
        other
            .execute_batch("ALTER TABLE away RENAME TO unsent_texts")
            .unwrap();
        drop(kept);
        assert_eq!(store.open().drafts.channel(A), "typed");
    }
}
