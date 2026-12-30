//! Part C wave 4: new-member history (protocol/06 § History bundle, protocol/01 § Joining,
//! protocol/04 § Franking).
//!
//! The sharer: a sharing device builds a bundle of a channel's recent rows from its own store,
//! seals it in parts under fresh attachment keys, and queues the type-7 envelope that points at
//! it. Entries carry the archive's entry layout (`archive::encode_entry`), with the original
//! envelope and `k_f`, so the joiner can recompute each franking commitment.
//!
//! The joiner: the new member's device opens the bundle its held type 7 points at and imports,
//! as shared history, only the entries that match the instance's fingerprint rows and whose
//! sender device its user's signed list names; the sharer and the instance are both untrusted for
//! content. Missing fingerprinted rows become gaps (`app_history_gaps`).
//!
//! Envelopes, part keys and entry contents never reach an error, a log or a `Debug` rendering.

use super::account_kind::{AWAITING_SHARED, StoredBody};
use super::archive::{
    Entry, EntryFields, RESTORED, blob16, decode_entry, encode_entry, ready_record,
};
use super::error::{
    E_CORE_INPUT, E_CORE_LIMIT, E_CORE_MLS, E_CORE_NOT_FOUND, E_CORE_STATE, E_CORE_STORAGE,
};
use super::groups::{STATE_ACTIVE, checked, group_row, hex};
use super::identity::malformed;
use super::messages::{STATUS_OK, StoredMessage, insert_message, refold_insert};
use super::trust::SharedSender;
use super::unlinked::{drop_among, shown_target};
use super::{ClientCore, ClientError, schema};
use crate::attachment::{TAG_LEN, blob_id, open_blob, seal_blob};
use crate::cbor::{CborError, Decoder, Encoder, decode_strict};
use crate::envelope::{
    Attachment, Envelope, EnvelopeType, HISTORY_MIME, HistoryBody, MAX_ATTACHMENTS,
};
use crate::identity::{DeviceList, sha256};
use crate::ids::MsgId;
use crate::mls::{StorageError, UnitScope};
use openmls_traits::OpenMlsProvider;
use openmls_traits::random::OpenMlsRand;
use rusqlite::{OptionalExtension, params, params_from_iter};
use std::collections::BTreeSet;
use std::ops::Range;
use zeroize::{Zeroize, Zeroizing};

/// The most entries a bundle carries (spec decision 1).
pub const BUNDLE_MAX_ENTRIES: usize = 10_000;
/// The most plaintext a bundle carries, its frame included: 64 MiB (spec decision 1).
pub const BUNDLE_MAX_PLAINTEXT: usize = 64 << 20;
/// The bundle plaintext's version.
const BUNDLE_V: u64 = 1;
/// The most groups a channel names for one bundle.
const MAX_CHANNEL_GROUPS: usize = 64;
const DAY: u64 = 86_400;
/// The plaintext besides its entries: the array head, v, request_id, channel_id, and the entries'
/// array head at its widest for `BUNDLE_MAX_ENTRIES` (3 bytes).
const FRAME: usize = 1 + 1 + 17 + 17 + 3;

fn input(detail: &'static str) -> ClientError {
    ClientError::new(E_CORE_INPUT, detail)
}

fn broken() -> ClientError {
    ClientError::new(E_CORE_STORAGE, "app_messages is malformed")
}

fn random<const N: usize>(core: &ClientCore) -> Result<[u8; N], ClientError> {
    core.provider
        .rand()
        .random_array::<N>()
        .map_err(|_| ClientError::new(E_CORE_MLS, "random failed"))
}

/// The bundle's entries as taken from the store, newest first.
struct Taken {
    /// The concatenated entries, without their array head.
    entries: Zeroizing<Vec<u8>>,
    count: usize,
    lo: u64,
    hi: u64,
}

/// A row that `take` measured against the caps.
struct Walked {
    /// Its entry, in the concatenated entries.
    entry: Range<usize>,
    group_id: [u8; 16],
    seq: u64,
    /// For an edit, the seq of its message.
    message: Option<u64>,
}

/// The rows of `groups` received at or after `since`, newest first (`recv_ts`, then `seq`,
/// descending), each as one archive-layout entry, until `BUNDLE_MAX_ENTRIES` or the next entry
/// would take the plaintext past `budget`: the walk stops at its first entry that does not fit, and
/// no older row takes its place. Only a readable row (status ok, an envelope, a
/// sender user, type 0 to 6) goes: a deleted, purged (`app_purges`), held or refused row never
/// does, nor a history envelope or opt-in (types 7 and 8). Edits, deletes, reactions and pins
/// are rows of their own and go as their own entries. A row this device holds as shared history
/// keeps its provenance (2) and original `shared_by`; a live row or one restored from this
/// account's archive (1) goes as live (0). A shared row with no sharer stops the build (fail
/// closed). `Ok(None)` when a row is inside the depth but the newest does not fit `budget`.
///
/// An edit goes only with its message. One whose message is not shown here (`shown_target`) is
/// passed over; one whose message the walk did not reach is left out after it, and has used its
/// room. A delete goes without its message: it blanks the edits the newcomer has.
fn take(
    c: &rusqlite::Connection,
    groups: &[[u8; 16]],
    since: i64,
    budget: usize,
) -> Result<Result<Option<Taken>, ClientError>, StorageError> {
    let marks = (0..groups.len())
        .map(|i| format!("?{}", i + 2))
        .collect::<Vec<_>>()
        .join(",");
    let mut stmt = c.prepare(&format!(
        "SELECT m.group_id, g.target_id, m.epoch, m.seq, m.sender_user, m.sender_device, \
         m.recv_ts, m.envelope, m.provenance, m.shared_by, m.type, m.reply_to \
         FROM app_messages m JOIN app_groups g ON g.group_id = m.group_id \
         WHERE m.group_id IN ({marks}) AND m.recv_ts >= ?1 AND m.seq > 0 AND m.status = 0 \
         AND m.envelope IS NOT NULL AND m.sender_user IS NOT NULL AND m.type BETWEEN 0 AND 6 \
         AND NOT EXISTS (SELECT 1 FROM app_purges p WHERE p.group_id = m.group_id \
         AND p.seq = m.seq) \
         ORDER BY m.recv_ts DESC, m.seq DESC, m.group_id"
    ))?;
    let args = std::iter::once(rusqlite::types::Value::Integer(since)).chain(
        groups
            .iter()
            .map(|g| rusqlite::types::Value::Blob(g.to_vec())),
    );
    let mut rows = stmt.query(params_from_iter(args))?;
    let mut entries = Zeroizing::new(Vec::new());
    let mut walked: Vec<Walked> = Vec::new();
    while let Some(r) = rows.next()? {
        if walked.len() == BUNDLE_MAX_ENTRIES {
            break;
        }
        let get = |i: usize| r.get::<_, Option<Vec<u8>>>(i);
        let int = |i: usize| -> Result<Option<u64>, StorageError> {
            Ok(u64::try_from(r.get::<_, i64>(i)?).ok())
        };
        let (Ok(Some(group_id)), Ok(Some(channel_id)), Ok(Some(user)), Ok(Some(device))) = (
            blob16(get(0)?),
            blob16(get(1)?),
            blob16(get(4)?),
            blob16(get(5)?),
        ) else {
            return Ok(Err(broken()));
        };
        let (Some(epoch), Some(seq), Some(recv_ts)) = (int(2)?, int(3)?, int(6)?) else {
            return Ok(Err(broken()));
        };
        let Some(envelope) = get(7)?.map(Zeroizing::new) else {
            return Ok(Err(broken()));
        };
        let (provenance, shared_by) = match (r.get::<_, i64>(8)?, blob16(get(9)?)) {
            (0 | 1, Ok(None)) => (0, None),
            (2, Ok(Some(sharer))) => (2, Some(sharer)),
            _ => return Ok(Err(broken())),
        };
        let message = if r.get::<_, i64>(10)? == i64::from(EnvelopeType::Edit.as_u8()) {
            let Ok(target) = blob16(get(11)?) else {
                return Ok(Err(broken()));
            };
            let shown = match target {
                Some(target) => shown_target(c, &group_id, seq, &user, &target)?,
                None => None,
            };
            if shown.is_none() {
                continue;
            }
            shown
        } else {
            None
        };
        let entry = encode_entry(&EntryFields {
            group_id: &group_id,
            channel_id: &channel_id,
            epoch,
            seq,
            sender_user: Some(&user),
            sender_device: &device,
            recv_ts,
            envelope: Some(envelope.as_slice()),
            provenance,
            shared_by: shared_by.as_ref(),
        });
        let start = entries.len();
        if (FRAME + start).saturating_add(entry.len()) > budget {
            if walked.is_empty() {
                return Ok(Ok(None));
            }
            break;
        }
        entries.extend_from_slice(&entry);
        walked.push(Walked {
            entry: start..entries.len(),
            group_id,
            seq,
            message,
        });
    }
    let reached: BTreeSet<_> = walked.iter().map(|w| (w.group_id, w.seq)).collect();
    walked.retain(|w| w.message.is_none_or(|m| reached.contains(&(w.group_id, m))));
    // What stays moves up in place: a second copy could take another 64 MiB.
    let (mut len, mut lo, mut hi) = (0, u64::MAX, 0u64);
    for w in &walked {
        entries.copy_within(w.entry.clone(), len);
        len += w.entry.len();
        lo = lo.min(w.seq);
        hi = hi.max(w.seq);
    }
    entries.truncate(len);
    let count = walked.len();
    if count == 0 {
        return Ok(Err(ClientError::new(
            E_CORE_NOT_FOUND,
            "no message inside the depth",
        )));
    }
    Ok(Ok(Some(Taken {
        entries,
        count,
        lo,
        hi,
    })))
}

/// The seqs that a bundle of all of `group` carries, newest first.
#[cfg(test)]
pub(super) fn bundle_seqs(c: &rusqlite::Connection, group: &[u8; 16]) -> Vec<u64> {
    let taken = match take(c, &[*group], 0, BUNDLE_MAX_PLAINTEXT).expect("take") {
        Ok(taken) => taken.expect("the newest entry fits"),
        Err(e) if e.code == E_CORE_NOT_FOUND => return Vec::new(),
        Err(e) => panic!("take: {}", e.code),
    };
    let mut d = Decoder::new(&taken.entries);
    let seqs = (0..taken.count)
        .map(|_| decode_entry(&mut d).expect("an entry").seq)
        .collect();
    d.finish().expect("nothing after the last entry");
    seqs
}

