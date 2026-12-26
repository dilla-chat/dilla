use crate::store::{Store, cbor_shape};
use dilla_core::cbor::{Decoder, Encoder, decode_strict};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use zeroize::Zeroizing;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StateError {
    Invalid,
    Conflict,
    Internal,
}

type StateRow = (Vec<u8>, i64, Option<Zeroizing<Vec<u8>>>);

pub(crate) fn get(store: &Store, payload: &[u8]) -> Result<Vec<u8>, StateError> {
    enum Query {
        One(i64, Vec<u8>),
        Scan(i64, Option<Vec<u8>>, u64),
    }
    let query = decode_strict(payload, |d| {
        let n = d.array_len()?;
        let sub = d.uint()?;
        match (sub, n) {
            (0, 3) => Ok(Query::One(read_area(d)?, read_key(d)?)),
            (1, 4) => {
                let a = read_area(d)?;
                let after = d.opt_bytes()?.map(ToOwned::to_owned);
                if after
                    .as_ref()
                    .is_some_and(|k| k.is_empty() || k.len() > 128)
                {
                    return Err(cbor_shape());
                }
                let limit = d.uint()?;
                if !(1..=100).contains(&limit) {
                    return Err(cbor_shape());
                }
                Ok(Query::Scan(a, after, limit))
            }
            _ => Err(cbor_shape()),
        }
    })
    .map_err(|_| StateError::Invalid)?;
    let conn = store.conn.lock().map_err(|_| StateError::Internal)?;
    match query {
        Query::One(area, key) => {
            let row: Option<(i64, Option<Vec<u8>>)> = conn
                .query_row(
                    "SELECT revision,value FROM bot_state WHERE area=?1 AND key=?2",
                    params![area, key],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .map_err(|_| StateError::Internal)?;
            let (rev, value) = row.unwrap_or((0, None));
            let value = value.map(Zeroizing::new);
            let mut e = Encoder::new();
            e.array(2)
                .uint(u64::try_from(rev).map_err(|_| StateError::Internal)?)
                .opt_bytes(value.as_ref().map(|v| v.as_slice()));
            Ok(e.into_vec())
        }
        Query::Scan(area, after, limit) => {
            let mut stmt=conn.prepare("SELECT key,revision,value FROM bot_state WHERE area=?1 AND (?2 IS NULL OR key>?2) ORDER BY key LIMIT ?3").map_err(|_|StateError::Internal)?;
            let result = stmt
                .query_map(
                    params![area, after, i64::try_from(limit).unwrap_or(100)],
                    |r| {
                        Ok((
                            r.get::<_, Vec<u8>>(0)?,
                            r.get::<_, i64>(1)?,
                            r.get::<_, Option<Vec<u8>>>(2)?.map(Zeroizing::new),
                        ))
                    },
                )
                .map_err(|_| StateError::Internal)?;
            let mut rows = Vec::new();
            for row in result {
                rows.push(row.map_err(|_| StateError::Internal)?)
            }
            let mut accepted: Vec<StateRow> = Vec::new();
            let mut next = None;
            for row in rows {
                let mut candidate = Encoder::new();
                candidate.array(2).array(accepted.len() + 1);
                for (k, r, v) in &accepted {
                    candidate
                        .array(3)
                        .bytes(k)
                        .uint(u64::try_from(*r).map_err(|_| StateError::Internal)?)
                        .opt_bytes(v.as_ref().map(|v| v.as_slice()));
                }
                candidate
                    .array(3)
                    .bytes(&row.0)
                    .uint(u64::try_from(row.1).map_err(|_| StateError::Internal)?)
                    .opt_bytes(row.2.as_ref().map(|v| v.as_slice()))
                    .opt_bytes(Some(&row.0));
                let candidate = Zeroizing::new(candidate.into_vec());
                if candidate.len() > dilla_core::bot::HELPER_PAYLOAD_MAX {
                    if accepted.is_empty() {
                        return Err(StateError::Internal);
                    }
                    break;
                }
                next = Some(row.0.clone());
                accepted.push(row);
            }
            let mut e = Encoder::new();
            e.array(2).array(accepted.len());
            for (k, r, v) in accepted {
                e.array(3)
                    .bytes(&k)
                    .uint(u64::try_from(r).map_err(|_| StateError::Internal)?)
                    .opt_bytes(v.as_ref().map(|v| v.as_slice()));
            }
            e.opt_bytes(next.as_deref());
            Ok(e.into_vec())
        }
    }
}

/// One change as a transaction carries it. A receipt keeps the digest of the array of them.
fn encode_change(e: &mut Encoder, area: i64, key: &[u8], expected: u64, value: Option<&[u8]>) {
    e.array(4)
        .uint(area as u64)
        .bytes(key)
        .uint(expected)
        .opt_bytes(value);
}

pub(crate) fn transaction(store: &mut Store, payload: &[u8]) -> Result<Vec<u8>, StateError> {
    let mut conn = store.conn.lock().map_err(|_| StateError::Internal)?;
    transact(&mut conn, payload)
}

fn transact(conn: &mut Connection, payload: &[u8]) -> Result<Vec<u8>, StateError> {
    let (id, changes_bytes, changes) = decode_strict(payload, |d| {
        d.array(2)?;
        let id = d.bytes_exact::<16>()?;
        if id == [0; 16] {
            return Err(cbor_shape());
        }
        let n = d.array_len()?;
        if !(1..=64).contains(&n) {
            return Err(cbor_shape());
        }
        let mut out = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        let mut encoded = Encoder::new();
        encoded.array(n);
        for _ in 0..n {
            d.array(4)?;
            let a = read_area(d)?;
            let k = read_key(d)?;
            let expected = d.uint()?;
            let value = d.opt_bytes()?.map(|v| Zeroizing::new(v.to_vec()));
            if let Some(v) = &value {
                validate_value(v).map_err(|_| cbor_shape())?
            }
            if !seen.insert((a, k.clone())) {
                return Err(cbor_shape());
            }
            encode_change(
                &mut encoded,
                a,
                &k,
                expected,
                value.as_ref().map(|v| v.as_slice()),
            );
            out.push((a, k, expected, value));
        }
        Ok((id, Zeroizing::new(encoded.into_vec()), out))
    })
    .map_err(|_| StateError::Invalid)?;
    let digest = Sha256::digest(&changes_bytes[..]);
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| StateError::Internal)?;
    let receipt: Option<(Vec<u8>, Vec<u8>)> = tx
        .query_row(
            "SELECT digest,result FROM bot_state_receipts WHERE id=?1",
            [id.as_slice()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(|_| StateError::Internal)?;
    if let Some((old, result)) = receipt {
        if old.as_slice() != digest.as_slice() {
            return Err(StateError::Conflict);
        }
        return Ok(result);
    }
    let mut revisions = Vec::new();
    for (area, key, expected, value) in changes {
        let current: Option<i64> = tx
            .query_row(
                "SELECT revision FROM bot_state WHERE area=?1 AND key=?2",
                params![area, key],
                |r| r.get(0),
            )
            .optional()
            .map_err(|_| StateError::Internal)?;
        let old = current.unwrap_or(0);
        if u64::try_from(old).ok() != Some(expected) {
            return Err(StateError::Conflict);
        }
        let next = old.checked_add(1).ok_or(StateError::Conflict)?;
        tx.execute("INSERT INTO bot_state(area,key,revision,value) VALUES(?1,?2,?3,?4) ON CONFLICT(area,key) DO UPDATE SET revision=excluded.revision,value=excluded.value",params![area,key,next,value.as_ref().map(|v|v.as_slice())]).map_err(|_|StateError::Internal)?;
        revisions.push(u64::try_from(next).map_err(|_| StateError::Internal)?);
    }
    let mut e = Encoder::new();
    e.array(revisions.len());
    for r in revisions {
        e.uint(r);
    }
    let result = e.into_vec();
    tx.execute(
        "INSERT INTO bot_state_receipts(id,digest,result) VALUES(?1,?2,?3)",
        params![id.as_slice(), digest.as_slice(), result],
    )
    .map_err(|_| StateError::Internal)?;
    tx.commit().map_err(|_| StateError::Internal)?;
    Ok(result)
}

/// The `bot_helper_meta` key that marks the v1 cleanup done.
const CLEANUP_V1_MARKER: &str = "bot_v2_cleanup_v1";

/// The v1 interaction-group state the Go Bot kept: (area, key prefix). Registrations and their queue (area 6), the
/// private response outbox (area 3) and the member-registration catch-up (area 9).
const V1_INTERACTION_STATE: [(i64, &[u8]); 3] = [
    (6, b"dilla.bot.interaction-registration."),
    (3, b"dilla.bot.interaction-response.v1/"),
    (9, b"dilla.bot.member-registration-catchup.v1"),
];

/// The AutoModeration state the Go Bot kept in area 8: its config and its pending decisions.
const V1_AUTOMOD_STATE: [(i64, &[u8]); 2] = [
    (8, b"dilla.bot.moderation.v1/"),
    (8, b"dilla.bot.automod-state.v1/"),
];

/// Bot v2 Task 23: deletes the v1 interaction-group state and the AutoModeration config and pending state, once (a
/// marker in `bot_helper_meta`). `groups` is how many kind-3 groups the core removed when it opened this store. It
/// answers the log lines to print; a second run answers none.
pub(crate) fn cleanup_v1(store: &mut Store, groups: u64) -> Result<Vec<String>, StateError> {
    let mut conn = store.conn.lock().map_err(|_| StateError::Internal)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| StateError::Internal)?;
    let done: Option<i64> = tx
        .query_row(
            "SELECT 1 FROM bot_helper_meta WHERE k=?1",
            [CLEANUP_V1_MARKER],
            |r| r.get(0),
        )
        .optional()
        .map_err(|_| StateError::Internal)?;
    if done.is_some() {
        return Ok(Vec::new());
    }
    let delete = |area: i64, prefix: &[u8]| -> Result<usize, StateError> {
        tx.execute(
            "DELETE FROM bot_state WHERE area=?1 AND substr(key,1,?2)=?3",
            params![
                area,
                i64::try_from(prefix.len()).map_err(|_| StateError::Internal)?,
                prefix
            ],
        )
        .map_err(|_| StateError::Internal)
    };
    for (area, prefix) in V1_INTERACTION_STATE {
        delete(area, prefix)?;
    }
    let mut config_rows = 0;
    for (area, prefix) in V1_AUTOMOD_STATE {
        config_rows += delete(area, prefix)?;
    }
    tx.execute_batch("DROP TABLE IF EXISTS bot_checkpoint_receipts;")
        .map_err(|_| StateError::Internal)?;
    tx.execute(
        "INSERT INTO bot_helper_meta(k,v) VALUES(?1,x'01')",
        [CLEANUP_V1_MARKER],
    )
    .map_err(|_| StateError::Internal)?;
    tx.commit().map_err(|_| StateError::Internal)?;
    let mut lines = vec![format!(
        "bot v2 cleanup: removed interaction groups n={groups}"
    )];
    if config_rows > 0 {
        lines.push("bot v2 cleanup: removed automod config".to_string());
    }
    Ok(lines)
}

/// Where an earlier Bot stored the words of a removed message: (area, key prefix, element). The evidence of a removal
/// or a warning under its two kinds of key, and the automatic cases.
const STORED_EXCERPTS: [(i64, &[u8], usize); 3] = [
    (9, b"ev2-", 10),
    (9, b"dilla.bot.moderation.evidence.v1/", 10),
    (4, b"mc1-", 13),
];

/// The helper's part of the clearing of old text at the open (`ClientCore::open_with_room`): whether a row still holds
/// the words of a removed message, and with `clear` takes them out of every row, in the caller's transaction.
///
/// Each blanked row counts as a change of its own. The receipt of the change that stored the old value goes with it,
/// because its digest would confirm a guessed message, and it can only be found from that value. No retry needs it: the
/// Bot reads such a row before it writes it.
pub(crate) fn stored_excerpts(conn: &Connection, clear: bool) -> rusqlite::Result<bool> {
    let mut blanked: Vec<(i64, Vec<u8>, Vec<u8>)> = Vec::new();
    let mut digests = HashSet::new();
    for (area, prefix, element) in STORED_EXCERPTS {
        let mut stmt = conn.prepare(
            "SELECT key,revision,value FROM bot_state \
             WHERE area=?1 AND substr(key,1,?2)=?3 AND typeof(value)='blob'",
        )?;
        let mut rows = stmt.query(params![area, prefix.len() as i64, prefix])?;
        while let Some(row) = rows.next()? {
            let value = row.get_ref(2)?.as_blob()?;
            let Some(empty) = without_text(value, element) else {
                continue;
            };
            if !clear {
                return Ok(true);
            }
            let key: Vec<u8> = row.get(0)?;
            let before = u64::try_from(row.get::<_, i64>(1)? - 1).unwrap_or(0);
            let mut change = Encoder::new();
            change.array(1);
            encode_change(&mut change, area, &key, before, Some(value));
            digests.insert(Sha256::digest(&Zeroizing::new(change.into_vec())[..]).to_vec());
            blanked.push((area, key, empty));
        }
    }
    if blanked.is_empty() {
        return Ok(false);
    }
    for (area, key, value) in blanked {
        conn.execute(
            "UPDATE bot_state SET revision=revision+1,value=?3 WHERE area=?1 AND key=?2",
            params![area, key, value],
        )?;
    }
    // One walk over the receipts, which have no index on the digest.
    let mut stmt = conn.prepare("SELECT id,digest FROM bot_state_receipts")?;
    let mut rows = stmt.query([])?;
    let mut receipts: Vec<Vec<u8>> = Vec::new();
    while let Some(row) = rows.next()? {
        if digests.contains(row.get_ref(1)?.as_blob()?) {
            receipts.push(row.get(0)?);
        }
    }
    for id in receipts {
        conn.execute("DELETE FROM bot_state_receipts WHERE id=?1", [id])?;
    }
    Ok(true)
}

/// `value`, a CBOR array, with the text at `element` empty and every other byte as it was. `None` when that element
/// is empty already, or is no text: such a row holds no excerpt, and a broken one does not stop the others.
fn without_text(value: &[u8], element: usize) -> Option<Vec<u8>> {
    let mut d = Decoder::new(value);
    if d.array_len().ok()? <= element {
        return None;
    }
    for _ in 0..element {
        d.skip().ok()?;
    }
    let start = d.position();
    if d.text().ok()?.is_empty() {
        return None;
    }
    let mut e = Encoder::new();
    e.raw(&value[..start]).text("").raw(&value[d.position()..]);
    Some(e.into_vec())
}

fn read_area(d: &mut Decoder<'_>) -> Result<i64, dilla_core::cbor::CborError> {
    let a = d.uint()?;
    // Area 10 is the voice moderation cases (batch 4).
    if a > 10 {
        return Err(cbor_shape());
    }
    Ok(a as i64)
}
fn read_key(d: &mut Decoder<'_>) -> Result<Vec<u8>, dilla_core::cbor::CborError> {
    let k = d.bytes()?.to_vec();
    if k.is_empty() || k.len() > 128 {
        return Err(cbor_shape());
    }
    Ok(k)
}
fn validate_value(v: &[u8]) -> Result<(), StateError> {
    if v.len() > 262144 || v.first().is_none_or(|b| b >> 5 != 4) {
        return Err(StateError::Invalid);
    }
    decode_strict(v, |d| {
        d.skip()?;
        Ok(())
    })
    .map_err(|_| StateError::Invalid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Store, StoreError};
    use dilla_core::{client::ClientCore, mls::ConnHandle};
    use std::{
        fs,
        os::unix::fs::PermissionsExt,
        path::{Path, PathBuf},
        sync::atomic::{AtomicU64, Ordering},
    };

    static NEXT: AtomicU64 = AtomicU64::new(0);
    fn temp_dir() -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "dilla-bot-core-{}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&p).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o700)).unwrap();
        p
    }
    fn store(path: &Path, key: [u8; 32]) -> Store {
        Store::open(path, [1; 16], [2; 16], [3; 16], &key).unwrap()
    }
    fn change(k: &[u8], rev: u64, v: Option<&[u8]>) -> Vec<u8> {
        let mut e = Encoder::new();
        e.array(4).uint(0).bytes(k).uint(rev).opt_bytes(v);
        e.into_vec()
    }
    fn build_transaction(id: [u8; 16], changes: &[Vec<u8>]) -> Vec<u8> {
        let mut c = Encoder::new();
        c.array(changes.len());
        for x in changes {
            c.raw(x);
        }
        let mut e = Encoder::new();
        e.array(2).bytes(&id).raw(&c.into_vec());
        e.into_vec()
    }
    fn state_get(k: &[u8]) -> Vec<u8> {
        let mut e = Encoder::new();
        e.array(3).uint(0).uint(0).bytes(k);
        e.into_vec()
    }
    fn decoded_pair(bytes: &[u8]) -> (u64, Option<Vec<u8>>) {
        decode_strict(bytes, |d| {
            d.array(2)?;
            Ok((d.uint()?, d.opt_bytes()?.map(ToOwned::to_owned)))
        })
        .unwrap()
    }

    /// Bot v2 Task 23: the one-time cleanup deletes the v1 interaction-group state (registrations, their queue, the
    /// response outbox and the member-registration catch-up) and the AutoModeration config and pending state, logs
    /// two lines, and keeps every other row. A second run deletes and logs nothing.
    #[test]
    fn cleanup_removes_interaction_state_and_automod_once() {
        let path = temp_dir();
        let mut s = store(&path, [0x37; 32]);
        let put = |s: &mut Store, area: u64, key: &[u8]| {
            let mut c = Encoder::new();
            c.array(4)
                .uint(area)
                .bytes(key)
                .uint(0)
                .opt_bytes(Some(&[0x80]));
            let mut id = [0; 16];
            id[..key.len().min(16)].copy_from_slice(&key[key.len().saturating_sub(16)..]);
            id[0] ^= area as u8 + 1;
            transaction(s, &build_transaction(id, &[c.into_vec()])).unwrap();
        };
        let removed: [(u64, &[u8]); 6] = [
            (6, b"dilla.bot.interaction-registration.v1/group-a"),
            (6, b"dilla.bot.interaction-registration.queue.v1"),
            (3, b"dilla.bot.interaction-response.v1/event-b"),
            (9, b"dilla.bot.member-registration-catchup.v1"),
            (
                8,
                b"dilla.bot.moderation.v1/instance/community/installation",
            ),
            (8, b"dilla.bot.automod-state.v1/meta"),
        ];
        for (area, key) in removed {
            put(&mut s, area, key);
        }
        put(&mut s, 8, b"dilla.bot.welcome.config.v1");
        let lines = cleanup_v1(&mut s, 2).unwrap();
        assert_eq!(
            lines,
            vec![
                "bot v2 cleanup: removed interaction groups n=2".to_string(),
                "bot v2 cleanup: removed automod config".to_string(),
            ]
        );
        let rows = |s: &Store| -> Vec<(i64, Vec<u8>)> {
            let c = s.conn.lock().unwrap();
            let mut stmt = c
                .prepare("SELECT area,key FROM bot_state ORDER BY area,key")
                .unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        };
        assert_eq!(rows(&s), vec![(8, b"dilla.bot.welcome.config.v1".to_vec())]);
        assert!(
            cleanup_v1(&mut s, 0).unwrap().is_empty(),
            "the second run logs nothing"
        );
        drop(s);
        let mut s = store(&path, [0x37; 32]);
        assert!(
            cleanup_v1(&mut s, 0).unwrap().is_empty(),
            "nor after a reopen"
        );
        drop(s);
        let _ = fs::remove_dir_all(path);
    }

    /// The words of a removed message, as an earlier Bot stored them. Every row has its own.
    fn words(n: usize) -> String {
        format!("SECRETWORDS{n:05} {}", "greenhouse ".repeat(n * 7 % 40))
    }

    /// A row of `len` elements as an earlier Bot stored it: `text` at `element`, a reason before it, and numbers.
    fn row(len: usize, element: usize, text: &str) -> Vec<u8> {
        let mut e = Encoder::new();
        e.array(len);
        for i in 0..len {
            match i {
                i if i == element => e.text(text),
                9 => e.text("the reason"),
                i if i % 3 == 0 => e.bytes(&[i as u8; 16]),
                i => e.uint(1_700_000_000 + i as u64),
            };
        }
        e.into_vec()
    }

    /// The five shapes an earlier Bot stored: (area, key prefix, elements, the excerpt's element).
    const SHAPES: [(u64, &str, usize, usize); 5] = [
        (9, "ev2-", 20, 10),
        (9, "ev2-", 19, 10),
        (9, "dilla.bot.moderation.evidence.v1/", 13, 10),
        (4, "mc1-", 19, 13),
        (4, "mc1-", 18, 13),
    ];

    /// The change that stores `text` in row `n`: (area, key, value, the change).
    fn stored_change(n: usize, expected: u64, text: &str) -> (u64, Vec<u8>, Vec<u8>, Vec<u8>) {
        let (area, prefix, len, element) = SHAPES[n % SHAPES.len()];
        // The Bot's keys are hashes, so the rows of one page of the index are of any age.
        let hash: String = Sha256::digest(n.to_be_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let key = format!("{prefix}{hash}").into_bytes();
        let value = row(len, element, text);
        let mut change = Encoder::new();
        encode_change(&mut change, area as i64, &key, expected, Some(&value));
        (area, key, value, change.into_vec())
    }

    /// What the receipt of that change holds. Somebody with the store can compute it from a guess and the blanked row.
    fn receipt_of(n: usize, expected: u64, text: &str) -> Vec<u8> {
        let mut changes = Encoder::new();
        changes.array(1).raw(&stored_change(n, expected, text).3);
        Sha256::digest(changes.into_vec()).to_vec()
    }

    fn receipt_id(n: usize, round: u8) -> [u8; 16] {
        let mut id = [round; 16];
        id[..8].copy_from_slice(&(n as u64 + 1).to_be_bytes());
        id
    }

    /// Stores `text` in row `n` as an earlier Bot did: one transaction of one change.
    fn put_text(conn: &ConnHandle, n: usize, expected: u64, round: u8, text: &str) {
        let (_, _, _, change) = stored_change(n, expected, text);
        let id = receipt_id(n, round);
        transact(&mut conn.lock().unwrap(), &build_transaction(id, &[change])).unwrap();
    }

    fn stored(conn: &ConnHandle, n: usize) -> (i64, Vec<u8>) {
        let (area, key, _, _) = stored_change(n, 0, "");
        conn.lock()
            .unwrap()
            .query_row(
                "SELECT revision,value FROM bot_state WHERE area=?1 AND key=?2",
                params![area as i64, key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap()
    }

    fn count(conn: &ConnHandle, sql: &str) -> i64 {
        conn.lock()
            .unwrap()
            .query_row(sql, [], |r| r.get(0))
            .unwrap()
    }

    fn receipts(conn: &ConnHandle) -> i64 {
        count(conn, "SELECT count(*) FROM bot_state_receipts")
    }

    fn sql(conn: &ConnHandle, sql: &str) {
        conn.lock().unwrap().execute_batch(sql).unwrap();
    }

    /// A Bot's store with the helper's tables, but without encryption, so that a test can search its files.
    fn plain_store(dir: &Path) -> ConnHandle {
        let keyed = temp_dir();
        let schema: String = {
            let s = store(&keyed, [0x71; 32]);
            let c = s.conn.lock().unwrap();
            let mut stmt = c
                .prepare("SELECT sql || ';' FROM sqlite_schema WHERE sql IS NOT NULL")
                .unwrap();
            stmt.query_map([], |r| r.get::<_, String>(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        };
        let _ = fs::remove_dir_all(keyed);
        let conn = plain_open(dir);
        sql(&conn, &schema);
        let mut core = ClientCore::open(conn.clone()).unwrap();
        core.bot_bootstrap_begin(&[1; 16], &[2; 16], &[3; 16], &[0x77; 32])
            .unwrap();
        core.bot_bootstrap_complete(&[4; 16], "store-bot", 1_800_000_000)
            .unwrap();
        conn
    }

    fn plain_open(dir: &Path) -> ConnHandle {
        let conn = Connection::open(dir.join("state.db")).unwrap();
        conn.execute_batch(
            "PRAGMA secure_delete=ON; PRAGMA journal_mode=WAL; PRAGMA synchronous=OFF;",
        )
        .unwrap();
        conn.busy_timeout(std::time::Duration::ZERO).unwrap();
        ConnHandle::new(conn.into())
    }

    /// A start of the Bot on a disk with `free` bytes. Answers whether old text may be left.
    fn start(conn: &ConnHandle, free: u64) -> bool {
        ClientCore::open_with_room(conn.clone(), &|| free, &stored_excerpts)
            .expect("the Bot starts")
            .bot_stored_text_kept()
    }

    /// How often `what` is in the store's file and in its log.
    fn in_files(dir: &Path, what: &[&[u8]]) -> usize {
        ["state.db", "state.db-wal"]
            .iter()
            .filter_map(|name| fs::read(dir.join(name)).ok())
            .map(|bytes| {
                what.iter()
                    .map(|w| bytes.windows(w.len()).filter(|b| b == w).count())
                    .sum::<usize>()
            })
            .sum()
    }

    /// Pieces of the stored words. "greenhouse" finds one without its beginning.
    const WORDS: [&[u8]; 2] = [b"SECRETWORDS", b"greenhouse"];

    /// Every excerpt goes at one open, however many there are, with the receipt that would confirm a guess, and
    /// nothing else of a row changes. Rows that cannot be read stop nothing, and are nothing to clear at the next open.
    #[test]
    fn every_stored_excerpt_is_blanked_at_the_open() {
        let path = temp_dir();
        let conn = plain_store(&path);
        // 250 of each shape; every fifth of them short enough to guess.
        let text = |n: usize| {
            if n % 25 < 5 {
                "yes".to_owned()
            } else {
                words(n)
            }
        };
        for n in 0..1250 {
            put_text(&conn, n, 0, 1, &text(n));
        }
        let guess = receipt_of(0, 0, "yes");
        assert!(in_files(&path, &[&guess]) > 0, "a guess is confirmed");
        // Rows beside them that hold no excerpt or cannot be read. They sort before, between and after the others.
        for (area, key, value) in [
            (
                9,
                &b"sframe.mic.v1\0counter"[..],
                Some(row(20, 10, "a counter's own text")),
            ),
            (9, b"ev2-", Some(vec![0x94, 0x01, 0xff])),
            (9, b"ev2-8", Some(vec![0x81, 0x01])),
            (9, b"ev2-g", Some(row(20, 3, "text elsewhere"))),
            (4, b"mc1-", Some(vec![0xff])),
            (4, b"mc1-8", None),
        ] {
            conn.lock()
                .unwrap()
                .execute(
                    "INSERT INTO bot_state(area,key,revision,value) VALUES(?1,?2,7,?3)",
                    params![area, key, value],
                )
                .unwrap();
        }
        sql(
            &conn,
            "INSERT INTO bot_state(area,key,revision,value) VALUES(9,x'6576322d38ff',7,'no bytes')",
        );
        assert!(!start(&conn, u64::MAX));
        for n in 0..1250 {
            let (_, _, empty, _) = stored_change(n, 0, "");
            assert_eq!(stored(&conn, n), (2, empty), "row {n}");
        }
        assert_eq!(receipts(&conn), 0);
        assert_eq!(
            count(&conn, "SELECT count(*) FROM bot_state WHERE revision=7"),
            7
        );
        assert_eq!(in_files(&path, &WORDS), 0);
        for n in (0..1250).step_by(24) {
            assert_eq!(
                in_files(&path, &[&receipt_of(n, 0, &text(n))]),
                0,
                "row {n}"
            );
        }
        // Without any room a store that holds something to clear says that it kept it.
        assert!(!start(&conn, 0), "a second open found something to clear");
        let _ = fs::remove_dir_all(path);
    }

    /// Other receipts stay, so a retry of another change is still answered as before.
    #[test]
    fn blanking_keeps_the_receipts_of_other_changes() {
        let path = temp_dir();
        let conn = plain_store(&path);
        let other = build_transaction([8; 16], &[change(b"a", 0, Some(&[0x81, 0x01]))]);
        let answer = transact(&mut conn.lock().unwrap(), &other).unwrap();
        put_text(&conn, 0, 0, 1, &words(0));
        assert!(!start(&conn, u64::MAX));
        assert_eq!(receipts(&conn), 1);
        assert_eq!(transact(&mut conn.lock().unwrap(), &other).unwrap(), answer);
        let _ = fs::remove_dir_all(path);
    }

    /// An earlier Bot that is put back stores words again. The next open of this one blanks them too.
    #[test]
    fn excerpts_of_an_older_bot_that_came_back_are_blanked() {
        let path = temp_dir();
        let conn = plain_store(&path);
        for n in 0..250 {
            put_text(&conn, n, 0, 1, &words(n));
        }
        assert!(!start(&conn, u64::MAX));
        for n in 200..450 {
            // Some rows anew, and some over a blanked one.
            put_text(&conn, n, if n < 250 { 2 } else { 0 }, 2, &words(n));
        }
        assert!(!start(&conn, u64::MAX));
        for n in 0..450 {
            assert_eq!(stored(&conn, n).1, stored_change(n, 0, "").2, "row {n}");
        }
        assert_eq!(receipts(&conn), 0);
        assert_eq!(in_files(&path, &WORDS), 0);
        let _ = fs::remove_dir_all(path);
    }

    /// After the open no byte of the store's files holds a piece of the words or a receipt of them: not in the unused
    /// space of a page and not in the log. Thousands of rows, written one by one, some deleted: with a few the pieces are
    /// missed by luck. A helper that is killed on the way leaves the words with their receipts, or neither, and the next
    /// open clears what is left.
    #[test]
    fn no_file_holds_a_piece_of_a_blanked_excerpt() {
        let (path, before, after) = (temp_dir(), temp_dir(), temp_dir());
        let conn = plain_store(&path);
        for n in 0..4000 {
            put_text(&conn, n, 0, 1, &words(n));
            // The Bot's other rows, which grow and shrink between them, as a music queue does. They make SQLite
            // move rows from page to page, and that leaves the pieces only VACUUM removes.
            for other in [n, n * 31 % (n + 1)] {
                conn.lock()
                    .unwrap()
                    .execute(
                        "INSERT INTO bot_state(area,key,revision,value) VALUES(7,?1,1,?2)
                         ON CONFLICT DO UPDATE SET revision=revision+1,value=excluded.value",
                        params![
                            other.to_be_bytes().as_slice(),
                            vec![3u8; (n + other) * 37 % 900]
                        ],
                    )
                    .unwrap();
            }
            if n % 7 == 0 {
                sql(
                    &conn,
                    &format!(
                        "DELETE FROM bot_state_receipts WHERE id=x'{:016x}0101010101010101'",
                        n + 1
                    ),
                );
                let (area, key, _, _) = stored_change(n, 0, "");
                conn.lock()
                    .unwrap()
                    .execute(
                        "UPDATE bot_state SET revision=2,value=NULL WHERE area=?1 AND key=?2",
                        params![area as i64, key],
                    )
                    .unwrap();
            }
        }
        let held = receipts(&conn);
        let copy = |to: &Path| {
            for name in ["state.db", "state.db-wal"] {
                fs::copy(path.join(name), to.join(name)).unwrap();
            }
        };
        // So little memory that a part of the clearing is in the log before it is whole.
        sql(&conn, "PRAGMA cache_size=8");
        // The files as a kill in the clearing leaves them, and as one after it, before the file is written anew: there a
        // reader keeps the log in use.
        let reader = plain_open(&path);
        sql(&reader, "BEGIN");
        count(&reader, "SELECT count(*) FROM bot_state");
        let core = ClientCore::open_with_room(conn.clone(), &|| u64::MAX, &|c, clear| {
            let found = stored_excerpts(c, clear);
            if clear {
                copy(&before);
            }
            found
        })
        .unwrap();
        assert!(core.bot_stored_text_kept());
        copy(&after);
        sql(&reader, "COMMIT");
        assert!(!start(&conn, u64::MAX));
        assert_eq!(in_files(&path, &WORDS), 0);

        for (killed, receipts_left) in [(&before, held), (&after, 0)] {
            assert!(
                in_files(killed, &WORDS) > 0,
                "the kill left nothing to clear: the test proves nothing"
            );
            let conn = plain_open(killed);
            assert_eq!(receipts(&conn), receipts_left);
            let blank = stored(&conn, 1).1 == stored_change(1, 0, "").2;
            assert_eq!(
                blank,
                receipts_left == 0,
                "the words and their receipt go together"
            );
            assert!(!start(&conn, u64::MAX));
            assert_eq!(receipts(&conn), 0);
            assert_eq!(in_files(killed, &WORDS), 0);
            for n in (1..4000).step_by(397) {
                assert_eq!(
                    in_files(killed, &[&receipt_of(n, 0, &words(n))]),
                    0,
                    "row {n}"
                );
            }
        }
        for dir in [path, before, after] {
            let _ = fs::remove_dir_all(dir);
        }
    }

    /// Without room, or when it fails half-way, the clearing changes no row and no receipt, and the start says that the
    /// text is kept. The next start does all of it.
    #[test]
    fn a_blanking_that_cannot_be_done_changes_nothing_and_is_tried_again() {
        let path = temp_dir();
        let conn = plain_store(&path);
        for n in 0..20 {
            put_text(&conn, n, 0, 1, &words(n));
        }
        let unchanged = |what: &str| {
            for n in 0..20 {
                let whole = (1, stored_change(n, 0, &words(n)).2);
                assert_eq!(stored(&conn, n), whole, "{what}, row {n}");
            }
            assert_eq!(receipts(&conn), 20, "{what}");
        };
        assert!(start(&conn, 0), "without room");
        unchanged("without room");
        for (table, change) in [("bot_state", "UPDATE"), ("bot_state_receipts", "DELETE")] {
            sql(
                &conn,
                &format!(
                    "CREATE TEMP TRIGGER full BEFORE {change} ON {table} BEGIN SELECT RAISE(ABORT,'disk full'); END;"
                ),
            );
            assert!(start(&conn, u64::MAX), "{table}");
            unchanged(table);
            sql(&conn, "DROP TRIGGER full;");
        }
        assert!(!start(&conn, u64::MAX));
        assert_eq!(receipts(&conn), 0);
        assert_eq!(in_files(&path, &WORDS), 0);
        let _ = fs::remove_dir_all(path);
    }

    #[test]
    fn member_registration_catchup_area_is_available() {
        let path = temp_dir();
        let s = store(&path, [0x35; 32]);
        let mut request = Encoder::new();
        request
            .array(3)
            .uint(0)
            .uint(9)
            .bytes(b"dilla.bot.member-registration-catchup.v1");
        assert_eq!(
            decoded_pair(&get(&s, &request.into_vec()).unwrap()),
            (0, None)
        );
        drop(s);
        let _ = fs::remove_dir_all(path);
    }

    /// Batch 4: the voice moderation cases' area 10 is open to reads and scans; area 11 is still refused.
    #[test]
    fn voice_case_area_is_available() {
        let path = temp_dir();
        let s = store(&path, [0x36; 32]);
        let mut request = Encoder::new();
        request.array(3).uint(0).uint(10).bytes(b"vc1-0");
        assert_eq!(
            decoded_pair(&get(&s, &request.into_vec()).unwrap()),
            (0, None)
        );
        let mut beyond = Encoder::new();
        beyond.array(3).uint(0).uint(11).bytes(b"vc1-0");
        assert!(get(&s, &beyond.into_vec()).is_err());
        drop(s);
        let _ = fs::remove_dir_all(path);
    }

    #[test]
    fn encrypted_store_reopens_and_rejects_wrong_key_and_plaintext_reader() {
        let path = temp_dir();
        let key = [0x42; 32];
        drop(store(&path, key));
        let db = path.join("state.db");
        let plain = rusqlite::Connection::open(&db).unwrap();
        assert!(
            plain
                .query_row("SELECT count(*) FROM sqlite_schema", [], |r| r
                    .get::<_, i64>(0))
                .is_err()
        );
        drop(plain);
        drop(store(&path, key));
        assert!(matches!(
            Store::open(&path, [1; 16], [2; 16], [3; 16], &[0x24; 32]),
            Err(StoreError::Key)
        ));
        let _ = fs::remove_dir_all(path);
    }

    #[test]
    fn core_opens_the_same_keyed_connection() {
        let path = temp_dir();
        let s = store(&path, [0x31; 32]);
        let _core = dilla_core::client::ClientCore::open(s.conn.clone()).unwrap();
        drop(s);
        let _ = fs::remove_dir_all(path);
    }

    #[test]
    fn cas_is_atomic_idempotent_and_tombstones_keep_revisions() {
        let path = temp_dir();
        let mut s = store(&path, [0x51; 32]);
        let first = build_transaction(
            [7; 16],
            &[
                change(b"a", 0, Some(&[0x81, 0x01])),
                change(b"b", 9, Some(&[0x81, 0x02])),
            ],
        );
        assert_eq!(transaction(&mut s, &first), Err(StateError::Conflict));
        assert_eq!(decoded_pair(&get(&s, &state_get(b"a")).unwrap()), (0, None));
        let committed = build_transaction([8; 16], &[change(b"a", 0, Some(&[0x81, 0x01]))]);
        let result = transaction(&mut s, &committed).unwrap();
        assert_eq!(result, transaction(&mut s, &committed).unwrap());
        assert_eq!(
            decoded_pair(&get(&s, &state_get(b"a")).unwrap()),
            (1, Some(vec![0x81, 0x01]))
        );
        let conflict = build_transaction([8; 16], &[change(b"a", 1, Some(&[0x81, 0x03]))]);
        assert_eq!(transaction(&mut s, &conflict), Err(StateError::Conflict));
        let deleted = build_transaction([9; 16], &[change(b"a", 1, None)]);
        transaction(&mut s, &deleted).unwrap();
        assert_eq!(decoded_pair(&get(&s, &state_get(b"a")).unwrap()), (2, None));
        drop(s);
        let _ = fs::remove_dir_all(path);
    }

    #[test]
    fn state_pages_are_lexical_and_retry_receipts_survive_reopen() {
        let path = temp_dir();
        let mut s = store(&path, [0x61; 32]);
        let bytes = build_transaction(
            [4; 16],
            &[
                change(b"z", 0, Some(&[0x80])),
                change(b"a", 0, Some(&[0x80])),
            ],
        );
        let result = transaction(&mut s, &bytes).unwrap();
        drop(s);
        let mut s = store(&path, [0x61; 32]);
        assert_eq!(transaction(&mut s, &bytes).unwrap(), result);
        let mut scan = Encoder::new();
        scan.array(4).uint(1).uint(0).null().uint(1);
        let page = get(&s, &scan.into_vec()).unwrap();
        let (rows, next) = decode_strict(&page, |d| {
            d.array(2)?;
            let n = d.array_len()?;
            let mut keys = Vec::new();
            for _ in 0..n {
                d.array(3)?;
                keys.push(d.bytes()?.to_vec());
                d.skip()?;
                d.skip()?;
            }
            Ok((keys, d.opt_bytes()?.map(ToOwned::to_owned)))
        })
        .unwrap();
        assert_eq!(rows, vec![b"a".to_vec()]);
        assert_eq!(next, Some(b"a".to_vec()));
        drop(s);
        let _ = fs::remove_dir_all(path);
    }

    #[test]
    fn maximum_value_is_returned_without_truncation_and_one_byte_over_is_rejected() {
        let path = temp_dir();
        let mut s = store(&path, [0x62; 32]);
        let make_value = |n: usize| {
            let mut v = vec![0x81, 0x5a, 0x00, 0x03, 0xff, 0xfa];
            v.resize(6 + n, 0x55);
            v
        };
        let exact = make_value(262138);
        assert_eq!(exact.len(), 262144);
        let bytes = build_transaction([44; 16], &[change(b"large", 0, Some(&exact))]);
        transaction(&mut s, &bytes).unwrap();
        assert_eq!(
            decoded_pair(&get(&s, &state_get(b"large")).unwrap()),
            (1, Some(exact))
        );
        let too_large = make_value(262139);
        assert_eq!(too_large.len(), 262145);
        let bytes = build_transaction([45; 16], &[change(b"oversize", 0, Some(&too_large))]);
        assert_eq!(transaction(&mut s, &bytes), Err(StateError::Invalid));
        drop(s);
        let _ = fs::remove_dir_all(path);
    }
}
