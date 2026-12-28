//! The joiner (Part C wave 4, Task 26): receives, verifies and imports the history a member shared with this device.
//!
//! A sharer's type 7 lands in the group like any row. Whenever a group's rows change, the core lists the held type 7s
//! that name this device (`history_held`); each one not yet handled is taken in seq order, one at a time per device, in
//! these steps:
//!
//! 1. `GET /v1/history/requests/{id}`: the envelope's MLS sender (user and device, as the core stored it) must be the
//!    request's claimant, else the envelope is ignored (`NOT_CLAIMANT`). A member can re-send any type 7 it decrypted,
//!    and a claim that lapsed names nobody: only the claimant's envelope is opened;
//! 2. `history_offer`: a `total_size` over 64 MiB plus 16 bytes per part is refused before anything is downloaded;
//! 3. every part is downloaded (bounded by its own size), then the request's fingerprint rows for the group are read,
//!    page by page, inside the type 7's `[lo, hi]`;
//! 4. `history_import`, with the type 7's authenticated sender as the sharer (ruling R79; the earliest envelope of the
//!    claimant is taken first, a server-supplied id never is). When entries were dropped and a sender's signed device
//!    list was not held, the group's lists are read once and the import runs once more: it merges by seq.
//!
//! Any failure before step 4 imports nothing; the core's import is one write unit per bundle. A step that may succeed
//! later (the request or a part not readable, a claim that lapsed) parks the envelope: it is tried again when a newer
//! envelope of the same request arrives (a replacement claimant's, which supersedes it) or after the next ready, at
//! most [`MAX_ATTEMPTS`] times a session. A refusal (oversized, a re-sent copy, a bundle the core refused) and an
//! import are final for that envelope, and an import finishes every other envelope of its request. The core's
//! `history_held` says which envelopes already imported, so after a restart the rest of their requests never run
//! again and nothing overwrites the completed import (Task 26 fix round 1, I1).
//!
//! The sharer is the earliest sender of the bundle's parts (fix round 1, I2): an envelope re-sending the parts of an
//! earlier envelope of its request from another sender is refused (`NOT_ORIGINAL`), even when the instance names its
//! sender the claimant, and the core's import refuses it too.
//!
//! Only outcome codes and counts leave this module ([`crate::state::diagnostics::DiagnosticsState::history_imports`],
//! [`crate::state::AppState::shared_imports`]): never an id, a name, a key or content.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex};

use dilla_core::cbor::Encoder;

use crate::client::Inner;
use crate::gateway::frames::Value;
use crate::http::routes::{self as r, NoBody};
use crate::state::messages::SharedImport;
use crate::state::{ChannelId, hex};
use crate::sync::api::with_core;
use crate::sync::value::{Rows, arr, bin16, bin32, uint};

/// The most parts a type 7 carries (`04` § History envelopes).
const MAX_PARTS: usize = 10;
/// The AEAD tag each stored part carries past its plaintext.
const TAG: u64 = 16;
/// The rows one fingerprint page answers at most (`09` § History).
const PAGE: usize = 1000;
/// The most fingerprint rows one import reads (the core's own bound).
const MAX_PRINTS: usize = 100_000;

/// How one held type 7 ended: the only thing that leaves this module, as a code and a count.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Outcome {
    /// Verified and imported.
    Imported,
    /// The envelope's sender is not the request's claimant (another member's copy, or a claim that lapsed).
    NotClaimant,
    /// The request could not be read (`GET …/requests/{id}` did not answer 200).
    RequestUnread,
    /// The core does not describe the envelope as one for this device and sender.
    OfferUnread,
    /// The bundle is larger than any honest sharer builds: refused before any download.
    Oversized,
    /// The envelope re-sends the parts of an earlier envelope of its request from another sender: a copy, whose sender
    /// is never the sharer (the earliest-sender ruling), refused before any download.
    NotOriginal,
    /// A part was not downloaded whole.
    DownloadFailed,
    /// The fingerprint rows could not be read.
    FingerprintsFailed,
    /// The core refused the bundle whole.
    ImportRefused,
}

impl Outcome {
    /// The stable code the diagnostics slice counts the outcome under.
    pub fn code(self) -> &'static str {
        match self {
            Self::Imported => "IMPORTED",
            Self::NotClaimant => "NOT_CLAIMANT",
            Self::RequestUnread => "REQUEST_UNREAD",
            Self::OfferUnread => "OFFER_UNREAD",
            Self::Oversized => "OVERSIZED",
            Self::NotOriginal => "NOT_ORIGINAL",
            Self::DownloadFailed => "DOWNLOAD_FAILED",
            Self::FingerprintsFailed => "FINGERPRINTS_FAILED",
            Self::ImportRefused => "IMPORT_REFUSED",
        }
    }

    /// The envelope is done with for good; otherwise it is parked and tried again later.
    fn is_final(self) -> bool {
        matches!(
            self,
            Self::Imported
                | Self::OfferUnread
                | Self::Oversized
                | Self::NotOriginal
                | Self::ImportRefused
        )
    }
}

