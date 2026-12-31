//! Asset edits (protocol/04 § Asset edit): the sounds' names and icons as they are shown.
//!
//! The instance lists at most one sealed edit per sound. This module keeps that list, judges its
//! rows, and lays the taken ones over the catalog's entries **for reading only** (`shown_sounds`):
//! an edit never enters `app_asset_catalog`, so no snapshot, re-announce or answer can carry one
//! (`snapshot` sends what `catalog_entries` reads).
//!
//! The list read last is the current state, whatever its `rev`s were before: a sound it does not
//! name is shown with its record's name and the edit taken for it is forgotten; a refused or a
//! waiting edit leaves the one taken last. An edit goes with its reference (`forget`,
//! `forget_unreferenced`).

use super::super::error::E_CORE_INPUT;
use super::super::{ClientError, avatars};
use super::{
    KeyVerdict, catalog_entries, catalog_entry, count_dropped, judged_key, listing_verdict,
};
use crate::assets::{
    ASSET_KIND_SOUND, AssetRecord, EditPlace, MAX_EDIT_REV, derive_asset_id, edit_row_in_range,
    edit_verifies, open_edit,
};
use crate::cbor::{CborError, Decoder};
use crate::identity::{DeviceList, sha256};
use crate::ids::DeviceId;
use crate::mls::StorageError;
use rusqlite::{OptionalExtension, params};
use std::collections::{BTreeMap, BTreeSet};

/// The list names at most this many edits: one per sound, and a community holds 48.
const MAX_EDITS: usize = 48;

/// `app_asset_edits.state`: no accepted record yet, so nothing is judged.
const WAITS_RECORD: i64 = 0;
/// `app_asset_edits.state`: the editor's device-list history is not held.
const WAITS_HISTORY: i64 = 1;
/// `app_asset_edits.state`: the listed edit is refused.
const REFUSED: i64 = 2;
/// `app_asset_edits.state`: the listed edit is the one in the `taken_*` columns.
const TAKEN: i64 = 3;
/// `app_asset_edits.state`: refused, because no version of the editor's history up to
/// `judged_version` names the device. The history can have been read just before the device was
/// added, so a newer list or history of the editor's judges it again.
const UNNAMED: i64 = 4;

/// One row per sound the list names. Additive, with no schema bump: an older client ignores it.
/// - `rev`: the number the list names, 0 when that is none an edit can have.
/// - `row_hash`: the listed row whole ([`Listed::hash`]). A list that brings it again says nothing
///   new, so a row judged to the end is not judged anew.
/// - `editor_user` to `sealed`: the listed edit while it waits (states 0 and 1) or may be judged
///   again (4), else NULL. A row out of range never has them, so a community keeps at most 48 times
///   284 sealed bytes.
/// - `judged_version`: in state 4 the last version of the history that refused it, else NULL.
/// - `taken_*`: the edit this device took last for the reference and has not forgotten.
pub(in crate::client) const EDITS_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS app_asset_edits (
  community_id  BLOB    NOT NULL CHECK (length(community_id) = 16),
  blob_id       BLOB    NOT NULL CHECK (length(blob_id) = 32),
  rev           INTEGER NOT NULL CHECK (rev >= 0),
  state         INTEGER NOT NULL CHECK (state IN (0, 1, 2, 3, 4)),
  row_hash      BLOB    NOT NULL CHECK (length(row_hash) = 32),
  editor_user   BLOB    CHECK (editor_user IS NULL OR length(editor_user) = 16),
  editor_device BLOB    CHECK (editor_device IS NULL OR length(editor_device) = 16),
  edited_ts     INTEGER CHECK (edited_ts IS NULL OR edited_ts >= 1),
  sealed        BLOB    CHECK (sealed IS NULL OR length(sealed) = 284),
  taken_editor  BLOB    CHECK (taken_editor IS NULL OR length(taken_editor) = 16),
  taken_name    TEXT,
  taken_icon    TEXT,
  judged_version INTEGER,
  PRIMARY KEY (community_id, blob_id),
  CHECK ((state IN (0, 1, 4)) = (sealed IS NOT NULL)),
  CHECK ((state = 4) = (judged_version IS NOT NULL))
) WITHOUT ROWID;
";

/// One row of the instance's answer, borrowed from it: a `sealed` out of range is never copied.
pub(super) struct Listed<'a> {
    blob_id: [u8; 32],
    rev: u64,
    editor_user: [u8; 16],
    editor_device: [u8; 16],
    edited_ts: u64,
    sealed: &'a [u8],
}

