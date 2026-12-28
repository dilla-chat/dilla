//! What a start without a connection shows: the instance's document and the lists of servers, channels, members and direct
//! messages as the instance last answered them, raw, in a table of the encrypted store on a connection of its own.

use std::sync::{Mutex, PoisonError};

use rusqlite::{Connection, OptionalExtension, params};

pub(crate) struct Kept(Mutex<Connection>);

impl Kept {
    pub(crate) fn open(conn: Connection) -> Result<Self, rusqlite::Error> {
        conn.execute_batch("CREATE TABLE IF NOT EXISTS kept_answers (k TEXT PRIMARY KEY, v BLOB NOT NULL)")?;
        Ok(Self(Mutex::new(conn)))
    }

    /// A write that fails keeps the older answer: the next one tries again.
    pub(crate) fn put(&self, k: &str, v: &[u8]) {
        let conn = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = conn.execute(
            "INSERT INTO kept_answers (k,v) VALUES (?1,?2) ON CONFLICT (k) DO UPDATE SET v=?2 WHERE v<>?2",
            params![k, v],
        );
    }

    pub(crate) fn get(&self, k: &str) -> Option<Vec<u8>> {
        let conn = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        conn.query_row("SELECT v FROM kept_answers WHERE k=?1", [k], |r| r.get(0))
            .optional()
            .ok()
            .flatten()
    }
}
