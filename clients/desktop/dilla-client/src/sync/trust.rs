//! The trust refresh: a port of state/trust.ts (`readDeviceListHistory`, `signedHeadList`, `headAttestation`,
//! `historyFrom`, `ingestAccountKind`) and the controller's `refreshTrustOnce`. The server only supplies bytes; the core
//! authenticates every signature and leaf. A leaf whose user's signed device list the core has not accepted keeps its
//! messages held (`cannot-read`) until its history is ingested here and `revalidate_pending` releases them.

use std::collections::{HashMap, HashSet};

use crate::gateway::frames::Value;

use super::api::{Api, CoreHandle, with_core};
use super::value::{self, DecodeError, Rows, arr, bin16, bin32, opt, text, u53, uint};

const MAX_VERSIONS: u64 = 1024;
/// trust.ts `MAX_REPLY_ROWS`: the most rows a core answer (pending leaves, trust state) is read with.
const MAX_REPLY_ROWS: usize = 4096;
const MAX_BYTES: usize = 4_194_304;
const PAGE: usize = 64;
const MAX_HEAD: usize = 1_048_576;

/// core-port.ts `PendingLeaf`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingLeaf {
    pub group_id: [u8; 16],
    pub leaf_index: u32,
    pub user_id: [u8; 16],
    pub cached_version: u64,
    /// `unknown`, `changed` or `ready-refresh`.
    pub reason: String,
}

/// trust.ts `decodeBoundedArray`: a top-level array of at most [`MAX_REPLY_ROWS`] rows.
fn bounded(raw: &[u8]) -> Result<Rows, DecodeError> {
    let rows = Rows::of(raw)?;
    if rows.iter().len() > MAX_REPLY_ROWS {
        return Err(DecodeError("limit"));
    }
    Ok(rows)
}

pub fn decode_pending_leaves(raw: &[u8]) -> Result<Vec<PendingLeaf>, DecodeError> {
    bounded(raw)?
        .iter()
        .map(|row| {
            let a = arr(row, 5)?;
            let leaf = u53(&a[1])?;
            let reason = text(&a[4])?;
            if !matches!(reason.as_str(), "unknown" | "changed" | "ready-refresh") {
                return Err(DecodeError("leaf reason"));
            }
            Ok(PendingLeaf {
                group_id: bin16(&a[0])?,
                leaf_index: u32::try_from(leaf).map_err(|_| DecodeError("leaf index"))?,
                user_id: bin16(&a[2])?,
                cached_version: uint(&a[3])?,
                reason,
            })
        })
        .collect()
}

/// core-port.ts `TrustRecord`: one `trust_state` row (ABI 8), public keys only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrustRecord {
    pub user_id: [u8; 16],
    pub umk: [u8; 32],
    pub first_seen: u64,
    pub verified: bool,
    pub changed_umk: Option<[u8; 32]>,
    /// The stored verdict of the user's leaves still in an active group (`E_UMK_CHANGED` wins), as the core spelt it.
    pub blocked: Option<String>,
}

/// trust.ts `decodeTrustState`: `[[user_id, umk, first_seen, verified 0|1, changed_umk|null, blocked|null]]`. The
/// five-element row of ABI 7 is refused, as is a verified bit other than 0 or 1.
pub fn decode_trust_state(raw: &[u8]) -> Result<Vec<TrustRecord>, DecodeError> {
    bounded(raw)?
        .iter()
        .map(|row| {
            let a = arr(row, 6)?;
            let verified = u53(&a[3])?;
            if verified > 1 {
                return Err(DecodeError("verified bit"));
            }
            Ok(TrustRecord {
                user_id: bin16(&a[0])?,
                umk: bin32(&a[1])?,
                first_seen: uint(&a[2])?,
                verified: verified == 1,
                changed_umk: opt(&a[4], bin32)?,
                blocked: opt(&a[5], text)?,
            })
        })
        .collect()
}

/// A device-list read that does not hold together (trust.ts `E_DEVICE_LIST_STALE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stale;

/// trust.ts `headRow`: `[version, list, ssk_signature, prev_hash]`, plus the account-kind attestation (wire 4), plus the
/// account's keys (wire 6).
fn head_row(head: &[u8]) -> Result<Vec<Value>, Stale> {
    match value::decode(head).map_err(|_| Stale)? {
        Value::Array(row) if matches!(row.len(), 4 | 5 | 8) => Ok(row),
        _ => Err(Stale),
    }
}

/// trust.ts `signedHeadList`: the signed DeviceList inside the head row, as the core caches it.
pub fn signed_head_list(head: &[u8]) -> Result<Vec<u8>, Stale> {
    head_row(head)?[1]
        .as_bytes()
        .map(<[u8]>::to_vec)
        .ok_or(Stale)
}

/// trust.ts `headAttestation`.
pub fn head_attestation(head: &[u8]) -> Result<Option<Vec<u8>>, Stale> {
    let row = head_row(head)?;
    match row.get(4) {
        Some(v) => v.as_bytes().map(|b| Some(b.to_vec())).ok_or(Stale),
        None => Ok(None),
    }
}

/// trust.ts `historyFrom`: the rows of `history` from `version` on, or `None` when it holds none. One malformed row
/// (trust.ts `arr(row, 4)`) makes the whole slice `None`, never a partial one.
pub fn history_from(history: &[u8], version: u64) -> Option<Vec<u8>> {
    let rows = Rows::of(history).ok()?;
    if rows.iter().len() as u64 > MAX_VERSIONS {
        return None;
    }
    let mut kept: Vec<Value> = Vec::new();
    for row in rows.iter() {
        let v = uint(&arr(row, 4).ok()?[0]).ok()?;
        if v >= version {
            kept.push(row.clone());
        }
    }
    (!kept.is_empty()).then(|| Value::Array(kept).encode())
}

/// trust.ts `readDeviceListHistory`: the user's served head and the signed rows from `cached_version` up to it, read
/// twice over when the head moved meanwhile; every bound trust.ts holds (1024 versions, 4 MiB, 64-row pages, rows that
/// chain one version at a time and end at the head) is held here.
pub async fn read_device_list_history(
    api: &Api,
    user: &[u8; 16],
    cached_version: u64,
) -> Result<(Vec<u8>, Vec<u8>), Stale> {
    read_history(api, user, cached_version)
        .await
        .map_err(|_| Stale)
}

/// Why a device-list read failed: the served rows did not hold together, or the instance refused or never answered a
/// request (its code and any `retry_after_ms` kept, so the trust pass can wait a rate limit out).
#[derive(Debug, Clone)]
pub(super) enum ReadFailure {
    Stale,
    Api(super::api::ApiError),
}

impl From<Stale> for ReadFailure {
    fn from(_: Stale) -> Self {
        Self::Stale
    }
}

impl ReadFailure {
    /// The outcome code only (`E_DEVICE_LIST_STALE`, or the instance's code), never an id.
    fn code(&self) -> &str {
        match self {
            Self::Stale => "E_DEVICE_LIST_STALE",
            Self::Api(e) => &e.code,
        }
    }

    fn retry_after_ms(&self) -> Option<u64> {
        match self {
            Self::Stale => None,
            Self::Api(e) => e.retry_after_ms,
        }
    }
}

