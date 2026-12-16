//! The picture cache (spec: pictures are cached decrypted, in the instance's encrypted store) and the decoded
//! in-memory LRU. The table `avatar_images` sits in the same SQLCipher file and key as the clip store, on a connection
//! of its own. A blob that failed to decrypt or decode is kept as a bad row with no bytes: it is never fetched again
//! until a record names another blob. Nothing here logs a blob id, picture bytes or a path.

use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, params};

use super::image::Picture;

/// The picture table, created on open.
pub const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS avatar_images (blob_id BLOB PRIMARY KEY, plain BLOB, bad INTEGER NOT NULL DEFAULT 0)";

/// How much decoded pixel data the in-memory LRU holds before it evicts (64 MiB).
pub const DECODED_BUDGET: usize = 64 * 1024 * 1024;

/// How long a write waits for the core's writes on the same database file.
const BUSY_TIMEOUT: Duration = Duration::from_secs(10);

/// Why the cache refused to open. Never carries a byte, an id or a path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("E_IMAGE_CACHE")]
pub struct ImageCacheError;

impl From<rusqlite::Error> for ImageCacheError {
    fn from(_: rusqlite::Error) -> Self {
        Self
    }
}

/// What the cache holds for a blob.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cached {
    /// Nothing: fetch it.
    Absent,
    /// It failed to decrypt or decode before: never fetch it again.
    Bad,
    /// Its decrypted plaintext (the stored parts back to back).
    Plain(Vec<u8>),
}