/// The groups a caller names, `[group_id…]`: 1 to `MAX_CHANNEL_GROUPS`, none twice.
fn decode_groups(bytes: &[u8]) -> Result<Vec<[u8; 16]>, ClientError> {
    let groups = decode_strict(bytes, |d| {
        let n = d.array_len()?;
        let mut out = Vec::with_capacity(n.min(MAX_CHANNEL_GROUPS));
        for _ in 0..n {
            out.push(d.bytes_exact::<16>()?);
        }
        Ok(out)
    })
    .map_err(|_| input("channel_groups is not [group_id…]"))?;
    let mut sorted = groups.clone();
    sorted.sort_unstable();
    sorted.dedup();
    if groups.is_empty() || groups.len() > MAX_CHANNEL_GROUPS || sorted.len() != groups.len() {
        return Err(input("channel_groups names 1 to 64 distinct groups"));
    }
    Ok(groups)
}

/// One part of a built bundle, as `history_bundle_build` answers it; its stored bytes borrowed.
struct BuiltPart<'a> {
    stored: &'a [u8],
    blob_id: [u8; 32],
    key: Zeroizing<[u8; 32]>,
    nonce: [u8; 12],
    size: u64,
}

/// The strict inverse of `history_bundle_build`'s answer: 1 to 10 parts, each a stored part at
/// least a tag long whose SHA-256 is its blob id and whose size is its plaintext's, then
/// `lo <= hi` and at least one entry.
fn decode_built(bytes: &[u8]) -> Result<(Vec<BuiltPart<'_>>, u64, u64, u64), ClientError> {
    let bad = || input("built is not a history bundle");
    // `decode_strict` by hand: the parts borrow their stored bytes from `bytes`.
    let mut d = Decoder::new(bytes);
    let (parts, lo, hi, entries) = (|| -> Result<_, CborError> {
        d.array(4)?;
        let n = d.array_len()?;
        let mut parts = Vec::with_capacity(n.min(MAX_ATTACHMENTS));
        for _ in 0..n {
            d.array(5)?;
            parts.push(BuiltPart {
                stored: d.bytes()?,
                blob_id: d.bytes_exact()?,
                key: Zeroizing::new(d.bytes_exact()?),
                nonce: d.bytes_exact()?,
                size: d.uint()?,
            });
        }
        let tail = (d.uint()?, d.uint()?, d.uint()?);
        Ok((parts, tail.0, tail.1, tail.2))
    })()
    .map_err(|_| bad())?;
    d.finish().map_err(|_| bad())?;
    if parts.is_empty() || parts.len() > MAX_ATTACHMENTS || lo > hi || lo == 0 || entries == 0 {
        return Err(bad());
    }
    for p in &parts {
        let len = p.stored.len();
        if len < TAG_LEN || sha256(p.stored) != p.blob_id || p.size != (len - TAG_LEN) as u64 {
            return Err(bad());
        }
    }
    Ok((parts, lo, hi, entries))
}