/// [`read_device_list_history`], keeping why a read failed.
pub(super) async fn read_history(
    api: &Api,
    user: &[u8; 16],
    cached_version: u64,
) -> Result<(Vec<u8>, Vec<u8>), ReadFailure> {
    let mut budget_bytes = 0usize;
    let mut budget_rows = 0u64;
    for _ in 0..2 {
        let Some(candidate) = api.get_device_list(user).await.map_err(ReadFailure::Api)? else {
            return Err(Stale.into());
        };
        if candidate.raw.len() > MAX_HEAD || candidate.version < cached_version {
            return Err(Stale.into());
        }
        let row = head_row(&candidate.raw)?;
        let chain_row = Value::Array(row[..4].to_vec());
        if row[0].as_uint() != Some(candidate.version)
            || row[1].as_bytes() != Some(candidate.blob.as_slice())
            || row[2].as_bytes().is_none_or(|b| b.len() != 64)
            || row[3].as_bytes().is_none_or(|b| b.len() != 32)
        {
            return Err(Stale.into());
        }
        if candidate.version - cached_version > MAX_VERSIONS {
            return Err(Stale.into());
        }
        let mut after = cached_version.saturating_sub(1);
        let mut rows: Vec<Value> = Vec::new();
        if candidate.version == cached_version {
            rows.push(chain_row.clone());
            after = candidate.version;
            budget_rows += 1;
            budget_bytes += candidate.raw.len();
            if budget_rows > MAX_VERSIONS || budget_bytes > MAX_BYTES {
                return Err(Stale.into());
            }
        }
        let mut overran = false;
        while after < candidate.version {
            let (raw, got) = api
                .get_device_list_history(user, after)
                .await
                .map_err(ReadFailure::Api)?;
            budget_bytes += raw.len();
            if raw.len() > MAX_HEAD
                || budget_bytes > MAX_BYTES
                || got.is_empty()
                || got.len() > PAGE
            {
                return Err(Stale.into());
            }
            if budget_rows + got.len() as u64 > MAX_VERSIONS {
                return Err(Stale.into());
            }
            for v in &got {
                let r = v.as_array().filter(|r| r.len() == 4).ok_or(Stale)?;
                let version = r[0].as_uint().ok_or(Stale)?;
                if version != after + 1 {
                    return Err(Stale.into());
                }
                if version > candidate.version {
                    overran = true;
                    break;
                }
                if r[1].as_bytes().is_none()
                    || r[2].as_bytes().is_none_or(|b| b.len() != 64)
                    || r[3].as_bytes().is_none_or(|b| b.len() != 32)
                {
                    return Err(Stale.into());
                }
                rows.push(v.clone());
                after = version;
            }
            budget_rows += got.len() as u64;
            if overran {
                break;
            }
            let last = got
                .last()
                .and_then(|r| r.as_array())
                .and_then(|r| r[0].as_uint());
            if last != Some(after) {
                return Err(Stale.into());
            }
        }
        if rows.last() != Some(&chain_row) {
            return Err(Stale.into());
        }
        let head = api.get_device_list(user).await.map_err(ReadFailure::Api)?;
        if overran && head.as_ref().is_none_or(|h| h.version <= candidate.version) {
            return Err(Stale.into());
        }
        if let Some(head) = head
            && head.version == candidate.version
            && head.raw == candidate.raw
        {
            let history = Value::Array(rows).encode();
            if history.len() > MAX_BYTES {
                return Err(Stale.into());
            }
            return Ok((candidate.raw, history));
        }
    }
    Err(Stale.into())
}

/// trust.ts `ingestAccountKind`: the head's attestation goes to the core before the history; any refusal is handled
/// as a withheld attestation (nothing stored, the ingest still runs).
async fn ingest_account_kind(core: &CoreHandle, user: [u8; 16], head: &[u8]) {
    let Ok(Some(attestation)) = head_attestation(head) else {
        return;
    };
    let _ = with_core(core, move |c| c.account_kind_ingest(&user, &attestation)).await;
}

/// controller.ts `LEAF_VERDICTS` (sync/errors.ts): the core's own leaf verdicts, the only refusals that say a device is
/// off its list. A stale read or a limit says nothing about the device.
pub(crate) const LEAF_VERDICTS: &[&str] = &[
    "E_DEVICE_UNLISTED",
    "E_DEVICE_REVOKED",
    "E_CREDENTIAL",
    "E_TIER_MISMATCH",
];

/// What the trust refresh remembers between passes: the leaves already fetched (controller `fetchedLeaves`), so a leaf
/// is read once per (group, leaf, user, cached version, reason) until something about it changes; the leaves whose read
/// or ingest failed, tried again on a backoff; and the controller's annotations of the trust slice the core stores
/// nothing for (`unlistedUsers`, `historyFailedUsers`, `pendingUsers`, `ownRefusedLeaves`).
#[derive(Default)]
pub struct TrustMemory {
    /// Leaves whose read was ingested. A leaf whose read or ingest failed is never put here: the rows it holds would wait
    /// for an unrelated epoch change or ready otherwise.
    fetched: HashSet<String>,
    /// Leaves whose read or ingest failed, by the same key: not read again before `due`.
    retry: HashMap<String, Retry>,
    /// Users with a leaf in an active group whose last read of the signed list failed, whatever the reason, or whose list
    /// the store did not take: what it says is not known yet. An answer that there is no such list is one.
    unanswered: HashSet<[u8; 16]>,
    /// The leaves themselves could not be read from the store: who else is unanswered is not known.
    leaves_unread: bool,
    /// Users answered since [`Self::take_answered_feeds`], and the feeds that wait for a moderator's list: by group and
    /// moderator, so that one who goes on removing messages does not close the channel again and again.
    answered: HashSet<[u8; 16]>,
    list_waits: HashMap<([u8; 16], [u8; 16]), ListWait>,
    unlisted: HashSet<[u8; 16]>,
    history_failed: HashSet<[u8; 16]>,
    pending: HashSet<[u8; 16]>,
    own_refused: HashSet<([u8; 16], u32)>,
}

/// The refresh's annotations the trust slice reads (controller.ts `publishTrust`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Annotations {
    /// A leaf verdict refused the user's history (`unlistedUsers`).
    pub unlisted: HashSet<[u8; 16]>,
    /// The user's history read has not completed: failed, or never accepted (`pendingUsers`).
    pub pending: HashSet<[u8; 16]>,
    /// An own-user leaf whose history the core refused as under another key (`ownRefusedLeaves` is non-empty).
    pub own_refused: bool,
}

/// A failed leaf's next try: 5 s after the first failure, doubling (the key-package backoff's steps,
/// [`crate::account::keypackages::RETRY_MIN_MS`]) to 5 min for a failed read or a stale one, or to
/// [`VERDICT_RETRY_MAX_MS`] for a leaf verdict's refusal; or later when the instance asked for a longer wait
/// (`E_RATE_LIMITED`'s `retry_after_ms`, at most [`RETRY_AFTER_MAX_MS`]).
#[derive(Clone, Debug)]
struct Retry {
    delay_ms: u64,
    due: tokio::time::Instant,
    /// The end of the wait the instance asked for itself (the time of the failure when it asked for none).
    asked: tokio::time::Instant,
    /// The last failure's outcome code: a failure is logged only when it is new for the leaf.
    code: String,
}

/// A removal feed's wait for one moderator's list. In memory only: a restart waits anew.
#[derive(Clone, Copy)]
struct ListWait {
    last_try: tokio::time::Instant,
    waited: std::time::Duration,
}

impl ListWait {
    /// The wait up to `now`. The time since the last try counts for no more than the longest step between two: a device
    /// that was away meanwhile did not try.
    fn until(&self, now: tokio::time::Instant) -> std::time::Duration {
        use crate::account::keypackages::RETRY_MAX_MS;
        let step = std::time::Duration::from_millis(RETRY_MAX_MS);
        self.waited + now.saturating_duration_since(self.last_try).min(step)
    }

