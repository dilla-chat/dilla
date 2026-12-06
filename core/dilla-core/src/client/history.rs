//! Part C wave 4: new-member history, the sharer's side (protocol/06 § History bundle, protocol/01
//! § Joining).
//!
//! A sharing device builds a bundle of a channel's recent rows from its own store, seals it in
//! parts under fresh attachment keys, and queues the type-7 envelope that points at it. Entries
//! carry the archive's entry layout (`archive::encode_entry`), with the original envelope and
//! `k_f`, so the joiner can recompute each franking commitment. Envelopes and part keys never
//! reach an error, a log or a `Debug` rendering.

use super::archive::{EntryFields, blob16, encode_entry};
use super::error::{
    E_CORE_INPUT, E_CORE_LIMIT, E_CORE_MLS, E_CORE_NOT_FOUND, E_CORE_STATE, E_CORE_STORAGE,
};
use super::groups::{STATE_ACTIVE, checked, group_row};
use super::{ClientCore, ClientError};
use crate::attachment::{TAG_LEN, blob_id, open_blob, seal_blob};
use crate::cbor::{CborError, Decoder, Encoder, decode_strict};
use crate::envelope::{
    Attachment, Envelope, EnvelopeType, HISTORY_MIME, HistoryBody, MAX_ATTACHMENTS,
};
use crate::identity::sha256;
use crate::ids::MsgId;
use crate::mls::StorageError;
use openmls_traits::OpenMlsProvider;
use openmls_traits::random::OpenMlsRand;
use rusqlite::{params, params_from_iter};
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

/// The rows of `groups` received at or after `since`, newest first (`recv_ts`, then `seq`,
/// descending), each as one archive-layout entry, until `BUNDLE_MAX_ENTRIES` or the next entry
/// would take the plaintext past `budget`: the bundle stops at its first entry that does not fit,
/// so it is one unbroken run of the newest rows. Only a readable row (status ok, an envelope, a
/// sender user, type 0 to 6) goes: a deleted, purged (`app_purges`), held or refused row never
/// does, nor a history envelope or opt-in (types 7 and 8). Edits, deletes, reactions and pins
/// are rows of their own and go as their own entries. A row this device holds as shared history
/// keeps its provenance (2) and original `shared_by`; a live row or one restored from this
/// account's archive (1) goes as live (0). A shared row with no sharer stops the build (fail
/// closed). `Ok(None)` when a row is inside the depth but the newest does not fit `budget`.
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
         m.recv_ts, m.envelope, m.provenance, m.shared_by FROM app_messages m \
         JOIN app_groups g ON g.group_id = m.group_id \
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
    let (mut count, mut lo, mut hi) = (0usize, u64::MAX, 0u64);
    let mut used = FRAME;
    while let Some(r) = rows.next()? {
        if count == BUNDLE_MAX_ENTRIES {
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
        if used.saturating_add(entry.len()) > budget {
            if count == 0 {
                return Ok(Ok(None));
            }
            break;
        }
        used += entry.len();
        entries.extend_from_slice(&entry);
        count += 1;
        lo = lo.min(seq);
        hi = hi.max(seq);
    }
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
    /// at 10 000 entries or 64 MiB of plaintext (`take`); a joiner never receives an empty
    /// bundle, so a depth holding no row is `E_CORE_NOT_FOUND`.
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
    /// The row is queued after the group's queued rows: its `created` is the newest of theirs.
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
                    "INSERT INTO app_outbox(msg_id,group_id,envelope,created,state) \
                     VALUES(?1,?2,?3,(SELECT COALESCE(MAX(created),0) FROM app_outbox \
                     WHERE group_id=?2),0)",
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
}
