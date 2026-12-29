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
use std::time::Duration;

use rusqlite::{Connection, params};

use crate::prefs::Prefs;
use crate::seams::{InstanceConfig, Keychain};
use crate::state::{ChannelId, MessageId};
use crate::store::{StoreError, open_side_connection};

const SCHEMA: &str =
    "CREATE TABLE IF NOT EXISTS unsent_texts (key TEXT PRIMARY KEY, text TEXT NOT NULL)";

pub(super) const CHANNEL: &str = "drafts.";
const THREAD: &str = "threads.draft.";

/// How long after a failed write the next try comes.
const RETRY: Duration = Duration::from_secs(1);

/// How long [`Drafts::flush`] waits at most: it can be called on the UI thread.
const FLUSH: Duration = Duration::from_secs(3);

type Texts = BTreeMap<String, String>;

/// Whether `key` is one of this area, in the table and in an old `prefs.json`.
fn is_own(key: &str) -> bool {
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
    /// Whether a thread writes. Not for texts in memory only, nor after the client let go.
    writes: bool,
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
        adopt(&mut conn, prefs)?;
        let drafts = Drafts::default();
        {
            let mut state = drafts.0.state();
            state.texts = read(&conn)?;
            state.writes = true;
        }
        let hold = Arc::new(());
        let open = Arc::downgrade(&hold);
        let shared = drafts.0.clone();
        std::thread::Builder::new()
            .name("dilla-drafts".into())
            .spawn(move || {
                write_changes(&shared, conn);
                drop(hold);
            })
            .expect("a thread starts");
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
        let mut texts = texts.and_then(|conn| read(&conn).ok()).unwrap_or_default();
        for (key, text) in left_in(&Prefs::instance(&cfg.data_dir)) {
            texts.entry(key).or_insert(text);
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

    /// Waits until a write has tried all that the store does not have, [`FLUSH`] at most. Whether the store has it now.
    pub fn flush(&self) -> bool {
        let mut state = self.0.state();
        if !state.unwritten.is_empty() {
            // Also what a write has failed on: it is tried again now.
            state.changes += 1;
            self.0.wake.notify_all();
        }
        let changes = state.changes;
        let (state, _) = self
            .0
            .tried
            .wait_timeout_while(state, FLUSH, |s| s.writes && s.tried < changes)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.unwritten.is_empty()
    }
}

/// The writer's thread: writes what changed until the client lets go. Then it tries once more what is left.
fn write_changes(shared: &Shared, mut conn: Connection) {
    let mut state = shared.state();
    loop {
        while state.unwritten.is_empty() && state.writes {
            state.tried = state.changes;
            shared.tried.notify_all();
            state = shared
                .wake
                .wait(state)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        if state.unwritten.is_empty() {
            return;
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
        if written.is_err() {
            log::warn!("drafts: unsent text could not be written to the store");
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
    for (key, text) in texts {
        match text {
            Some(text) => tx.execute(
                "INSERT OR REPLACE INTO unsent_texts (key, text) VALUES (?1, ?2)",
                params![key, text],
            )?,
            None => tx.execute("DELETE FROM unsent_texts WHERE key = ?1", [key])?,
        };
    }
    tx.commit()
}

fn read(conn: &Connection) -> rusqlite::Result<Texts> {
    let mut rows = conn.prepare("SELECT key, text FROM unsent_texts")?;
    let rows = rows.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    rows.collect()
}

/// The texts of this area that an older app left in `prefs`.
fn left_in(prefs: &Prefs) -> Vec<(String, String)> {
    let mut texts = prefs.text_values();
    texts.retain(|(key, text)| is_own(key) && !text.trim().is_empty());
    texts
}

/// Moves what an older app kept in `prefs` to the store. The file lets go of it only once the store has it, so a stop in
/// between leaves it in both, and the next start then finds it there. The file can also hold other text for a key: somebody
/// went back to the older app for a while. Both are kept then.
fn adopt(conn: &mut Connection, prefs: &Prefs) -> rusqlite::Result<()> {
    let texts = read(conn)?;
    let moved: Vec<_> = left_in(prefs)
        .into_iter()
        .filter_map(|(key, text)| match texts.get(&key) {
            Some(there) if there.contains(&text) => None,
            Some(there) => {
                let both = super::sending::before(there, &text);
                Some((key, Some(both)))
            }
            None => Some((key, Some(text))),
        })
        .collect();
    if !moved.is_empty() {
        write(conn, &moved)?;
    }
    if prefs.forget(is_own).is_err() {
        log::warn!(
            "drafts: the unsent text of an older app could not be removed from the preferences"
        );
    }
    Ok(())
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

        fn file(&self) -> String {
            std::fs::read_to_string(self.prefs.path()).unwrap_or_default()
        }
    }

    const A: ChannelId = ChannelId([0xa1; 16]);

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
        let open = kept.open.clone();
        // Whoever still has the texts does not hold the store.
        let late = kept.drafts.clone();
        kept.drafts.set_channel(A, "a thought");
        drop(kept);
        let deadline = std::time::Instant::now() + FLUSH;
        while open.strong_count() > 0 {
            assert!(std::time::Instant::now() < deadline, "the store is let go");
            std::thread::yield_now();
        }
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
        let old = |prefs: &Prefs| {
            prefs.set(&draft, &"typed").unwrap();
            prefs.set(&thread, &"a reply").unwrap();
            prefs.set(&waits, &"on its way").unwrap();
        };
        old(&store.prefs);
        store.prefs.set("layout.sidebarWidth", &240).unwrap();
        let mut conn = store.conn();
        conn.execute_batch(SCHEMA).unwrap();
        adopt(&mut conn, &store.prefs).unwrap();
        // As if the app had stopped before the file was written, with a write of it under way.
        old(&store.prefs);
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

    /// Somebody went back to the older app, wrote there, and updated again: both texts are there.
    #[test]
    fn text_from_a_visit_to_the_older_app_is_joined() {
        let store = Store::new();
        store.open().drafts.set_channel(A, "new");
        store.prefs.set(&channel_key(A), &"old").unwrap();
        for _ in 0..2 {
            assert_eq!(store.open().drafts.channel(A), "new\n\nold");
        }
    }

    /// The store did not take the texts: the file keeps them.
    #[test]
    fn the_file_keeps_what_the_store_did_not_take() {
        let store = Store::new();
        store.prefs.set(&channel_key(A), &"typed").unwrap();
        let conn = store.conn();
        conn.execute_batch("CREATE TABLE unsent_texts (key TEXT PRIMARY KEY)")
            .unwrap();
        assert!(Kept::over(conn, &store.prefs).is_err());
        assert!(store.file().contains("typed"));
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
