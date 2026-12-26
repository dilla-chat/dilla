//! The full-text index filled anew after a deletion.
//!
//! With `secure-delete` FTS5 takes a deleted row's words out of its pages at once, but not every one: a page's key can
//! keep its first word, a word that an older version marked as deleted keeps the mark, and in a large index a word can
//! lose track of its own entries. No command of FTS5 ends all of these. The index holds nothing that `app_search_rows`
//! does not, so it is filled anew instead: a second one in small steps, which then takes the place of the first.
//!
//! Whatever deletes a row or changes its text owes a refill, by a trigger, so an older version of the client does too.
//! While the second index fills, triggers keep the part that is filled in step with the rows; a search reads the first.
//! Every step is a transaction, so the app may end between any two.
//!
//! The store's log keeps the pages as they were, with the message itself, so it is emptied when a refill ends. SQLite may
//! also leave bytes of a deleted row in the unused space of its own pages, which `secure_delete` does not always overwrite
//! and no refill reaches; only `VACUUM` ends that.

use super::schema::{meta_del, meta_get, meta_has, meta_put};
use super::{ClientCore, ClientError};
use crate::mls::{StorageError, empty_log};
use rusqlite::{OptionalExtension, params};
use std::time::{Duration, Instant};

/// `app_meta`: whether the index may hold words of deleted rows. Without the key nobody looked: it is a store of an older
/// version.
const OWED: &str = "search_owed";
const NO: &[u8] = &[0];
/// `app_meta`, while it is there: a refill ended, and the log was not emptied since.
const LOG: &str = "search_log_owed";

const OWED_TRIGGERS: &str = "
CREATE TRIGGER IF NOT EXISTS app_search_rows_owed_delete AFTER DELETE ON app_search_rows
WHEN (SELECT v FROM app_meta WHERE k='search_owed') IS NOT x'01' BEGIN
  INSERT INTO app_meta(k,v) VALUES('search_owed',x'01') ON CONFLICT(k) DO UPDATE SET v=excluded.v;
END;
CREATE TRIGGER IF NOT EXISTS app_search_rows_owed_update AFTER UPDATE OF body ON app_search_rows
WHEN old.body<>new.body AND (SELECT v FROM app_meta WHERE k='search_owed') IS NOT x'01' BEGIN
  INSERT INTO app_meta(k,v) VALUES('search_owed',x'01') ON CONFLICT(k) DO UPDATE SET v=excluded.v;
END;
";

/// The second index, and in `app_search_refill` the last row it was filled with: the rows up to that one are in it, and the
/// triggers keep them so. It merges nothing by itself, since a merge can take long.
const START: &str = "
DROP TABLE IF EXISTS app_search_next;
CREATE VIRTUAL TABLE app_search_next USING fts5(body, content='', tokenize='unicode61 remove_diacritics 2');
INSERT INTO app_search_next(app_search_next,rank) VALUES('secure-delete',1),('automerge',0),('crisismerge',1999);
CREATE TABLE app_search_refill(place INTEGER NOT NULL, merging INTEGER NOT NULL);
INSERT INTO app_search_refill VALUES(0,0);
CREATE TRIGGER app_search_next_insert AFTER INSERT ON app_search_rows
WHEN new.rowid<=(SELECT place FROM app_search_refill) BEGIN
  INSERT INTO app_search_next(rowid,body) VALUES(new.rowid,new.body);
END;
CREATE TRIGGER app_search_next_delete AFTER DELETE ON app_search_rows
WHEN old.rowid<=(SELECT place FROM app_search_refill) BEGIN
  INSERT INTO app_search_next(app_search_next,rowid,body) VALUES('delete',old.rowid,old.body);
END;
CREATE TRIGGER app_search_next_update AFTER UPDATE OF body ON app_search_rows
WHEN old.rowid<=(SELECT place FROM app_search_refill) BEGIN
  INSERT INTO app_search_next(app_search_next,rowid,body) VALUES('delete',old.rowid,old.body);
  INSERT INTO app_search_next(rowid,body) VALUES(new.rowid,new.body);
END;
";

/// The second index takes the name of the first, with FTS5's own settings for merges. A trigger that names a table which is
/// not there would keep SQLite from renaming one, so the triggers go first; `schema::APP_FTS5` makes the first ones again.
/// The one step without a bound, since it deletes the old index whole: about 0.1 to 0.2 s after 100,000 messages.
const SWITCH: &str = "
DROP TRIGGER app_search_next_insert;
DROP TRIGGER app_search_next_delete;
DROP TRIGGER app_search_next_update;
DROP TABLE app_search_refill;
DROP TRIGGER IF EXISTS app_search_rows_insert;
DROP TRIGGER IF EXISTS app_search_rows_delete;
DROP TRIGGER IF EXISTS app_search_rows_update;
DROP TABLE app_search;
INSERT INTO app_search_next(app_search_next,rank) VALUES('automerge',4),('crisismerge',16);
ALTER TABLE app_search_next RENAME TO app_search;
";