/// One held type 7 of the core's `history_held`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Held {
    pub seq: u64,
    pub request_id: [u8; 16],
    pub sender_user: [u8; 16],
    pub sender_device: [u8; 16],
    /// A row this sender shared is held inside the envelope's range: the import ran before.
    pub imported: bool,
}

/// `[[seq, request_id, sender_user, sender_device, imported]…]`; `Err` when it does not read.
pub(crate) fn decode_held(raw: &[u8]) -> Result<Vec<Held>, ()> {
    let rows = Rows::of(raw).map_err(|_| ())?;
    rows.iter()
        .map(|row| {
            let a = arr(row, 5).map_err(|_| ())?;
            Ok(Held {
                seq: uint(&a[0]).map_err(|_| ())?,
                request_id: bin16(&a[1]).map_err(|_| ())?,
                sender_user: bin16(&a[2]).map_err(|_| ())?,
                sender_device: bin16(&a[3]).map_err(|_| ())?,
                imported: match uint(&a[4]).map_err(|_| ())? {
                    0 => false,
                    1 => true,
                    _ => return Err(()),
                },
            })
        })
        .collect()
}

/// A request's claimant: its user and device.
pub(crate) type Claimant = ([u8; 16], [u8; 16]);

/// `GET /v1/history/requests/{id}`: `[state, claimant_user|null, claimant_device|null, depth_days]` → the claimant, when
/// one holds a live claim or reported the request done; `Err` when it does not read.
pub(crate) fn decode_claimant(raw: &[u8]) -> Result<Option<Claimant>, ()> {
    let v = Value::decode(raw).map_err(|_| ())?;
    let a = arr(&v, 4).map_err(|_| ())?;
    uint(&a[0]).map_err(|_| ())?;
    uint(&a[3]).map_err(|_| ())?;
    match (&a[1], &a[2]) {
        (Value::Null, Value::Null) => Ok(None),
        (user, device) => Ok(Some((
            bin16(user).map_err(|_| ())?,
            bin16(device).map_err(|_| ())?,
        ))),
    }
}

/// The core's `history_offer`: `[request_id, joiner_device, lo, hi, total_size, [[blob_id, size]…], sender_user,
/// sender_device]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Offer {
    pub request_id: [u8; 16],
    pub lo: u64,
    pub hi: u64,
    pub total: u64,
    pub parts: Vec<([u8; 32], u64)>,
    pub sender_user: [u8; 16],
    pub sender_device: [u8; 16],
}

pub(crate) fn decode_offer(raw: &[u8]) -> Result<Offer, ()> {
    let v = Value::decode(raw).map_err(|_| ())?;
    let a = arr(&v, 8).map_err(|_| ())?;
    bin16(&a[1]).map_err(|_| ())?;
    let parts = a[5]
        .as_array()
        .ok_or(())?
        .iter()
        .map(|p| {
            let p = arr(p, 2).map_err(|_| ())?;
            Ok((bin32(&p[0]).map_err(|_| ())?, uint(&p[1]).map_err(|_| ())?))
        })
        .collect::<Result<Vec<_>, ()>>()?;
    Ok(Offer {
        request_id: bin16(&a[0]).map_err(|_| ())?,
        lo: uint(&a[2]).map_err(|_| ())?,
        hi: uint(&a[3]).map_err(|_| ())?,
        total: uint(&a[4]).map_err(|_| ())?,
        parts,
        sender_user: bin16(&a[6]).map_err(|_| ())?,
        sender_device: bin16(&a[7]).map_err(|_| ())?,
    })
}

/// Whether an offer is one this device downloads: 1 to 10 parts, and at most `limit` bytes of plaintext plus each
/// part's tag in all (an honest sharer's bundle stops at 64 MiB of plaintext).
pub(crate) fn fits(offer: &Offer, limit: u64) -> bool {
    let n = offer.parts.len();
    (1..=MAX_PARTS).contains(&n) && offer.total <= limit.saturating_add(TAG * n as u64)
}

/// One fingerprint row: `[seq, epoch, uploader_user, uploader_device, C, T, recv_ts]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Print {
    pub seq: u64,
    pub epoch: u64,
    pub user: [u8; 16],
    pub device: [u8; 16],
    pub c: [u8; 32],
    pub t: [u8; 32],
    pub recv_ts: u64,
}