/// Opens the leading parts of a built bundle until its header `[v = 1, request_id, channel_id,
/// entries-head]` (at most `FRAME` bytes) is read, and requires it to name `request_id`,
/// `channel_id` and `entries` entries; else `E_CORE_INPUT` (review Important 1: every member of
/// the group the type 7 goes to receives the part keys, so a bundle never goes to another
/// channel's group or answers another request). The opened bytes are zeroized.
fn check_header(
    parts: &[BuiltPart<'_>],
    request_id: &[u8; 16],
    channel_id: &[u8],
    entries: u64,
) -> Result<(), ClientError> {
    let bad = || input("the bundle is not for this request and channel");
    let mut head: Zeroizing<Vec<u8>> = Zeroizing::new(Vec::with_capacity(FRAME + 64));
    for p in parts {
        if head.len() >= FRAME {
            break;
        }
        let plain = Zeroizing::new(
            open_blob(&p.key, &p.nonce, &p.blob_id, p.size, p.stored).map_err(|_| bad())?,
        );
        let take = plain.len().min(FRAME - head.len());
        head.extend_from_slice(&plain[..take]);
    }
    let mut d = Decoder::new(&head);
    let ok =
        (|| -> Result<bool, CborError> {
            d.array(4)?;
            let v = d.uint()?;
            let (req, chan) = (d.bytes_exact::<16>()?, d.bytes_exact::<16>()?);
            // The entries' head alone: the input ends inside the entries, so the count is read from
            // the head without the decoder's remaining-bytes bound.
            let count = entries_head(&head[d.position()..])?;
            Ok(v == BUNDLE_V
                && req == *request_id
                && chan.as_slice() == channel_id
                && count == entries)
        })()
        .map_err(|_| bad())?;
    if !ok {
        return Err(bad());
    }
    Ok(())
}

/// The element count of a CBOR array head at the start of `b` (major 4, a definite length).
fn entries_head(b: &[u8]) -> Result<u64, CborError> {
    let first = *b.first().ok_or(CborError::Truncated)?;
    if first >> 5 != 4 {
        return Err(CborError::TypeMismatch {
            expected: "array",
            offset: 0,
        });
    }
    let width = match first & 0x1f {
        n @ 0..=23 => return Ok(u64::from(n)),
        24 => 1,
        25 => 2,
        26 => 4,
        27 => 8,
        _ => return Err(CborError::Truncated),
    };
    let bytes = b.get(1..1 + width).ok_or(CborError::Truncated)?;
    Ok(bytes.iter().fold(0u64, |n, x| (n << 8) | u64::from(*x)))
}

impl ClientCore {
    /// Builds a history bundle for one joiner's request (protocol/06 § History bundle) and answers
    /// `[[[part_stored, blob_id, key, nonce, size]…], lo, hi, entries]`.
    ///
    /// `channel_groups` is `[group_id…]`, the channel's groups: 1 to 64, none twice, each a text
    /// group this device holds (else `E_CORE_NOT_FOUND`), all of one channel. `depth_days` is the
    /// channel's depth (ruling R72): -1 takes every row, a positive count the rows received at or
    /// after `now − days`; 0 (sharing off) and any other negative are `E_CORE_INPUT`: the caller
    /// never builds for a channel that shares nothing. The rows are taken newest first and stop
    /// at 10 000 entries or 64 MiB of plaintext (`take`). An edit goes only when its message, by the
    /// same author, is shown here and goes in the same bundle. A joiner never receives an empty
    /// bundle, so a depth holding no row that goes is `E_CORE_NOT_FOUND`.
    ///
    /// The plaintext `[v = 1, request_id, channel_id, entries]` is cut into consecutive slices of
    /// at most `max_part − 16` bytes, each sealed as an attachment (`04` § Attachments) under its
    /// own fresh key and nonce, so every stored part is at most `max_part` bytes (the instance's
    /// `blobs.max_blob_bytes`). A type 7 carries at most 10 parts, so the plaintext also stops at
    /// ten parts; a `max_part` of 16 or less is `E_CORE_INPUT`, and one too small for the newest
    /// entry in ten parts is `E_CORE_LIMIT`. `lo` and `hi` are the least and greatest `seq`
    /// among the entries. Nothing is written.
    pub fn history_bundle_build(
        &mut self,
        request_id: &[u8; 16],
        channel_groups: &[u8],
        depth_days: i64,
        now: u64,
        max_part: u64,
    ) -> Result<Vec<u8>, ClientError> {
        self.own()?;
        let now = checked("now", now)?;
        let since = match depth_days {
            -1 => 0,
            d if d > 0 => now.saturating_sub(d.saturating_mul(DAY as i64)).max(0),
            _ => return Err(input("depth_days is -1 or a positive day count")),
        };
        if max_part <= TAG_LEN as u64 {
            return Err(input("max_part leaves no room for a part"));
        }
        let groups = decode_groups(channel_groups)?;
        let slice = usize::try_from(max_part - TAG_LEN as u64)
            .unwrap_or(usize::MAX)
            .min(BUNDLE_MAX_PLAINTEXT);
        let budget = slice
            .saturating_mul(MAX_ATTACHMENTS)
            .min(BUNDLE_MAX_PLAINTEXT);
        let (channel_id, taken) = self.read(|c| {
            let mut channel: Option<Vec<u8>> = None;
            for g in &groups {
                let Some(row) = group_row(c, g)? else {
                    return Ok(Err(ClientError::new(E_CORE_NOT_FOUND, "group is not held")));
                };
                if row.kind != 0 {
                    return Ok(Err(input("not a text group")));
                }
                if channel.as_ref().is_some_and(|t| *t != row.target_id) {
                    return Ok(Err(input("the groups are not of one channel")));
                }
                channel = Some(row.target_id);
            }
            let Some(Ok(channel)) = channel.map(|t| <[u8; 16]>::try_from(t.as_slice())) else {
                return Ok(Err(ClientError::new(
                    E_CORE_STORAGE,
                    "app_groups is malformed",
                )));
            };
            Ok(take(c, &groups, since, budget)?.map(|t| (channel, t)))
        })??;
        let taken = taken.ok_or_else(|| {
            ClientError::new(
                E_CORE_LIMIT,
                "the newest message does not fit the bundle's parts",
            )
        })?;

        let mut plain = Encoder::with_capacity(taken.entries.len() + FRAME);
        plain
            .array(4)
            .uint(BUNDLE_V)
            .bytes(request_id)
            .bytes(&channel_id)
            .array(taken.count)
            .raw(&taken.entries);
        let plain = Zeroizing::new(plain.into_vec());
        drop(taken.entries);
        let slices = plain.chunks(slice);
        if slices.len() > MAX_ATTACHMENTS {
            // `take` keeps the plaintext within ten slices; this only holds the line.
            return Err(ClientError::new(
                E_CORE_LIMIT,
                "the bundle needs too many parts",
            ));
        }
        let mut out = Encoder::with_capacity(plain.len() + slices.len() * 128 + 32);
        out.array(4).array(slices.len());
        for part in slices {
            let key = Zeroizing::new(random::<32>(self)?);
            let nonce = random::<12>(self)?;
            let stored = seal_blob(&key, &nonce, part);
            out.array(5)
                .bytes(&stored)
                .bytes(&blob_id(&stored))
                .bytes(key.as_slice())
                .bytes(&nonce)
                .uint(part.len() as u64);
        }
        out.uint(taken.lo).uint(taken.hi).uint(taken.count as u64);
        Ok(out.into_vec())
    }

    /// Queues the type-7 history envelope for a built bundle (protocol/04 § History envelopes) in
    /// `group_id`'s outbox and answers `[msg_id]`. `built` is `history_bundle_build`'s answer,
    /// checked strictly (`E_CORE_INPUT` otherwise): each part becomes one history attachment
    /// (`mime = "application/vnd.dilla.history"`, `name = ""`, no `w`, `h` or `thumb`) and the
    /// body names `request_id`, `joiner_device`, `group_id` and the bundle's `lo`, `hi` and entry
    /// count. The group must be a held text group (`E_CORE_NOT_FOUND`, `E_CORE_INPUT`), active
    /// (`E_CORE_STATE`) and not send-blocked. The bundle's sealed header must name `request_id`,
    /// the group's channel and the entry count (`check_header`, else `E_CORE_INPUT`): every
    /// member of the group receives the part keys. `send_encrypt` uploads the row as class 2 and
    /// `send_confirm` stores it out of sight like any type 7; `send_prepare` still refuses type 7.
    /// The row is queued after the group's queued rows (`queue_seq`); its `created` is the newest of theirs.
    pub fn history_envelope(
        &mut self,
        group_id: &[u8; 16],
        request_id: &[u8; 16],
        joiner_device: &[u8; 16],
        built: &[u8],
    ) -> Result<Vec<u8>, ClientError> {
        self.own()?;
        let (parts, lo_seq, hi_seq, entries) = decode_built(built)?;
        let row = self
            .read(|c| group_row(c, group_id))?
            .ok_or_else(|| ClientError::new(E_CORE_NOT_FOUND, "group is not held"))?;
        if row.kind != 0 {
            return Err(input("not a text group"));
        }
        if row.state != STATE_ACTIVE {
            return Err(ClientError::new(
                E_CORE_STATE,
                format!("group state {}", row.state),
            ));
        }
        if let Some(code) = self.send_block_code(group_id)? {
            return Err(ClientError::new(code, ""));
        }
        check_header(&parts, request_id, &row.target_id, entries)?;
        let msg_id = random::<16>(self)?;
        let k_f = random::<32>(self)?;
        let mut env = Envelope {
            v: 1,
            msg_id: MsgId::from_bytes(msg_id),
            kind: EnvelopeType::History,
            thread_id: None,
            reply_to: None,
            body: HistoryBody {
                request_id: *request_id,
                joiner_device: *joiner_device,
                group_id: *group_id,
                lo_seq,
                hi_seq,
                entries,
            }
            .to_body(),
            attachments: parts
                .iter()
                .map(|p| Attachment {
                    blob_id: p.blob_id,
                    key: *p.key,
                    nonce: p.nonce,
                    size: p.size,
                    mime: HISTORY_MIME.to_owned(),
                    w: None,
                    h: None,
                    thumb: None,
                    name: String::new(),
                })
                .collect(),
            previews: Vec::new(),
            k_f,
        };
        drop(parts);
        let encoded = env.validate().and_then(|()| env.encode());
        // The part keys' and `k_f`'s copies in the envelope are wiped whether or not it encoded;
        // only the stored envelope (`bytes`, itself zeroized on drop) keeps them.
        for a in &mut env.attachments {
            a.key.zeroize();
        }
        env.k_f.zeroize();
        drop(env);
        let bytes = Zeroizing::new(encoded?);
        self.write(|_, u| {
            u.with_conn(|c| {
                c.execute(
                    "INSERT INTO app_outbox(msg_id,group_id,envelope,created,state,queue_seq) \
                     VALUES(?1,?2,?3,(SELECT COALESCE(MAX(created),0) FROM app_outbox \
                     WHERE group_id=?2),0,(SELECT COALESCE(MAX(queue_seq),0)+1 FROM app_outbox))",
                    params![msg_id.as_slice(), group_id.as_slice(), bytes.as_slice()],
                )?;
                Ok(())
            })?;
            Ok(())
        })?;
        let mut e = Encoder::new();
        e.array(1).bytes(&msg_id);
        Ok(e.into_vec())
    }

    /// Describes the type-7 history envelope this device holds at `(group_id, seq)` (accepted,
    /// status ok), so the client can decide before it downloads anything:
    /// `[request_id, joiner_device, lo, hi, total_size, [[blob_id, size]…], sender_user,
    /// sender_device]`, where `size` is each part's plaintext length and `total_size` the stored
    /// bytes of all parts (each part's `size` plus its 16-byte tag). No part key is answered.
    /// `E_CORE_NOT_FOUND` when no held type 7 is there; `E_CORE_INPUT` when its body names
    /// another group than the one it came in.
    pub fn history_offer(&self, group_id: &[u8; 16], seq: u64) -> Result<Vec<u8>, ClientError> {
        self.own()?;
        let seq = checked("seq", seq)?;
        let row: Option<[Option<Vec<u8>>; 3]> = self.read(|c| {
            c.query_row(
                "SELECT envelope, sender_user, sender_device FROM app_messages \
                 WHERE group_id = ?1 AND seq = ?2 AND type = 7 AND status = 0",
                params![group_id.as_slice(), seq],
                |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?]),
            )
            .optional()
            .map_err(Into::into)
        })?;
        let Some([Some(envelope), user, device]) = row else {
            return Err(ClientError::new(
                E_CORE_NOT_FOUND,
                "no history envelope is held there",
            ));
        };
        let envelope = Zeroizing::new(envelope);
        let (Ok(Some(user)), Ok(Some(device))) = (blob16(user), blob16(device)) else {
            return Err(broken());
        };
        let (body, mut env) = history_of(&envelope).ok_or_else(broken)?;
        let parts: Vec<([u8; 32], u64)> = env
            .attachments
            .iter()
            .map(|a| (a.blob_id, a.size))
            .collect();
        wipe(&mut env);
        if body.group_id != *group_id {
            return Err(input("the history envelope names another group"));
        }
        let total = parts.iter().fold(0u64, |t, (_, size)| {
            t.saturating_add(size.saturating_add(TAG_LEN as u64))
        });
        let mut e = Encoder::new();
        e.array(8)
            .bytes(&body.request_id)
            .bytes(&body.joiner_device)
            .uint(body.lo_seq)
            .uint(body.hi_seq)
            .uint(total)
            .array(parts.len());
        for (blob_id, size) in &parts {
            e.array(2).bytes(blob_id).uint(*size);
        }
        e.bytes(&user).bytes(&device);
        Ok(e.into_vec())
    }

    /// The type-7 history envelopes this device holds in `group_id` (accepted, status ok) whose body
    /// names this device as the joiner and the group they came in (Task 26, the joiner's trigger):
    /// `[[seq, request_id, sender_user, sender_device, imported]…]`, by seq. The sender is the
    /// MLS-authenticated one the row was stored under; `imported` is 1 when the group holds a row
    /// that sender shared (provenance 2) inside the type 7's `[lo, hi]`, or held one that did not
    /// stay ([`emptied`]), so an import that already ran is not fetched again after a restart. Only
    /// stored bodies are read: no envelope, no part key.
    pub fn history_held(&self, group_id: &[u8; 16]) -> Result<Vec<u8>, ClientError> {
        let own = self.own()?;
        type Row = (i64, String, Option<Vec<u8>>, Option<Vec<u8>>);
        let rows: Vec<Row> = self.read(|c| {
            // A type 7 is never a mention, so the mentions index serves the scan.
            let mut q = c.prepare(
                "SELECT seq, body, sender_user, sender_device FROM app_messages \
                 WHERE group_id = ?1 AND mention = 0 AND type = 7 AND status = 0 ORDER BY seq",
            )?;
            q.query_map([group_id.as_slice()], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })?
            .collect::<Result<_, _>>()
            .map_err(Into::into)
        })?;
        let mut held = Vec::new();
        for (seq, body, user, device) in rows {
            let Ok(body) = HistoryBody::parse(&body) else {
                continue;
            };
            let (Ok(Some(user)), Ok(Some(device)), Ok(seq)) =
                (blob16(user), blob16(device), u64::try_from(seq))
            else {
                continue;
            };
            if body.joiner_device != own.device_id || body.group_id != *group_id {
                continue;
            }
            let (lo, hi) = (
                i64::try_from(body.lo_seq).unwrap_or(i64::MAX),
                i64::try_from(body.hi_seq).unwrap_or(i64::MAX),
            );
            let imported = self.read(|c| {
                c.query_row(
                    "SELECT 1 FROM app_messages WHERE group_id = ?1 AND seq BETWEEN ?2 AND ?3 \
                     AND provenance = 2 AND shared_by = ?4 LIMIT 1",
                    params![group_id.as_slice(), lo, hi, user.as_slice()],
                    |_| Ok(()),
                )
                .optional()
                .map_err(StorageError::from)
                .and_then(|row| {
                    Ok(row.is_some() || schema::meta_has(c, &emptied(&body.request_id, &user))?)
                })
            })?;
            held.push((seq, body.request_id, user, device, imported));
        }
        let mut e = Encoder::new();
        e.array(held.len());
        for (seq, request, user, device, imported) in &held {
            e.array(5)
                .uint(*seq)
                .bytes(request)
                .bytes(user)
                .bytes(device)
                .uint(u64::from(*imported));
        }
        Ok(e.into_vec())
    }

    /// Verifies and imports a downloaded history bundle (protocol/04 § Franking, the joiner's
    /// check; protocol/06 § History bundle) and answers `[imported, dropped, [[group_id, lo,
    /// hi]…]]`.
    ///
    /// `parts` is `[stored…]`, the downloaded parts in order; they must be exactly the parts of a
    /// type 7 this device holds (accepted) in `group_id` that answers `request_id` for this device
    /// and names that group, the earliest such held type 7 of `group_id` sent by `sharer_user`: a
    /// re-sent copy comes later in the group and never makes its sender the sharer (`E_CORE_INPUT`
    /// when the earliest envelope with these parts has another sender, `E_CORE_NOT_FOUND` when
    /// none is held). Seqs are per group, so only `group_id`'s envelopes are compared: a copy in
    /// another group can neither block nor decide the import (Task 26 re-review N1).
    /// `fingerprints` is `[[group_id, [[seq, epoch, uploader_user, uploader_device, C, T,
    /// recv_ts]…]]…]`, the
    /// instance's fingerprint rows for the request (`09` § History), each group once, seqs
    /// strictly ascending, at most 100 000 rows (`E_CORE_LIMIT`). The bundle is refused whole
    /// (`E_CORE_INPUT`, nothing stored) when a part does not open, its sealed header does not
    /// name `request_id`, the type 7's channel and its entry count, or it is not the strict layout.
    ///
    /// Each entry is then checked on its own and dropped (counted, never stored) when it fails any
    /// check: the strict entry and envelope decode (types 0 to 6 only); its seq inside the type
    /// 7's `[lo, hi]`; its channel and group (a text group of the type 7's channel this device
    /// holds); a fingerprint row at its `(group_id, seq)` whose `C` equals the one recomputed from
    /// its envelope and `k_f`, and whose uploader user, uploader device, epoch and `recv_ts`
    /// equal the entry's (decision 11, ruling R78); and its sender device listed in the sender
    /// user's signed device-list history (`trust::shared_sender`, fail closed; with no list that
    /// vouches for the user yet, kept unseen until `device_list_ingest` stores one). A verified
    /// entry is stored as shared history: provenance 2, `shared_by` the authenticated sharer
    /// (ruling R79; the bundle's own `shared_by` is ignored), the fingerprint's `T` as its
    /// franking tag, never unread and never a mention, and folded. The sender rule (protocol/04
    /// § Envelope) comes last: a type-0 body over 4 000 bytes is stored only from an account the
    /// instance attests as a Bot, dropped from one attested as anything else, and, with no
    /// attestation held yet, kept unseen (counted as neither, its seq a gap) until
    /// `account_kind_ingest` learns the kind.
    /// It never replaces a held row of any rank (live and restored outrank shared; a removal or
    /// deletion always wins), so an entry at a seq already held counts as neither.
    ///
    /// After the last entry, a stored edit whose message is neither shown here nor waiting (for its
    /// sender's attestation or signed list) is removed again and counted as dropped, its seq a gap:
    /// an older sharer sends such an edit, and its message may have been removed. The edit of a post
    /// that waits for the attestation goes when `account_kind_ingest` does not store the post.
    ///
    /// Gaps are per group: a fingerprint row of a group, inside the seq range of that group's own
    /// entries (and the type 7's `[lo, hi]`), at a seq this device holds nothing for, is missing.
    /// Each run of missing rows is one gap; the group's stored gaps (`app_history_gaps`) are
    /// merged with them less what is now held, and answered for every group the bundle covers.
    pub fn history_import(
        &mut self,
        request_id: &[u8; 16],
        group_id: &[u8; 16],
        sharer_user: &[u8; 16],
        parts: &[u8],
        fingerprints: &[u8],
    ) -> Result<Vec<u8>, ClientError> {
        let own = self.own()?;
        let stored = decode_parts(parts)?;
        let prints = decode_prints(fingerprints)?;
        let ids: Vec<[u8; 32]> = stored.iter().map(|p| blob_id(p)).collect();
        let held = match self
            .read(|c| find_held(c, request_id, group_id, &own.device_id, sharer_user, &ids))?
        {
            Found::Held(held) => held,
            Found::OtherSender => {
                return Err(input("the sharer did not send this history envelope"));
            }
            Found::Nothing => {
                return Err(ClientError::new(
                    E_CORE_NOT_FOUND,
                    "no held history envelope names these parts",
                ));
            }
        };
        let row = self
            .read(|c| group_row(c, &held.group_id))?
            .ok_or_else(|| ClientError::new(E_CORE_NOT_FOUND, "group is not held"))?;
        if row.kind != 0 {
            return Err(input("not a text group"));
        }
        let channel = <[u8; 16]>::try_from(row.target_id.as_slice())
            .map_err(|_| ClientError::new(E_CORE_STORAGE, "app_groups is malformed"))?;
        let plain_len = held
            .parts
            .iter()
            .try_fold(0usize, |t, p| t.checked_add(usize::try_from(p.3).ok()?))
            .filter(|n| *n <= BUNDLE_MAX_PLAINTEXT)
            .ok_or_else(|| ClientError::new(E_CORE_LIMIT, "the bundle is too large"))?;
        let built: Vec<BuiltPart<'_>> = stored
            .iter()
            .zip(&held.parts)
            .map(|(s, (blob_id, key, nonce, size))| BuiltPart {
                stored: s,
                blob_id: *blob_id,
                key: key.clone(),
                nonce: *nonce,
                size: *size,
            })
            .collect();
        check_header(&built, request_id, &channel, held.body.entries)?;
        let plain = open_parts(&built, plain_len)?;
        drop(built);
        let raw = split_entries(&plain)?;
        let imp = Import {
            request: request_id,
            own_user: &own.user_id,
            own_device: &own.device_id,
            sharer: sharer_user,
            channel: &channel,
            prints: &prints,
            lo: held.body.lo_seq,
            hi: held.body.hi_seq,
        };
        self.write(|_, u| {
            let rec = ready_record(u)?;
            let own_list =
                DeviceList::decode(&rec.device_list).map_err(|_| malformed(schema::IDENTITY))?;
            Ok(u.with_conn(|c| import_entries(c, &imp, &own_list, &raw))?)
        })
    }

    /// Whether this device saw `(user, device)` join `group_id` at `join_epoch` (Task 25 fix rounds
    /// 1 and 2): `[added_at_epoch, held_before, joined_after]`, each 0 or 1. `added_at_epoch` is 1
    /// when a commit this device applied at `join_epoch` added a leaf of that user and device, the
    /// user holding no leaf of the group before it (`app_leaf_seen`, `observed`). `held_before` is 1
    /// when the user came into the group before `join_epoch` (`app_leaf_added`), held a leaf before
    /// it, or was first met at or before it in a Welcome, a join or an earlier tree. `joined_after`
    /// is 1 when another user came in at `join_epoch` or later (added with the joiner, added later,
    /// or added back after a removal) or was first met then: a type 7 sent now would also reach
    /// them, so the request is not one lone newcomer's. A request's joiner is new only when the
    /// answer is `[1, 0, 0]`; a leaf from before the tables existed has no row and proves nothing.
    pub fn history_joined_at(
        &self,
        group_id: &[u8; 16],
        user: &[u8; 16],
        device: &[u8; 16],
        join_epoch: u64,
    ) -> Result<Vec<u8>, ClientError> {
        self.own()?;
        let epoch = checked("join_epoch", join_epoch)?;
        let (added, before, after) = self.read(|c| joined_at(c, group_id, user, device, epoch))?;
        let mut e = Encoder::new();
        e.array(3)
            .uint(u64::from(added))
            .uint(u64::from(before))
            .uint(u64::from(after));
        Ok(e.into_vec())
    }
}

