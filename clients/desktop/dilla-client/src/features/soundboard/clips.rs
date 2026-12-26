//! The clip store (spec § 6, Caching): each sound's decrypted, validated samples, keyed by `asset_id`, in the table
//! `sound_clips` of the instance's encrypted store (a connection of its own on the same SQLCipher file and key,
//! [`crate::store::open_clip_store`]), plus a decoded copy in memory for the community of the live call. A blob that
//! failed validation is kept as a bad row with no samples: it is never fetched again for that `asset_id`.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};

use rusqlite::{Connection, OptionalExtension, params};

use super::AssetId;
use crate::state::CommunityId;

/// The clip table, created on open.
pub const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS sound_clips (\
    community_id BLOB NOT NULL, \
    asset_id BLOB PRIMARY KEY, \
    pcm BLOB, \
    bad INTEGER NOT NULL DEFAULT 0)";

/// Why the clip store refused. Never carries a sample, an id or a path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("E_CLIP_STORE")]
pub struct ClipStoreError;

impl From<rusqlite::Error> for ClipStoreError {
    fn from(_: rusqlite::Error) -> Self {
        Self
    }
}

/// A decoded clip held in memory, with its community.
type Held = (CommunityId, Arc<[i16]>);

/// How long a clip write waits for the core's writes on the same database file.
const CLIP_BUSY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// The clip store of one client.
pub struct ClipStore {
    conn: Mutex<Connection>,
    /// The decoded copies held in memory, each with its community.
    mem: Mutex<HashMap<AssetId, Held>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn to_bytes(pcm: &[i16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(pcm.len() * 2);
    for s in pcm {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

fn from_bytes(b: &[u8]) -> Arc<[i16]> {
    b.as_chunks::<2>()
        .0
        .iter()
        .map(|c| i16::from_le_bytes(*c))
        .collect()
}

impl ClipStore {
    /// The store over `conn`, its table created if it is not there.
    pub fn open(conn: Connection) -> Result<Self, ClipStoreError> {
        conn.execute_batch(SCHEMA)?;
        // A clip write (up to about 1 MB) waits out the core's writes rather than failing at the store's 2 s.
        conn.busy_timeout(CLIP_BUSY_TIMEOUT)?;
        Ok(Self {
            conn: Mutex::new(conn),
            mem: Mutex::default(),
        })
    }

    /// A store in memory only (tests; and a client whose store connection could not be opened, so sounds still play
    /// in this session).
    pub fn memory() -> Self {
        let conn = Connection::open_in_memory().expect("an in-memory SQLite database opens");
        Self::open(conn).expect("the clip table is created in memory")
    }

    /// Keeps `pcm` as the validated clip of `asset` (no longer bad).
    pub fn put(
        &self,
        community: CommunityId,
        asset: AssetId,
        pcm: Arc<[i16]>,
    ) -> Result<(), ClipStoreError> {
        lock(&self.conn).execute(
            "INSERT OR REPLACE INTO sound_clips(community_id,asset_id,pcm,bad) VALUES(?1,?2,?3,0)",
            params![community.0.as_slice(), asset.0.as_slice(), to_bytes(&pcm)],
        )?;
        lock(&self.mem).insert(asset, (community, pcm));
        Ok(())
    }

    /// The validated clip of `asset`; `None` when none is kept or it is bad. A clip read from disk stays in memory
    /// until [`Self::keep_in_memory`] drops its community.
    pub fn get(&self, asset: AssetId) -> Option<Arc<[i16]>> {
        if let Some((_, pcm)) = lock(&self.mem).get(&asset) {
            return Some(pcm.clone());
        }
        let row: Option<(Vec<u8>, Option<Vec<u8>>)> = lock(&self.conn)
            .query_row(
                "SELECT community_id,pcm FROM sound_clips WHERE asset_id=?1 AND bad=0",
                [asset.0.as_slice()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .ok()
            .flatten();
        let (community, pcm) = row?;
        let community = CommunityId(community.try_into().ok()?);
        let pcm = from_bytes(&pcm?);
        lock(&self.mem).insert(asset, (community, pcm.clone()));
        Some(pcm)
    }

    /// Drops `asset`'s clip, or its bad mark.
    pub fn delete(&self, asset: AssetId) -> Result<(), ClipStoreError> {
        lock(&self.mem).remove(&asset);
        lock(&self.conn).execute(
            "DELETE FROM sound_clips WHERE asset_id=?1",
            [asset.0.as_slice()],
        )?;
        Ok(())
    }

    /// Drops every clip and bad mark of `community` (it was left): answers the sounds dropped.
    pub fn delete_community(&self, community: CommunityId) -> Result<Vec<AssetId>, ClipStoreError> {
        let held = self.held(community)?;
        lock(&self.mem).retain(|_, (c, _)| *c != community);
        lock(&self.conn).execute(
            "DELETE FROM sound_clips WHERE community_id=?1",
            [community.0.as_slice()],
        )?;
        Ok(held.into_iter().map(|(a, _)| a).collect())
    }

    /// Every community the store holds a clip or a bad mark of.
    pub fn communities(&self) -> Result<Vec<CommunityId>, ClipStoreError> {
        let conn = lock(&self.conn);
        let mut stmt = conn.prepare("SELECT DISTINCT community_id FROM sound_clips")?;
        let rows = stmt.query_map([], |r| r.get::<_, Vec<u8>>(0))?;
        let mut out = Vec::new();
        for r in rows {
            if let Ok(id) = <[u8; 16]>::try_from(r?.as_slice()) {
                out.push(CommunityId(id));
            }
        }
        Ok(out)
    }

    /// Marks `asset` bad: its blob failed to open or validate. Its clip, if any, is dropped.
    pub fn mark_bad(&self, community: CommunityId, asset: AssetId) -> Result<(), ClipStoreError> {
        lock(&self.mem).remove(&asset);
        lock(&self.conn).execute(
            "INSERT OR REPLACE INTO sound_clips(community_id,asset_id,pcm,bad) VALUES(?1,?2,NULL,1)",
            params![community.0.as_slice(), asset.0.as_slice()],
        )?;
        Ok(())
    }

    /// Whether `asset` is marked bad.
    pub fn is_bad(&self, asset: AssetId) -> bool {
        lock(&self.conn)
            .query_row(
                "SELECT bad FROM sound_clips WHERE asset_id=?1",
                [asset.0.as_slice()],
                |r| r.get::<_, i64>(0),
            )
            .optional()
            .ok()
            .flatten()
            == Some(1)
    }

    /// Every sound of `community` the store holds a row for, each with whether it is bad.
    pub fn held(&self, community: CommunityId) -> Result<Vec<(AssetId, bool)>, ClipStoreError> {
        let conn = lock(&self.conn);
        let mut stmt =
            conn.prepare("SELECT asset_id,bad FROM sound_clips WHERE community_id=?1")?;
        let rows = stmt.query_map([community.0.as_slice()], |r| {
            Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, i64>(1)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, bad) = row?;
            if let Ok(id) = <[u8; 16]>::try_from(id.as_slice()) {
                out.push((AssetId(id), bad != 0));
            }
        }
        Ok(out)
    }

    /// The validated clips and the bad marks of `community`, as two sets.
    pub fn status(&self, community: CommunityId) -> (HashSet<AssetId>, HashSet<AssetId>) {
        let mut cached = HashSet::new();
        let mut bad = HashSet::new();
        for (a, b) in self.held(community).unwrap_or_default() {
            if b {
                bad.insert(a);
            } else {
                cached.insert(a);
            }
        }
        (cached, bad)
    }

    /// Keeps in memory only the decoded clips of `community` (the live call's), or none.
    pub fn keep_in_memory(&self, community: Option<CommunityId>) {
        lock(&self.mem).retain(|_, (c, _)| Some(*c) == community);
    }

    /// Tests: the store's connection, held as a clip write holds it while it waits for the core's writes to the same
    /// database file. Every write to the store waits until the guard is dropped.
    #[cfg(test)]
    pub(super) fn busy(&self) -> MutexGuard<'_, Connection> {
        lock(&self.conn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const C: CommunityId = CommunityId([1; 16]);
    const D: CommunityId = CommunityId([2; 16]);

    #[test]
    fn clips_put_get_bad_delete() {
        let s = ClipStore::memory();
        let a = AssetId([3; 16]);
        let b = AssetId([4; 16]);
        assert!(s.get(a).is_none());
        s.put(C, a, Arc::from(vec![1i16, -2, 3])).unwrap();
        assert_eq!(&s.get(a).unwrap()[..], &[1, -2, 3]);
        // Read back from disk once memory let it go.
        s.keep_in_memory(None);
        assert_eq!(&s.get(a).unwrap()[..], &[1, -2, 3]);
        s.mark_bad(C, b).unwrap();
        assert!(s.is_bad(b) && !s.is_bad(a));
        assert!(s.get(b).is_none());
        let (cached, bad) = s.status(C);
        assert!(cached.contains(&a) && bad.contains(&b));
        s.delete(a).unwrap();
        assert!(s.get(a).is_none());
        s.put(D, a, Arc::from(vec![7i16])).unwrap();
        let mut dropped = s.delete_community(C).unwrap();
        dropped.sort();
        assert_eq!(dropped, vec![b]);
        assert!(!s.is_bad(b));
        assert_eq!(&s.get(a).unwrap()[..], &[7]);
    }
}