    fn is_over(&self, now: tokio::time::Instant) -> bool {
        use crate::account::keypackages::LIST_WAIT_MAX_MS;
        self.until(now) >= std::time::Duration::from_millis(LIST_WAIT_MAX_MS)
    }
}

/// The longest wait an instance's `retry_after_ms` can ask of a leaf's or a group's next read.
const RETRY_AFTER_MAX_MS: u64 = 900_000;
/// The longest wait after a leaf verdict's refusal ([`LEAF_VERDICTS`]): the list was read and judged, so it is read
/// again only now and then, in case the user's list changed.
const VERDICT_RETRY_MAX_MS: u64 = 1_800_000;

/// The wait an instance's `retry_after_ms` asks for, bounded (0: none).
pub(super) fn asked_ms(retry_after_ms: Option<u64>) -> u64 {
    retry_after_ms.unwrap_or(0).min(RETRY_AFTER_MAX_MS)
}

/// The wait after one more failure in a row, the last wait being `previous` (0: the first failure): 5 s, doubling to
/// `cap`, or the wait the instance asked for ([`asked_ms`]) when that is longer.
pub(super) fn retry_wait_ms(previous: u64, cap: u64, asked_ms: u64) -> u64 {
    previous
        .saturating_mul(2)
        .clamp(crate::account::keypackages::RETRY_MIN_MS, cap)
        .max(asked_ms)
}

impl TrustMemory {
    /// Whether a pass reads the leaf `key` at `now`: not once a read of it was ingested, and not before a failed one's
    /// retry is due.
    fn due(&self, key: &str, now: tokio::time::Instant) -> bool {
        !self.fetched.contains(key) && self.retry.get(key).is_none_or(|r| r.due <= now)
    }

    /// The leaf's read was ingested: it is not read again until something about it changes, and its retry ends.
    fn settled(&mut self, key: String) {
        self.retry.remove(&key);
        self.fetched.insert(key);
    }

    /// The leaf's read or ingest failed at `now` with `code`: it stays unfetched and is tried again after the next
    /// backoff step (capped at 5 min, or [`VERDICT_RETRY_MAX_MS`] for a leaf verdict), or after `retry_after_ms` if the
    /// instance asked for longer. Answers the wait in ms, and whether the failure is new for the leaf (its first since
    /// it was last read, or another code than the last one): only a new one is logged.
    fn failed(
        &mut self,
        key: String,
        now: tokio::time::Instant,
        retry_after_ms: Option<u64>,
        code: &str,
    ) -> (u64, bool) {
        use crate::account::keypackages::RETRY_MAX_MS;
        let last = self.retry.get(&key);
        let new = last.is_none_or(|r| r.code != code);
        let previous = last.map_or(0, |r| r.delay_ms);
        let cap = if LEAF_VERDICTS.contains(&code) {
            VERDICT_RETRY_MAX_MS
        } else {
            RETRY_MAX_MS
        };
        let asked_ms = asked_ms(retry_after_ms);
        let delay_ms = retry_wait_ms(previous, cap, asked_ms);
        self.retry.insert(
            key,
            Retry {
                delay_ms,
                due: now + std::time::Duration::from_millis(delay_ms),
                asked: now + std::time::Duration::from_millis(asked_ms),
                code: code.to_owned(),
            },
        );
        (delay_ms, new)
    }

    /// `group`'s feed met an entry of `user`, whose list no request got: whether it has waited for them long enough
    /// ([`crate::account::keypackages::LIST_WAIT_MAX_MS`]), which stays so until the list is answered. Without `counts`
    /// the time up to now is not added.
    pub(super) fn list_wait_over(
        &mut self,
        group: [u8; 16],
        user: [u8; 16],
        now: tokio::time::Instant,
        counts: bool,
    ) -> bool {
        let wait = self.list_waits.entry((group, user)).or_insert(ListWait {
            last_try: now,
            waited: std::time::Duration::ZERO,
        });
        if counts {
            wait.waited = wait.until(now);
        }
        wait.last_try = now;
        wait.is_over(now)
    }

    /// The lists `group`'s feed would no longer wait for at its next try are asked for once more by the next pass,
    /// whatever their retry says.
    pub(super) fn ask_again_for_ended_waits(
        &mut self,
        group: &[u8; 16],
        now: tokio::time::Instant,
    ) {
        for ((g, user), wait) in &self.list_waits {
            if g == group && wait.is_over(now) {
                let user = format!(":{}:", crate::state::hex(user));
                self.retry.retain(|key, _| !key.contains(&user));
            }
        }
    }

    /// `user`'s list was answered, whatever it says: no feed waits for it any more.
    pub(super) fn list_answered(&mut self, user: &[u8; 16]) {
        self.list_waits.retain(|(_, u), _| u != user);
    }

    /// Ends the waits for the lists a pass was answered since this was last asked, and names their groups.
    pub(super) fn take_answered_feeds(&mut self) -> HashSet<[u8; 16]> {
        let answered = std::mem::take(&mut self.answered);
        let unanswered = &self.unanswered;
        let ended = |u: &[u8; 16]| answered.contains(u) && !unanswered.contains(u);
        let mut feeds = HashSet::new();
        self.list_waits.retain(|(g, u), _| {
            let ended = ended(u);
            if ended {
                feeds.insert(*g);
            }
            !ended
        });
        feeds
    }

    /// Every wait has lasted `by` longer. Answers whether there is one.
    #[cfg(feature = "testing")]
    pub(super) fn age_list_waits(&mut self, by: std::time::Duration) -> bool {
        for wait in self.list_waits.values_mut() {
            wait.waited += by;
        }
        !self.list_waits.is_empty()
    }

    /// The failed leaves of `group` are read by the next pass, for a person who waits for them: this device's own backoff
    /// is left out, a wait the instance asked for is not. Leaves read already are not read again.
    pub(super) fn ask_again_for(&mut self, group: &[u8; 16]) {
        let prefix = format!("{}:", crate::state::hex(group));
        for (_, retry) in self
            .retry
            .iter_mut()
            .filter(|(k, _)| k.starts_with(&prefix))
        {
            retry.due = retry.asked;
        }
    }

    /// When the earliest failed leaf is due again, if any.
    pub fn next_retry(&self) -> Option<tokio::time::Instant> {
        self.retry.values().map(|r| r.due).min()
    }

    /// The users whose signed list could not be read for now ([`Self::unanswered`]); `None` when that is not known.
    pub(super) fn unanswered(&self) -> Option<HashSet<[u8; 16]>> {
        (!self.leaves_unread).then(|| self.unanswered.clone())
    }

    pub fn annotations(&self) -> Annotations {
        Annotations {
            unlisted: self.unlisted.clone(),
            pending: self.pending.clone(),
            own_refused: !self.own_refused.is_empty(),
        }
    }

    /// controller.ts `verifyContact`: the user's leaves are fetched again on the next pass.
    pub fn forget_user(&mut self, user: &[u8; 16]) {
        let hex = crate::state::hex(user);
        let other = |key: &String| key.split(':').nth(2) != Some(hex.as_str());
        self.fetched.retain(other);
        self.retry.retain(|key, _| other(key));
    }

    /// controller.ts `onReady`'s `fetchedLeaves.clear()`: every leaf is read again by the next pass. The annotations
    /// (unlisted, history pending, refused own leaves) are kept: only a pass that reads the user again changes them.
    pub fn forget_read_leaves(&mut self) {
        self.fetched.clear();
        self.retry.clear();
    }