/// A leaf as `app_leaf_seen` keys it: user, device, signature key.
pub(super) type SeenLeaf = ([u8; 16], [u8; 16], [u8; 32]);

/// Records the leaves of a group's tree at `epoch` in `app_leaf_seen`, keeping the first sighting of
/// each. `before` is the tree the commit just applied started from, `None` for a tree this device met
/// whole (a Welcome, an external join). A leaf of `after` is `observed` only when `before` is known,
/// lacks it, and holds no leaf of its user: a replaced leaf of a member (a new signature key) is never
/// an add. The leaves of `before` are recorded at the epoch before, unobserved, so a member whose rows
/// predate the table is never taken for a newcomer by a later commit.
pub(super) fn record_leaves(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    epoch: u64,
    before: Option<&[SeenLeaf]>,
    after: &[SeenLeaf],
) -> Result<(), StorageError> {
    let epoch = i64::try_from(epoch).map_err(|_| StorageError::Codec("epoch overflow".into()))?;
    let mut insert = c.prepare_cached(
        "INSERT OR IGNORE INTO app_leaf_seen \
         (group_id,user_id,device_id,signature_key,first_epoch,observed) VALUES(?1,?2,?3,?4,?5,?6)",
    )?;
    if let Some(before) = before {
        for (user, device, sig) in before {
            insert.execute(params![
                group_id.as_slice(),
                user.as_slice(),
                device.as_slice(),
                sig.as_slice(),
                (epoch - 1).max(0),
                0
            ])?;
        }
    }
    for leaf in after {
        let (user, device, sig) = leaf;
        let observed = before.is_some_and(|b| !b.contains(leaf) && !b.iter().any(|l| l.0 == *user));
        insert.execute(params![
            group_id.as_slice(),
            user.as_slice(),
            device.as_slice(),
            sig.as_slice(),
            epoch,
            i64::from(observed)
        ])?;
    }
    // The add events (fix round 2): every user of `after` who held no leaf in `before`, a first add
    // and a re-add alike; in a tree met whole, every user.
    let mut added = c.prepare_cached(
        "INSERT OR IGNORE INTO app_leaf_added (group_id,user_id,epoch) VALUES(?1,?2,?3)",
    )?;
    for (user, _, _) in after {
        if before.is_none_or(|b| !b.iter().any(|l| l.0 == *user)) {
            added.execute(params![group_id.as_slice(), user.as_slice(), epoch])?;
        }
    }
    Ok(())
}

/// [`ClientCore::history_joined_at`] on a connection: `(added_at_epoch, held_before, joined_after)`.
pub(super) fn joined_at(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    user: &[u8; 16],
    device: &[u8; 16],
    epoch: i64,
) -> Result<(bool, bool, bool), StorageError> {
    // Another user came in at the joiner's epoch (a co-add) or later (a first add or a re-add), or
    // was first met there or later: the type 7 would reach them too.
    let after: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM app_leaf_added WHERE group_id=?1 AND user_id<>?2 AND epoch>=?3) \
         OR EXISTS(SELECT 1 FROM app_leaf_seen WHERE group_id=?1 AND user_id<>?2 \
           AND (first_epoch>?3 OR (observed=0 AND first_epoch>=?3)))",
        params![group_id.as_slice(), user.as_slice(), epoch],
        |r| r.get(0),
    )?;
    let added: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM app_leaf_seen WHERE group_id=?1 AND user_id=?2 AND device_id=?3 \
         AND first_epoch=?4 AND observed=1)",
        params![group_id.as_slice(), user.as_slice(), device.as_slice(), epoch],
        |r| r.get(0),
    )?;
    // The joiner came in earlier (an add event before the epoch) or held a leaf before it.
    let before: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM app_leaf_added WHERE group_id=?1 AND user_id=?2 AND epoch<?3) \
         OR EXISTS(SELECT 1 FROM app_leaf_seen WHERE group_id=?1 AND user_id=?2 \
           AND (first_epoch<?3 OR (observed=0 AND first_epoch<=?3)))",
        params![group_id.as_slice(), user.as_slice(), epoch],
        |r| r.get(0),
    )?;
    Ok((added, before, after))
}

// ---------------------------------------------------------------------------------------------
// The joiner's side (Task 24): verifying and importing a bundle.

/// The reason a gap row carries in the timeline (`gap_views`).
pub(super) const GAP_REASON: &str = "E_HISTORY_GAP";
/// The reason of the row that stands for shared messages which wait for the signed device list of a sender who can still
/// be asked for it ([`gap_views`]).
const UNCHECKED_REASON: &str = "E_HISTORY_UNCHECKED";
/// The most fingerprint rows one import reads.
const MAX_PRINTS: usize = 100_000;

fn bad(expected: &'static str) -> CborError {
    CborError::TypeMismatch {
        expected,
        offset: 0,
    }
}

/// SQLite stores a signed 64-bit integer: a larger seq is refused rather than wrapped.
fn fits(v: u64) -> bool {
    i64::try_from(v).is_ok()
}

/// One fingerprint row of the instance (protocol/02 § Retention, fingerprint rows), by its seq.
struct Print {
    epoch: u64,
    user: [u8; 16],
    device: [u8; 16],
    c: [u8; 32],
    t: [u8; 32],
    recv_ts: u64,
}

/// The fingerprint rows of each group, by seq.
type Prints = std::collections::BTreeMap<[u8; 16], std::collections::BTreeMap<u64, Print>>;