/// One fingerprint page, strictly ascending and every seq at or after `from`; `Err` when it does not read.
pub(crate) fn decode_prints_page(raw: &[u8], from: u64) -> Result<Vec<Print>, ()> {
    let rows = Rows::of(raw).map_err(|_| ())?;
    let mut out: Vec<Print> = Vec::new();
    for row in rows.iter() {
        let a = arr(row, 7).map_err(|_| ())?;
        let p = Print {
            seq: uint(&a[0]).map_err(|_| ())?,
            epoch: uint(&a[1]).map_err(|_| ())?,
            user: bin16(&a[2]).map_err(|_| ())?,
            device: bin16(&a[3]).map_err(|_| ())?,
            c: bin32(&a[4]).map_err(|_| ())?,
            t: bin32(&a[5]).map_err(|_| ())?,
            recv_ts: uint(&a[6]).map_err(|_| ())?,
        };
        if p.seq < from || out.last().is_some_and(|l| l.seq >= p.seq) {
            return Err(());
        }
        out.push(p);
    }
    Ok(out)
}

/// The core's `fingerprints`: `[[group_id, [[seq, epoch, uploader_user, uploader_device, C, T, recv_ts]…]]]`.
pub(crate) fn encode_prints(group: &[u8; 16], prints: &[Print]) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(1).array(2).bytes(group).array(prints.len());
    for p in prints {
        e.array(7)
            .uint(p.seq)
            .uint(p.epoch)
            .bytes(&p.user)
            .bytes(&p.device)
            .bytes(&p.c)
            .bytes(&p.t)
            .uint(p.recv_ts);
    }
    e.into_vec()
}

/// The core's `parts`: `[stored…]`.
fn encode_parts(parts: &[Vec<u8>]) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(parts.len());
    for p in parts {
        e.bytes(p);
    }
    e.into_vec()
}

/// The core's `history_import` answer `[imported, dropped, [[group_id, lo, hi]…]]`: the counts.
pub(crate) fn decode_imported(raw: &[u8]) -> Result<(u64, u64, u32), ()> {
    let v = Value::decode(raw).map_err(|_| ())?;
    let a = arr(&v, 3).map_err(|_| ())?;
    let gaps = a[2].as_array().ok_or(())?.len();
    Ok((
        uint(&a[0]).map_err(|_| ())?,
        uint(&a[1]).map_err(|_| ())?,
        u32::try_from(gaps).unwrap_or(u32::MAX),
    ))
}

/// Whether `offer` carries exactly the parts of an earlier held envelope of its request from another sender: it is a
/// re-sent copy, and its sender is never the bundle's sharer (the earliest-sender ruling; the core refuses it too).
pub(crate) fn copies_earlier(offer: &Offer, earlier: &[Offer]) -> bool {
    earlier.iter().any(|e| {
        e.parts == offer.parts
            && (e.sender_user, e.sender_device) != (offer.sender_user, offer.sender_device)
    })
}

/// The most times one envelope is tried in a session (Task 26 review I1): a step that keeps failing stops costing
/// requests and downloads on every ready.
const MAX_ATTEMPTS: u32 = 3;

/// Feature `testing`: the receiver's bookkeeping after each scan.
#[cfg(feature = "testing")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReceiverStats {
    /// Scans that ended.
    pub scans: u64,
    /// Envelopes done with for this session.
    pub finished: usize,
    /// Envelopes waiting for a newer envelope of their request or the next ready.
    pub parked: usize,
    /// `GET …/requests/{id}` reads (step 1).
    pub requests: u64,
}

/// The joiner's memory: which held type 7s were handled, and the one queue every import goes through.
#[derive(Default)]
pub(crate) struct Receiver {
    st: Mutex<RxState>,
    #[cfg(feature = "testing")]
    pub(crate) hold: super::share::HoldSlot,
    /// Feature `testing`: an import waits here once it ended, before its outcome is published.
    #[cfg(feature = "testing")]
    pub(crate) outcome_hold: super::share::HoldSlot,
    /// Feature `testing`: a lower plaintext bound than the 64 MiB an honest bundle stops at.
    #[cfg(feature = "testing")]
    pub(crate) limit: Mutex<Option<u64>>,
    /// Feature `testing`: the parts downloaded so far.
    #[cfg(feature = "testing")]
    pub(crate) fetched: std::sync::atomic::AtomicU64,
    /// Feature `testing`: [`ReceiverStats`], as each scan ends.
    #[cfg(feature = "testing")]
    pub(crate) stats: tokio::sync::watch::Sender<ReceiverStats>,
}