    /// A user an earlier pass found not on their list (the tests seed it).
    #[cfg(test)]
    pub(crate) fn mark_unlisted_for_test(&mut self, user: [u8; 16]) {
        self.unlisted.insert(user);
    }

    /// controller.ts `refreshGroupTrust`'s first half: forgets the leaves of `group` already fetched, so the next pass
    /// reads them again.
    pub fn forget_group(&mut self, group: &[u8; 16]) {
        let prefix = format!("{}:", crate::state::hex(group));
        self.fetched.retain(|k| !k.starts_with(&prefix));
        self.retry.retain(|k, _| !k.starts_with(&prefix));
    }
}

/// One engine's trust refresh: a single pass at a time (controller.ts `trustRefresh` and `trustRefreshAgain`), and the
/// revision its passes move whenever they changed what the trust slice shows, so the slice is read again even when
/// nothing was ingested.
pub struct TrustPass {
    revision: tokio::sync::watch::Sender<u64>,
    /// Held while a pass runs; a later request waits on it.
    running: tokio::sync::Mutex<()>,
    /// A pass was asked for that no running pass has started on yet.
    again: std::sync::atomic::AtomicBool,
}

impl Default for TrustPass {
    fn default() -> Self {
        Self {
            revision: tokio::sync::watch::channel(0).0,
            running: tokio::sync::Mutex::new(()),
            again: std::sync::atomic::AtomicBool::new(false),
        }
    }
}

impl TrustPass {
    /// Runs `pass` unless a pass already running absorbs the request: a request during a pass makes exactly one more pass
    /// run after it, however many came meanwhile. Returns once a pass that began after the request has finished.
    pub async fn run<F, Fut>(&self, mut pass: F)
    where
        F: FnMut() -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        use std::sync::atomic::Ordering;
        self.again.store(true, Ordering::SeqCst);
        let _running = self.running.lock().await;
        while self.again.swap(false, Ordering::SeqCst) {
            pass().await;
        }
    }

    /// Wakes on every pass that changed what the trust slice shows.
    pub fn revisions(&self) -> tokio::sync::watch::Receiver<u64> {
        self.revision.subscribe()
    }

    fn bump(&self) {
        self.revision.send_modify(|n| *n = n.wrapping_add(1));
    }
}

/// `Engine::refresh_trust`: one single-flight pass ([`TrustPass::run`]) of [`refresh_once`]; an ingest tells the hooks
/// and marks every active group changed, as before. Answers when the earliest failed leaf is due again, if any.
pub(crate) async fn refresh(engine: &super::Engine, now_s: u64) -> Option<tokio::time::Instant> {
    engine
        .trust_pass
        .run(|| async {
            // The pass counts as reading until it ends (the test hold waits it out).
            #[cfg(feature = "testing")]
            let _reading = engine.trust_pass_held().await;
            if engine.stopped() {
                return;
            }
            if refresh_once(
                &engine.api,
                &engine.core,
                &engine.trust,
                &engine.trust_pass,
                now_s,
            )
            .await
            {
                engine.hooks.trust_changed();
                for g in engine.groups().await.iter().filter(|g| g.state == 2) {
                    engine.hooks.group_changed(g.group_id);
                }
            }
        })
        .await;
    engine.trust.lock().await.next_retry()
}

/// The engine's trust revision, for the trust area's watcher.
pub(crate) fn revisions_of(engine: &super::Engine) -> tokio::sync::watch::Receiver<u64> {
    engine.trust_pass.revisions()
}

/// A user's served device-list head and the signed rows read up to it.
type Signed = (Vec<u8>, Vec<u8>);

/// The own user of the core, if it has one.
async fn own_user(core: &CoreHandle) -> Option<[u8; 16]> {
    with_core(core, |c| c.identity())
        .await
        .ok()
        .and_then(|raw| super::api::Identity::decode(&raw))
        .and_then(|i| i.user_id)
}

/// The trust memory's key of a pending leaf: (group, leaf, user, cached version, reason).
fn leaf_key(leaf: &PendingLeaf) -> String {
    format!(
        "{}:{}:{}:{}:{}",
        crate::state::hex(&leaf.group_id),
        leaf.leaf_index,
        crate::state::hex(&leaf.user_id),
        leaf.cached_version,
        leaf.reason
    )
}