/// `[[group_id, [[seq, epoch, uploader_user, uploader_device, C, T, recv_ts]…]]…]`: 1 to 64 groups, none twice,
/// each group's seqs strictly ascending, positive and in range; at most `MAX_PRINTS` rows in all
/// (`E_CORE_LIMIT`), else `E_CORE_INPUT`.
fn decode_prints(bytes: &[u8]) -> Result<Prints, ClientError> {
    let mut over = false;
    let prints = decode_strict(bytes, |d| {
        let n = d.array_len()?;
        if n == 0 || n > MAX_CHANNEL_GROUPS {
            return Err(bad("1 to 64 groups"));
        }
        let mut out = Prints::new();
        let mut total = 0usize;
        for _ in 0..n {
            d.array(2)?;
            let group: [u8; 16] = d.bytes_exact()?;
            let m = d.array_len()?;
            total = total.saturating_add(m);
            if total > MAX_PRINTS {
                over = true;
                return Err(bad("at most 100 000 rows"));
            }
            let mut rows = std::collections::BTreeMap::new();
            let mut last = 0u64;
            for _ in 0..m {
                d.array(7)?;
                let seq = d.uint()?;
                let print = Print {
                    epoch: d.uint()?,
                    user: d.bytes_exact()?,
                    device: d.bytes_exact()?,
                    c: d.bytes_exact()?,
                    t: d.bytes_exact()?,
                    recv_ts: d.uint()?,
                };
                if seq <= last || !fits(seq) {
                    return Err(bad("seqs strictly ascending"));
                }
                last = seq;
                rows.insert(seq, print);
            }
            if out.insert(group, rows).is_some() {
                return Err(bad("each group once"));
            }
        }
        Ok(out)
    });
    prints.map_err(|_| {
        if over {
            ClientError::new(E_CORE_LIMIT, "too many fingerprint rows")
        } else {
            input("fingerprints is not [[group_id, [[seq, epoch, user, device, C, T, recv_ts]…]]…]")
        }
    })
}

/// `[stored…]`: 1 to 10 parts, borrowed from `bytes`.
fn decode_parts(bytes: &[u8]) -> Result<Vec<&[u8]>, ClientError> {
    let wrong = || input("parts is not [stored…]");
    let mut d = Decoder::new(bytes);
    let parts = (|| -> Result<Vec<&[u8]>, CborError> {
        let n = d.array_len()?;
        let mut out = Vec::with_capacity(n.min(MAX_ATTACHMENTS));
        for _ in 0..n {
            out.push(d.bytes()?);
        }
        Ok(out)
    })()
    .map_err(|_| wrong())?;
    d.finish().map_err(|_| wrong())?;
    if parts.is_empty() || parts.len() > MAX_ATTACHMENTS {
        return Err(wrong());
    }
    Ok(parts)
}

/// A decoded type 7 and its body; `None` when it is not one.
fn history_of(bytes: &[u8]) -> Option<(HistoryBody, Envelope)> {
    let mut env = Envelope::decode(bytes).ok()?;
    let body = (env.kind == EnvelopeType::History)
        .then(|| HistoryBody::parse(&env.body).ok())
        .flatten();
    match body {
        Some(body) => Some((body, env)),
        None => {
            wipe(&mut env);
            None
        }
    }
}

/// Wipes the part keys and `k_f` of a decoded envelope.
fn wipe(env: &mut Envelope) {
    for a in &mut env.attachments {
        a.key.zeroize();
    }
    env.k_f.zeroize();
}

/// One part of a held type 7: `(blob_id, key, nonce, size)`.
type HeldPart = ([u8; 32], Zeroizing<[u8; 32]>, [u8; 12], u64);

/// The held type 7 an import opens: its group, its body, and per part
/// `(blob_id, key, nonce, size)`.
struct Held {
    group_id: [u8; 16],
    body: HistoryBody,
    parts: Vec<HeldPart>,
}

/// What `find_held` found.
enum Found {
    /// The sharer's type 7.
    Held(Held),
    /// Only another member's copy (every member decrypts the type 7 and can re-send it).
    OtherSender,
    Nothing,
}

/// The earliest accepted type 7 (status ok) of `group` that answers `request_id` for `own_device`,
/// names the group it came in, and lists exactly the parts `ids`, in order; it must have been sent by
/// `sharer`. A replacement claimant's type 7 names other parts, so each bundle finds its own
/// envelope. Every member decrypts a type 7 and can re-send it, but a copy always comes after
/// the original: a later copy cannot block the original sender's import, and the copier can never
/// be named the sharer (Task 26 review I2, the earliest-sender ruling), even when the instance
/// names the copier as the request's claimant (`OtherSender`).
fn find_held(
    c: &rusqlite::Connection,
    request_id: &[u8; 16],
    group: &[u8; 16],
    own_device: &[u8; 16],
    sharer: &[u8; 16],
    ids: &[[u8; 32]],
) -> Result<Found, StorageError> {
    let hex: String = request_id.iter().map(|b| format!("{b:02x}")).collect();
    // Seqs are per group: "earliest" is taken in the importing group only.
    let mut stmt = c.prepare(
        "SELECT group_id, sender_user, envelope FROM app_messages WHERE group_id = ?2 \
         AND type = 7 AND status = 0 AND envelope IS NOT NULL AND substr(body, 4, 32) = ?1 \
         ORDER BY seq ASC",
    )?;
    let mut rows = stmt.query(params![hex, group.as_slice()])?;
    while let Some(r) = rows.next()? {
        let envelope = Zeroizing::new(r.get::<_, Vec<u8>>(2)?);
        let (Ok(Some(group_id)), Ok(Some(sender_user))) = (
            blob16(r.get::<_, Option<Vec<u8>>>(0)?),
            blob16(r.get::<_, Option<Vec<u8>>>(1)?),
        ) else {
            continue;
        };
        let Some((body, mut env)) = history_of(&envelope) else {
            continue;
        };
        let matches = body.request_id == *request_id
            && body.joiner_device == *own_device
            && body.group_id == group_id
            && env.attachments.len() == ids.len()
            && env
                .attachments
                .iter()
                .zip(ids)
                .all(|(a, id)| a.blob_id == *id);
        let parts = matches.then(|| {
            env.attachments
                .iter()
                .map(|a| (a.blob_id, Zeroizing::new(a.key), a.nonce, a.size))
                .collect()
        });
        wipe(&mut env);
        // The earliest envelope with these parts decides: its sender is the bundle's sharer.
        match parts {
            Some(_) if sender_user != *sharer => return Ok(Found::OtherSender),
            Some(parts) => {
                return Ok(Found::Held(Held {
                    group_id,
                    body,
                    parts,
                }));
            }
            None => {}
        }
    }
    Ok(Found::Nothing)
}

/// Opens every part (`04` § Attachments) into one plaintext of `len` bytes, allocated once so no
/// unzeroized copy is left behind by a reallocation; `E_CORE_INPUT` when a part does not open.
fn open_parts(parts: &[BuiltPart<'_>], len: usize) -> Result<Zeroizing<Vec<u8>>, ClientError> {
    let mut plain = Zeroizing::new(Vec::with_capacity(len));
    for p in parts {
        let opened = Zeroizing::new(
            open_blob(&p.key, &p.nonce, &p.blob_id, p.size, p.stored)
                .map_err(|_| input("a part of the bundle does not open"))?,
        );
        if plain.len() + opened.len() > len {
            return Err(input("a part of the bundle does not open"));
        }
        plain.extend_from_slice(&opened);
    }
    Ok(plain)
}

/// The entries of a bundle plaintext `[v, request_id, channel_id, entries]` (its header already
/// checked), each as its raw bytes, so each is decoded and judged on its own; at most
/// `BUNDLE_MAX_ENTRIES`, and nothing after them (`E_CORE_INPUT` otherwise).
fn split_entries(plain: &[u8]) -> Result<Vec<&[u8]>, ClientError> {
    let wrong = || input("the bundle is not the strict layout");
    let mut d = Decoder::new(plain);
    let raw = (|| -> Result<Vec<&[u8]>, CborError> {
        d.array(4)?;
        d.uint()?;
        d.bytes_exact::<16>()?;
        d.bytes_exact::<16>()?;
        let n = d.array_len()?;
        if n > BUNDLE_MAX_ENTRIES {
            return Err(bad("at most 10 000 entries"));
        }
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            out.push(d.skip()?);
        }
        Ok(out)
    })()
    .map_err(|_| wrong())?;
    d.finish().map_err(|_| wrong())?;
    Ok(raw)
}

/// What one import checks its entries against.
struct Import<'a> {
    request: &'a [u8; 16],
    own_user: &'a [u8; 16],
    own_device: &'a [u8; 16],
    sharer: &'a [u8; 16],
    channel: &'a [u8; 16],
    prints: &'a Prints,
    lo: u64,
    hi: u64,
}

/// `app_meta`: the bundle of this request from this sharer was imported, and no row tells it: nothing of it stayed but
/// edits that had no message, or what stayed waits unseen (`app_awaiting_kind`) and needs no bundle any more.
fn emptied(request: &[u8; 16], sharer: &[u8; 16]) -> String {
    format!("history_emptied:{}{}", hex(request), hex(sharer))
}

/// What became of one entry.
enum Fate {
    /// Verified and stored as shared history, an envelope of this kind.
    Imported(EnvelopeType),
    /// Verified, but its seq is held already (a row of any rank, or a removal): nothing changes.
    Held,
    /// A check failed: never stored.
    Dropped,
    /// Verified, but a body only a Bot may send from an account this device holds no
    /// attestation for: kept unseen in `app_awaiting_kind` (counted as neither, its seq a gap).
    Awaiting,
    /// Every check passed that can be made without the signed list of its sender, which is missing: kept unseen in
    /// `app_awaiting_kind` too. Counted as neither, and no stored gap: what is said of it is decided when the timeline is
    /// read ([`gap_views`]).
    Unlisted,
}