/// The decrypted pictures of one client, on disk.
pub struct ImageCache {
    conn: Mutex<Connection>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl ImageCache {
    /// The cache over `conn`, its table created if it is not there.
    pub fn open(conn: Connection) -> Result<Self, ImageCacheError> {
        conn.execute_batch(SCHEMA)?;
        conn.busy_timeout(BUSY_TIMEOUT)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// A cache in memory only (tests; and a client whose store connection could not be opened, so pictures still show
    /// in this session).
    pub fn memory() -> Self {
        let conn = Connection::open_in_memory().expect("an in-memory SQLite database opens");
        Self::open(conn).expect("the picture table is created in memory")
    }

    /// What is kept for `blob`. A read that fails is `Absent`: the picture is fetched again.
    pub fn get(&self, blob: &[u8; 32]) -> Cached {
        let row: Option<(Option<Vec<u8>>, i64)> = lock(&self.conn)
            .query_row(
                "SELECT plain,bad FROM avatar_images WHERE blob_id=?1",
                [blob.as_slice()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .ok()
            .flatten();
        match row {
            None => Cached::Absent,
            Some((_, bad)) if bad != 0 => Cached::Bad,
            Some((Some(plain), _)) => Cached::Plain(plain),
            Some((None, _)) => Cached::Absent,
        }
    }

    /// Keeps `plain` as the decrypted picture of `blob` (no longer bad). A write that fails is only logged: the
    /// picture is fetched again next time.
    pub fn put(&self, blob: &[u8; 32], plain: &[u8]) {
        let done = lock(&self.conn).execute(
            "INSERT OR REPLACE INTO avatar_images(blob_id,plain,bad) VALUES(?1,?2,0)",
            params![blob.as_slice(), plain],
        );
        if done.is_err() {
            log::warn!("avatars: a picture was not cached");
        }
    }

    /// Marks `blob` bad: it failed to decrypt or decode. Its bytes, if any, are dropped.
    pub fn mark_bad(&self, blob: &[u8; 32]) {
        let done = lock(&self.conn).execute(
            "INSERT OR REPLACE INTO avatar_images(blob_id,plain,bad) VALUES(?1,NULL,1)",
            [blob.as_slice()],
        );
        if done.is_err() {
            log::warn!("avatars: a bad picture was not marked");
        }
    }

    /// Drops every row (picture or bad mark) whose blob `named` does not hold: the blobs no record names any more.
    pub fn retain(&self, named: &HashSet<[u8; 32]>) {
        let conn = lock(&self.conn);
        let held: Vec<Vec<u8>> = conn
            .prepare("SELECT blob_id FROM avatar_images")
            .and_then(|mut stmt| {
                stmt.query_map([], |r| r.get::<_, Vec<u8>>(0))
                    .and_then(Iterator::collect)
            })
            .unwrap_or_default();
        for id in held {
            let keep = <[u8; 32]>::try_from(id.as_slice()).is_ok_and(|id| named.contains(&id));
            if !keep
                && conn
                    .execute(
                        "DELETE FROM avatar_images WHERE blob_id=?1",
                        [id.as_slice()],
                    )
                    .is_err()
            {
                log::warn!("avatars: a stale picture was not dropped");
            }
        }
    }
}

/// The decoded pictures held in memory, least recently used first, within a budget of decoded bytes.
pub struct DecodedLru {
    budget: usize,
    bytes: usize,
    /// Oldest at the front.
    entries: VecDeque<([u8; 32], Arc<Picture>)>,
}

impl Default for DecodedLru {
    fn default() -> Self {
        Self::with_budget(DECODED_BUDGET)
    }
}

impl DecodedLru {
    pub fn with_budget(budget: usize) -> Self {
        Self {
            budget,
            bytes: 0,
            entries: VecDeque::new(),
        }
    }

    /// The decoded picture of `blob`, now the most recently used.
    pub fn get(&mut self, blob: &[u8; 32]) -> Option<Arc<Picture>> {
        let at = self.entries.iter().position(|(b, _)| b == blob)?;
        let entry = self.entries.remove(at)?;
        let picture = entry.1.clone();
        self.entries.push_back(entry);
        Some(picture)
    }

    /// Keeps `picture` as the most recently used, then evicts the least recently used until the budget holds (the
    /// newest entry always stays).
    pub fn insert(&mut self, blob: [u8; 32], picture: Arc<Picture>) {
        if let Some(at) = self.entries.iter().position(|(b, _)| *b == blob)
            && let Some((_, old)) = self.entries.remove(at)
        {
            self.bytes -= old.bytes();
        }
        self.bytes += picture.bytes();
        self.entries.push_back((blob, picture));
        while self.bytes > self.budget && self.entries.len() > 1 {
            if let Some((_, old)) = self.entries.pop_front() {
                self.bytes -= old.bytes();
            }
        }
    }

    /// The decoded bytes held.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::avatars::image::RgbaFrame;

    fn still(side: u32) -> Arc<Picture> {
        let frame = RgbaFrame {
            w: side,
            h: side,
            rgba: vec![0u8; (side * side * 4) as usize].into(),
        };
        Arc::new(Picture {
            still: frame,
            frames: None,
        })
    }

    #[test]
    fn cache_marks_bad_and_retains() {
        let cache = ImageCache::memory();
        let (a, b) = ([1u8; 32], [2u8; 32]);
        assert_eq!(cache.get(&a), Cached::Absent);
        cache.put(&a, b"picture bytes");
        cache.put(&b, b"other");
        assert_eq!(cache.get(&a), Cached::Plain(b"picture bytes".to_vec()));
        cache.mark_bad(&a);
        assert_eq!(cache.get(&a), Cached::Bad);
        // A new put for a blob clears its bad mark.
        cache.put(&a, b"again");
        assert_eq!(cache.get(&a), Cached::Plain(b"again".to_vec()));
        cache.mark_bad(&a);
        // Retaining only `a` drops `b` and keeps a's bad mark.
        cache.retain(&HashSet::from([a]));
        assert_eq!(cache.get(&a), Cached::Bad);
        assert_eq!(cache.get(&b), Cached::Absent);
        cache.retain(&HashSet::new());
        assert_eq!(cache.get(&a), Cached::Absent);
    }

    #[test]
    fn the_cache_survives_a_reopen_of_the_same_file() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let path = dir.path().join("pictures.db");
        let blob = [7u8; 32];
        let first = ImageCache::open(Connection::open(&path).expect("opens")).expect("table");
        first.put(&blob, &[9, 8, 7]);
        drop(first);
        let second = ImageCache::open(Connection::open(&path).expect("opens")).expect("table");
        assert_eq!(second.get(&blob), Cached::Plain(vec![9, 8, 7]));
    }

    #[test]
    fn lru_evicts_by_bytes() {
        // A 256 x 256 still is 262_144 decoded bytes; the budget holds two of them.
        let one = still(256).bytes();
        assert_eq!(one, 262_144);
        let mut lru = DecodedLru::with_budget(2 * one + 10);
        let (a, b, c) = ([1u8; 32], [2u8; 32], [3u8; 32]);
        lru.insert(a, still(256));
        lru.insert(b, still(256));
        assert_eq!(lru.bytes(), 2 * one);
        lru.insert(c, still(256));
        assert!(lru.get(&a).is_none(), "the oldest is evicted");
        assert!(lru.get(&b).is_some());
        assert!(lru.get(&c).is_some());
        assert_eq!(lru.len(), 2);
        assert_eq!(lru.bytes(), 2 * one);
    }

    #[test]
    fn lru_keeps_what_was_read_last() {
        let one = still(256).bytes();
        let mut lru = DecodedLru::with_budget(2 * one);
        let (a, b, c) = ([1u8; 32], [2u8; 32], [3u8; 32]);
        lru.insert(a, still(256));
        lru.insert(b, still(256));
        // Reading a makes b the least recently used.
        assert!(lru.get(&a).is_some());
        lru.insert(c, still(256));
        assert!(lru.get(&b).is_none());
        assert!(lru.get(&a).is_some());
        // Inserting a blob again replaces it without double-counting.
        lru.insert(a, still(128));
        assert_eq!(lru.bytes(), one + 128 * 128 * 4);
    }

    #[test]
    fn the_default_budget_is_64_mib() {
        assert_eq!(DECODED_BUDGET, 67_108_864);
        assert_eq!(DecodedLru::default().bytes(), 0);
    }
}