/// controller.ts `refreshTrustOnce`: every pending leaf's user history is read once per pass from the oldest version any
/// of its leaves caches, ingested for that leaf, and the leaf's held rows are revalidated; the annotations the trust slice
/// shows (unlisted, history pending, an own leaf under another key) are kept in `memory`. Answers whether anything was
/// ingested.
pub async fn refresh_once(
    api: &Api,
    core: &CoreHandle,
    memory: &tokio::sync::Mutex<TrustMemory>,
    pass: &TrustPass,
    now_s: u64,
) -> bool {
    let Ok(Ok(leaves)) = with_core(core, |c| {
        c.pending_leaves().map(|raw| decode_pending_leaves(&raw))
    })
    .await
    else {
        memory.lock().await.leaves_unread = true;
        return false;
    };
    let own = own_user(core).await;
    let before = memory.lock().await.annotations();
    {
        let mut m = memory.lock().await;
        m.leaves_unread = false;
        // A user the core no longer reports in any active group has no history left to wait for.
        let present: HashSet<[u8; 16]> = leaves.iter().map(|l| l.user_id).collect();
        m.history_failed.retain(|u| present.contains(u));
        m.unanswered.retain(|u| present.contains(u));
        // A refused own leaf the core no longer reports has left the group (a validated Remove).
        let current: HashSet<([u8; 16], u32)> =
            leaves.iter().map(|l| (l.group_id, l.leaf_index)).collect();
        m.own_refused.retain(|l| current.contains(l));
    }
    // Users with a leaf whose signed history the core has never accepted; a successful ingest below caches their list.
    let mut unknown: HashSet<[u8; 16]> = leaves
        .iter()
        .filter(|l| l.reason == "unknown")
        .map(|l| l.user_id)
        .collect();
    let mut oldest: HashMap<[u8; 16], u64> = HashMap::new();
    for leaf in &leaves {
        let v = oldest.entry(leaf.user_id).or_insert(leaf.cached_version);
        *v = (*v).min(leaf.cached_version);
    }
    // Per user: the served head and its signed history, or why a read of them failed this pass.
    let mut histories: HashMap<[u8; 16], Result<Signed, ReadFailure>> = HashMap::new();
    let mut ingested = false;
    let now = tokio::time::Instant::now();
    // The outcome codes logged this pass: one line per code, however many leaves share it.
    let mut logged: HashSet<String> = HashSet::new();
    {
        // A failed leaf the core no longer reports (judged since, gone, or under a new cached version or reason) has no
        // retry left: its new key, if any, is read at once.
        let keys: HashSet<String> = leaves.iter().map(leaf_key).collect();
        memory.lock().await.retry.retain(|k, _| keys.contains(k));
    }
    for leaf in leaves {
        let key = leaf_key(&leaf);
        if !memory.lock().await.due(&key, now) {
            continue;
        }
        let user = leaf.user_id;
        if let std::collections::hash_map::Entry::Vacant(slot) = histories.entry(user) {
            let from = oldest.get(&user).copied().unwrap_or(leaf.cached_version);
            #[cfg(feature = "testing")]
            faults::trust_read_gate(core, &user).await;
            let read = read_history(api, &user, from).await;
            let mut m = memory.lock().await;
            if matches!(read, Err(ReadFailure::Api(_))) {
                m.unanswered.insert(user);
            } else {
                m.unanswered.remove(&user);
                m.answered.insert(user);
            }
            match &read {
                Ok(_) => {
                    m.history_failed.remove(&user);
                }
                Err(_) => {
                    m.history_failed.insert(user);
                }
            }
            slot.insert(read);
        }
        // Neither a failed read nor a refused ingest counts as a read: the leaf keeps its rows held and is tried again
        // once its backoff is due (or at once after an epoch change, a ready or a verification).
        let (head, history) = match histories.get(&user) {
            Some(Ok(signed)) => signed.clone(),
            Some(Err(e)) => {
                let (wait, code) = (e.retry_after_ms(), e.code().to_owned());
                let (_, new) = memory.lock().await.failed(key, now, wait, &code);
                if new && logged.insert(code.clone()) {
                    // The outcome code only: no user, device, group or key.
                    log::warn!(
                        "trust: a signed device-list read failed: {code}; tried again on a backoff"
                    );
                }
                #[cfg(feature = "testing")]
                faults::trust_read_failed(core, &user).await;
                continue;
            }
            None => continue,
        };
        let Ok(head_list) = signed_head_list(&head) else {
            let code = "E_DEVICE_LIST_STALE";
            let (_, new) = memory.lock().await.failed(key, now, None, code);
            if new && logged.insert(code.to_owned()) {
                log::warn!(
                    "trust: a signed device-list read failed: {code}; tried again on a backoff"
                );
            }
            continue;
        };
        ingest_account_kind(core, user, &head).await;
        let (g, index) = (leaf.group_id, leaf.leaf_index);
        let verdict = with_core(core, move |c| {
            c.device_list_ingest(&g, index, &user, &history, &head_list, now_s)
        })
        .await;
        // A refusal (a leaf verdict, a stale read) keeps the leaf untrusted and is tried again on the backoff. Only the
        // core's own leaf verdicts mark the user unlisted; an own-user history under another key is an own-trust signal
        // instead.
        let verdict = match verdict {
            Ok(v) => v,
            // The group went while its list was read (a call was left): no failure of the list, and nothing to try again.
            // A join of the same call would have the same leaf, and wait for its backoff.
            Err(e) if e.code == "E_CORE_NOT_FOUND" => continue,
            Err(e) => {
                let mut m = memory.lock().await;
                if LEAF_VERDICTS.contains(&e.code) {
                    m.unlisted.insert(user);
                }
                if super::removals::store_code(e.code) {
                    m.unanswered.insert(user);
                }
                if e.code == "E_UMK_CHANGED" && own == Some(user) {
                    m.own_refused.insert((g, index));
                }
                let (_, new) = m.failed(key, now, None, e.code);
                if new && logged.insert(e.code.to_owned()) {
                    log::warn!(
                        "trust: a signed device-list ingest was refused: {}; tried again on a backoff",
                        e.code
                    );
                }
                continue;
            }
        };
        memory.lock().await.settled(key);
        let version = value::decode(&verdict).ok().and_then(|v| {
            v.as_array()
                .and_then(|a| a.first())
                .and_then(Value::as_uint)
        });
        // The core caches this version now and anchors the user's later ingests on it.
        if let (Some(version), Some(Ok((head, history)))) = (version, histories.get(&user).cloned())
            && let Some(rest) = history_from(&history, version)
        {
            histories.insert(user, Ok((head, rest)));
        }
        {
            let mut m = memory.lock().await;
            m.unlisted.remove(&user);
            m.own_refused.remove(&(g, index));
        }
        unknown.remove(&user);
        let _ = with_core(core, move |c| c.revalidate_pending(&g, index, 256)).await;
        ingested = true;
    }
    let after = {
        let mut m = memory.lock().await;
        let pending: HashSet<[u8; 16]> = m.history_failed.union(&unknown).copied().collect();
        m.pending = pending;
        m.annotations()
    };
    if ingested || after != before {
        pass.bump();
    }
    ingested
}

/// The engine's trust memory, for the trust area (`crate::features::trust`): the annotations it publishes and the
/// user a verification asks to read again.
pub(crate) async fn annotations_of(engine: &super::Engine) -> Annotations {
    engine.trust.lock().await.annotations()
}

pub(crate) async fn forget_user(engine: &super::Engine, user: &[u8; 16]) {
    engine.trust.lock().await.forget_user(user);
}

/// Test-only fault injection (feature `testing`): one device's reads of one user's signed device list are refused
/// `429 E_RATE_LIMITED`, as a cold start's rate-limit window does, before any request is written. Every reader goes
/// through [`Api::get_device_list`]: the trust pass, a commit's Add check, the Bot catalog's pin.
#[cfg(feature = "testing")]
pub mod faults {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use super::super::api::{ApiError, CoreHandle, Identity, with_core};

    /// One armed fault's state and what it saw.
    #[derive(Clone, Copy, Default)]
    struct Seen {
        status: u16,
        code: &'static str,
        /// Reads of the list it refused (any reader: the trust pass, an Add check, the Bot catalog's pin).
        refused: u32,
        /// Trust passes whose read of the list failed (each recorded the leaf's failure before this counts it).
        trust_failed: u32,
        /// Trust passes waiting at [`trust_read_gate`] now.
        trust_waiting: u32,
        /// A trust pass's read of the list waits at the gate ([`DeviceListFault::hold_trust_reads`]).
        hold: bool,
        /// The next failed trust read ends the fault ([`DeviceListFault::fail_held_then_lift`]).
        lift_after_trust_failure: bool,
        /// Reads go through again.
        lifted: bool,
    }

    /// The reading device and the read user.
    type Key = ([u8; 16], [u8; 16]);
    type Faults = HashMap<Key, Seen>;

    static FAIL: Mutex<Option<Faults>> = Mutex::new(None);
    /// Moves on every change, so tests and the gate wait on it instead of polling.
    static CHANGED: std::sync::LazyLock<tokio::sync::watch::Sender<u64>> =
        std::sync::LazyLock::new(|| tokio::sync::watch::channel(0).0);

    fn faults() -> std::sync::MutexGuard<'static, Option<Faults>> {
        FAIL.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn changed() {
        CHANGED.send_modify(|n| *n = n.wrapping_add(1));
    }

    /// Every read of `user`'s device list by `device` is refused (429) until the answered guard is dropped or
    /// [`DeviceListFault::lift`]ed.
    pub fn fail_device_list_reads(device: [u8; 16], user: [u8; 16]) -> DeviceListFault {
        fail_device_list_reads_with(device, user, 429, "E_RATE_LIMITED")
    }

    /// [`fail_device_list_reads`] with another `status` and `code` (0 for a local failure).
    pub fn fail_device_list_reads_with(
        device: [u8; 16],
        user: [u8; 16],
        status: u16,
        code: &'static str,
    ) -> DeviceListFault {
        let seen = Seen {
            status,
            code,
            ..Seen::default()
        };
        faults()
            .get_or_insert_with(HashMap::new)
            .insert((device, user), seen);
        changed();
        DeviceListFault { device, user }
    }

    /// An armed [`fail_device_list_reads`]: dropping it (a test that panics included) lifts it.
    pub struct DeviceListFault {
        device: [u8; 16],
        user: [u8; 16],
    }

    impl DeviceListFault {
        fn seen(&self) -> Seen {
            faults()
                .as_ref()
                .and_then(|m| m.get(&(self.device, self.user)).copied())
                .unwrap_or_default()
        }

        fn update(&self, f: impl FnOnce(&mut Seen)) {
            if let Some(seen) = faults()
                .as_mut()
                .and_then(|m| m.get_mut(&(self.device, self.user)))
            {
                f(seen);
            }
            changed();
        }