/// Judges and stores the entries in the caller's write unit, removes the edits that came without their message, then
/// works out each group's gaps; answers `[imported, dropped, [[group_id, lo, hi]…]]`.
fn import_entries(
    c: &rusqlite::Connection,
    imp: &Import<'_>,
    own_list: &DeviceList,
    raw: &[&[u8]],
) -> Result<Vec<u8>, StorageError> {
    let (mut imported, mut dropped) = (0u64, 0u64);
    let mut waits = false;
    let mut of_no_kind = BTreeSet::new();
    let mut edits = Vec::new();
    // Each group's own entry range: gaps are never judged against another group's range.
    let mut ranges: std::collections::BTreeMap<[u8; 16], (u64, u64)> =
        std::collections::BTreeMap::new();
    for bytes in raw {
        let mut d = Decoder::new(bytes);
        let entry = match decode_entry(&mut d) {
            Ok(entry) if d.finish().is_ok() => entry,
            _ => {
                dropped += 1;
                continue;
            }
        };
        if imp.prints.contains_key(&entry.group_id) && (imp.lo..=imp.hi).contains(&entry.seq) {
            let r = ranges
                .entry(entry.group_id)
                .or_insert((entry.seq, entry.seq));
            r.0 = r.0.min(entry.seq);
            r.1 = r.1.max(entry.seq);
        }
        match import_entry(c, imp, own_list, &entry)? {
            Fate::Imported(kind) => {
                imported += 1;
                if kind == EnvelopeType::Edit {
                    edits.push((entry.group_id, entry.seq));
                }
            }
            Fate::Held => {}
            Fate::Awaiting => {
                waits = true;
                of_no_kind.insert((entry.group_id, entry.seq));
            }
            Fate::Unlisted => {
                waits = true;
                close_gap(c, &entry.group_id, entry.seq)?;
            }
            Fate::Dropped => dropped += 1,
        }
    }
    // A bundle is newest first, so an edit comes before its message: only now is it known to have none.
    let unlinked = drop_among(c, &edits)?;
    imported -= unlinked;
    dropped += unlinked;
    if (unlinked > 0 || waits) && imported == 0 {
        schema::meta_put(c, &emptied(imp.request, imp.sharer), &[1])?;
    }
    if imported > 0 {
        // A later list ingest retracts the shared rows of a device the list refuses.
        schema::meta_put(c, RESTORED, &[1])?;
    }
    let mut gaps = Vec::new();
    for (group, (lo, hi)) in &ranges {
        if !held_text_group(c, group, imp.channel)? {
            continue;
        }
        let Some(prints) = imp.prints.get(group) else {
            continue;
        };
        for (l, h) in merge_gaps(c, group, prints, &of_no_kind, *lo, *hi)? {
            gaps.push((*group, l, h));
        }
    }
    let mut e = Encoder::new();
    e.array(3).uint(imported).uint(dropped).array(gaps.len());
    for (group, lo, hi) in &gaps {
        e.array(3).bytes(group).uint(*lo).uint(*hi);
    }
    Ok(e.into_vec())
}