impl Listed<'_> {
    /// Every field, the one of variable length last.
    fn hash(&self) -> [u8; 32] {
        let mut row = Vec::with_capacity(80 + self.sealed.len());
        row.extend_from_slice(&self.blob_id);
        row.extend_from_slice(&self.rev.to_be_bytes());
        row.extend_from_slice(&self.editor_user);
        row.extend_from_slice(&self.editor_device);
        row.extend_from_slice(&self.edited_ts.to_be_bytes());
        row.extend_from_slice(self.sealed);
        sha256(&row)
    }
}

/// The answer of `GET …/asset-edits?kind=0`, or the refusal of the whole of it (`E_CORE_INPUT`):
/// bytes that are not one item of deterministic CBOR, a 49th row, a row of another shape, or rows
/// that are not in strictly ascending order of `blob_id`.
pub(super) fn decode_list(bytes: &[u8]) -> Result<Vec<Listed<'_>>, ClientError> {
    let mut d = Decoder::new(bytes);
    let rows = decode_rows(&mut d)
        .and_then(|rows| d.finish().map(|()| rows))
        .map_err(|e| ClientError::new(E_CORE_INPUT, format!("edits_body: {e}")))?;
    if rows.windows(2).any(|w| w[0].blob_id >= w[1].blob_id) {
        return Err(ClientError::new(
            E_CORE_INPUT,
            "edits_body: rows out of order",
        ));
    }
    Ok(rows)
}

fn decode_rows<'a>(d: &mut Decoder<'a>) -> Result<Vec<Listed<'a>>, CborError> {
    let n = d.array_len()?;
    if n > MAX_EDITS {
        return Err(CborError::WrongArrayLen {
            expected: MAX_EDITS,
            actual: n,
        });
    }
    (0..n)
        .map(|_| {
            d.array(6)?;
            Ok(Listed {
                blob_id: d.bytes_exact()?,
                rev: d.uint()?,
                editor_user: d.bytes_exact()?,
                editor_device: d.bytes_exact()?,
                edited_ts: d.uint()?,
                sealed: d.bytes()?,
            })
        })
        .collect()
}