        async fn wait(&self, within: std::time::Duration, until: impl Fn(Seen) -> bool) -> bool {
            let mut rx = CHANGED.subscribe();
            tokio::time::timeout(within, rx.wait_for(|_| until(self.seen())))
                .await
                .is_ok_and(|r| r.is_ok())
        }

        /// How many reads it refused so far.
        pub fn refused(&self) -> u32 {
            self.seen().refused
        }

        /// How many trust passes failed to read the list so far.
        pub fn trust_failures(&self) -> u32 {
            self.seen().trust_failed
        }

        /// A trust pass's read of the list waits (before any request) until [`Self::fail_held_then_lift`]: so no pass
        /// can read it while the test sets up what a failed read must not release. Other readers are refused at once.
        pub fn hold_trust_reads(&self) {
            self.update(|s| s.hold = true);
        }

        /// Waits up to `within` until a trust pass waits at the held read. Answers whether one does.
        pub async fn trust_read_waiting(&self, within: std::time::Duration) -> bool {
            self.wait(within, |s| s.trust_waiting > 0).await
        }

        /// The held trust reads go on and fail (refused, as every read still is), and the first such failure ends the
        /// fault: from then on every read goes through, as a rate-limit window ending right after it refused a pass.
        pub fn fail_held_then_lift(&self) {
            self.update(|s| {
                s.lift_after_trust_failure = true;
                s.hold = false;
            });
        }

        /// Waits up to `within` until a trust pass of the device has failed to read the list at least once (the pass
        /// recorded the leaf's failure first). Answers whether one has.
        pub async fn trust_pass_failed(&self, within: std::time::Duration) -> bool {
            self.wait(within, |s| s.trust_failed > 0).await
        }

        /// The reads go through again, as a rate-limit window ending.
        pub fn lift(self) {}
    }

    impl Drop for DeviceListFault {
        fn drop(&mut self) {
            if let Some(m) = faults().as_mut() {
                m.remove(&(self.device, self.user));
            }
            changed();
        }
    }

    /// The core's own device, while any fault is armed.
    async fn own_device(core: &CoreHandle) -> Option<[u8; 16]> {
        if faults().as_ref().is_none_or(HashMap::is_empty) {
            return None;
        }
        with_core(core, |c| c.identity())
            .await
            .ok()
            .and_then(|raw| Identity::decode(&raw))
            .and_then(|i| i.device_id)
    }

    /// The refusal for this read, if one is armed (not lifted) for the reading device (the core's own) and `user`.
    pub(in crate::sync) async fn device_list_read(
        core: &CoreHandle,
        user: &[u8; 16],
    ) -> Option<ApiError> {
        let device = own_device(core).await?;
        let (status, code) = {
            let mut fail = faults();
            let seen = fail.as_mut()?.get_mut(&(device, *user))?;
            if seen.lifted {
                return None;
            }
            seen.refused += 1;
            (seen.status, seen.code)
        };
        changed();
        let mut e = ApiError::local(status, code, "injected device-list read failure");
        e.retry_after_ms = (status == 429).then_some(1000);
        Some(e)
    }

    /// A trust pass about to read `user`'s list waits here while the fault holds trust reads.
    pub(super) async fn trust_read_gate(core: &CoreHandle, user: &[u8; 16]) {
        let Some(device) = own_device(core).await else {
            return;
        };
        let key = (device, *user);
        let held =
            |f: &Option<Faults>| f.as_ref().and_then(|m| m.get(&key)).is_some_and(|s| s.hold);
        let mut rx = CHANGED.subscribe();
        {
            let mut fail = faults();
            if !held(&fail) {
                return;
            }
            if let Some(s) = fail.as_mut().and_then(|m| m.get_mut(&key)) {
                s.trust_waiting += 1;
            }
        }
        changed();
        let _ = rx.wait_for(|_| !held(&faults())).await;
        if let Some(s) = faults().as_mut().and_then(|m| m.get_mut(&key)) {
            s.trust_waiting -= 1;
        }
        changed();
    }