/// Whether this device holds `group` as a text group of `channel`.
fn held_text_group(
    c: &rusqlite::Connection,
    group: &[u8; 16],
    channel: &[u8; 16],
) -> Result<bool, StorageError> {
    let row: Option<(Vec<u8>, i64)> = c
        .query_row(
            "SELECT target_id, kind FROM app_groups WHERE group_id = ?1",
            [group.as_slice()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(row.is_some_and(|(target, kind)| kind == 0 && target == channel))
}

/// One entry (`history_import`'s checks, in order; any failure drops it).
fn import_entry(
    c: &rusqlite::Connection,
    imp: &Import<'_>,
    own_list: &DeviceList,
    entry: &Entry<'_>,
) -> Result<Fate, StorageError> {
    // A bundle never carries a deletion entry, and a content entry names its sender.
    let (Some(envelope), Some(user)) = (entry.envelope, entry.sender_user.as_ref()) else {
        return Ok(Fate::Dropped);
    };
    // Only inside the type 7's `[lo, hi]` (defence in depth: the fingerprint binds it anyway).
    if !(imp.lo..=imp.hi).contains(&entry.seq)
        || entry.channel_id != *imp.channel
        || !held_text_group(c, &entry.group_id, imp.channel)?
    {
        return Ok(Fate::Dropped);
    }
    let Some(print) = imp
        .prints
        .get(&entry.group_id)
        .and_then(|rows| rows.get(&entry.seq))
    else {
        return Ok(Fate::Dropped);
    };
    let Ok(env) = Envelope::decode(envelope) else {
        return Ok(Fate::Dropped);
    };
    // A history envelope or opt-in (types 7 and 8) is never shared.
    if env.kind.as_u8() > 6 {
        return Ok(Fate::Dropped);
    }
    let Ok(commitment) = env.commitment() else {
        return Ok(Fate::Dropped);
    };
    // The instance's row binds C, the uploader user and device, the epoch and the receive time
    // (decision 11, ruling R78): the sharer can neither alter, re-attribute nor re-date an entry
    // alone. The user is bound here, not by the signed list: a user may list any device id.
    if commitment != print.c
        || *user != print.user
        || entry.sender_device != print.device
        || entry.epoch != print.epoch
        || entry.recv_ts != print.recv_ts
    {
        return Ok(Fate::Dropped);
    }
    match entry_sender(c, imp.own_user, own_list, user, &entry.sender_device)? {
        SharedSender::Listed => {}
        SharedSender::Refused => return Ok(Fate::Dropped),
        SharedSender::Unknown => {
            let fate = await_shared(c, imp, entry, &env, envelope, user, &print.t)?;
            return Ok(match fate {
                Fate::Awaiting => Fate::Unlisted,
                held => held,
            });
        }
    }
    super::sync::settle_copy(c, imp.own_user, imp.own_device, entry)?;
    // protocol/04 § Envelope limits: an entry carries no credential, so a type-0 body over 4 000
    // bytes needs the instance's attestation that its sender is a Bot. Without one yet, the
    // verified entry waits unseen for it (`account_kind_ingest` settles it, `release_shared`);
    // another kind refuses it for good.
    match super::account_kind::stored_body_verdict(c, env.kind, env.body.len(), user)? {
        StoredBody::Allowed => store_shared(c, entry, &env, envelope, user, &print.t, imp.sharer),
        StoredBody::Refused => Ok(Fate::Dropped),
        StoredBody::Unknown => await_shared(c, imp, entry, &env, envelope, user, &print.t),
    }
}

/// What the signed list of `user` says of `device`; the own list for this device's own user.
fn entry_sender(
    c: &rusqlite::Connection,
    own_user: &[u8; 16],
    own_list: &DeviceList,
    user: &[u8; 16],
    device: &[u8; 16],
) -> Result<SharedSender, StorageError> {
    if user != own_user {
        return super::trust::shared_sender(c, user, device);
    }
    Ok(match super::trust::list_refusal(own_list, device) {
        None => SharedSender::Listed,
        Some(_) => SharedSender::Refused,
    })
}

/// Keeps an entry whose sender is not judged yet, unseen (`Fate::Awaiting`), unless its seq is held.
fn await_shared(
    c: &rusqlite::Connection,
    imp: &Import<'_>,
    entry: &Entry<'_>,
    env: &Envelope,
    envelope: &[u8],
    user: &[u8; 16],
    tag: &[u8; 32],
) -> Result<Fate, StorageError> {
    if seq_held(c, &entry.group_id, entry.seq, env.kind)? {
        return Ok(Fate::Held);
    }
    let encoded = encode_entry(&EntryFields {
        group_id: &entry.group_id,
        channel_id: &entry.channel_id,
        epoch: entry.epoch,
        seq: entry.seq,
        sender_user: Some(user),
        sender_device: &entry.sender_device,
        recv_ts: entry.recv_ts,
        envelope: Some(envelope),
        provenance: u64::from(entry.provenance),
        shared_by: entry.shared_by.as_ref(),
    });
    super::account_kind::await_kind(
        c,
        AWAITING_SHARED,
        &entry.group_id,
        entry.seq,
        user,
        &encoded,
        Some(imp.sharer),
        Some(tag),
    )?;
    Ok(Fate::Awaiting)
}

/// Whether `seq` of `group` is held for an entry of `kind`: a row of any rank, or a removal (ruling R54) that keeps it out.
pub(super) fn seq_held(
    c: &rusqlite::Connection,
    group: &[u8; 16],
    seq: u64,
    kind: EnvelopeType,
) -> Result<bool, StorageError> {
    let held = c
        .query_row(
            "SELECT 1 FROM app_messages WHERE group_id = ?1 AND seq = ?2",
            params![group.as_slice(), seq as i64],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    Ok(held || super::removals::keeps_out(c, group, seq, kind)?)
}

/// Stores one verified entry as shared history under the rank rule: shared is the lowest rank, and
/// an equal rank never replaces; a removal always wins (ruling R54).
fn store_shared(
    c: &rusqlite::Connection,
    entry: &Entry<'_>,
    env: &Envelope,
    envelope: &[u8],
    user: &[u8; 16],
    tag: &[u8; 32],
    sharer: &[u8; 16],
) -> Result<Fate, StorageError> {
    if seq_held(c, &entry.group_id, entry.seq, env.kind)? {
        return Ok(Fate::Held);
    }
    insert_message(
        c,
        &StoredMessage {
            group_id: &entry.group_id,
            seq: entry.seq,
            epoch: entry.epoch,
            recv_ts: entry.recv_ts,
            status: STATUS_OK,
            reason: "",
            sender_user: Some(user),
            sender_device: &entry.sender_device,
            sender_leaf: None,
            sender_sig_key: None,
            sender_kind: None,
            sender_tier: None,
            msg_id: Some(env.msg_id.as_bytes()),
            ty: Some(env.kind.as_u8()),
            reply_to: env.reply_to.as_ref().map(MsgId::as_bytes),
            thread_id: env.thread_id.as_ref().map(MsgId::as_bytes),
            body: &env.body,
            envelope: Some(envelope),
            // The instance's tag T, as its fingerprint row carries it, so the row can be reported.
            franking_tag: tag,
            // History, not news: a shared row never counts as a mention.
            mention: false,
        },
    )?;
    // Every imported row is shared (2), whatever the entry said, and shared by the sharer the
    // type 7's MLS sender authenticates (ruling R79): the bundle's own `shared_by` claim is
    // unverifiable and ignored.
    c.execute(
        "UPDATE app_messages SET provenance = 2, shared_by = ?3 WHERE group_id = ?1 AND seq = ?2",
        params![
            entry.group_id.as_slice(),
            entry.seq as i64,
            sharer.as_slice()
        ],
    )?;
    refold_insert(
        c,
        &entry.group_id,
        entry.seq,
        env,
        user,
        &entry.sender_device,
        None,
    )?;
    Ok(Fate::Imported(env.kind))
}

/// Settles the shared entries of `user` that waited for a signed list, if one vouches for
/// them now (a key change may still wait for the person's word).
pub(super) fn release_listed(u: &UnitScope<'_>, user: &[u8; 16]) -> Result<bool, ClientError> {
    let rows = u.with_conn(|c| {
        if !super::account_kind::shared_waits(c, user)?
            || super::trust::trusted_list(c, user)?.is_err()
        {
            return Ok(Vec::new());
        }
        super::account_kind::take_awaiting(c, user, AWAITING_SHARED..=AWAITING_SHARED)
    })?;
    let settled = !rows.is_empty() && release_shared(u, &rows)?;
    if settled {
        u.with_conn(super::trust::bump_generation)?;
    }
    Ok(settled)
}

/// Settles the shared entries that waited for a fact about their sender (`Fate::Awaiting`), in the
/// caller's write unit, now that their kind or their signed list is stored. Every other check passed
/// at the import; those that can change while it waits run again (the group still held as its text
/// group, the sender's device listed), then the sender rule and the rank rule. A stored entry leaves
/// its gap; one that lacks another fact waits on; any other is dropped and is a gap from now on, and
/// the shared edits of its message go with it. Answers whether any was settled.
pub(super) fn release_shared(
    u: &UnitScope<'_>,
    rows: &[super::account_kind::AwaitingRow],
) -> Result<bool, ClientError> {
    let rec = ready_record(u)?;
    let own_list = DeviceList::decode(&rec.device_list).map_err(|_| malformed(schema::IDENTITY))?;
    Ok(u.with_conn(|c| release_shared_rows(c, &rec.user_id, &own_list, rows))?)
}

fn release_shared_rows(
    c: &rusqlite::Connection,
    own_user: &[u8; 16],
    own_list: &DeviceList,
    rows: &[super::account_kind::AwaitingRow],
) -> Result<bool, StorageError> {
    let mut imported = false;
    let mut named = BTreeSet::new();
    let mut edits = Vec::new();
    let mut ended = Vec::new();
    let mut settled = rows.len();
    for (origin, bytes, sharer, tag) in rows {
        let mut d = Decoder::new(bytes);
        let Ok(entry) = decode_entry(&mut d) else {
            continue;
        };
        let Some(Ok(env)) = entry.envelope.map(Envelope::decode) else {
            continue;
        };
        let message = (entry.group_id, *env.msg_id.as_bytes());
        // Unless it waits on (below), it waits no longer, whatever becomes of it.
        named.insert(message);
        ended.push((entry.group_id, entry.seq, env.kind));
        if d.finish().is_err() {
            continue;
        }
        let (Some(envelope), Some(user)) = (entry.envelope, entry.sender_user.as_ref()) else {
            continue;
        };
        let (Ok(Some(sharer)), Some(Ok(tag))) = (
            blob16(sharer.clone()),
            tag.as_deref().map(<[u8; 32]>::try_from),
        ) else {
            continue;
        };
        // The import's checks that can change while the entry waits, run again: the group is
        // still held as the entry's text group, and the sender's device still listed (a signed
        // list may have revoked it meanwhile). The fingerprint binding cannot change. A gone group
        // (state 4: removed, its history kept) counts as held on purpose, as at the import.
        let sender = entry_sender(c, own_user, own_list, user, &entry.sender_device)?;
        if sender == SharedSender::Refused
            || !held_text_group(c, &entry.group_id, &entry.channel_id)?
        {
            continue;
        }
        let fate =
            match super::account_kind::stored_body_verdict(c, env.kind, env.body.len(), user)? {
                StoredBody::Refused => Fate::Dropped,
                StoredBody::Unknown => Fate::Awaiting,
                StoredBody::Allowed if sender == SharedSender::Unknown => Fate::Unlisted,
                StoredBody::Allowed => {
                    store_shared(c, &entry, &env, envelope, user, &tag, &sharer)?
                }
            };
        match fate {
            Fate::Imported(kind) => {
                imported = true;
                if kind == EnvelopeType::Edit {
                    edits.push((entry.group_id, entry.seq));
                }
            }
            Fate::Held | Fate::Dropped => {}
            Fate::Awaiting | Fate::Unlisted => {
                super::account_kind::await_kind(
                    c,
                    *origin,
                    &entry.group_id,
                    entry.seq,
                    user,
                    bytes,
                    Some(&sharer),
                    Some(&tag),
                )?;
                named.remove(&message);
                ended.pop();
                if sender == SharedSender::Listed {
                    open_gap(c, &entry.group_id, entry.seq)?;
                }
                settled -= 1;
            }
        }
    }
    super::unlinked::drop_shared_edits(c, &named)?;
    // As at the import: an edit whose message was dropped then does not stay.
    drop_among(c, &edits)?;
    // Stored now, or held meanwhile (a live copy or a removal arrived): no gap. Else it is one, if the group is still here.
    for (group, seq, kind) in &ended {
        if seq_held(c, group, *seq, *kind)? {
            close_gap(c, group, *seq)?;
        } else if group_row(c, group)?.is_some() {
            open_gap(c, group, *seq)?;
        }
    }
    if imported {
        schema::meta_put(c, RESTORED, &[1])?;
    }
    Ok(settled > 0)
}

/// Takes `seq` out of `group`'s stored gaps, splitting the gap that holds it.
fn close_gap(c: &rusqlite::Connection, group: &[u8; 16], seq: u64) -> Result<(), StorageError> {
    let g = group.as_slice();
    let s = seq as i64;
    let around: Option<(i64, i64)> = c
        .query_row(
            "SELECT lo, hi FROM app_history_gaps WHERE group_id = ?1 AND lo <= ?2 AND hi >= ?2",
            params![g, s],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((lo, hi)) = around else {
        return Ok(());
    };
    c.execute(
        "DELETE FROM app_history_gaps WHERE group_id = ?1 AND lo = ?2 AND hi = ?3",
        params![g, lo, hi],
    )?;
    let mut put =
        c.prepare("INSERT INTO app_history_gaps (group_id, lo, hi) VALUES (?1, ?2, ?3)")?;
    if lo < s {
        put.execute(params![g, lo, s - 1])?;
    }
    if s < hi {
        put.execute(params![g, s + 1, hi])?;
    }
    Ok(())
}

/// Puts `seq` into `group`'s stored gaps, joined with the gaps it touches.
fn open_gap(c: &rusqlite::Connection, group: &[u8; 16], seq: u64) -> Result<(), StorageError> {
    let g = group.as_slice();
    let s = i64::try_from(seq).map_err(|_| StorageError::Codec("seq out of range".into()))?;
    let near: Vec<(i64, i64)> = {
        let mut q = c.prepare(
            "SELECT lo, hi FROM app_history_gaps WHERE group_id = ?1 AND lo <= ?2 + 1 AND hi >= ?2 - 1",
        )?;
        q.query_map(params![g, s], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?
    };
    let (mut lo, mut hi) = (s, s);
    for (l, h) in near {
        c.execute(
            "DELETE FROM app_history_gaps WHERE group_id = ?1 AND lo = ?2 AND hi = ?3",
            params![g, l, h],
        )?;
        (lo, hi) = (lo.min(l), hi.max(h));
    }
    c.execute(
        "INSERT INTO app_history_gaps (group_id, lo, hi) VALUES (?1, ?2, ?3)",
        params![g, lo, hi],
    )?;
    Ok(())
}

/// `group`'s gaps after an import whose entries of `group` span `[lo, hi]`: each run of its
/// fingerprint rows in that span with nothing held at their seq (no row of any rank, no removal, nothing that waits for its
/// sender's list, whichever bundle brought it; `of_no_kind` are those of this import that wait for a kind),
/// merged with the gaps stored before less the seqs held now, overlapping or touching ranges
/// joined. Stores them in `app_history_gaps` and answers them, by seq.
fn merge_gaps(
    c: &rusqlite::Connection,
    group: &[u8; 16],
    prints: &std::collections::BTreeMap<u64, Print>,
    of_no_kind: &BTreeSet<([u8; 16], u64)>,
    lo: u64,
    hi: u64,
) -> Result<Vec<(u64, u64)>, StorageError> {
    let g = group.as_slice();
    let mut runs: Vec<(u64, u64)> = Vec::new();
    let mut unlisted: BTreeSet<u64> = waiting_seqs(c, group, 0, 0)?
        .into_iter()
        .map(|(seq, _)| seq)
        .collect();
    unlisted.retain(|seq| !of_no_kind.contains(&(*group, *seq)));
    let mut open: Option<(u64, u64)> = None;
    for seq in prints.range(lo..=hi).map(|(s, _)| *s) {
        let held = c
            .query_row(
                "SELECT 1 FROM app_messages WHERE group_id = ?1 AND seq = ?2",
                params![g, seq as i64],
                |_| Ok(()),
            )
            .optional()?
            .is_some()
            || super::removals::is_tombstoned(c, group, seq)?
            || unlisted.contains(&seq);
        if held {
            runs.extend(open.take());
        } else {
            open = Some(open.map_or((seq, seq), |(l, _)| (l, seq)));
        }
    }
    runs.extend(open);
    let stored: Vec<(i64, i64)> = {
        let mut q = c.prepare("SELECT lo, hi FROM app_history_gaps WHERE group_id = ?1")?;
        q.query_map([g], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?
    };
    for (l, h) in stored {
        let held: Vec<i64> = {
            let mut q = c.prepare(
                "SELECT seq FROM app_messages WHERE group_id = ?1 AND seq BETWEEN ?2 AND ?3 \
                 ORDER BY seq",
            )?;
            q.query_map(params![g, l, h], |r| r.get(0))?
                .collect::<Result<_, _>>()?
        };
        let mut start = l;
        for s in held {
            if s > start {
                runs.push((start as u64, (s - 1) as u64));
            }
            start = s + 1;
        }
        if start <= h {
            runs.push((start as u64, h as u64));
        }
    }
    runs.sort_unstable();
    let mut merged: Vec<(u64, u64)> = Vec::with_capacity(runs.len());
    for (l, h) in runs {
        match merged.last_mut() {
            Some(last) if l <= last.1.saturating_add(1) => last.1 = last.1.max(h),
            _ => merged.push((l, h)),
        }
    }
    c.execute("DELETE FROM app_history_gaps WHERE group_id = ?1", [g])?;
    let mut put =
        c.prepare("INSERT INTO app_history_gaps (group_id, lo, hi) VALUES (?1, ?2, ?3)")?;
    for (l, h) in &merged {
        put.execute(params![g, *l as i64, *h as i64])?;
    }
    Ok(merged)
}

/// The senders of the shared entries that wait unseen in `group`.
pub(super) fn waiting_senders(
    c: &rusqlite::Connection,
    group: &[u8; 16],
) -> Result<BTreeSet<[u8; 16]>, StorageError> {
    let mut q = c.prepare_cached(
        "SELECT DISTINCT user_id FROM app_awaiting_kind WHERE origin = ?1 AND group_id = ?2",
    )?;
    Ok(
        q.query_map(params![AWAITING_SHARED, group.as_slice()], |r| r.get(0))?
            .collect::<Result<_, _>>()?,
    )
}

/// The shared entries that wait unseen in `group` above `floor` and below `before` (0 = no bound) and in no stored gap, by
/// seq: they wait for their sender's signed list, or for the release that it allows. One that waits for its sender's kind
/// alone is in a gap.
fn waiting_seqs(
    c: &rusqlite::Connection,
    group: &[u8; 16],
    floor: i64,
    before: i64,
) -> Result<Vec<(u64, [u8; 16])>, StorageError> {
    let mut q = c.prepare_cached(
        "SELECT a.seq, a.user_id FROM app_awaiting_kind a WHERE a.origin = ?1 AND a.group_id = ?2 \
         AND a.seq > ?3 AND (?4 = 0 OR a.seq < ?4) AND NOT EXISTS (SELECT 1 FROM app_history_gaps g \
         WHERE g.group_id = a.group_id AND a.seq BETWEEN g.lo AND g.hi) ORDER BY a.seq",
    )?;
    let which = params![AWAITING_SHARED, group.as_slice(), floor, before];
    Ok(
        q.query_map(which, |r| Ok((r.get::<_, i64>(0)? as u64, r.get(1)?)))?
            .collect::<Result<_, _>>()?,
    )
}

/// One line of the timeline that stands for messages which do not show.
struct Untold {
    lo: u64,
    hi: u64,
    /// They wait for the list of somebody who can be asked for it; else they were not shared, or nobody can be asked.
    unchecked: bool,
    /// They are entries that wait, not a stored gap.
    waiting: bool,
}

/// The rows of one timeline page that tell of messages which do not show, by seq: each stored gap whose `hi` is above
/// `floor` and below `before` (0 = no bound), and each run of shared entries that wait outside of a gap ([`waiting_seqs`]). Of
/// those the senders in `here` have a leaf in an active group, so their list is asked for, unless it came with a changed
/// key that the person has to confirm ([`UNCHECKED_REASON`]). The others have none, and a list is only taken for a leaf:
/// their entries are told of as a gap ([`GAP_REASON`]) while they have none, and stay kept. What waits joins a neighbour of the same kind if no held row is
/// between them. Each is one row of the 22-element shape at `seq = hi` (`ClientCore::timeline`), if no row is held there.
/// Its `recv_ts` is the next held row's after it, else the last one's before it, else 0, so it sorts with its neighbours.
pub(super) fn gap_views(
    c: &rusqlite::Connection,
    group: &[u8; 16],
    floor: u64,
    before: i64,
    here: &BTreeSet<[u8; 16]>,
) -> Result<Vec<super::wire::TimelineView>, StorageError> {
    let g = group.as_slice();
    let floor = i64::try_from(floor).unwrap_or(i64::MAX);
    let mut lines: Vec<Untold> = {
        let mut q = c.prepare_cached(
            "SELECT lo, hi FROM app_history_gaps WHERE group_id = ?1 AND hi > ?2 AND (?3 = 0 OR hi < ?3)",
        )?;
        q.query_map(params![g, floor, before], |r| {
            Ok(Untold {
                lo: r.get::<_, i64>(0)? as u64,
                hi: r.get::<_, i64>(1)? as u64,
                unchecked: false,
                waiting: false,
            })
        })?
        .collect::<Result<_, _>>()?
    };
    let waiting = waiting_seqs(c, group, floor, before)?;
    if !waiting.is_empty() {
        let held: Vec<u64> = {
            let mut q = c.prepare_cached(
                "SELECT seq FROM app_messages WHERE group_id = ?1 AND seq > ?2 \
                 AND (?3 = 0 OR seq < ?3) ORDER BY seq",
            )?;
            q.query_map(params![g, floor, before], |r| r.get::<_, i64>(0))?
                .map(|seq| seq.map(|seq| seq as u64))
                .collect::<Result<_, _>>()?
        };
        // A live copy may have come meanwhile: it is what shows.
        let unseen = waiting
            .iter()
            .filter(|(seq, _)| held.binary_search(seq).is_err());
        lines.extend(unseen.map(|(seq, user)| Untold {
            lo: *seq,
            hi: *seq,
            unchecked: here.contains(user),
            waiting: true,
        }));
        lines.sort_by_key(|line| line.hi);
        let mut held = held.into_iter().peekable();
        let mut joined: Vec<Untold> = Vec::new();
        for line in lines {
            let from = joined.last().map_or(0, |last| last.hi);
            while held.next_if(|seq| *seq <= from).is_some() {}
            let apart = held.peek().is_some_and(|seq| *seq < line.lo);
            match joined.last_mut() {
                Some(last)
                    if !apart
                        && last.unchecked == line.unchecked
                        && (last.waiting || line.waiting) =>
                {
                    last.hi = line.hi;
                    last.waiting |= line.waiting;
                }
                _ => joined.push(line),
            }
        }
        lines = joined;
    }
    let mut out = Vec::new();
    for line in lines {
        let (lo, hi) = (line.lo as i64, line.hi as i64);
        let (held, recv_ts): (bool, i64) = c
            .prepare_cached(
                "SELECT EXISTS (SELECT 1 FROM app_messages WHERE group_id = ?1 AND seq = ?3), COALESCE( \
                 (SELECT recv_ts FROM app_messages WHERE group_id = ?1 AND seq > ?3 ORDER BY seq LIMIT 1), \
                 (SELECT recv_ts FROM app_messages WHERE group_id = ?1 AND seq < ?2 ORDER BY seq DESC LIMIT 1), 0)",
            )?
            .query_row(params![g, lo, hi], |r| Ok((r.get(0)?, r.get(1)?)))?;
        if held {
            continue;
        }
        let reason = if line.unchecked {
            UNCHECKED_REASON
        } else {
            GAP_REASON
        };
        out.push(super::wire::TimelineView {
            seq: line.hi,
            epoch: 0,
            recv_ts: u64::try_from(recv_ts).unwrap_or(0),
            status: 1,
            reason: reason.to_owned(),
            sender_user: None,
            sender_device: vec![0; 16],
            sender_kind: None,
            sender_tier: None,
            msg_id: None,
            ty: None,
            body: String::new(),
            edited_seq: 0,
            reply: None,
            reactions: Vec::new(),
            pinned: false,
            attachments: Vec::new(),
            mention: false,
            thread: None,
            provenance: 2,
            shared_by: None,
            previews: Vec::new(),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const G: [u8; 16] = [1; 16];

    fn conn() -> rusqlite::Connection {
        let c = rusqlite::Connection::open_in_memory().unwrap();
        c.execute_batch(schema::LEAF_SEEN_SCHEMA).unwrap();
        c.execute_batch(schema::LEAF_ADDED_SCHEMA).unwrap();
        c
    }

    fn leaf(user: u8, device: u8, sig: u8) -> SeenLeaf {
        ([user; 16], [device; 16], [sig; 32])
    }

    fn proof(c: &rusqlite::Connection, user: u8, device: u8, epoch: i64) -> (bool, bool, bool) {
        joined_at(c, &G, &[user; 16], &[device; 16], epoch).unwrap()
    }

    /// Only a leaf a commit added, of a user with no earlier leaf, proves a join, and only at that epoch.
    #[test]
    fn only_a_leaf_a_commit_added_proves_a_join_at_its_epoch() {
        let c = conn();
        let (a, b, e) = (leaf(1, 1, 1), leaf(2, 2, 2), leaf(5, 5, 5));
        // The tree as this device met it (a Welcome at epoch 3): nobody in it is new.
        record_leaves(&c, &G, 3, None, &[a, b]).unwrap();
        assert_eq!(proof(&c, 2, 2, 3), (false, true, true));
        // A commit at 4 adds E.
        record_leaves(&c, &G, 4, Some(&[a, b]), &[a, b, e]).unwrap();
        assert_eq!(proof(&c, 5, 5, 4), (true, false, false));
        // The same E at another epoch, an old member at E's epoch, and another device of E: no proof.
        assert_eq!(proof(&c, 5, 5, 5), (false, true, false));
        assert_eq!(proof(&c, 2, 2, 4), (false, true, true));
        assert_eq!(proof(&c, 5, 6, 4), (false, false, false));
        // A later commit leaves E's first sighting as it was.
        record_leaves(&c, &G, 5, Some(&[a, b, e]), &[a, b, e]).unwrap();
        assert_eq!(proof(&c, 5, 5, 4), (true, false, false));
    }

    /// A member a commit added is no lone newcomer when someone else was added with them or after them: a type 7 sent
    /// now would reach that member too (a server naming a founding member at their own epoch).
    #[test]
    fn a_co_added_or_later_joiner_ends_an_earlier_one_being_new() {
        let c = conn();
        let (a, b, d, e) = (leaf(1, 1, 1), leaf(2, 2, 2), leaf(4, 4, 4), leaf(5, 5, 5));
        // The creator's group gains Bea alone at 1: she is new there.
        record_leaves(&c, &G, 0, None, &[a]).unwrap();
        record_leaves(&c, &G, 1, Some(&[a]), &[a, b]).unwrap();
        assert_eq!(proof(&c, 2, 2, 1), (true, false, false));
        // Dag and Eir come in together at 2: neither is new alone, and Bea is no longer the last.
        record_leaves(&c, &G, 2, Some(&[a, b]), &[a, b, d, e]).unwrap();
        assert_eq!(proof(&c, 4, 4, 2), (true, false, true));
        assert_eq!(proof(&c, 5, 5, 2), (true, false, true));
        assert_eq!(proof(&c, 2, 2, 1), (true, false, true));
    }

    /// A member removed and added back is an add event of their own: whoever joined while they were away is no lone
    /// newcomer once they are back (the type 7 would show them the history of their absence).
    #[test]
    fn a_re_add_after_the_joiner_ends_the_joiner_being_new() {
        let c = conn();
        let (a, k, j) = (leaf(1, 1, 1), leaf(3, 3, 3), leaf(6, 6, 6));
        record_leaves(&c, &G, 0, None, &[a, k]).unwrap();
        record_leaves(&c, &G, 1, Some(&[a, k]), &[a]).unwrap();
        record_leaves(&c, &G, 2, Some(&[a]), &[a, j]).unwrap();
        assert_eq!(proof(&c, 6, 6, 2), (true, false, false));
        // Kai comes back under the same key: his first sighting is unchanged, but the re-add is an event.
        record_leaves(&c, &G, 3, Some(&[a, j]), &[a, j, k]).unwrap();
        assert_eq!(proof(&c, 6, 6, 2), (true, false, true));
        // And Kai himself is not new at 3: he came in at 0.
        assert_eq!(proof(&c, 3, 3, 3), (false, true, false));
    }

    /// A member's replaced leaf (a new signature key) is never an add, and a member whose rows predate the table is
    /// recorded from the first commit this device applies, so neither is ever taken for a newcomer.
    #[test]
    fn a_replaced_leaf_or_an_unrecorded_member_is_never_new() {
        let c = conn();
        let (a, b, b2) = (leaf(1, 1, 1), leaf(2, 2, 2), leaf(2, 2, 9));
        // No rows at all (a store from before the table): nothing is proven.
        assert_eq!(proof(&c, 2, 2, 7), (false, false, false));
        // A commit at 7 swaps B's leaf for one under a new key.
        record_leaves(&c, &G, 7, Some(&[a, b]), &[a, b2]).unwrap();
        assert_eq!(proof(&c, 2, 2, 7), (false, true, false));
        // A user who left and comes back is not new either.
        record_leaves(&c, &G, 8, Some(&[a, b2]), &[a]).unwrap();
        record_leaves(&c, &G, 9, Some(&[a]), &[a, b2]).unwrap();
        assert_eq!(proof(&c, 2, 2, 9), (false, true, false));
    }
}
