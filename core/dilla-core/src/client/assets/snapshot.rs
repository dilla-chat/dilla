//! Wire 8: how a sound catalog reaches a device (spec § 4 Joiner snapshots, § 1 Restore). From
//! wire 9 it carries the server icon, and from wire 10 custom emoji, beside the sounds.
//!
//! The core decides which snapshot, request or re-announce is due (plan R1); the caller sends the
//! uploads it hands out and supplies the time. One row of `app_asset_state` per community holds
//! the timers:
//! - `joined_epoch`: the group epoch this device joined at, while it still waits for a snapshot;
//!   `NULL` once its catalog is complete (a snapshot alone does not end the wait), once its
//!   request went out, or for the device that created the group (nothing is owed to a creator).
//! - `join_at_ms`: when the join was first seen by `assets_due` (`NULL` until then); `0` for an
//!   external join, whose request is due at once (spec § 4).
//! - `complete`: 1 once the reference lists of all three catalog kinds (sounds, the icon from
//!   wire 9 and custom emoji from wire 10), read since the join (or since a prune or gap), back the
//!   completeness judgment; a device that has not read all three lists is never complete.
//!   `app_asset_list_read` holds which kinds' lists were read since then (a wire-9 store's table,
//!   whose CHECK refuses kind 3, is rebuilt by `rebuild_list_read`).
//! - `last_request_ms`: this device's last op 3, for the once-a-minute limit.
//! - `answer_since_seq`, `answer_due_ms`: an unanswered op 3 read at that seq, and the deadline
//!   drawn for it (0 to 5 s); cleared only by a whole snapshot read after it that covers this
//!   device's catalog. `app_asset_snapshot_rx` assembles those snapshots' parts per sender and
//!   epoch meanwhile (at most `MAX_ASSEMBLIES`).
//! - `reannounce_due_ms`, `carried`: after joining a re-created group, the re-announce deadline
//!   (0 to 10 s) and the `blob_id`s (32 bytes each) the new group has carried since; `carried` is
//!   `NULL` when nothing is to be re-announced.
//! - `owed_epoch`: the epoch of this device's own merged commit that added devices; the committer
//!   answers it with one snapshot (`assets_after_commit`).

use super::super::error::{E_CORE_INPUT, E_CORE_RELOAD, E_CORE_STORAGE};
use super::super::groups::{STATE_ACTIVE, checked};
use super::super::history::SeenLeaf;
use super::super::{ClientCore, ClientError, Own};
use super::{assets_group, catalog_entries, complete, is_assets_row, reference};
use crate::assets::{AssetOp, AssetRecord, MAX_PARTS, MAX_RECORDS_PER_PART};
use crate::cbor::{Encoder, decode_strict};
use crate::mls::{DillaGroup, StorageError};
use rusqlite::{OptionalExtension, params};