    /// A trust pass of this device recorded a failed read of `user`'s list.
    pub(super) async fn trust_read_failed(core: &CoreHandle, user: &[u8; 16]) {
        let Some(device) = own_device(core).await else {
            return;
        };
        if let Some(seen) = faults().as_mut().and_then(|m| m.get_mut(&(device, *user))) {
            seen.trust_failed += 1;
            if seen.lift_after_trust_failure {
                seen.lifted = true;
            }
        }
        changed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn head_rows_and_history_slices() {
        let row = |v: u64| {
            Value::Array(vec![
                Value::Uint(v),
                Value::Bytes(vec![v as u8; 3]),
                Value::Bytes(vec![0; 64]),
                Value::Bytes(vec![0; 32]),
            ])
        };
        let mut head = row(3).as_array().unwrap().to_vec();
        head.push(Value::Bytes(vec![9; 5]));
        let head = Value::Array(head).encode();
        assert_eq!(signed_head_list(&head).unwrap(), vec![3; 3]);
        assert_eq!(head_attestation(&head).unwrap(), Some(vec![9; 5]));
        assert_eq!(head_attestation(&row(3).encode()).unwrap(), None);
        assert!(signed_head_list(&Value::Array(vec![Value::Uint(1)]).encode()).is_err());
        let history = Value::Array(vec![row(1), row(2), row(3)]).encode();
        assert_eq!(
            history_from(&history, 2),
            Some(Value::Array(vec![row(2), row(3)]).encode())
        );
        assert_eq!(history_from(&history, 4), None);
    }

    fn id16(n: u8) -> Value {
        Value::Bytes(vec![n; 16])
    }
    fn key32(n: u8) -> Value {
        Value::Bytes(vec![n; 32])
    }
    fn trust_row(verified: u64, changed: Value, blocked: Value) -> Value {
        Value::Array(vec![
            id16(2),
            key32(4),
            Value::Uint(12),
            Value::Uint(verified),
            changed,
            blocked,
        ])
    }

    // trust.test.ts "bounds core-owned pending and trust rows before copying".
    #[test]
    fn bounds_core_owned_pending_and_trust_rows() {
        let leaf = || {
            Value::Array(vec![
                id16(1),
                Value::Uint(0),
                id16(2),
                Value::Uint(0),
                Value::Text("unknown".into()),
            ])
        };
        let one = decode_pending_leaves(&Value::Array(vec![leaf()]).encode()).unwrap();
        assert_eq!((one[0].leaf_index, one[0].reason.as_str()), (0, "unknown"));
        let many = Value::Array((0..4097).map(|_| leaf()).collect()).encode();
        assert!(decode_pending_leaves(&many).is_err());
        let rows = decode_trust_state(
            &Value::Array(vec![trust_row(0, Value::Null, Value::Null)]).encode(),
        )
        .unwrap();
        assert_eq!(
            (
                rows[0].first_seen,
                rows[0].verified,
                rows[0].blocked.clone()
            ),
            (12, false, None)
        );
        let short_key = Value::Array(vec![Value::Array(vec![
            id16(2),
            Value::Bytes(vec![0; 31]),
            Value::Uint(12),
            Value::Uint(0),
            Value::Null,
            Value::Null,
        ])])
        .encode();
        assert!(decode_trust_state(&short_key).is_err());
    }

    // trust.test.ts "reads the ABI-8 blocked verdict of a trust row and refuses the ABI-7 five-element row".
    #[test]
    fn reads_the_blocked_verdict_and_refuses_abi_7_rows() {
        use crate::state::trust::TrustBlock;
        for code in [
            "E_UMK_CHANGED",
            "E_CREDENTIAL",
            "E_DEVICE_UNLISTED",
            "E_TIER_MISMATCH",
        ] {
            let rows = decode_trust_state(
                &Value::Array(vec![trust_row(1, Value::Null, Value::Text(code.into()))]).encode(),
            )
            .unwrap();
            assert!(rows[0].verified);
            assert_eq!(rows[0].blocked.as_deref(), Some(code));
        }
        let rows = decode_trust_state(
            &Value::Array(vec![trust_row(
                0,
                key32(5),
                Value::Text("E_UMK_CHANGED".into()),
            )])
            .encode(),
        )
        .unwrap();
        assert_eq!(rows[0].changed_umk, Some([5; 32]));
        // A code the page has no copy for fails closed as a failed identity check.
        let rows = decode_trust_state(
            &Value::Array(vec![trust_row(
                1,
                Value::Null,
                Value::Text("E_SOMETHING_NEW".into()),
            )])
            .encode(),
        )
        .unwrap();
        assert_eq!(
            TrustBlock::of(rows[0].blocked.as_deref().unwrap()),
            TrustBlock::Credential
        );
        let five = Value::Array(vec![Value::Array(vec![
            id16(2),
            key32(4),
            Value::Uint(12),
            Value::Uint(0),
            Value::Null,
        ])])
        .encode();
        assert!(decode_trust_state(&five).is_err());
        assert!(
            decode_trust_state(
                &Value::Array(vec![trust_row(0, Value::Null, Value::Uint(7))]).encode()
            )
            .is_err()
        );
        assert!(
            decode_trust_state(
                &Value::Array(vec![trust_row(2, Value::Null, Value::Null)]).encode()
            )
            .is_err()
        );
    }

    // trust.test.ts "answers null, never a partial or empty slice, for an input that leaves nothing to slice".
    #[test]
    fn history_slices_are_all_or_nothing() {
        let row = |v: u64| {
            Value::Array(vec![
                Value::Uint(v),
                Value::Bytes(vec![v as u8]),
                Value::Bytes(vec![0; 64]),
                key32(v as u8),
            ])
        };
        assert_eq!(history_from(&Value::Array(vec![]).encode(), 0), None);
        let two = Value::Array(vec![row(1), row(2)]).encode();
        assert_eq!(history_from(&two, 3), None);
        assert_eq!(
            history_from(&two, 2),
            Some(Value::Array(vec![row(2)]).encode())
        );
        let malformed = Value::Array(vec![
            row(1),
            Value::Array(vec![Value::Uint(2), Value::Bytes(vec![2])]),
        ])
        .encode();
        assert_eq!(history_from(&malformed, 1), None);
        assert_eq!(history_from(&Value::Uint(7).encode(), 0), None);
        assert_eq!(history_from(&[0xff], 1), None);
    }
    // Review fix 3 (controller.ts `trustRefresh` / `trustRefreshAgain`): one pass at a time; a request during a pass
    // runs exactly one more pass after it, however many came, and every caller returns after a pass that began after
    // its request.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn refresh_passes_are_single_flight_with_one_again() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let pass = std::sync::Arc::new(TrustPass::default());
        let (running, most, runs) = (
            std::sync::Arc::new(AtomicUsize::new(0)),
            std::sync::Arc::new(AtomicUsize::new(0)),
            std::sync::Arc::new(AtomicUsize::new(0)),
        );
        let mut tasks = Vec::new();
        for _ in 0..8 {
            let (pass, running, most, runs) =
                (pass.clone(), running.clone(), most.clone(), runs.clone());
            tasks.push(tokio::spawn(async move {
                pass.run(|| async {
                    let now = running.fetch_add(1, Ordering::SeqCst) + 1;
                    most.fetch_max(now, Ordering::SeqCst);
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                    runs.fetch_add(1, Ordering::SeqCst);
                    running.fetch_sub(1, Ordering::SeqCst);
                })
                .await;
            }));
        }
        for t in tasks {
            t.await.unwrap();
        }
        assert_eq!(most.load(Ordering::SeqCst), 1, "never two passes at once");
        let n = runs.load(Ordering::SeqCst);
        assert!(
            (1..=3).contains(&n),
            "the burst of 8 coalesced into {n} passes"
        );
        // Idle again: the next request runs its own pass.
        pass.run(|| async {
            runs.fetch_add(1, Ordering::SeqCst);
        })
        .await;
        assert_eq!(runs.load(Ordering::SeqCst), n + 1);
    }

    #[test]
    fn each_engine_has_its_own_revision() {
        let (a, b) = (TrustPass::default(), TrustPass::default());
        let (ra, rb) = (a.revisions(), b.revisions());
        a.bump();
        assert!(ra.has_changed().unwrap());
        assert!(
            !rb.has_changed().unwrap(),
            "one engine's pass does not wake another's watcher"
        );
    }

    /// controller.ts `onReady` clears only `fetchedLeaves`: a new connection reads every leaf again, and a user an earlier
    /// pass found unlisted or still pending stays so (no Verify, sends blocked) until a pass reads them again.
    #[test]
    fn a_ready_forgets_the_read_leaves_and_keeps_the_annotations() {
        let (user, other) = ([7u8; 16], [8u8; 16]);
        let mut m = TrustMemory::default();
        m.fetched.insert(format!(
            "{}:1:{}:3:ready-refresh",
            crate::state::hex(&[1; 16]),
            crate::state::hex(&user)
        ));
        m.unlisted.insert(user);
        m.pending.insert(other);
        m.history_failed.insert(other);
        m.own_refused.insert(([1; 16], 2));
        let before = m.annotations();
        m.forget_read_leaves();
        assert!(m.fetched.is_empty(), "every leaf is read again");
        assert_eq!(m.annotations(), before, "the annotations are kept");
        assert!(m.history_failed.contains(&other));
    }