#[derive(Default)]
pub(crate) struct RxState {
    /// The groups whose held type 7s are to be looked at.
    dirty: BTreeSet<[u8; 16]>,
    /// The worker is running: requests are taken one at a time.
    running: bool,
    /// Envelopes `(group, seq)` done with for this session.
    finished: HashSet<([u8; 16], u64)>,
    /// Envelopes that may succeed later, with their request.
    parked: HashMap<([u8; 16], u64), [u8; 16]>,
    /// How often each envelope was tried this session (at most [`MAX_ATTEMPTS`]).
    attempts: HashMap<([u8; 16], u64), u32>,
    /// Requests one of whose envelopes imported (in this session, or before: the core's `imported`): every other
    /// envelope of theirs is superseded and never runs (one import per request).
    done: HashSet<[u8; 16]>,
}

impl RxState {
    /// The envelopes of `held` (one group's, by seq) to run now, after settling what the core and this session already
    /// know: an envelope of a request that imported is finished unrun, a parked envelope runs again only when its
    /// request has an envelope not seen before, and an envelope tried [`MAX_ATTEMPTS`] times is finished.
    pub(crate) fn plan(&mut self, g: [u8; 16], held: &[Held]) -> Vec<Held> {
        self.done
            .extend(held.iter().filter(|h| h.imported).map(|h| h.request_id));
        let fresh: HashSet<[u8; 16]> = held
            .iter()
            .filter(|h| {
                let key = (g, h.seq);
                !self.finished.contains(&key) && !self.parked.contains_key(&key)
            })
            .map(|h| h.request_id)
            .collect();
        let mut run = Vec::new();
        for h in held {
            let key = (g, h.seq);
            if self.done.contains(&h.request_id)
                || self.attempts.get(&key).copied().unwrap_or(0) >= MAX_ATTEMPTS
            {
                self.parked.remove(&key);
                self.finished.insert(key);
                continue;
            }
            if self.finished.contains(&key)
                || self.parked.contains_key(&key) && !fresh.contains(&h.request_id)
            {
                continue;
            }
            run.push(*h);
        }
        run
    }

    /// Whether `h` is still to run: an envelope of its request may have imported meanwhile.
    pub(crate) fn begin(&mut self, g: [u8; 16], h: &Held) -> bool {
        let key = (g, h.seq);
        if self.done.contains(&h.request_id) {
            self.parked.remove(&key);
            self.finished.insert(key);
            return false;
        }
        *self.attempts.entry(key).or_default() += 1;
        true
    }

    /// Records how `h` ended. An import finishes every envelope of its request, older and newer alike.
    pub(crate) fn ended(&mut self, g: [u8; 16], h: &Held, outcome: Outcome) {
        let key = (g, h.seq);
        if outcome.is_final() {
            self.parked.remove(&key);
            self.finished.insert(key);
        } else {
            self.parked.insert(key, h.request_id);
        }
        if outcome == Outcome::Imported {
            self.done.insert(h.request_id);
            let superseded: Vec<_> = self
                .parked
                .iter()
                .filter(|(_, r)| **r == h.request_id)
                .map(|(k, _)| *k)
                .collect();
            for k in superseded {
                self.parked.remove(&k);
                self.finished.insert(k);
            }
        }
    }

    /// After a ready: the parked envelopes may run again (each within its attempts).
    fn unpark(&mut self) {
        self.parked.clear();
    }
}

impl Receiver {
    fn lock(&self) -> std::sync::MutexGuard<'_, RxState> {
        self.st
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The plaintext bound offers are held to.
    fn limit(&self) -> u64 {
        #[cfg(feature = "testing")]
        if let Some(limit) = *self
            .limit
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            return limit;
        }
        dilla_core::client::BUNDLE_MAX_PLAINTEXT as u64
    }
}

/// A group's rows changed (the engine's hook): its held type 7s are looked at on the receiver's one worker.
pub(crate) fn on_group_changed(inner: &Arc<Inner>, group: [u8; 16]) {
    let start = {
        let mut st = inner.receiver().lock();
        st.dirty.insert(group);
        !std::mem::replace(&mut st.running, true)
    };
    if start {
        spawn_worker(inner);
    }
}

/// After a ready: every text group is looked at (a type 7 held before a restart included), and every parked envelope
/// may run again, within its attempts. The look itself is local; only an envelope that runs reads the instance.
pub(crate) fn on_ready(inner: &Arc<Inner>) {
    let inner2 = inner.clone();
    drop(inner.spawn(async move {
        let groups: Vec<[u8; 16]> = inner2
            .engine()
            .groups()
            .await
            .into_iter()
            .filter(|g| g.kind == 0)
            .map(|g| g.group_id)
            .collect();
        let start = {
            let mut st = inner2.receiver().lock();
            st.unpark();
            st.dirty.extend(groups);
            !st.dirty.is_empty() && !std::mem::replace(&mut st.running, true)
        };
        if start {
            spawn_worker(&inner2);
        }
        Ok::<(), crate::ClientError>(())
    }));
}