/// Replaces the community's list by `rows` and judges each of them that is new or still waits. The
/// others stay as they were judged: the row is the same, and so is the record it was judged with, for
/// a row goes with its entry. Judged anew, a taken edit whose editor's history is not held would lose
/// its editor and ask for that history at every read.
pub(super) fn replace(
    c: &rusqlite::Connection,
    community: &[u8; 16],
    rows: &[Listed<'_>],
) -> Result<(), StorageError> {
    let held: Vec<[u8; 32]> = {
        let mut stmt = c.prepare("SELECT blob_id FROM app_asset_edits WHERE community_id=?1")?;
        stmt.query_map([community.as_slice()], |r| r.get(0))?
            .collect::<Result<_, _>>()?
    };
    for blob_id in &held {
        if rows.binary_search_by_key(blob_id, |r| r.blob_id).is_err() {
            forget(c, community, blob_id)?;
        }
    }
    for row in rows {
        let hash = row.hash();
        if settled(c, community, &row.blob_id, &hash)? {
            continue;
        }
        store(c, community, row, &hash)?;
        judge(c, community, &row.blob_id, None)?;
    }
    Ok(())
}

/// Whether the row held for `blob_id` is this one, and taken or refused by all this device knows.
fn settled(
    c: &rusqlite::Connection,
    community: &[u8; 16],
    blob_id: &[u8; 32],
    hash: &[u8; 32],
) -> Result<bool, StorageError> {
    let held: Option<(i64, Option<[u8; 16]>, Option<i64>)> = c
        .query_row(
            "SELECT state,editor_user,judged_version FROM app_asset_edits \
             WHERE community_id=?1 AND blob_id=?2 AND row_hash=?3",
            params![community.as_slice(), blob_id.as_slice(), hash.as_slice()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    Ok(match held {
        Some((TAKEN | REFUSED, ..)) => true,
        Some((UNNAMED, Some(editor), Some(judged))) => !listed_since(c, &editor, judged)?,
        _ => false,
    })
}

/// Whether the list this device trusts for `editor` is newer than version `judged`.
fn listed_since(
    c: &rusqlite::Connection,
    editor: &[u8; 16],
    judged: i64,
) -> Result<bool, StorageError> {
    Ok(avatars::owner_list(c, editor)?.is_some_and(|list| list.unsigned.version > judged as u64))
}

/// Stores one listed row beside the edit taken for its reference, which stays. A row out of range is
/// a refused edit of which the number alone is kept: the next edit is made on it.
fn store(
    c: &rusqlite::Connection,
    community: &[u8; 16],
    row: &Listed<'_>,
    hash: &[u8; 32],
) -> Result<(), StorageError> {
    let kept = edit_row_in_range(row.rev, row.edited_ts, row.sealed).then_some(row);
    if kept.is_none() {
        count_dropped(c)?;
    }
    let rev = if row.rev <= MAX_EDIT_REV { row.rev } else { 0 };
    c.execute(
        "INSERT INTO app_asset_edits(community_id,blob_id,rev,state,editor_user,editor_device,\
         edited_ts,sealed,row_hash) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9) \
         ON CONFLICT(community_id,blob_id) DO UPDATE SET rev=excluded.rev,state=excluded.state,\
         editor_user=excluded.editor_user,editor_device=excluded.editor_device,\
         edited_ts=excluded.edited_ts,sealed=excluded.sealed,row_hash=excluded.row_hash,\
         judged_version=NULL",
        params![
            community.as_slice(),
            row.blob_id.as_slice(),
            rev as i64,
            if kept.is_some() {
                WAITS_RECORD
            } else {
                REFUSED
            },
            kept.map(|r| r.editor_user.as_slice()),
            kept.map(|r| r.editor_device.as_slice()),
            kept.map(|r| r.edited_ts as i64),
            kept.map(|r| r.sealed),
            hash.as_slice(),
        ],
    )?;
    Ok(())
}

/// A listed edit that is not judged to the end.
struct Pending {
    rev: u64,
    editor_user: [u8; 16],
    editor_device: [u8; 16],
    edited_ts: u64,
    sealed: Vec<u8>,
}

fn pending(
    c: &rusqlite::Connection,
    community: &[u8; 16],
    blob_id: &[u8; 32],
) -> Result<Option<Pending>, StorageError> {
    c.query_row(
        "SELECT rev,editor_user,editor_device,edited_ts,sealed FROM app_asset_edits \
         WHERE community_id=?1 AND blob_id=?2 AND sealed IS NOT NULL",
        params![community.as_slice(), blob_id.as_slice()],
        |r| {
            Ok(Pending {
                rev: r.get::<_, i64>(0)? as u64,
                editor_user: r.get(1)?,
                editor_device: r.get(2)?,
                edited_ts: r.get::<_, i64>(3)? as u64,
                sealed: r.get(4)?,
            })
        },
    )
    .optional()
    .map_err(Into::into)
}

/// Judges the row of `blob_id`, if there is one that is not settled, by rules 2 to 6 of protocol/04 § Asset
/// edit, "Taking an edit". Without an accepted sound's entry it goes on waiting: a parked record is
/// none, for it can be a forgery. `history` is the editor's validated history when the caller has
/// just read it; without it the list this device trusts for them decides, and one that does not name
/// the device leaves the row waiting for the history.
pub(super) fn judge(
    c: &rusqlite::Connection,
    community: &[u8; 16],
    blob_id: &[u8; 32],
    history: Option<&[DeviceList]>,
) -> Result<(), StorageError> {
    let Some(row) = pending(c, community, blob_id)? else {
        return Ok(());
    };
    let asset_id = derive_asset_id(community, blob_id);
    let Some(record) = catalog_entry(c, community, &asset_id, ASSET_KIND_SOUND)? else {
        return Ok(());
    };
    let place = EditPlace {
        community: *community,
        asset_id,
        rev: row.rev,
    };
    let Ok(edit) = open_edit(&record.key, &place, &row.sealed) else {
        return refuse(c, community, blob_id);
    };
    let verdict = judged_key(
        history,
        || avatars::owner_list(c, &row.editor_user),
        |lists| {
            listing_verdict(lists, &row.editor_device, row.edited_ts, |dsk_pub| {
                edit_verifies(&place, &edit, &row.editor_device, dsk_pub)
            })
        },
    )?;
    // A whole history that does not name the device is a refusal too, but not for good.
    let unnamed = history
        .filter(|lists| !lists.iter().any(|l| names(l, &row.editor_device)))
        .and_then(<[DeviceList]>::last);
    match verdict {
        KeyVerdict::Invalid => match unnamed {
            Some(last) => {
                let judged = last.unsigned.version;
                refuse_until_listed(c, community, blob_id, judged)
            }
            None => refuse(c, community, blob_id),
        },
        KeyVerdict::Unlisted => {
            c.execute(
                "UPDATE app_asset_edits SET state=?3,judged_version=NULL \
                 WHERE community_id=?1 AND blob_id=?2",
                params![community.as_slice(), blob_id.as_slice(), WAITS_HISTORY],
            )?;
            Ok(())
        }
        KeyVerdict::Valid => {
            c.execute(
                "UPDATE app_asset_edits SET state=?3,taken_editor=editor_user,taken_name=?4,\
                 taken_icon=?5,editor_user=NULL,editor_device=NULL,edited_ts=NULL,sealed=NULL,\
                 judged_version=NULL WHERE community_id=?1 AND blob_id=?2",
                params![
                    community.as_slice(),
                    blob_id.as_slice(),
                    TAKEN,
                    edit.name,
                    edit.icon
                ],
            )?;
            Ok(())
        }
    }
}

/// The listed edit is refused: counted, and its bytes go. The one taken before it stays.
fn refuse(
    c: &rusqlite::Connection,
    community: &[u8; 16],
    blob_id: &[u8; 32],
) -> Result<(), StorageError> {
    c.execute(
        "UPDATE app_asset_edits SET state=?3,editor_user=NULL,editor_device=NULL,edited_ts=NULL,\
         sealed=NULL,judged_version=NULL WHERE community_id=?1 AND blob_id=?2",
        params![community.as_slice(), blob_id.as_slice(), REFUSED],
    )?;
    count_dropped(c)
}

/// `refuse`, by a history up to version `judged` that does not name the device. The row stays, and
/// is judged again once the editor's list or history here is a newer one.
fn refuse_until_listed(
    c: &rusqlite::Connection,
    community: &[u8; 16],
    blob_id: &[u8; 32],
    judged: u64,
) -> Result<(), StorageError> {
    c.execute(
        "UPDATE app_asset_edits SET state=?3,judged_version=?4 \
         WHERE community_id=?1 AND blob_id=?2",
        params![
            community.as_slice(),
            blob_id.as_slice(),
            UNNAMED,
            i64::try_from(judged).unwrap_or(i64::MAX)
        ],
    )?;
    count_dropped(c)
}

fn names(list: &DeviceList, device: &[u8; 16]) -> bool {
    list.lookup(&DeviceId::from_bytes(*device)).is_some()
}

/// Judges by `lists`, `user`'s validated history, every edit that waits for it or was refused by an
/// older one.
pub(super) fn judge_by_history(
    c: &rusqlite::Connection,
    community: &[u8; 16],
    user: &[u8; 16],
    lists: &[DeviceList],
) -> Result<(), StorageError> {
    let waiting: Vec<[u8; 32]> = {
        let mut stmt = c.prepare(
            "SELECT blob_id FROM app_asset_edits WHERE community_id=?1 AND editor_user=?3 \
             AND (state=?2 OR judged_version<?4)",
        )?;
        let last = lists.last().map_or(0, |l| l.unsigned.version);
        stmt.query_map(
            params![
                community.as_slice(),
                WAITS_HISTORY,
                user.as_slice(),
                i64::try_from(last).unwrap_or(i64::MAX)
            ],
            |r| r.get(0),
        )?
        .collect::<Result<_, _>>()?
    };
    for blob_id in &waiting {
        judge(c, community, blob_id, Some(lists))?;
    }
    Ok(())
}

/// Judges by the lists this device trusts now every edit that waits for a history, and each one
/// refused by a history older than its editor's list. One whose device that list does not name
/// either waits for the history.
pub(super) fn judge_again(
    c: &rusqlite::Connection,
    community: &[u8; 16],
) -> Result<(), StorageError> {
    let open: Vec<([u8; 32], [u8; 16], Option<i64>)> = {
        let mut stmt = c.prepare(
            "SELECT blob_id,editor_user,judged_version FROM app_asset_edits \
             WHERE community_id=?1 AND state IN (?2,?3)",
        )?;
        stmt.query_map(params![community.as_slice(), WAITS_HISTORY, UNNAMED], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?
        .collect::<Result<_, _>>()?
    };
    for (blob_id, editor, judged) in &open {
        if judged.map_or(Ok(true), |judged| listed_since(c, editor, judged))? {
            judge(c, community, blob_id, None)?;
        }
    }
    Ok(())
}

/// The editors whose history an edit of the community waits for; of `blob_id` alone when given.
pub(super) fn needs_history(
    c: &rusqlite::Connection,
    community: &[u8; 16],
    blob_id: Option<&[u8; 32]>,
) -> Result<BTreeSet<[u8; 16]>, StorageError> {
    let mut stmt = c.prepare(
        "SELECT editor_user FROM app_asset_edits WHERE community_id=?1 AND state=?2 \
         AND (?3 IS NULL OR blob_id=?3)",
    )?;
    stmt.query_map(
        params![
            community.as_slice(),
            WAITS_HISTORY,
            blob_id.map(|b| b.as_slice())
        ],
        |r| r.get(0),
    )?
    .collect::<Result<_, _>>()
    .map_err(Into::into)
}

/// Forgets what is held for a reference: the listed row and the edit taken.
pub(super) fn forget(
    c: &rusqlite::Connection,
    community: &[u8; 16],
    blob_id: &[u8; 32],
) -> Result<(), StorageError> {
    c.execute(
        "DELETE FROM app_asset_edits WHERE community_id=?1 AND blob_id=?2",
        params![community.as_slice(), blob_id.as_slice()],
    )?;
    Ok(())
}

/// After a read of the sounds' reference list: forgets every edit whose reference is not in it,
/// live and confirmed, whether or not this device ever held the record.
pub(super) fn forget_unreferenced(
    c: &rusqlite::Connection,
    community: &[u8; 16],
) -> Result<(), StorageError> {
    c.execute(
        "DELETE FROM app_asset_edits WHERE community_id=?1 AND NOT EXISTS \
         (SELECT 1 FROM app_asset_refs r WHERE r.community_id=app_asset_edits.community_id \
         AND r.blob_id=app_asset_edits.blob_id AND r.kind=?2 AND r.confirmed<>0)",
        params![community.as_slice(), i64::from(ASSET_KIND_SOUND)],
    )?;
    Ok(())
}

/// What the list says of one sound, for reading.
struct Overlay {
    rev: u64,
    /// The taken edit is the listed one.
    current: bool,
    /// `(editor_user, name, icon)`.
    taken: Option<([u8; 16], String, String)>,
}

fn overlays(
    c: &rusqlite::Connection,
    community: &[u8; 16],
) -> Result<BTreeMap<[u8; 32], Overlay>, StorageError> {
    let mut stmt = c.prepare(
        "SELECT blob_id,rev,state,taken_editor,taken_name,taken_icon FROM app_asset_edits \
         WHERE community_id=?1",
    )?;
    stmt.query_map([community.as_slice()], |r| {
        let taken = match r.get::<_, Option<[u8; 16]>>(3)? {
            Some(editor) => Some((editor, r.get(4)?, r.get(5)?)),
            None => None,
        };
        Ok((
            r.get(0)?,
            Overlay {
                rev: r.get::<_, i64>(1)? as u64,
                current: r.get::<_, i64>(2)? == TAKEN,
                taken,
            },
        ))
    })?
    .collect::<Result<_, _>>()
    .map_err(Into::into)
}

/// One sound as it is shown: its record, untouched, and the name and icon laid over it. For the
/// catalog's answer and the name check alone; whatever leaves this device reads `catalog_entries`.
pub(super) struct ShownSound {
    pub(super) record: AssetRecord,
    pub(super) uploader_user: [u8; 16],
    pub(super) created_ts: u64,
    pub(super) name: String,
    pub(super) icon: String,
    pub(super) duration_ms: u32,
    /// The `rev` the list names, 0 for none: the `base_rev` of the next edit. Also of an edit that
    /// is refused or waits.
    pub(super) edit_rev: u64,
    /// Who made that edit; `None` unless this device took it.
    pub(super) editor: Option<[u8; 16]>,
}

/// The community's sounds in the catalog's order, with the taken edits laid over.
pub(super) fn shown_sounds(
    c: &rusqlite::Connection,
    community: &[u8; 16],
) -> Result<Vec<ShownSound>, StorageError> {
    let mut overlays = overlays(c, community)?;
    let mut out = Vec::new();
    for (record, uploader_user, created_ts) in catalog_entries(c, community)? {
        let Some(meta) = record.meta.sound() else {
            continue;
        };
        let duration_ms = meta.duration_ms;
        let (edit_rev, current, taken) = overlays
            .remove(&record.blob_id)
            .map_or((0, false, None), |o| (o.rev, o.current, o.taken));
        let (editor, name, icon) = match taken {
            Some((editor, name, icon)) => (Some(editor), name, icon),
            None => (None, meta.name.clone(), meta.icon.clone()),
        };
        out.push(ShownSound {
            uploader_user,
            created_ts,
            name,
            icon,
            duration_ms,
            edit_rev,
            editor: editor.filter(|_| current),
            record,
        });
    }
    Ok(out)
}