/// How much one step does.
#[derive(Clone, Copy)]
struct Step {
    /// The rows it reads at most, and for how long at most. Writing them out takes about as long again.
    rows: usize,
    time: Duration,
    /// The pages a merge writes, about.
    pages: i64,
    /// An index of this many rows and characters at most is filled in one step, where it is.
    small: (i64, i64),
}

const STEP: Step = Step {
    rows: 2_500,
    time: Duration::from_millis(12),
    pages: 64,
    small: (1_000, 200_000),
};

/// Whether this SQLite has the full-text index.
pub(super) fn has_index(c: &rusqlite::Connection) -> Result<bool, StorageError> {
    Ok(meta_get(c, "search_fts5")?.as_deref() == Some(&[1]))
}

/// At open: deletions leave the index as far as FTS5 does it, and owe a refill for the rest. `filled`: it was just filled.
pub(super) fn prepare(c: &rusqlite::Connection, filled: bool) -> Result<(), StorageError> {
    if !has_index(c)? {
        return Ok(());
    }
    let on: Option<i64> = c
        .query_row(
            "SELECT v FROM app_search_config WHERE k='secure-delete'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if on != Some(1) {
        deletes_securely(c, true)?;
    }
    c.execute_batch(OWED_TRIGGERS)?;
    if filled {
        meta_put(c, OWED, NO)?;
    }
    Ok(())
}

/// Whether the index takes each deleted row's words out of its pages (`secure-delete`). [`prepare`] turns that on for
/// every store. It costs much for each row (a minute for 100,000 of them, not 6 s), so whoever deletes every row and then
/// empties the index whole turns it off for that, in one transaction with both, and on again at its end.
pub(super) fn deletes_securely(c: &rusqlite::Connection, on: bool) -> Result<(), StorageError> {
    if has_index(c)? {
        c.execute(
            "INSERT INTO app_search(app_search,rank) VALUES('secure-delete',?1)",
            [on],
        )?;
    }
    Ok(())
}

impl ClientCore {
    /// One step of filling the search index anew, when a deletion or a changed text owes it. Call it again, with a pause,
    /// while it answers `true`; the next open goes on where the last one stopped. `false`: nothing is owed, or the new
    /// index was just put in place and the log emptied. What is deleted meanwhile may owe the next refill, which begins
    /// only when the log of the last one is empty: while something else reads the store, the log only grows.
    ///
    /// A refill of a large store writes the whole index, so the caller chooses when to begin one.
    pub fn refill_search_step(&mut self) -> Result<bool, ClientError> {
        if self.read(|c| meta_has(c, LOG))? && !self.empty_search_log()? {
            return Ok(true);
        }
        if !self.read(|c| Ok(has_index(c)? && (is_owed(c)? || under_way(c)?)))? {
            return Ok(false);
        }
        let more = self.write(|_, u| {
            Ok(u.with_conn(|c| {
                let more = step(c, STEP)?;
                if !more {
                    meta_put(c, LOG, &[1])?;
                }
                Ok(more)
            })?)
        })?;
        Ok(more || !self.empty_search_log()?)
    }

    /// Whether the log that a refill owes to empty is empty now.
    fn empty_search_log(&mut self) -> Result<bool, ClientError> {
        let empty = self.provider.storage().read(empty_log)?;
        if empty {
            self.write(|_, u| Ok(u.with_conn(|c| meta_del(c, LOG))?))?;
        }
        Ok(empty)
    }
}

fn is_owed(c: &rusqlite::Connection) -> Result<bool, StorageError> {
    Ok(meta_get(c, OWED)?.as_deref() != Some(NO))
}

fn under_way(c: &rusqlite::Connection) -> Result<bool, StorageError> {
    Ok(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='app_search_refill')",
        [],
        |r| r.get(0),
    )?)
}