fn spawn_worker(inner: &Arc<Inner>) {
    let inner2 = inner.clone();
    drop(inner.spawn(async move {
        loop {
            let next = {
                let mut st = inner2.receiver().lock();
                let next = st.dirty.pop_first();
                if next.is_none() {
                    st.running = false;
                }
                next
            };
            let Some(g) = next else {
                return Ok::<(), crate::ClientError>(());
            };
            scan(&inner2, g).await;
        }
    }));
}

/// The held type 7s of `g` not handled yet, oldest first.
async fn scan(inner: &Arc<Inner>, g: [u8; 16]) {
    let receiver = inner.receiver().clone();
    let held = with_core(inner.engine().core(), move |c| c.history_held(&g))
        .await
        .map_err(|_| ())
        .and_then(|raw| decode_held(&raw))
        .unwrap_or_default();
    // What the core says already imported supersedes the rest of its request, unrun and unpublished: a restart never
    // runs a superseded envelope again, so a completed import is never shown as failed.
    let run = receiver.lock().plan(g, &held);
    for h in run {
        if !receiver.lock().begin(g, &h) {
            continue;
        }
        // The earlier envelopes of the request, to tell an original from a re-sent copy (the earliest-sender ruling).
        let earlier: Vec<Held> = held
            .iter()
            .filter(|e| e.request_id == h.request_id && e.seq < h.seq)
            .copied()
            .collect();
        let outcome = receive(inner, &receiver, g, &h, &earlier).await;
        record(inner, outcome);
        receiver.lock().ended(g, &h, outcome);
    }
    #[cfg(feature = "testing")]
    {
        let (finished, parked) = {
            let st = receiver.lock();
            (st.finished.len(), st.parked.len())
        };
        receiver.stats.send_modify(|s| {
            s.scans += 1;
            s.finished = finished;
            s.parked = parked;
        });
    }
}

/// Counts `outcome` in the diagnostics slice.
fn record(inner: &Inner, outcome: Outcome) {
    let code = outcome.code();
    inner.publish(move |s| {
        *s.diagnostics
            .history_imports
            .entry(code.to_owned())
            .or_default() += 1;
    });
}

/// Publishes the import's progress in `channel`. A failure never hides an import that completed there.
fn progress(inner: &Inner, channel: ChannelId, state: SharedImport) {
    inner.publish(move |s| {
        let done = matches!(
            s.shared_imports.get(&channel),
            Some(SharedImport::Done { .. })
        );
        if !(done && matches!(state, SharedImport::Failed(_))) {
            s.shared_imports.insert(channel, state);
        }
    });
}

/// One held type 7, the brief's four steps in order.
async fn receive(
    inner: &Arc<Inner>,
    receiver: &Receiver,
    g: [u8; 16],
    h: &Held,
    earlier: &[Held],
) -> Outcome {
    #[cfg(feature = "testing")]
    receiver.hold.wait().await;
    let Some(row) = inner.engine().row(g).await.filter(|r| r.kind == 0) else {
        return Outcome::OfferUnread;
    };
    let channel = ChannelId(row.target_id);
    let outcome = steps(inner, receiver, g, channel, h, earlier).await;
    #[cfg(feature = "testing")]
    receiver.outcome_hold.wait().await;
    match outcome {
        Ok((imported, gaps)) => {
            progress(inner, channel, SharedImport::Done { imported, gaps });
            Outcome::Imported
        }
        Err(no) => {
            progress(inner, channel, SharedImport::Failed(no.code()));
            no
        }
    }
}