    /// The #releases fault (fix/releases-bot-channel-sync): a leaf whose read failed was kept as read, so the rows it
    /// held waited for an unrelated epoch change. A failed read or ingest is tried again by the first pass after its
    /// backoff (5 s, doubling, a rate limit's longer wait winning, capped), and only an ingested read is kept.
    #[test]
    fn a_failed_leaf_read_is_tried_again_by_the_next_pass() {
        use std::time::Duration;
        let s = Duration::from_secs;
        let key = format!(
            "{}:3:{}:0:unknown",
            crate::state::hex(&[1; 16]),
            crate::state::hex(&[9; 16])
        );
        const NET: &str = "E_NETWORK";
        let mut m = TrustMemory::default();
        let t0 = tokio::time::Instant::now();
        assert!(m.due(&key, t0), "the first pass reads the leaf");
        assert_eq!(m.failed(key.clone(), t0, None, NET), (5_000, true));
        assert!(
            !m.due(&key, t0 + s(4)),
            "a pass inside the backoff leaves it"
        );
        assert_eq!(m.next_retry(), Some(t0 + s(5)), "a retry is armed");
        assert!(
            m.due(&key, t0 + s(5)),
            "the next pass once due reads it again"
        );
        let t1 = t0 + s(5);
        assert_eq!(
            m.failed(key.clone(), t1, None, NET),
            (10_000, false),
            "the wait doubles; the same failure again is not logged again"
        );
        assert_eq!(
            m.failed(key.clone(), t1, Some(60_000), "E_RATE_LIMITED"),
            (60_000, true),
            "a rate limit's longer wait wins; another code is logged"
        );
        for _ in 0..8 {
            m.failed(key.clone(), t1, None, NET);
        }
        assert_eq!(
            m.failed(key.clone(), t1, None, NET),
            (300_000, false),
            "a failed read is capped at 5 min"
        );
        assert_eq!(
            m.failed(key.clone(), t1, Some(u64::MAX), NET).0,
            RETRY_AFTER_MAX_MS,
            "an instance's wait is bounded too"
        );
        m.settled(key.clone());
        assert!(
            !m.due(&key, t1 + s(3600)),
            "an ingested read is not read again"
        );
        assert_eq!(m.next_retry(), None, "the retry stops once it succeeds");
        assert!(
            m.failed(key.clone(), t1, None, NET).1,
            "a failure after a success is new again"
        );

        // An epoch change (or a ready) reads a failed leaf at once, as before.
        let mut m = TrustMemory::default();
        m.failed(key.clone(), t0, None, NET);
        m.forget_group(&[1; 16]);
        assert!(m.due(&key, t0));
        assert_eq!(m.next_retry(), None);

        // A join reads it at once too, but not before the instance's own wait is over, and no other group's leaves.
        let mut m = TrustMemory::default();
        m.failed(key.clone(), t0, None, NET);
        m.ask_again_for(&[2; 16]);
        assert!(!m.due(&key, t0), "another group's join");
        m.ask_again_for(&[1; 16]);
        assert!(m.due(&key, t0));
        assert_eq!(m.failed(key.clone(), t0, None, NET).0, 10_000);
        m.failed(key.clone(), t0, Some(60_000), "E_RATE_LIMITED");
        m.ask_again_for(&[1; 16]);
        assert!(!m.due(&key, t0 + s(59)), "the instance asked to wait");
        assert!(m.due(&key, t0 + s(60)));
        m.settled(key.clone());
        m.ask_again_for(&[1; 16]);
        assert!(!m.due(&key, t0 + s(60)), "read already");
    }

    /// A feed waits ten minutes of tries for a moderator's list, from the first try that met them, and then no more until the
    /// list is answered. Time the device was away counts as one step, and time in which the group's members were not all
    /// read does not count.
    #[test]
    fn a_feed_waits_ten_minutes_of_tries_for_a_moderators_list() {
        let (g, h, user) = ([7; 16], [6; 16], [9; 16]);
        let t0 = tokio::time::Instant::now();
        let at = |secs| t0 + std::time::Duration::from_secs(secs);
        let mut m = TrustMemory::default();
        // The feed's own steps: 5 s, doubling to 5 min.
        for secs in [0, 5, 15, 35, 75, 155, 315, 599] {
            assert!(!m.list_wait_over(g, user, at(secs), true), "{secs} s");
        }
        assert!(!m.list_wait_over(h, user, at(600), true), "another feed");
        assert!(!m.list_wait_over(g, [8; 16], at(600), true), "another one");
        assert!(m.list_wait_over(g, user, at(600), true));
        assert!(m.list_wait_over(g, user, at(601), false), "over is over");
        m.list_answered(&user);
        assert!(!m.list_wait_over(g, user, at(602), true), "a new wait");
        // Away for a day after a first try.
        assert!(!m.list_wait_over(h, user, at(1000), true));
        assert!(!m.list_wait_over(h, user, at(86_400), true));
        // Behind for as long as that.
        for step in 1..100 {
            assert!(!m.list_wait_over(h, user, at(86_400 + step * 300), false));
        }
        let from = 86_400 + 99 * 300;
        assert!(!m.list_wait_over(h, user, at(from + 299), true));
        assert!(m.list_wait_over(h, user, at(from + 300), true));
    }

    /// Before a feed gives up on a list it is asked for once more, though its retry is not due; another one is not.
    #[test]
    fn a_list_is_asked_for_again_before_its_wait_ends() {
        let (g, user, other) = ([7; 16], [9; 16], [8; 16]);
        let key = |u: &[u8; 16]| {
            let hex = crate::state::hex;
            format!("{}:3:{}:0:unknown", hex(&g), hex(u))
        };
        let now = tokio::time::Instant::now();
        let mut m = TrustMemory::default();
        for u in [&user, &other] {
            m.failed(key(u), now, Some(900_000), "E_RATE_LIMITED");
        }
        m.list_wait_over(g, user, now, true);
        m.ask_again_for_ended_waits(&g, now);
        assert!(!m.due(&key(&user), now), "not over yet");
        m.list_waits.get_mut(&(g, user)).unwrap().waited = std::time::Duration::from_secs(600);
        m.ask_again_for_ended_waits(&[6; 16], now);
        assert!(!m.due(&key(&user), now), "another feed's");
        m.ask_again_for_ended_waits(&g, now);
        assert!(m.due(&key(&user), now) && !m.due(&key(&other), now));
    }

    /// The feeds that wait for a list are named once when it is answered, not while no request gets it.
    #[test]
    fn an_answered_list_names_the_feeds_that_wait_for_it() {
        let (g, user) = ([7; 16], [9; 16]);
        let now = tokio::time::Instant::now();
        let mut m = TrustMemory::default();
        m.list_wait_over(g, user, now, true);
        m.list_wait_over([6; 16], [8; 16], now, true);
        assert!(m.take_answered_feeds().is_empty());
        m.answered.insert(user);
        assert_eq!(m.take_answered_feeds(), HashSet::from([g]));
        assert!(m.take_answered_feeds().is_empty());
        assert_eq!(m.list_waits.len(), 1, "the other goes on");
    }

    /// A leaf verdict's refusal (the list was read and judged) backs off to 30 min; a failed or stale read to 5 min.
    /// Each is logged once, not on every retry, and again only when its code changes.
    #[test]
    fn a_verdict_refusal_backs_off_longer_and_is_logged_once() {
        let key = format!(
            "{}:2:{}:4:ready-refresh",
            crate::state::hex(&[1; 16]),
            crate::state::hex(&[9; 16])
        );
        let t = tokio::time::Instant::now();
        let mut m = TrustMemory::default();
        let mut logged = 0;
        let mut last = 0;
        for _ in 0..12 {
            let (delay, new) = m.failed(key.clone(), t, None, "E_DEVICE_UNLISTED");
            logged += usize::from(new);
            last = delay;
        }
        assert_eq!(
            last, VERDICT_RETRY_MAX_MS,
            "a verdict's refusal is capped at 30 min"
        );
        assert_eq!(logged, 1, "logged once, not on every retry");
        let (delay, new) = m.failed(key.clone(), t, None, "E_DEVICE_REVOKED");
        assert!(new, "another verdict code is logged");
        assert_eq!(delay, VERDICT_RETRY_MAX_MS);
        let mut m = TrustMemory::default();
        for _ in 0..12 {
            last = m.failed(key.clone(), t, None, "E_DEVICE_LIST_STALE").0;
        }
        assert_eq!(
            last,
            crate::account::keypackages::RETRY_MAX_MS,
            "a stale read is capped at 5 min"
        );
    }

    #[test]
    fn forgetting_a_group_keeps_the_other_groups_leaves() {
        let (g, other) = ([1u8; 16], [2u8; 16]);
        let mut m = TrustMemory::default();
        for (group, leaf) in [(g, 1), (g, 2), (other, 1)] {
            m.fetched.insert(format!(
                "{}:{leaf}:{}:3:unknown",
                crate::state::hex(&group),
                crate::state::hex(&[9; 16])
            ));
        }
        m.forget_group(&g);
        assert_eq!(m.fetched.len(), 1);
        assert!(
            m.fetched
                .iter()
                .all(|k| k.starts_with(&crate::state::hex(&other)))
        );
    }
}