/// The per-community timers (see the module comment). Additive, with no schema bump.
pub(in crate::client) const SNAPSHOT_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS app_asset_state (
  community_id      BLOB    PRIMARY KEY CHECK (length(community_id) = 16),
  joined_epoch      INTEGER CHECK (joined_epoch IS NULL OR joined_epoch >= 0),
  join_at_ms        INTEGER CHECK (join_at_ms IS NULL OR join_at_ms >= 0),
  complete          INTEGER NOT NULL DEFAULT 0 CHECK (complete IN (0, 1)),
  last_request_ms   INTEGER CHECK (last_request_ms IS NULL OR last_request_ms >= 0),
  answer_due_ms     INTEGER CHECK (answer_due_ms IS NULL OR answer_due_ms >= 0),
  answer_since_seq  INTEGER CHECK (answer_since_seq IS NULL OR answer_since_seq >= 0),
  reannounce_due_ms INTEGER CHECK (reannounce_due_ms IS NULL OR reannounce_due_ms >= 0),
  carried           BLOB,
  owed_epoch        INTEGER CHECK (owed_epoch IS NULL OR owed_epoch >= 0)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS app_asset_snapshot_rx (
  community_id  BLOB    NOT NULL CHECK (length(community_id) = 16),
  sender_device BLOB    NOT NULL CHECK (length(sender_device) = 16),
  epoch         INTEGER NOT NULL CHECK (epoch >= 0),
  parts         INTEGER NOT NULL CHECK (parts BETWEEN 1 AND 64),
  seen          INTEGER NOT NULL,
  covered       BLOB    NOT NULL,
  first_seq     INTEGER NOT NULL CHECK (first_seq >= 0),
  PRIMARY KEY (community_id, sender_device, epoch)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS app_asset_list_read (
  community_id BLOB    NOT NULL CHECK (length(community_id) = 16),
  kind         INTEGER NOT NULL CHECK (kind IN (0, 1, 3)),
  PRIMARY KEY (community_id, kind)
) WITHOUT ROWID;
";

/// Plan ruling R1: a wire-9 store's `app_asset_list_read` CHECK admits kinds 0 and 1 only, so it
/// is dropped before `SNAPSHOT_SCHEMA` recreates it with kind 3. Its rows only record the lists
/// read since the join, prune or gap, so the next list read of each kind refills it; a catalog
/// already judged complete stays so (`app_asset_state.complete`).
pub(in crate::client) fn rebuild_list_read(c: &rusqlite::Connection) -> Result<(), StorageError> {
    let sql: Option<String> = c
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type='table' AND name='app_asset_list_read'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if sql.is_some_and(|s| !list_read_admits_kind_3(&s)) {
        c.execute_batch("DROP TABLE app_asset_list_read;")?;
    }
    Ok(())
}

/// Whether a stored `app_asset_list_read` definition's `kind IN (...)` list names kind 3: the list
/// is parsed, so `(0, 13)` is no match. A definition without a list that parses is rebuilt too.
fn list_read_admits_kind_3(sql: &str) -> bool {
    let Some(start) = sql.find("kind IN (") else {
        return false;
    };
    let rest = &sql[start + "kind IN (".len()..];
    let Some(end) = rest.find(')') else {
        return false;
    };
    let kinds: Result<Vec<u8>, _> = rest[..end].split(',').map(|k| k.trim().parse()).collect();
    kinds.is_ok_and(|k| k.contains(&3))
}

/// At most this many snapshots are assembled per community while an answer waits.
const MAX_ASSEMBLIES: i64 = 16;

/// A joiner without a snapshot for its join epoch requests one after this (spec § 4).
const JOIN_WAIT_MS: u64 = 30_000;
/// A device that reads a request waits a random 0 to this before answering it.
const ANSWER_BACKOFF_MS: u64 = 5_000;
/// After joining a re-created group, a device waits a random 0 to this before re-announcing.
const REANNOUNCE_WAIT_MS: u64 = 10_000;
/// A device sends op 3 at most once per this.
const REPEAT_REQUEST_MS: u64 = 60_000;
/// A confirmed reference this old with no catalog entry makes the device request a snapshot.
const MISSING_ENTRY_MS: u64 = 60_000;
/// An own add unsent this long after `asset_prepare_sound` gives up: the reference is deleted.
const UNSENT_ADD_MS: u64 = 86_400_000;
/// An own add is retried only this long after it was prepared, so the add dialog's own send is
/// not raced while it is still uploading.
const RETRY_ADD_AFTER_MS: u64 = 60_000;
/// `assets_due` actions.
const DUE_REQUEST: u64 = 0;
const DUE_ANSWER: u64 = 1;
const DUE_REANNOUNCE: u64 = 2;
const DUE_RETRY_ADD: u64 = 3;
const DUE_DELETE_REFERENCE: u64 = 4;
#[cfg(feature = "test-hooks")]
const TEST_SEED: &str = "asset_test_seed";
#[cfg(feature = "test-hooks")]
const TEST_COUNTER: &str = "asset_test_counter";

/// How this device came to hold the community's assets group.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::client) enum Joined {
    /// It created the group (`group_create_assets`).
    Created,
    /// The instance's Add, committed by another member (`assets_welcomes_apply`).
    Welcome,
    /// Its own external commit (`group_join_assets_external`).
    External,
}

struct State {
    joined_epoch: Option<u64>,
    join_at_ms: Option<u64>,
    complete: bool,
    last_request_ms: Option<u64>,
    answer_due_ms: Option<u64>,
    answer_since_seq: Option<u64>,
    reannounce_due_ms: Option<u64>,
    carried: Option<Vec<u8>>,
}

fn opt_u64(v: Option<i64>) -> Option<u64> {
    v.map(|v| v.max(0) as u64)
}

fn to_i64(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

fn state(c: &rusqlite::Connection, community: &[u8; 16]) -> Result<Option<State>, StorageError> {
    c.query_row(
        "SELECT joined_epoch,join_at_ms,complete,last_request_ms,answer_due_ms,answer_since_seq,\
         reannounce_due_ms,carried FROM app_asset_state WHERE community_id=?1",
        [community.as_slice()],
        |r| {
            Ok(State {
                joined_epoch: opt_u64(r.get(0)?),
                join_at_ms: opt_u64(r.get(1)?),
                complete: r.get::<_, i64>(2)? != 0,
                last_request_ms: opt_u64(r.get(3)?),
                answer_due_ms: opt_u64(r.get(4)?),
                answer_since_seq: opt_u64(r.get(5)?),
                reannounce_due_ms: opt_u64(r.get(6)?),
                carried: r.get(7)?,
            })
        },
    )
    .optional()
    .map_err(Into::into)
}

/// Whether a reference list read since the join backs this device's judgment. A community this
/// device holds no state for (no assets group joined) counts as read: its parking stays at the
/// strict caps.
pub(super) fn list_read(
    c: &rusqlite::Connection,
    community: &[u8; 16],
) -> Result<bool, StorageError> {
    let read: Option<i64> = c
        .query_row(
            "SELECT complete FROM app_asset_state WHERE community_id=?1",
            [community.as_slice()],
            |r| r.get(0),
        )
        .optional()?;
    Ok(read.is_none_or(|v| v != 0))
}

/// Whether snapshot records are deferred to the list read: this device joined and has not read
/// the list since (a joiner that waits for its snapshot). A prune does not defer: after it, records
/// park under the usual caps.
pub(super) fn defers(c: &rusqlite::Connection, community: &[u8; 16]) -> Result<bool, StorageError> {
    let defers: Option<bool> = c
        .query_row(
            "SELECT joined_epoch IS NOT NULL AND complete=0 FROM app_asset_state \
             WHERE community_id=?1",
            [community.as_slice()],
            |r| r.get(0),
        )
        .optional()?;
    Ok(defers.unwrap_or(false))
}

/// `asset_refs_ingest` read the list of `kind`: once all three catalog kinds' lists (sounds, the
/// icon and the emoji) are read since the join, prune or gap, the judgment is backed from then on.
/// Fewer lists back nothing: the other kinds' references are not known yet.
pub(super) fn mark_list_read(
    c: &rusqlite::Connection,
    community: &[u8; 16],
    kind: u8,
) -> Result<(), StorageError> {
    c.execute(
        "INSERT OR IGNORE INTO app_asset_list_read(community_id,kind) VALUES(?1,?2)",
        params![community.as_slice(), i64::from(kind)],
    )?;
    c.execute(
        "UPDATE app_asset_state SET complete=1 WHERE community_id=?1 AND \
         (SELECT COUNT(*) FROM app_asset_list_read WHERE community_id=?1) = 3",
        [community.as_slice()],
    )?;
    Ok(())
}

/// A join, prune or gap: no list read so far backs the judgment any more.
fn forget_list_reads(c: &rusqlite::Connection, community: &[u8; 16]) -> Result<(), StorageError> {
    c.execute(
        "DELETE FROM app_asset_list_read WHERE community_id=?1",
        [community.as_slice()],
    )?;
    Ok(())
}

/// Spec § 4: complete when a list read since the join backs it and the catalog holds an accepted
/// entry for every live, confirmed reference of that list.
pub(super) fn judged_complete(
    c: &rusqlite::Connection,
    community: &[u8; 16],
) -> Result<bool, StorageError> {
    Ok(list_read(c, community)? && complete(c, community)?)
}

/// A snapshot request read at `seq`: unless one already waits, it waits for an answer, its
/// deadline drawn by the next `assets_due`.
pub(super) fn on_request(
    c: &rusqlite::Connection,
    community: &[u8; 16],
    seq: u64,
) -> Result<(), StorageError> {
    c.execute(
        "UPDATE app_asset_state SET answer_since_seq=?2,answer_due_ms=NULL \
         WHERE community_id=?1 AND answer_since_seq IS NULL",
        params![community.as_slice(), to_i64(seq)],
    )?;
    Ok(())
}

/// One snapshot part as read: its MLS sender, log seq and header.
pub(super) struct Part {
    pub(super) sender: [u8; 16],
    pub(super) seq: u64,
    pub(super) epoch: u64,
    pub(super) part: u32,
    pub(super) parts: u32,
}

/// The completeness judgment, and a joiner that is complete waits for no snapshot any more
/// (spec § 4). Only completeness ends the wait: a snapshot that parked or delivered a single
/// record does not. Answers the judgment.
pub(super) fn settle_join(
    c: &rusqlite::Connection,
    community: &[u8; 16],
) -> Result<bool, StorageError> {
    let complete = judged_complete(c, community)?;
    if complete {
        c.execute(
            "UPDATE app_asset_state SET joined_epoch=NULL \
             WHERE community_id=?1 AND joined_epoch IS NOT NULL",
            [community.as_slice()],
        )?;
    }
    Ok(complete)
}

/// The `blob_id`s this device's answer would have to carry: every live, confirmed reference it
/// holds a catalog entry for, sounds, the icon (wire 9) and the emoji (wire 10) alike.
fn answer_blobs(
    c: &rusqlite::Connection,
    community: &[u8; 16],
) -> Result<Vec<[u8; 32]>, StorageError> {
    let mut stmt = c.prepare(
        "SELECT r.blob_id FROM app_asset_refs r WHERE r.community_id=?1 AND r.kind IN (?2,?3,?4) \
         AND r.confirmed<>0 AND EXISTS (SELECT 1 FROM app_asset_catalog a \
         WHERE a.community_id=r.community_id AND a.blob_id=r.blob_id)",
    )?;
    stmt.query_map(
        params![
            community.as_slice(),
            i64::from(crate::assets::ASSET_KIND_SOUND),
            i64::from(crate::assets::ASSET_KIND_ICON),
            i64::from(crate::assets::ASSET_KIND_EMOJI)
        ],
        |r| r.get(0),
    )?
    .collect::<Result<_, _>>()
    .map_err(Into::into)
}

/// A snapshot part read: `held` are the `blob_id`s of its records the catalog now holds as sent.
/// A joiner whose catalog is now complete stops waiting. While a request waits for this device's
/// answer, the parts of each (sender, epoch) snapshot read after the request are assembled; the
/// answer is cancelled only when all `parts` arrived and together they carried every reference
/// this device would answer with. A partial, empty, forged or narrower snapshot cancels nothing,
/// so one member cannot silence the others' answers (security review of Task 3).
pub(super) fn on_snapshot(
    c: &rusqlite::Connection,
    community: &[u8; 16],
    p: &Part,
    held: &[[u8; 32]],
) -> Result<(), StorageError> {
    settle_join(c, community)?;
    let since: Option<Option<i64>> = c
        .query_row(
            "SELECT answer_since_seq FROM app_asset_state WHERE community_id=?1",
            [community.as_slice()],
            |r| r.get(0),
        )
        .optional()?;
    let Some(since) = opt_u64(since.flatten()) else {
        return Ok(());
    };
    if p.seq <= since || p.parts == 0 || p.parts > MAX_PARTS || p.part >= p.parts {
        return Ok(());
    }
    let row: Option<(i64, i64, Vec<u8>)> = c
        .query_row(
            "SELECT parts,seen,covered FROM app_asset_snapshot_rx \
             WHERE community_id=?1 AND sender_device=?2 AND epoch=?3",
            params![community.as_slice(), p.sender.as_slice(), to_i64(p.epoch)],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    // A sender that changes its part count starts over.
    let (mut seen, mut covered) = match row {
        Some((parts, seen, covered)) if parts == i64::from(p.parts) => (seen as u64, covered),
        _ => (0u64, Vec::new()),
    };
    seen |= 1u64 << p.part;
    for blob in held {
        if !covered.as_chunks::<32>().0.contains(blob) {
            covered.extend_from_slice(blob);
        }
    }
    let all = if p.parts == 64 {
        u64::MAX
    } else {
        (1u64 << p.parts) - 1
    };
    if seen == all {
        let needed = answer_blobs(c, community)?;
        if needed
            .iter()
            .all(|b| covered.as_chunks::<32>().0.contains(b))
        {
            return clear_answer(c, community);
        }
    }
    c.execute(
        "INSERT INTO app_asset_snapshot_rx(community_id,sender_device,epoch,parts,seen,covered,first_seq) \
         VALUES(?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(community_id,sender_device,epoch) DO UPDATE SET \
         parts=excluded.parts,seen=excluded.seen,covered=excluded.covered",
        params![
            community.as_slice(),
            p.sender.as_slice(),
            to_i64(p.epoch),
            i64::from(p.parts),
            seen as i64,
            covered,
            to_i64(p.seq)
        ],
    )?;
    // Bounded: the oldest assemblies give way. Losing one only means this device answers too.
    c.execute(
        "DELETE FROM app_asset_snapshot_rx WHERE community_id=?1 AND first_seq <= \
         COALESCE((SELECT first_seq FROM app_asset_snapshot_rx WHERE community_id=?1 \
          ORDER BY first_seq DESC LIMIT 1 OFFSET ?2), -1)",
        params![community.as_slice(), MAX_ASSEMBLIES],
    )?;
    Ok(())
}

/// Records the group carried (an add or snapshot record this device accepted or already held as
/// it is): a pending re-announce leaves them out.
pub(super) fn on_carried(
    c: &rusqlite::Connection,
    community: &[u8; 16],
    blob_ids: &[[u8; 32]],
) -> Result<(), StorageError> {
    if blob_ids.is_empty() {
        return Ok(());
    }
    let carried: Option<Option<Vec<u8>>> = c
        .query_row(
            "SELECT carried FROM app_asset_state WHERE community_id=?1",
            [community.as_slice()],
            |r| r.get(0),
        )
        .optional()?;
    let Some(Some(mut carried)) = carried else {
        return Ok(());
    };
    for blob in blob_ids {
        if !carried.as_chunks::<32>().0.contains(blob) {
            carried.extend_from_slice(blob);
        }
    }
    c.execute(
        "UPDATE app_asset_state SET carried=?2 WHERE community_id=?1",
        params![community.as_slice(), carried],
    )?;
    Ok(())
}

/// This device merged its own commit into `group_id` at `epoch`: when it added a device and the
/// group is an assets group, one snapshot is owed (`assets_after_commit`).
pub(in crate::client) fn note_own_commit(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    epoch: u64,
    before: &[SeenLeaf],
    after: &[SeenLeaf],
) -> Result<(), StorageError> {
    let added = after
        .iter()
        .any(|(_, device, _)| !before.iter().any(|(_, held, _)| held == device));
    if added {
        c.execute(
            "UPDATE app_asset_state SET owed_epoch=?2 WHERE community_id=\
             (SELECT target_id FROM app_groups WHERE group_id=?1 AND kind=4)",
            params![group_id.as_slice(), to_i64(epoch)],
        )?;
    }
    Ok(())
}

/// A uniform draw in `0..=bound`, from the CSPRNG's `os` bits; under the test hook, from the seed
/// `assets_test_seed` set.
fn draw(c: &rusqlite::Connection, os: u64, bound: u64) -> Result<u64, StorageError> {
    #[cfg(feature = "test-hooks")]
    if let Some(mut seed) = super::schema::meta_get(c, TEST_SEED)? {
        let counter = super::schema::meta_get(c, TEST_COUNTER)?
            .and_then(|v| <[u8; 8]>::try_from(v.as_slice()).ok())
            .map_or(0, u64::from_be_bytes);
        super::schema::meta_put(c, TEST_COUNTER, &counter.wrapping_add(1).to_be_bytes())?;
        seed.extend_from_slice(&counter.to_be_bytes());
        let h = crate::identity::sha256(&seed);
        let v = u64::from_be_bytes(h[..8].try_into().unwrap_or([0; 8]));
        return Ok(v % (bound + 1));
    }
    #[cfg(not(feature = "test-hooks"))]
    let _ = c;
    Ok(os % (bound + 1))
}

/// Anchors what waits for a time: the join's, a request's answer deadline, the re-announce
/// deadline. Answers the state after it.
fn anchor(
    c: &rusqlite::Connection,
    community: &[u8; 16],
    now_ms: u64,
    os_answer: u64,
    os_reannounce: u64,
) -> Result<Option<State>, StorageError> {
    let Some(mut s) = state(c, community)? else {
        return Ok(None);
    };
    if s.join_at_ms.is_none() {
        s.join_at_ms = Some(now_ms);
        c.execute(
            "UPDATE app_asset_state SET join_at_ms=?2 WHERE community_id=?1",
            params![community.as_slice(), to_i64(now_ms)],
        )?;
    }
    if s.answer_since_seq.is_some() && s.answer_due_ms.is_none() {
        let due = now_ms.saturating_add(draw(c, os_answer, ANSWER_BACKOFF_MS)?);
        s.answer_due_ms = Some(due);
        c.execute(
            "UPDATE app_asset_state SET answer_due_ms=?2 WHERE community_id=?1",
            params![community.as_slice(), to_i64(due)],
        )?;
    }
    if s.carried.is_some() && s.reannounce_due_ms.is_none() {
        let due = now_ms.saturating_add(draw(c, os_reannounce, REANNOUNCE_WAIT_MS)?);
        s.reannounce_due_ms = Some(due);
        c.execute(
            "UPDATE app_asset_state SET reannounce_due_ms=?2 WHERE community_id=?1",
            params![community.as_slice(), to_i64(due)],
        )?;
    }
    Ok(Some(s))
}

/// Whether a confirmed reference (a sound, the icon or an emoji) created at or before `ts` (the
/// instance's seconds) has no entry.
fn missing_since(
    c: &rusqlite::Connection,
    community: &[u8; 16],
    ts: u64,
) -> Result<bool, StorageError> {
    let n: i64 = c.query_row(
        "SELECT COUNT(*) FROM app_asset_refs r WHERE r.community_id=?1 AND r.kind IN (?2,?4,?5) \
         AND r.confirmed<>0 AND r.created_ts<=?3 AND NOT EXISTS (SELECT 1 FROM app_asset_catalog a \
         WHERE a.community_id=r.community_id AND a.blob_id=r.blob_id)",
        params![
            community.as_slice(),
            i64::from(crate::assets::ASSET_KIND_SOUND),
            to_i64(ts),
            i64::from(crate::assets::ASSET_KIND_ICON),
            i64::from(crate::assets::ASSET_KIND_EMOJI)
        ],
        |r| r.get(0),
    )?;
    Ok(n > 0)
}

fn clear_answer(c: &rusqlite::Connection, community: &[u8; 16]) -> Result<(), StorageError> {
    c.execute(
        "UPDATE app_asset_state SET answer_since_seq=NULL,answer_due_ms=NULL WHERE community_id=?1",
        [community.as_slice()],
    )?;
    c.execute(
        "DELETE FROM app_asset_snapshot_rx WHERE community_id=?1",
        [community.as_slice()],
    )?;
    Ok(())
}

fn clear_reannounce(c: &rusqlite::Connection, community: &[u8; 16]) -> Result<(), StorageError> {
    c.execute(
        "UPDATE app_asset_state SET carried=NULL,reannounce_due_ms=NULL WHERE community_id=?1",
        [community.as_slice()],
    )?;
    Ok(())
}

/// A storage or reload failure is the caller's; any other refusal (the send gate, a pending
/// commit or proposal) leaves the action for a later call.
fn fatal(e: ClientError) -> Result<(), ClientError> {
    if e.code == E_CORE_STORAGE || e.code == E_CORE_RELOAD {
        Err(e)
    } else {
        Ok(())
    }
}

/// One `assets_due` action: `[action, uploads | null, data | null]`.
struct Due {
    action: u64,
    uploads: Option<Vec<Vec<u8>>>,
    data: Option<Vec<u8>>,
}

fn encode_uploads(e: &mut Encoder, uploads: &[Vec<u8>]) {
    e.array(uploads.len());
    for u in uploads {
        e.raw(u);
    }
}

fn encode_due(due: &[Due]) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(due.len());
    for d in due {
        e.array(3).uint(d.action);
        match &d.uploads {
            Some(u) => encode_uploads(&mut e, u),
            None => {
                e.null();
            }
        }
        e.opt_bytes(d.data.as_deref());
    }
    e.into_vec()
}

fn community_of(target: &[u8]) -> Result<[u8; 16], ClientError> {
    target
        .try_into()
        .map_err(|_| ClientError::new(E_CORE_STORAGE, "app_groups target_id is malformed"))
}

impl ClientCore {
    fn held_epoch(&self, id: &[u8; 16]) -> Result<u64, ClientError> {
        if let Some(g) = self.groups.get(id) {
            return Ok(g.epoch());
        }
        Ok(
            DillaGroup::load(&self.provider, &openmls::prelude::GroupId::from_slice(id))?
                .map_or(0, |g| g.epoch()),
        )
    }

    fn os_random(&self) -> Result<u64, ClientError> {
        Ok(u64::from_be_bytes(self.random_asset::<8>()?))
    }

    /// Starts the timers of a join (spec § 4). A device that already holds catalog entries for
    /// the community joined a re-created group (spec § 1, Restore): it re-announces them.
    pub(in crate::client) fn assets_joined(
        &mut self,
        id: &[u8; 16],
        how: Joined,
    ) -> Result<(), ClientError> {
        let row: Option<(i64, Vec<u8>)> = self.read(|c| {
            c.query_row(
                "SELECT kind,target_id FROM app_groups WHERE group_id=?1",
                [id.as_slice()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(Into::into)
        })?;
        let Some((kind, target)) = row else {
            return Ok(());
        };
        if !is_assets_row(kind) {
            return Ok(());
        }
        let community = community_of(&target)?;
        let epoch = checked("epoch", self.held_epoch(id)?)?;
        let (joined_epoch, join_at) = match how {
            Joined::Created => (None, None),
            Joined::Welcome => (Some(epoch), None),
            Joined::External => (Some(epoch), Some(0i64)),
        };
        self.write(|_, u| {
            u.with_conn(|c| {
                let cached: bool = c.query_row(
                    "SELECT EXISTS (SELECT 1 FROM app_asset_catalog WHERE community_id=?1)",
                    [community.as_slice()],
                    |r| r.get(0),
                )?;
                let carried: Option<Vec<u8>> = cached.then(Vec::new);
                c.execute(
                    "INSERT INTO app_asset_state(community_id,joined_epoch,join_at_ms,complete,carried) \
                     VALUES(?1,?2,?3,0,?4) ON CONFLICT(community_id) DO UPDATE SET \
                     joined_epoch=excluded.joined_epoch,join_at_ms=excluded.join_at_ms,complete=0,\
                     last_request_ms=NULL,answer_due_ms=NULL,answer_since_seq=NULL,\
                     reannounce_due_ms=NULL,carried=excluded.carried,owed_epoch=NULL",
                    params![community.as_slice(), joined_epoch, join_at, carried],
                )?;
                c.execute(
                    "DELETE FROM app_asset_snapshot_rx WHERE community_id=?1",
                    [community.as_slice()],
                )?;
                forget_list_reads(c, &community)?;
                Ok(())
            })
            .map_err(Into::into)
        })
    }

    /// Encrypts `records` as one snapshot (op 2) of as many parts as it needs, at the group's
    /// epoch, running `on_done` in the unit of the last part.
    fn send_snapshot(
        &mut self,
        community: &[u8; 16],
        group_id: &[u8; 16],
        records: &[AssetRecord],
        on_done: impl Fn(&rusqlite::Connection) -> Result<(), StorageError>,
    ) -> Result<Vec<Vec<u8>>, ClientError> {
        let epoch = self.held_epoch(group_id)?;
        let chunks: Vec<&[AssetRecord]> = records
            .chunks(MAX_RECORDS_PER_PART)
            .take(MAX_PARTS as usize)
            .collect();
        let parts = chunks.len() as u32;
        let mut uploads = Vec::with_capacity(chunks.len());
        for (i, chunk) in chunks.iter().enumerate() {
            let op = AssetOp::Snapshot {
                epoch,
                part: i as u32,
                parts,
                records: chunk.to_vec(),
            };
            let upload = if i + 1 == chunks.len() {
                self.assets_upload(community, &op, &on_done)?
            } else {
                self.assets_upload(community, &op, |_| Ok(()))?
            };
            uploads.push(upload);
        }
        Ok(uploads)
    }

    fn catalog_records(&self, community: &[u8; 16]) -> Result<Vec<AssetRecord>, ClientError> {
        Ok(self
            .read(|c| catalog_entries(c, community))?
            .into_iter()
            .map(|(r, _, _)| r)
            .collect())
    }

    /// The committer of an Add commit into an assets group, after `commit_confirm`: `[[group_id,
    /// upload_body], …]`, the parts of one snapshot of its catalog (spec § 4, only the committer
    /// answers an Add). Empty when the commit added no device, the list was not read since the
    /// join, the catalog is empty, or the send is blocked (the joiner's timeout covers that).
    pub fn assets_after_commit(&mut self, group_id: &[u8; 16]) -> Result<Vec<u8>, ClientError> {
        self.own()?;
        let empty = || {
            let mut e = Encoder::new();
            e.array(0);
            e.into_vec()
        };
        let row: Option<(i64, Vec<u8>, i64)> = self.read(|c| {
            c.query_row(
                "SELECT kind,target_id,state FROM app_groups WHERE group_id=?1",
                [group_id.as_slice()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(Into::into)
        })?;
        let Some((kind, target, state)) = row else {
            return Err(ClientError::new(super::super::error::E_CORE_NOT_FOUND, ""));
        };
        if !is_assets_row(kind) || state != STATE_ACTIVE {
            return Ok(empty());
        }
        let community = community_of(&target)?;
        let epoch = self.held_epoch(group_id)?;
        let owed = self.write(|_, u| {
            u.with_conn(|c| {
                let owed: Option<Option<i64>> = c
                    .query_row(
                        "SELECT owed_epoch FROM app_asset_state WHERE community_id=?1",
                        [community.as_slice()],
                        |r| r.get(0),
                    )
                    .optional()?;
                c.execute(
                    "UPDATE app_asset_state SET owed_epoch=NULL WHERE community_id=?1",
                    [community.as_slice()],
                )?;
                Ok(opt_u64(owed.flatten()) == Some(epoch))
            })
            .map_err(Into::into)
        })?;
        // Fix round 1 (I2): any catalog backed by a list read answers; a sound whose reference has
        // no add is only missing from the snapshot. "Complete" is the joiner's wait alone.
        let backed = self.read(|c| Ok(self::state(c, &community)?.is_some_and(|s| s.complete)))?;
        if !owed || !backed {
            return Ok(empty());
        }
        let records = self.catalog_records(&community)?;
        if records.is_empty() {
            return Ok(empty());
        }
        let id = community;
        match self.send_snapshot(&community, group_id, &records, move |c| {
            clear_answer(c, &id)
        }) {
            Ok(uploads) => {
                let mut e = Encoder::new();
                encode_uploads(&mut e, &uploads);
                Ok(e.into_vec())
            }
            Err(e) => {
                fatal(e)?;
                Ok(empty())
            }
        }
    }

    /// What is due for `community` at `now_ms`: `[[action, uploads: [[group_id, body]] | null,
    /// data | null]]`. The caller posts every upload as it posts `asset_send_add`'s.
    /// - `0` request (op 3): the catalog is incomplete against a list read since the join, at
    ///   most once a minute, and either the join waits for its snapshot past 30 s (at once after an
    ///   external join) or a confirmed reference has had no entry for 60 s.
    /// - `1` answer (op 2): a request read and its deadline (0 to 5 s, drawn on the first call
    ///   after it was read) passed with no covering snapshot read since; from any non-empty
    ///   catalog backed by a list read since the join (fix round 1, I2).
    /// - `2` re-announce (op 2): after joining a re-created group, past its deadline (0 to 10 s),
    ///   the held records with their original signatures that the new group has not carried.
    /// - `3` retry an unsent add: an own add prepared over a minute ago whose reference the list
    ///   shows confirmed; `data` is its `asset_id`, to confirm with `asset_send_confirm`.
    /// - `4` delete a reference: an own add unsent 24 h after it was prepared, or one whose retry
    ///   `asset_send_add` refuses with `E_ASSET_CLOCK`; `data` is its `blob_id`, and its outbox
    ///   entry is dropped.
    pub fn assets_due(
        &mut self,
        community: &[u8; 16],
        now_ms: u64,
    ) -> Result<Vec<u8>, ClientError> {
        let own = self.own()?;
        let now = checked("now_ms", now_ms)?;
        let mut due = Vec::new();
        self.due_outbox(community, &own, now_ms, &mut due)?;
        let Some((group_id, group_state)) = self.read(|c| assets_group(c, community))? else {
            return Ok(encode_due(&due));
        };
        if group_state != STATE_ACTIVE {
            return Ok(encode_due(&due));
        }
        let (os_answer, os_reannounce) = (self.os_random()?, self.os_random()?);
        let Some(st) = self.write(|_, u| {
            u.with_conn(|c| anchor(c, community, now_ms, os_answer, os_reannounce))
                .map_err(Into::into)
        })?
        else {
            return Ok(encode_due(&due));
        };
        let complete_now = self.write(|_, u| {
            u.with_conn(|c| settle_join(c, community))
                .map_err(Into::into)
        })?;
        let id = *community;

        // 0: a request.
        if st.complete
            && !complete_now
            && st
                .last_request_ms
                .is_none_or(|t| now_ms >= t.saturating_add(REPEAT_REQUEST_MS))
        {
            let fire = match st.joined_epoch {
                Some(_) => st
                    .join_at_ms
                    .is_some_and(|t| now_ms >= t.saturating_add(JOIN_WAIT_MS)),
                None => self.read(|c| {
                    missing_since(
                        c,
                        community,
                        now_ms.saturating_sub(MISSING_ENTRY_MS) / 1_000,
                    )
                })?,
            };
            if fire {
                let op = AssetOp::Request {
                    for_device: own.device_id,
                };
                match self.assets_upload(community, &op, move |c| {
                    c.execute(
                        "UPDATE app_asset_state SET last_request_ms=?2,joined_epoch=NULL WHERE community_id=?1",
                        params![id.as_slice(), now],
                    )?;
                    Ok(())
                }) {
                    Ok(upload) => due.push(Due {
                        action: DUE_REQUEST,
                        uploads: Some(vec![upload]),
                        data: None,
                    }),
                    Err(e) => fatal(e)?,
                }
            }
        }

        // 1: an answer.
        if st.answer_since_seq.is_some()
            && st.answer_due_ms.is_some_and(|d| now_ms >= d)
            && st.complete
        {
            let records = self.catalog_records(community)?;
            if records.is_empty() {
                self.write(|_, u| u.with_conn(|c| clear_answer(c, &id)).map_err(Into::into))?;
            } else {
                match self.send_snapshot(community, &group_id, &records, move |c| {
                    clear_answer(c, &id)
                }) {
                    Ok(uploads) => due.push(Due {
                        action: DUE_ANSWER,
                        uploads: Some(uploads),
                        data: None,
                    }),
                    Err(e) => fatal(e)?,
                }
            }
        }

        // 2: a re-announce.
        if let Some(carried) = st.carried.as_ref()
            && st.reannounce_due_ms.is_some_and(|d| now_ms >= d)
        {
            let records: Vec<AssetRecord> = self
                .catalog_records(community)?
                .into_iter()
                .filter(|r| !carried.as_chunks::<32>().0.contains(&r.blob_id))
                .collect();
            if records.is_empty() {
                self.write(|_, u| {
                    u.with_conn(|c| clear_reannounce(c, &id))
                        .map_err(Into::into)
                })?;
            } else {
                match self.send_snapshot(community, &group_id, &records, move |c| {
                    clear_reannounce(c, &id)
                }) {
                    Ok(uploads) => due.push(Due {
                        action: DUE_REANNOUNCE,
                        uploads: Some(uploads),
                        data: None,
                    }),
                    Err(e) => fatal(e)?,
                }
            }
        }
        due.sort_by_key(|d| d.action);
        Ok(encode_due(&due))
    }

    /// Actions 3 and 4: the own adds the asset outbox still holds unsent.
    fn due_outbox(
        &mut self,
        community: &[u8; 16],
        own: &Own,
        now_ms: u64,
        due: &mut Vec<Due>,
    ) -> Result<(), ClientError> {
        let rows: Vec<([u8; 16], Vec<u8>, i64)> = self.read(|c| {
            let mut stmt = c.prepare(
                "SELECT asset_id,record_cbor,created_at FROM app_asset_outbox \
                 WHERE community_id=?1 AND sent=0 ORDER BY created_at,asset_id",
            )?;
            stmt.query_map([community.as_slice()], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?
            .collect::<Result<_, _>>()
            .map_err(Into::into)
        })?;
        for (asset_id, bytes, created_at) in rows {
            let created = created_at.max(0) as u64;
            let Ok(record) = AssetRecord::decode(&bytes) else {
                continue;
            };
            if now_ms >= created.saturating_add(UNSENT_ADD_MS) {
                self.write(|_, u| {
                    u.with_conn(|c| {
                        c.execute(
                            "DELETE FROM app_asset_outbox WHERE asset_id=?1",
                            [asset_id.as_slice()],
                        )?;
                        Ok(())
                    })
                    .map_err(Into::into)
                })?;
                due.push(Due {
                    action: DUE_DELETE_REFERENCE,
                    uploads: None,
                    data: Some(record.blob_id.to_vec()),
                });
                continue;
            }
            if now_ms < created.saturating_add(RETRY_ADD_AFTER_MS) {
                continue;
            }
            let confirmed = self
                .read(|c| reference(c, community, &record.blob_id))?
                .is_some_and(|r| r.confirmed != 0 && r.uploader_device == own.device_id);
            if !confirmed {
                continue;
            }
            match self.asset_send_add(&asset_id) {
                Ok(upload) => due.push(Due {
                    action: DUE_RETRY_ADD,
                    uploads: Some(vec![upload]),
                    data: Some(asset_id.to_vec()),
                }),
                // Receivers would refuse the record (final review I2): never send it; the
                // reference goes, so no member keeps waiting for an entry.
                Err(e) if e.code == super::E_ASSET_CLOCK => {
                    self.write(|_, u| {
                        u.with_conn(|c| {
                            c.execute(
                                "DELETE FROM app_asset_outbox WHERE asset_id=?1",
                                [asset_id.as_slice()],
                            )?;
                            Ok(())
                        })
                        .map_err(Into::into)
                    })?;
                    due.push(Due {
                        action: DUE_DELETE_REFERENCE,
                        uploads: None,
                        data: Some(record.blob_id.to_vec()),
                    });
                }
                Err(e) => fatal(e)?,
            }
        }
        Ok(())
    }

    /// `E_PRUNED` or a gap in the assets group's log: the catalog is incomplete until the list is
    /// read again; then a missing entry is requested (spec § 4).
    pub fn asset_mark_pruned(&mut self, community: &[u8; 16]) -> Result<(), ClientError> {
        self.own()?;
        self.write(|_, u| {
            u.with_conn(|c| {
                c.execute(
                    "UPDATE app_asset_state SET complete=0 WHERE community_id=?1",
                    [community.as_slice()],
                )?;
                forget_list_reads(c, community)?;
                Ok(())
            })
            .map_err(Into::into)
        })
    }

    /// Whether the community's catalog is complete (spec § 4): all three kinds' lists read since
    /// the join back it and every live, confirmed reference has an accepted entry. A storage failure
    /// answers false (incomplete).
    pub fn assets_complete(&self, community: &[u8; 16]) -> bool {
        self.read(|c| judged_complete(c, community))
            .unwrap_or(false)
    }

    /// Test hook: the 0 to 5 s and 0 to 10 s draws come from `seed` from now on, deterministically.
    #[cfg(feature = "test-hooks")]
    pub fn assets_test_seed(&mut self, seed: u64) -> Result<(), ClientError> {
        self.write(|_, u| {
            u.with_conn(|c| {
                super::schema::meta_put(c, TEST_SEED, &seed.to_be_bytes())?;
                super::schema::meta_put(c, TEST_COUNTER, &0u64.to_be_bytes())
            })
            .map_err(Into::into)
        })
    }
}

/// The joined outcomes (0) of an `assets_welcomes_apply` answer, `[[welcome_id, group_id,
/// outcome, reason]]`.
pub(in crate::client) fn joined_by_welcome(outcomes: &[u8]) -> Result<Vec<[u8; 16]>, ClientError> {
    decode_strict(outcomes, |d| {
        let n = d.array_len()?;
        let mut out = Vec::new();
        for _ in 0..n {
            d.array(4)?;
            d.uint()?;
            let id = d.bytes_exact::<16>()?;
            let outcome = d.uint()?;
            d.text()?;
            if outcome == 0 {
                out.push(id);
            }
        }
        Ok(out)
    })
    .map_err(|e| ClientError::new(E_CORE_INPUT, format!("welcome outcomes: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Final fix wave S5: the stored CHECK's kind list is parsed, never matched as text.
    #[test]
    fn the_list_read_check_is_parsed() {
        assert!(list_read_admits_kind_3(SNAPSHOT_SCHEMA));
        for (sql, admits) in [
            ("CHECK (kind IN (0, 1, 3))", true),
            ("CHECK (kind IN (3,0,1))", true),
            ("CHECK (kind IN (0, 1))", false),
            ("CHECK (kind IN (0, 1, 13))", false),
            ("CHECK (kind IN (0, 1, 23)) CHECK (x IN (3))", false),
            ("CHECK (kind IN (0, x3))", false),
            ("CHECK (kind BETWEEN 0 AND 3)", false),
        ] {
            assert_eq!(list_read_admits_kind_3(sql), admits, "{sql}");
        }
    }
}