async fn steps(
    inner: &Arc<Inner>,
    receiver: &Receiver,
    g: [u8; 16],
    channel: ChannelId,
    h: &Held,
    earlier: &[Held],
) -> Result<(u64, u32), Outcome> {
    // 1. The request: its claimant must be the envelope's MLS sender.
    #[cfg(feature = "testing")]
    receiver.stats.send_modify(|s| s.requests += 1);
    let claimant = match super::share::socket(
        inner,
        "GET",
        format!("/v1/history/requests/{}", hex(&h.request_id)),
        None,
    )
    .await
    {
        Some((200, raw)) => decode_claimant(&raw).map_err(|()| Outcome::RequestUnread)?,
        _ => return Err(Outcome::RequestUnread),
    };
    if claimant != Some((h.sender_user, h.sender_device)) {
        return Err(Outcome::NotClaimant);
    }

    // 2. The offer, refused before any download when it is larger than an honest bundle.
    let seq = h.seq;
    let offer = with_core(inner.engine().core(), move |c| c.history_offer(&g, seq))
        .await
        .map_err(|_| ())
        .and_then(|raw| decode_offer(&raw))
        .map_err(|()| Outcome::OfferUnread)?;
    if offer.request_id != h.request_id
        || offer.sender_user != h.sender_user
        || offer.sender_device != h.sender_device
        || offer.lo == 0
        || offer.lo > offer.hi
    {
        return Err(Outcome::OfferUnread);
    }
    if !fits(&offer, receiver.limit()) {
        return Err(Outcome::Oversized);
    }
    // The earliest sender of these parts is their sharer: a copy another member re-sent is refused here, before any
    // download, even when the instance names its sender the claimant (the core refuses it too).
    let mut before = Vec::with_capacity(earlier.len());
    for e in earlier {
        let seq = e.seq;
        if let Ok(o) = with_core(inner.engine().core(), move |c| c.history_offer(&g, seq))
            .await
            .map_err(|_| ())
            .and_then(|raw| decode_offer(&raw))
        {
            before.push(o);
        }
    }
    if copies_earlier(&offer, &before) {
        return Err(Outcome::NotOriginal);
    }

    // 3. The parts, then the fingerprint rows.
    let total = u32::try_from(offer.parts.len()).unwrap_or(u32::MAX);
    progress(inner, channel, SharedImport::Importing { done: 0, total });
    let mut parts = Vec::with_capacity(offer.parts.len());
    for (i, (blob, size)) in offer.parts.iter().enumerate() {
        let stored = size.saturating_add(TAG);
        let reply = inner
            .api()
            .http_route_capped::<r::GetBlob>(&[&channel.hex(), &hex(blob)], NoBody, true, stored)
            .await
            .map_err(|_| Outcome::DownloadFailed)?;
        if reply.status != 200 || reply.body.len() as u64 != stored {
            return Err(Outcome::DownloadFailed);
        }
        #[cfg(feature = "testing")]
        receiver
            .fetched
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        parts.push(reply.body);
        let done = u32::try_from(i + 1).unwrap_or(u32::MAX);
        progress(inner, channel, SharedImport::Importing { done, total });
    }
    let prints = fingerprints(inner, h.request_id, g, offer.lo, offer.hi).await?;

    // 4. The import, under the envelope's authenticated sender (the claimant).
    let parts = Arc::new(encode_parts(&parts));
    let printed = Arc::new(encode_prints(&g, &prints));
    let (request, sharer) = (h.request_id, h.sender_user);
    let _importing = inner.upkeep().imports().begin();
    let import = |parts: Arc<Vec<u8>>, printed: Arc<Vec<u8>>| async move {
        with_core(inner.engine().core(), move |c| {
            c.history_import(&request, &g, &sharer, &parts, &printed)
        })
        .await
        .map_err(|_| ())
        .and_then(|raw| decode_imported(&raw))
    };
    let (mut imported, dropped, mut gaps) = import(parts.clone(), printed.clone())
        .await
        .map_err(|()| Outcome::ImportRefused)?;
    // Entries of a sender whose signed list this device does not hold were dropped: read the group's lists once, and
    // import once more if that brought one in (the core merges by seq; nothing held is replaced).
    if dropped > 0 && lists_arrived(inner, g, &prints).await {
        let (more, _, left) = import(parts, printed)
            .await
            .map_err(|()| Outcome::ImportRefused)?;
        imported += more;
        gaps = left;
    }
    inner.reread(g);
    Ok((imported, gaps))
}

/// Every fingerprint row of the request in `g` inside `[lo, hi]`, page by page.
async fn fingerprints(
    inner: &Inner,
    request: [u8; 16],
    g: [u8; 16],
    lo: u64,
    hi: u64,
) -> Result<Vec<Print>, Outcome> {
    let mut out: Vec<Print> = Vec::new();
    let mut from = lo;
    loop {
        let raw = match super::share::socket(
            inner,
            "GET",
            format!(
                "/v1/history/requests/{}/fingerprints?group={}&from={from}&limit={PAGE}",
                hex(&request),
                hex(&g)
            ),
            None,
        )
        .await
        {
            Some((200, raw)) => raw,
            _ => return Err(Outcome::FingerprintsFailed),
        };
        let page = decode_prints_page(&raw, from).map_err(|()| Outcome::FingerprintsFailed)?;
        if page.len() > PAGE {
            return Err(Outcome::FingerprintsFailed);
        }
        let full = page.len() == PAGE;
        let last = page.last().map(|p| p.seq);
        out.extend(page.into_iter().filter(|p| p.seq <= hi));
        if out.len() > MAX_PRINTS {
            return Err(Outcome::FingerprintsFailed);
        }
        match last {
            Some(last) if full && last < hi => from = last + 1,
            _ => return Ok(out),
        }
    }
}