fn step(c: &rusqlite::Connection, by: Step) -> Result<bool, StorageError> {
    if !under_way(c)? {
        // From here on a deletion owes the next refill.
        meta_put(c, OWED, NO)?;
        let (rows, text): (i64, i64) = c.query_row(
            "SELECT count(*),COALESCE(sum(length(body)),0) FROM (SELECT body FROM app_search_rows LIMIT ?1)",
            [by.small.0 + 1],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if rows <= by.small.0 && text <= by.small.1 {
            c.execute_batch(
                "INSERT INTO app_search(app_search) VALUES('delete-all');
                 INSERT INTO app_search(rowid,body) SELECT rowid,body FROM app_search_rows;",
            )?;
            return Ok(false);
        }
        c.execute_batch(START)?;
    }
    let (place, merging): (i64, bool) =
        c.query_row("SELECT place,merging FROM app_search_refill", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
    if place < i64::MAX {
        let place = fill(c, place, by)?.unwrap_or(i64::MAX);
        c.execute("UPDATE app_search_refill SET place=?1", [place])?;
        return Ok(true);
    }
    // The parts that the steps wrote become one. A negative number puts them all in one merge, which a positive one goes on
    // with; the insert itself counts as one change.
    let before = c.total_changes();
    c.execute(
        "INSERT INTO app_search_next(app_search_next,rank) VALUES('merge',?1)",
        [if merging { by.pages } else { -by.pages }],
    )?;
    if c.total_changes() - before >= 2 {
        c.execute("UPDATE app_search_refill SET merging=1", [])?;
        return Ok(true);
    }
    c.execute_batch(SWITCH)?;
    c.execute_batch(super::schema::APP_FTS5)?;
    Ok(false)
}

/// Fills the second index with the rows after `place`. Answers the last one it read, `None` when it was the last there is.
fn fill(c: &rusqlite::Connection, place: i64, by: Step) -> Result<Option<i64>, StorageError> {
    let since = Instant::now();
    let mut read =
        c.prepare_cached("SELECT rowid,body FROM app_search_rows WHERE rowid>?1 ORDER BY rowid")?;
    let mut write = c.prepare_cached("INSERT INTO app_search_next(rowid,body) VALUES(?1,?2)")?;
    let mut rows = read.query([place])?;
    let mut done = 0;
    while let Some(row) = rows.next()? {
        let place: i64 = row.get(0)?;
        let body: String = row.get(1)?;
        write.execute(params![place, body])?;
        done += 1;
        if done >= by.rows || since.elapsed() >= by.time {
            return Ok(Some(place));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::{Duration, Step, is_owed, step, under_way};
    use rusqlite::{Connection, OptionalExtension, params};
    use std::collections::BTreeMap;

    const TINY: Step = Step {
        rows: 7,
        time: Duration::from_secs(1),
        pages: 1,
        small: (0, 0),
    };

    fn count(db: &Connection, sql: &str) -> i64 {
        db.query_row(sql, [], |r| r.get(0)).expect(sql)
    }

    /// The names and definitions of everything that belongs to the index.
    fn definitions(db: &Connection) -> BTreeMap<String, String> {
        db.prepare("SELECT name,COALESCE(sql,'') FROM sqlite_master WHERE name LIKE 'app_search%'")
            .unwrap()
            .query_map([], |r| {
                Ok((r.get(0)?, r.get::<_, String>(1)?.replace(['"', '\''], "")))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    /// Rows come, change and go between any two steps, and now and then the app ends within one, which undoes it. Both
    /// indexes stay sound; the one in use never has what is gone, and after the last step neither the new one nor its
    /// pages do.
    #[test]
    fn the_steps_and_the_changes_between_them_end_in_a_sound_index() {
        for seed in 1..=12_u64 {
            let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
            let mut random = |n: u64| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 20) % n
            };
            let db = Connection::open_in_memory().unwrap();
            super::super::schema::migrate_conn(&db).unwrap();
            let fresh = definitions(&db);
            let mut live: BTreeMap<i64, String> = BTreeMap::new();
            let mut gone: Vec<String> = Vec::new();
            let mut n = 0;
            let mut change = |live: &mut BTreeMap<i64, String>, gone: &mut Vec<String>, kind| {
                n += 1;
                let word = format!("w{:03}x{n:05}", n * 7919 % 1000);
                let at = live
                    .keys()
                    .nth(random(live.len().max(1) as u64) as usize)
                    .copied();
                match (kind, at) {
                    (0, _) | (_, None) => {
                        db.execute(
                            "INSERT INTO app_search_rows(group_id,seq,user_id,device_id,body,terms) VALUES(zeroblob(16),?1,zeroblob(16),zeroblob(16),'comet '||?2,?2)",
                            params![n, word],
                        )
                        .unwrap();
                        live.insert(n, word);
                    }
                    (1, Some(at)) => {
                        db.execute(
                            "UPDATE app_search_rows SET body='comet '||?2,terms=?2 WHERE seq=?1",
                            params![at, word],
                        )
                        .unwrap();
                        gone.extend(live.insert(at, word));
                    }
                    (_, Some(at)) => {
                        db.execute("DELETE FROM app_search_rows WHERE seq=?1", [at])
                            .unwrap();
                        gone.extend(live.remove(&at));
                    }
                }
            };
            for _ in 0..150 {
                change(&mut live, &mut gone, 0);
            }
            for _ in 0..10 {
                change(&mut live, &mut gone, 2);
            }
            assert!(is_owed(&db).unwrap());
            let mut steps = 0;
            loop {
                if steps % 3 == 1 {
                    db.execute_batch("BEGIN").unwrap();
                    step(&db, TINY).unwrap();
                    db.execute_batch("ROLLBACK").unwrap();
                }
                db.execute_batch("BEGIN").unwrap();
                let more = step(&db, TINY).unwrap();
                db.execute_batch(
                    "COMMIT; INSERT INTO app_search(app_search) VALUES('integrity-check')",
                )
                .unwrap();
                if !more {
                    break;
                }
                db.execute_batch(
                    "INSERT INTO app_search_next(app_search_next) VALUES('integrity-check')",
                )
                .unwrap();
                steps += 1;
                assert!(steps < 500, "seed {seed}: it ends");
                for kind in 0..3 {
                    change(&mut live, &mut gone, kind);
                }
                // The last row that was filled in goes too.
                let last: Option<i64> = db
                    .query_row(
                        "SELECT seq FROM app_search_rows WHERE rowid=(SELECT place FROM app_search_refill)",
                        [],
                        |r| r.get(0),
                    )
                    .optional()
                    .unwrap();
                if let Some(last) = last {
                    db.execute("DELETE FROM app_search_rows WHERE seq=?1", [last])
                        .unwrap();
                    gone.extend(live.remove(&last));
                }
                let found = |word: &String| {
                    let sql = "SELECT count(*) FROM app_search WHERE app_search MATCH ?1";
                    db.query_row(sql, [word], |r| r.get::<_, i64>(0)).unwrap()
                };
                assert!(gone.iter().all(|word| found(word) == 0), "seed {seed}");
                assert!(live.values().all(|word| found(word) == 1), "seed {seed}");
            }
            assert!(steps > 20, "{steps} steps");
            assert!(!under_way(&db).unwrap());
            assert_eq!(definitions(&db), fresh, "seed {seed}");
            let merges = "SELECT group_concat(v) FROM (SELECT v FROM app_search_config WHERE k IN ('automerge','crisismerge') ORDER BY k)";
            let merges: String = db.query_row(merges, [], |r| r.get(0)).unwrap();
            assert_eq!(merges, "4,16", "FTS5's own settings");
            db.execute_batch(
                "CREATE VIRTUAL TABLE temp.v USING fts5vocab('main','app_search','row')",
            )
            .unwrap();
            assert_eq!(
                count(&db, "SELECT count(*) FROM temp.v"),
                live.len() as i64 + 1
            );
            assert_eq!(
                count(&db, "SELECT cnt FROM temp.v WHERE term='comet'"),
                live.len() as i64
            );
            // What went meanwhile owes the next one, after which no page has it.
            assert!(is_owed(&db).unwrap());
            while step(&db, TINY).unwrap() {}
            assert!(!is_owed(&db).unwrap());
            for word in &gone {
                let sql = "SELECT (SELECT count(*) FROM app_search_data WHERE instr(block,CAST(?1 AS BLOB))) \
                    +(SELECT count(*) FROM app_search_idx WHERE instr(term,CAST(?1 AS BLOB)))";
                // The index leaves out what a word has in common with the word before.
                let pages: i64 = db.query_row(sql, [&word[5..]], |r| r.get(0)).unwrap();
                assert_eq!(pages, 0, "seed {seed}: {word}");
            }
        }
    }

    /// The last row there is was just filled in and goes, and a new one gets its rowid.
    #[test]
    fn a_row_that_takes_the_place_of_the_last_one_is_in_the_new_index() {
        let db = Connection::open_in_memory().unwrap();
        super::super::schema::migrate_conn(&db).unwrap();
        let add = |seq: i64, word: &str| {
            db.execute(
                "INSERT INTO app_search_rows(group_id,seq,user_id,device_id,body,terms) VALUES(zeroblob(16),?1,zeroblob(16),zeroblob(16),?2,?2)",
                params![seq, word],
            )
            .unwrap();
            db.last_insert_rowid()
        };
        for seq in 0..TINY.rows as i64 {
            add(seq, "comet");
        }
        db.execute_batch("UPDATE app_search_rows SET body='zebra' WHERE seq=0")
            .unwrap();
        assert!(step(&db, TINY).unwrap());
        let place = count(&db, "SELECT place FROM app_search_refill");
        db.execute("DELETE FROM app_search_rows WHERE rowid=?1", [place])
            .unwrap();
        assert_eq!(add(100, "lantern"), place);
        while step(&db, TINY).unwrap() {}
        let sql = "SELECT count(*) FROM app_search WHERE app_search MATCH 'lantern'";
        assert_eq!(count(&db, sql), 1);
    }
}