/// Whether reading `g`'s signed device lists brought in a list of an uploader whose list this device did not hold: the
/// one retry an import gets for entries it dropped as unverified.
async fn lists_arrived(inner: &Inner, g: [u8; 16], prints: &[Print]) -> bool {
    let own = inner.snapshot().account.user_id.map(|u| u.0);
    let users: BTreeSet<[u8; 16]> = prints
        .iter()
        .map(|p| p.user)
        .filter(|u| Some(*u) != own)
        .collect();
    let unlisted = |users: BTreeSet<[u8; 16]>| async move {
        with_core(inner.engine().core(), move |c| {
            users
                .into_iter()
                .filter(|u| matches!(c.trusted_device_list(u), Ok(None)))
                .collect::<BTreeSet<_>>()
        })
        .await
    };
    let missing = unlisted(users).await;
    if missing.is_empty() {
        return false;
    }
    inner.engine().refresh_group_trust(g).await;
    let still = unlisted(missing.clone()).await;
    still.len() < missing.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offer(total: u64, parts: usize) -> Offer {
        Offer {
            request_id: [1; 16],
            lo: 1,
            hi: 2,
            total,
            parts: vec![([2; 32], 1); parts],
            sender_user: [3; 16],
            sender_device: [4; 16],
        }
    }

    /// Step 2: 64 MiB of plaintext plus each part's tag is the most an honest sharer sends; a byte more, no part or more
    /// than ten parts is refused before any download.
    #[test]
    fn an_offer_fits_only_within_the_bundle_bound() {
        let max = dilla_core::client::BUNDLE_MAX_PLAINTEXT as u64;
        assert!(fits(&offer(max + 16, 1), max));
        assert!(fits(&offer(max + 160, 10), max));
        assert!(!fits(&offer(max + 17, 1), max));
        assert!(!fits(&offer(max + 161, 10), max));
        assert!(!fits(&offer(17, 0), max));
        assert!(!fits(&offer(17, 11), max));
    }

    /// Step 1: only a claimant names a device; a lapsed claim (`null`s) names nobody, and a malformed answer fails.
    #[test]
    fn the_request_names_its_claimant_or_nobody() {
        let row =
            |u: Value, d: Value| Value::Array(vec![Value::Uint(1), u, d, Value::Uint(30)]).encode();
        assert_eq!(
            decode_claimant(&row(Value::Bytes(vec![1; 16]), Value::Bytes(vec![2; 16]))),
            Ok(Some(([1; 16], [2; 16])))
        );
        assert_eq!(decode_claimant(&row(Value::Null, Value::Null)), Ok(None));
        assert!(decode_claimant(&row(Value::Bytes(vec![1; 16]), Value::Null)).is_err());
        assert!(decode_claimant(&Value::Array(vec![Value::Uint(1)]).encode()).is_err());
    }

    /// Step 3: a page must ascend strictly from `from`; it re-encodes as the core's one-group fingerprints.
    #[test]
    fn a_fingerprint_page_ascends_from_its_start() {
        let row = |seq: u64| {
            Value::Array(vec![
                Value::Uint(seq),
                Value::Uint(1),
                Value::Bytes(vec![1; 16]),
                Value::Bytes(vec![2; 16]),
                Value::Bytes(vec![3; 32]),
                Value::Bytes(vec![4; 32]),
                Value::Uint(100),
            ])
        };
        let page = |seqs: &[u64]| Value::Array(seqs.iter().map(|s| row(*s)).collect()).encode();
        let got = decode_prints_page(&page(&[3, 4, 9]), 3).unwrap();
        assert_eq!(got.iter().map(|p| p.seq).collect::<Vec<_>>(), vec![3, 4, 9]);
        assert!(decode_prints_page(&page(&[4, 4]), 1).is_err());
        assert!(decode_prints_page(&page(&[5, 4]), 1).is_err());
        assert!(decode_prints_page(&page(&[2]), 3).is_err());
        let encoded = encode_prints(&[7; 16], &got);
        let v = Value::decode(&encoded).unwrap();
        let groups = v.as_array().unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(
            groups[0].as_array().unwrap()[1].as_array().unwrap().len(),
            3
        );
    }

    /// The trigger: held rows decode strictly.
    #[test]
    fn held_rows_decode_strictly() {
        let row = |imported: u64| {
            Value::Array(vec![Value::Array(vec![
                Value::Uint(5),
                Value::Bytes(vec![1; 16]),
                Value::Bytes(vec![2; 16]),
                Value::Bytes(vec![3; 16]),
                Value::Uint(imported),
            ])])
            .encode()
        };
        let held = decode_held(&row(1)).unwrap();
        assert_eq!(held.len(), 1);
        assert!(held[0].imported && held[0].seq == 5);
        assert!(decode_held(&row(2)).is_err());
    }

    fn held(seq: u64, request: u8, imported: bool) -> Held {
        Held {
            seq,
            request_id: [request; 16],
            sender_user: [seq as u8; 16],
            sender_device: [seq as u8; 16],
            imported,
        }
    }

    const G: [u8; 16] = [9; 16];

    /// Review I1, after a restart: the core says the replacement's envelope imported, so the superseded envelope of
    /// the same request is finished without running, and nothing is left parked for a ready to retry.
    #[test]
    fn an_imported_request_finishes_its_superseded_envelopes_unrun() {
        let mut st = RxState::default();
        let held = [held(4, 1, false), held(9, 1, true), held(12, 2, false)];
        let run = st.plan(G, &held);
        assert_eq!(run.iter().map(|h| h.seq).collect::<Vec<_>>(), vec![12]);
        assert!(st.finished.contains(&(G, 4)) && st.finished.contains(&(G, 9)));
        st.unpark();
        assert_eq!(st.plan(G, &held).len(), 1, "only request 2 is still open");
    }

    /// Review I1, within a session: the replacement's import finishes the older parked envelope and any newer one of
    /// the request (one import per request).
    #[test]
    fn an_import_finishes_older_and_newer_envelopes_of_its_request() {
        let mut st = RxState::default();
        let old = held(4, 1, false);
        let new = held(9, 1, false);
        assert!(st.begin(G, &old));
        st.ended(G, &old, Outcome::NotClaimant);
        assert!(st.parked.contains_key(&(G, 4)));
        assert!(st.begin(G, &new));
        st.ended(G, &new, Outcome::Imported);
        assert!(st.parked.is_empty());
        assert!(st.finished.contains(&(G, 4)));
        let newer = held(15, 1, false);
        assert!(st.plan(G, &[old, new, newer]).is_empty());
        assert!(!st.begin(G, &newer));
    }

    /// Review I1/M3: a parked envelope runs again only within its attempts, then is finished for the session.
    #[test]
    fn a_parked_envelope_runs_at_most_max_attempts_times() {
        let mut st = RxState::default();
        let h = held(4, 1, false);
        let mut runs = 0;
        for _ in 0..10 {
            st.unpark();
            for h in st.plan(G, &[h]) {
                assert!(st.begin(G, &h));
                st.ended(G, &h, Outcome::NotClaimant);
                runs += 1;
            }
        }
        assert_eq!(runs, MAX_ATTEMPTS);
        assert!(st.finished.contains(&(G, 4)) && st.parked.is_empty());
    }

    /// Review I2: an envelope carrying an earlier envelope's parts from another sender is a copy; the same sender, or
    /// other parts (a replacement claimant's own bundle), is not.
    #[test]
    fn a_re_sent_copy_is_told_from_an_original() {
        let original = offer(100, 1);
        let mut copy = original.clone();
        copy.sender_user = [7; 16];
        copy.sender_device = [8; 16];
        assert!(copies_earlier(&copy, std::slice::from_ref(&original)));
        let mut device_only = original.clone();
        device_only.sender_device = [8; 16];
        assert!(copies_earlier(
            &device_only,
            std::slice::from_ref(&original)
        ));
        assert!(!copies_earlier(&original, std::slice::from_ref(&original)));
        let mut replacement = copy.clone();
        replacement.parts = vec![([5; 32], 1)];
        assert!(!copies_earlier(&replacement, &[original]));
        assert!(!copies_earlier(&copy, &[]));
    }

    /// Only an import and a refusal are final; a step that may pass later parks the envelope.
    #[test]
    fn only_imports_and_refusals_are_final() {
        assert!(Outcome::Imported.is_final());
        assert!(Outcome::Oversized.is_final());
        assert!(Outcome::ImportRefused.is_final());
        assert!(Outcome::NotOriginal.is_final());
        assert!(!Outcome::NotClaimant.is_final());
        assert!(!Outcome::RequestUnread.is_final());
        assert!(!Outcome::DownloadFailed.is_final());
        assert!(!Outcome::FingerprintsFailed.is_final());
    }
}
