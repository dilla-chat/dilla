//! Moderation-removal recovery: a port of `packages/client-core/src/sync/removals.ts` (`recoverModerationRemovals`) and
//! of `getModerationRemovals`' strict page decoder (`http/routes.ts`).
//!
//! A moderator's signed removal is stored by the instance in a per-group feed. A device that was offline when the
//! removal was made never saw its `message.deleted` (op 21), so before a community group's timeline is published the
//! device reads the feed from its durable cursor, refreshes each moderator's signed device-list history (so the proof's
//! signature is checked against a list the core accepted, not one the server just handed over), and ingests every entry:
//! the core verifies it and tombstones the target, so the removed plaintext is gone from the store before anything
//! shows it. An entry this device cannot check, whatever the reason, only hides its message ([`Unchecked`]).
//!
//! Where it runs, as in the TS engine and the screens plan (Task 2): after every apply of a community group (the engine's
//! `apply_hook`, before the group is reported changed), when a community channel is opened, on each `message.deleted`
//! frame, and after every ready for every active community group ([`recover_moderation_removals`]).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use dilla_core::bot::{FileRemovalProof, RemovalProof};
use dilla_core::client::{ClientCore, Rechecked, RemovalFeedEntry};

use crate::client::Inner;
use crate::http::routes as r;
use crate::state::hex;
use crate::state::messages::TimelineUnavailable;

use super::SyncError;
use super::api::{Api, ApiError, CoreHandle, with_core};
use super::trust::{ReadFailure, TrustMemory, head_attestation, read_history, signed_head_list};
use super::value::{self, DecodeError, arr};

/// removals.ts `PAGE_LIMIT` (routes.ts `MODERATION_REMOVALS_PAGE`).
pub const PAGE_LIMIT: u64 = 250;
/// removals.ts `PAGE_BUDGET`: pages read per recovery before it gives up (E_REMOVAL_SYNC_LIMIT).
pub const PAGE_BUDGET: u32 = 8;

/// The two feeds of a community group that one reader follows. They share how a page is read and judged and the wait for a
/// signer's list; each has its own revisions, cursor and entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Feed {
    /// Removed messages.
    Messages,
    /// Files removed from messages ([`super::file_removals`]).
    Files,
}

type CoreAnswer<T> = Result<T, dilla_core::client::ClientError>;

impl Feed {
    /// Ingests `entries` and answers the cursor; none of them moves nothing.
    fn ingest(
        self,
        c: &mut ClientCore,
        group: &[u8; 16],
        entries: &[RemovalFeedEntry],
    ) -> CoreAnswer<u64> {
        match self {
            Self::Messages => c.ingest_removals(group, entries),
            Self::Files => c.ingest_file_removals(group, entries),
        }
    }

    fn ingest_unchecked(
        self,
        c: &mut ClientCore,
        group: &[u8; 16],
        entry: &RemovalFeedEntry,
    ) -> CoreAnswer<u64> {
        match self {
            Self::Messages => c.ingest_unchecked_removal(group, entry),
            Self::Files => c.ingest_unchecked_file_removal(group, entry),
        }
    }

    /// The stored entries after `after` that this device could not check, a page of them.
    pub(super) fn unverified(
        self,
        c: &ClientCore,
        group: &[u8; 16],
        after: u64,
    ) -> CoreAnswer<Vec<RemovalFeedEntry>> {
        let limit = PAGE_LIMIT as u32;
        match self {
            Self::Messages => c.unverified_removals(group, after, limit),
            Self::Files => c.unverified_file_removals(group, after, limit),
        }
    }

    /// Judges a page of `signer`'s unchecked entries after `after` and up to `upto` ([`ClientCore::recheck_removals`]).
    pub(super) fn recheck(
        self,
        c: &mut ClientCore,
        group: &[u8; 16],
        signer: &[u8; 16],
        after: u64,
        upto: u64,
    ) -> CoreAnswer<Rechecked> {
        match self {
            Self::Messages => c.recheck_removals(group, signer, after, upto),
            Self::Files => c.recheck_file_removals(group, signer, after, upto),
        }
    }

    fn verifies(
        self,
        c: &ClientCore,
        group: &[u8; 16],
        entry: &RemovalFeedEntry,
    ) -> CoreAnswer<bool> {
        match self {
            Self::Messages => c.removal_verifies(group, entry),
            Self::Files => c.file_removal_verifies(group, entry),
        }
    }

    fn actor_history_version(
        self,
        c: &ClientCore,
        group: &[u8; 16],
        entry: &RemovalFeedEntry,
    ) -> CoreAnswer<u64> {
        match self {
            Self::Messages => c.removal_actor_history_version(group, entry),
            Self::Files => c.file_removal_actor_history_version(group, entry),
        }
    }

    fn refresh_actor_history(
        self,
        c: &mut ClientCore,
        group: &[u8; 16],
        entry: &RemovalFeedEntry,
        history: &[u8],
        head: &[u8],
    ) -> CoreAnswer<u64> {
        match self {
            Self::Messages => c.refresh_removal_actor_history(group, entry, history, head),
            Self::Files => c.refresh_file_removal_actor_history(group, entry, history, head),
        }
    }

    /// The moderator that `proof` names.
    fn actor(self, proof: &[u8]) -> Result<[u8; 16], SyncError> {
        let actor = match self {
            Self::Messages => RemovalProof::decode(proof).map(|p| p.actor_user),
            Self::Files => FileRemovalProof::decode(proof).map(|p| p.actor_user),
        };
        Ok(*actor.map_err(|_| feed_error("malformed proof"))?.as_bytes())
    }
}

/// One page of the feed: `[removal_rows, next_revision]`, each row `[revision, proof, signature64, accepted_at]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemovalPage {
    pub rows: Vec<RemovalFeedEntry>,
    pub next_revision: u64,
}

/// Why a feed read failed, sorted for the retry: a transient failure (the network, a 5xx, a 429, an unknown outcome, a
/// history read racing a list change, a store that fails) is retried with the backoff; a terminal one (any other refusal,
/// a feed that does not hold together) stops the retries and is shown as the channel's state. A removal whose
/// signer this device cannot check is no failure: it hides its own message and the feed moves on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FeedFailure {
    Transient(String),
    Terminal(TimelineUnavailable),
}

/// The status-0 (local, no answer from the instance) codes a feed read can fail with, sorted. Every code the client
/// raises with status 0 is listed in one of the two (`local_codes_are_all_sorted` holds the source to this), so a new
/// transport code cannot default to terminal unnoticed:
/// - transient: the transport (`E_NETWORK`, `E_OUTCOME_UNKNOWN`), a device-list read racing a list change
///   (`E_DEVICE_LIST_STALE`), a feed still ahead after the page budget (`E_REMOVAL_SYNC_LIMIT`), the engine stopping, a
///   group that cannot be read yet (`E_GROUP_NOT_ACTIVE`, `E_COMMIT_PENDING`), a read that panicked (`E_PANICKED`);
/// - terminal: an answer that does not decode or is too large (`E_DECODE`, `E_BODY_TOO_LARGE`), a feed that does not
///   hold together (`E_REMOVAL_FEED`), a request the client cannot write (`E_ROUTE`, `E_IDEMPOTENCY_REQUIRED`,
///   `E_FRAME_LIMIT`), a resync the instance refused (`E_NOT_MEMBER`), and the other status-0 codes of the client
///   (none of them can reach a feed read today).
pub const TRANSIENT_LOCAL: &[&str] = &[
    "E_NETWORK",
    "E_OUTCOME_UNKNOWN",
    "E_DEVICE_LIST_STALE",
    "E_REMOVAL_SYNC_LIMIT",
    "E_SYNC_STOPPED",
    "E_GROUP_NOT_ACTIVE",
    "E_COMMIT_PENDING",
    "E_PANICKED",
    // Wire 8: an assets group this device is not a member of yet (its Welcome or external join still to come).
    "E_SYNC_JOIN",
];
/// The terminal status-0 codes ([`TRANSIENT_LOCAL`]).
pub const TERMINAL_LOCAL: &[&str] = &[
    "E_DECODE",
    "E_BODY_TOO_LARGE",
    "E_REMOVAL_FEED",
    "E_ROUTE",
    "E_IDEMPOTENCY_REQUIRED",
    "E_FRAME_LIMIT",
    "E_RANDOM",
    "E_CORE_POISONED",
    "E_SYNC_HEAL_MISMATCH",
    "E_SYNC_HEAL_GENERATION",
    "E_NOT_MEMBER",
    // The gateway stopped on a changed instance signer key: nothing reads on until the client restarts.
    "E_CORE_STATE",
];

/// Why the feed of a group that just turned active is unread: nothing read it yet.
pub(crate) fn not_read_yet() -> FeedFailure {
    FeedFailure::Transient("E_GROUP_NOT_ACTIVE".into())
}

/// Whether an error of the transport or of the instance is one the same request may not meet later.
fn transient(e: &ApiError) -> bool {
    match e.status {
        0 => TRANSIENT_LOCAL.contains(&e.code.as_str()),
        status => status >= 500 || status == 429,
    }
}

/// Sorts a feed read's error ([`FeedFailure`]).
pub fn classify(e: &SyncError) -> FeedFailure {
    match e {
        SyncError::Stopped => FeedFailure::Transient("E_SYNC_STOPPED".into()),
        SyncError::Api(a) if transient(a) => FeedFailure::Transient(a.code.clone()),
        SyncError::Api(a) if a.status == 0 => {
            FeedFailure::Terminal(TimelineUnavailable::FeedInvalid {
                code: a.code.clone(),
            })
        }
        SyncError::Api(a) => FeedFailure::Terminal(TimelineUnavailable::FeedRefused {
            status: a.status,
            code: a.code.clone(),
        }),
        // The store could not be read or written: that says nothing about the feed.
        SyncError::Core(c) if c.code != "E_CORE_INPUT" => FeedFailure::Transient(c.code.to_owned()),
        other => FeedFailure::Terminal(TimelineUnavailable::FeedInvalid { code: other.code() }),
    }
}

fn feed_error(detail: &str) -> SyncError {
    SyncError::Api(ApiError::local(0, "E_REMOVAL_FEED", detail))
}

/// routes.ts `getModerationRemovals`' decoder: at most `limit` rows, revisions one after another from `after`, and a
/// next revision that is exactly the last row's (or `after` for an empty page).
pub fn decode_page(raw: &[u8], after: u64, limit: u64) -> Result<RemovalPage, DecodeError> {
    let v = value::decode(raw)?;
    let tuple = arr(&v, 2)?;
    let rows = tuple[0]
        .as_array()
        .ok_or(DecodeError("moderation removal rows"))?;
    if rows.len() as u64 > limit {
        return Err(DecodeError("too many moderation removals"));
    }
    let next_revision = value::uint(&tuple[1])?;
    let mut expected = after;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let a = arr(row, 4)?;
        expected = expected
            .checked_add(1)
            .ok_or(DecodeError("moderation removal revision"))?;
        let revision = value::uint(&a[0])?;
        if revision != expected {
            return Err(DecodeError("moderation removal revision gap"));
        }
        let proof = value::bytes(&a[1])?;
        let signature: [u8; 64] = a[2]
            .as_bytes()
            .and_then(|b| b.try_into().ok())
            .ok_or(DecodeError("moderation removal signature"))?;
        out.push(RemovalFeedEntry {
            revision,
            proof,
            signature,
            accepted_at: value::uint(&a[3])?,
        });
    }
    if next_revision != expected {
        return Err(DecodeError("moderation removal cursor mismatch"));
    }
    Ok(RemovalPage {
        rows: out,
        next_revision,
    })
}

/// removals.ts' checks of a page against the cursor it was read from (a decoder that let them through is no excuse).
fn check_page(page: &RemovalPage, cursor: u64) -> Result<(), SyncError> {
    if page.rows.is_empty() {
        if page.next_revision != cursor {
            return Err(feed_error("empty page advanced cursor"));
        }
        return Ok(());
    }
    if page.rows.len() as u64 > PAGE_LIMIT
        || page.next_revision != cursor.saturating_add(page.rows.len() as u64)
    {
        return Err(feed_error("invalid revision range"));
    }
    let mut expected = cursor;
    for row in &page.rows {
        expected += 1;
        if row.revision != expected {
            return Err(feed_error("revision gap"));
        }
    }
    Ok(())
}

/// A moderator, by user id, and their entries of one page.
type ActorEntries = ([u8; 16], Vec<RemovalFeedEntry>);

/// The entries of `rows` by actor, in the order the actors first appear.
pub(super) fn actors_of(
    feed: Feed,
    rows: &[RemovalFeedEntry],
) -> Result<Vec<ActorEntries>, SyncError> {
    let mut out: Vec<ActorEntries> = Vec::new();
    for row in rows {
        let actor = feed.actor(&row.proof)?;
        match out.iter_mut().find(|(a, _)| *a == actor) {
            Some((_, rows)) => rows.push(row.clone()),
            None => out.push((actor, vec![row.clone()])),
        }
    }
    Ok(out)
}

async fn read_page(
    feed: Feed,
    #[cfg_attr(not(feature = "testing"), allow(unused_variables))] core: &CoreHandle,
    api: &Api,
    group: &[u8; 16],
    after: u64,
) -> Result<RemovalPage, SyncError> {
    #[cfg(feature = "testing")]
    if let Some((status, code)) = faults::take(feed, core, group).await {
        return Err(SyncError::Api(ApiError::local(
            status,
            code,
            "injected feed failure",
        )));
    }
    let (hexed, from, limit) = (hex(group), after.to_string(), PAGE_LIMIT.to_string());
    let params = [hexed.as_str(), from.as_str(), limit.as_str()];
    let answer = match feed {
        Feed::Messages => {
            api.socket_call::<r::GetModerationRemovals>(&params, None, None, true)
                .await?
        }
        Feed::Files => {
            api.socket_call::<r::GetFileRemovals>(&params, None, None, true)
                .await?
        }
    };
    #[cfg(feature = "testing")]
    // Of the feed of messages, the one the delay is for.
    if feed == Feed::Messages
        && let Some(code) = faults::late(group).await
    {
        let late = ApiError::local(0, code, "injected feed failure");
        return Err(SyncError::Api(late));
    }
    Ok(decode_page(&answer.body, after, PAGE_LIMIT)?)
}

/// What a feed read does with an entry whose signer this device cannot check.
pub(crate) enum Unchecked {
    /// Stops before it with `E_CORE_INPUT`: the caller reads the leaves it has not judged yet, then reads on with
    /// [`Self::Hide`].
    Report,
    /// Ingests it as it is: the core hides the message, wipes nothing, and the feed moves on. Not one of a signer in
    /// `known_later`: that stops before it with [`stale`], as a later read may check it.
    Hide { known_later: KnownLater },
}

/// The signers this device may be able to check soon, though not now.
pub(crate) enum KnownLater {
    /// Anyone: the group's members are not all read since the last ready, so the signer may be one of them.
    Anyone,
    /// These members, whose signed lists could not be read for now, for as long as the feed waits for them.
    Members(HashSet<[u8; 16]>),
}

/// What a read of a moderator's history came to ([`refresh_actor`]).
pub(super) enum Refreshed {
    /// The instance answered, whatever its answer is worth. `taken` when this device now holds the list it answered.
    Answered { taken: bool },
    /// This device trusts no list of theirs to go on from: nothing was asked.
    NotAsked,
    /// No request got it, or it was refused. `later` when the same request may be answered yet.
    Unanswered { later: bool },
}

/// A core error that says nothing about the entry: the store could not be read or written, or a commit of the group is
/// pending.
fn not_now(e: &SyncError) -> bool {
    !matches!(e, SyncError::Core(c) if !store_code(c.code) && c.code != "E_CORE_STATE")
}

/// The error of a store that could not be read.
pub(super) fn store_unread() -> SyncError {
    SyncError::Core(dilla_core::client::ClientError {
        code: "E_CORE_STORAGE",
        detail: String::new(),
    })
}

/// The core's codes of a store that could not be read or written.
pub(super) fn store_code(code: &str) -> bool {
    matches!(code, "E_CORE_STORAGE" | "E_CORE_RELOAD")
}

/// Refreshes the signed device-list history of `actor` before `entries`, their removals of one page, are judged. It
/// extends a list this device already trusts; what it cannot do (no such list, a history that does not chain or is too
/// long to read) leaves the entries to be judged by what is there. A store that failed, or a pending commit, is an error,
/// tried again.
pub(super) async fn refresh_actor(
    feed: Feed,
    core: &CoreHandle,
    api: &Api,
    group: [u8; 16],
    actor: [u8; 16],
    entries: &[RemovalFeedEntry],
) -> Result<Refreshed, SyncError> {
    let mut read = None;
    // An entry with a fault of its own answers for itself only: another one of the page may carry the refresh.
    for entry in entries {
        let entry = entry.clone();
        if read.is_none() {
            let e = entry.clone();
            let cached = with_core(core, move |c| feed.actor_history_version(c, &group, &e));
            let cached = match cached.await.map_err(SyncError::from) {
                Ok(version) => version,
                Err(e) if not_now(&e) => return Err(e),
                Err(_) => continue,
            };
            let (head, history) = match read_history(api, &actor, cached).await {
                Ok(read) => read,
                Err(ReadFailure::Api(e)) => {
                    let later = transient(&e);
                    return Ok(Refreshed::Unanswered { later });
                }
                Err(ReadFailure::Stale) => return Ok(Refreshed::Answered { taken: false }),
            };
            ingest_account_kind(core, actor, &head).await;
            let Ok(list) = signed_head_list(&head) else {
                return Ok(Refreshed::Answered { taken: false });
            };
            read = Some(Arc::new((history, list)));
        }
        let Some(signed) = read.clone() else { continue };
        let refreshed = with_core(core, move |c| {
            feed.refresh_actor_history(c, &group, &entry, &signed.0, &signed.1)
        });
        match refreshed.await.map_err(SyncError::from) {
            Ok(_) => return Ok(Refreshed::Answered { taken: true }),
            Err(e) if not_now(&e) => return Err(e),
            Err(_) => {}
        }
    }
    Ok(if read.is_some() {
        Refreshed::Answered { taken: false }
    } else {
        Refreshed::NotAsked
    })
}

/// removals.ts `recoverModerationRemovals` for one community group: reads `feed` from the core's durable cursor and
/// ingests every entry, each moderator's history refreshed first. Answers how many entries were ingested. Must run on
/// the group's lane (it reads and moves the group's cursor). Any error means the timeline is not to be published yet
/// (the next apply, ready or open tries again).
///
/// The feed waits for a moderator's list only so long ([`TrustMemory::list_wait_over`]): then their entries are ingested as
/// ones that cannot be checked, until the list is answered; those get their second look then ([`super::second_look`]). While `behind`, that time is not meant
/// to count; up to five minutes of each such gap can, for a moderator whose user key is not pinned (protocol/10).
pub(crate) async fn recover_group(
    feed: Feed,
    core: &CoreHandle,
    api: &Api,
    trust: &tokio::sync::Mutex<TrustMemory>,
    group: [u8; 16],
    behind: bool,
    unchecked: Unchecked,
) -> Result<u64, SyncError> {
    // core-port.ts `removalCursor`: an ingest of nothing answers the cursor.
    let mut cursor = with_core(core, move |c| feed.ingest(c, &group, &[])).await?;
    let mut ingested = 0u64;
    for _ in 0..PAGE_BUDGET {
        let page = read_page(feed, core, api, &group, cursor).await?;
        check_page(&page, cursor)?;
        if page.rows.is_empty() {
            return Ok(ingested);
        }
        // Each previously trusted actor's signed history is refreshed before any proof of the page is verified.
        // Every actor is tried before the feed stops for one, so that the waits run side by side.
        let mut refreshed = HashMap::new();
        for (actor, entries) in actors_of(feed, &page.rows)? {
            let asked = trust.lock().await.list_asked();
            let read = refresh_actor(feed, core, api, group, actor, &entries).await?;
            refreshed.insert(actor, (read, asked));
        }
        // The entries judged by no list, those that wait for one, and those that wait unless what is here vouches.
        let (mut unread, mut waits, mut held) = (HashSet::new(), HashSet::new(), HashSet::new());
        for row in &page.rows {
            let actor = feed.actor(&row.proof)?;
            let mut trust = trust.lock().await;
            let now = tokio::time::Instant::now();
            match (refreshed.get(&actor), &unchecked) {
                (Some((Refreshed::Unanswered { .. }, _)), _) => {
                    if trust.list_wait_over(group, actor, now, !behind) {
                        unread.insert(row.revision);
                    } else {
                        waits.insert(row.revision);
                    }
                }
                (Some((Refreshed::Answered { taken }, asked)), _) => {
                    trust.list_answered(&actor);
                    if *taken {
                        trust.list_taken(actor, *asked);
                    } else {
                        // What this device holds may be older than the entry.
                        trust.list_older(group, actor);
                    }
                }
                (_, Unchecked::Hide { known_later }) => {
                    let later = match known_later {
                        KnownLater::Anyone => true,
                        KnownLater::Members(users) => {
                            users.contains(&actor)
                                && !trust.list_wait_over(group, actor, now, !behind)
                        }
                    };
                    if later {
                        held.insert(row.revision);
                    }
                }
                (_, Unchecked::Report) => {}
            }
        }
        for row in &page.rows {
            let (one, revision) = (row.clone(), row.revision);
            if waits.contains(&revision) {
                return Err(stale());
            }
            // The list this device has may be older than what no request gets: it vouches for nothing.
            let uncheckable = unread.contains(&revision);
            let passed_over = match &unchecked {
                _ if uncheckable => None,
                Unchecked::Report => Some(SyncError::Core(dilla_core::client::ClientError {
                    code: "E_CORE_INPUT",
                    detail: "a removal is not verified".into(),
                })),
                Unchecked::Hide { .. } => held.contains(&revision).then(stale),
            };
            let must_verify = passed_over.is_some();
            let persisted = with_core(core, move |c| {
                if must_verify && !feed.verifies(c, &group, &one)? {
                    return Ok(None);
                }
                if uncheckable {
                    return feed.ingest_unchecked(c, &group, &one).map(Some);
                }
                feed.ingest(c, &group, std::slice::from_ref(&one)).map(Some)
            })
            .await?;
            let Some(persisted) = persisted else {
                return Err(passed_over.unwrap_or_else(stale));
            };
            if persisted != revision {
                return Err(feed_error("core cursor mismatch"));
            }
            ingested += 1;
        }
        cursor = page.next_revision;
        if (page.rows.len() as u64) < PAGE_LIMIT {
            return Ok(ingested);
        }
    }
    Err(SyncError::Api(ApiError::local(
        0,
        "E_REMOVAL_SYNC_LIMIT",
        "feed remains ahead after bounded recovery",
    )))
}

fn stale() -> SyncError {
    SyncError::Api(ApiError::local(0, "E_DEVICE_LIST_STALE", ""))
}

/// trust.ts `ingestAccountKind`: a refusal is a withheld attestation (nothing stored, the history refresh still runs),
/// so no attestation outcome stalls the feed.
async fn ingest_account_kind(core: &CoreHandle, user: [u8; 16], head: &[u8]) {
    let Ok(Some(attestation)) = head_attestation(head) else {
        return;
    };
    let _ = with_core(core, move |c| c.account_kind_ingest(&user, &attestation)).await;
}

/// The screens plan's entry point (Task 2): every active community group's feed is read again on its lane, `open`'s first,
/// and this answers once all of them have run; each group read is reported, so its timeline shows the tombstones. The
/// client runs it after every ready (a removal made while this device was away arrives with no `message.deleted` frame)
/// and reads a group's timeline only after its feed, so a removed message's plaintext is never published.
///
/// Answers the groups whose feed is still unread, with why ([`FeedFailure`]): the client keeps their timelines
/// unpublished, retries the transient ones ([`retry_moderation_removals`]) and shows the terminal ones as the channel's
/// state. `None` when the groups could not be read from the store: the caller asks again and shows nothing until then.
pub(crate) async fn recover_moderation_removals(
    inner: &Inner,
    open: Option<[u8; 16]>,
) -> Option<HashMap<[u8; 16], FeedFailure>> {
    Arc::clone(inner.engine()).recover_removals_all(open).await
}

/// The retry of [`recover_moderation_removals`]' transient groups: answers those still unread.
pub(crate) async fn retry_moderation_removals(
    inner: &Inner,
    groups: Vec<[u8; 16]>,
) -> HashMap<[u8; 16], FeedFailure> {
    Arc::clone(inner.engine()).recover_removals_of(groups).await
}

/// Test-only fault injection (feature `testing`): the next `n` feed reads of a group fail as an unreachable instance
/// would (`E_NETWORK`), before any request is written.
#[cfg(feature = "testing")]
pub mod faults {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use super::super::api::{CoreHandle, Identity, with_core};
    use super::Feed;

    /// Per feed and group: how many reads still fail, with what status and code, and how many were failed so far.
    type Faults = HashMap<(Feed, [u8; 16]), (u32, u16, &'static str, u32)>;
    static FAIL: Mutex<Option<Faults>> = Mutex::new(None);

    fn faults() -> std::sync::MutexGuard<'static, Option<Faults>> {
        FAIL.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The next `n` reads of `group`'s removal feed fail as an unreachable instance would (`E_NETWORK`).
    pub fn fail_next_feed_reads(group: [u8; 16], n: u32) {
        fail_next_feed_reads_with(group, n, 0, "E_NETWORK");
    }

    /// The next `n` reads of `group`'s removal feed are refused with `status` and `code` (0 for a local failure).
    pub fn fail_next_feed_reads_with(group: [u8; 16], n: u32, status: u16, code: &'static str) {
        fail_next_reads_of(Feed::Messages, group, n, status, code);
    }

    /// [`fail_next_feed_reads_with`] of `feed`.
    pub fn fail_next_reads_of(
        feed: Feed,
        group: [u8; 16],
        n: u32,
        status: u16,
        code: &'static str,
    ) {
        faults()
            .get_or_insert_with(HashMap::new)
            .insert((feed, group), (n, status, code, 0));
    }

    /// How many pages of each group's file feed were asked for in this process, those that failed here included.
    static FILE_READS: Mutex<Option<HashMap<[u8; 16], u32>>> = Mutex::new(None);

    pub fn file_reads(group: [u8; 16]) -> u32 {
        let reads = FILE_READS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        reads.as_ref().and_then(|m| m.get(&group)).map_or(0, |n| *n)
    }

    /// How many reads of `group`'s feed were failed so far.
    pub fn failed_reads(group: [u8; 16]) -> u32 {
        faults()
            .as_ref()
            .and_then(|m| m.get(&(Feed::Messages, group)))
            .map_or(0, |f| f.3)
    }

    /// The one device whose reads of a group's feed fail for good, and with what code.
    struct Broken {
        device: [u8; 16],
        group: [u8; 16],
        code: &'static str,
    }
    static BROKEN: Mutex<Vec<Broken>> = Mutex::new(Vec::new());

    /// Every read of `group`'s removal feed by `device` alone fails as a local failure `code` from here on.
    pub fn break_feed_of(device: [u8; 16], group: [u8; 16], code: &'static str) {
        BROKEN
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(Broken {
                device,
                group,
                code,
            });
    }

    async fn broken(core: &CoreHandle, group: &[u8; 16]) -> Option<&'static str> {
        let (device, code) = {
            let broken = BROKEN
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let found = broken.iter().find(|b| b.group == *group)?;
            (found.device, found.code)
        };
        let raw = with_core(core, |c| c.identity()).await.ok()?;
        let own = Identity::decode(&raw)?.device_id?;
        (own == device).then_some(code)
    }

    /// Per group: how long the next answer of its feed takes, and the code it then fails with, if it does.
    type Late = HashMap<[u8; 16], (std::time::Duration, Option<&'static str>)>;
    static LATE: Mutex<Option<Late>> = Mutex::new(None);

    /// The next page of `group`'s feed is handed on only `after` it was read, or fails with `code` then: on the way, so
    /// that nothing of it is ingested.
    pub fn delay_next_feed_page(
        group: [u8; 16],
        after: std::time::Duration,
        code: Option<&'static str>,
    ) {
        LATE.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get_or_insert_with(HashMap::new)
            .insert(group, (after, code));
    }

    pub(super) async fn late(group: &[u8; 16]) -> Option<&'static str> {
        let late = LATE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_mut()
            .and_then(|m| m.remove(group));
        let (after, code) = late?;
        tokio::time::sleep(after).await;
        code
    }

    pub(super) async fn take(
        feed: Feed,
        core: &CoreHandle,
        group: &[u8; 16],
    ) -> Option<(u16, &'static str)> {
        if feed == Feed::Files {
            let mut reads = FILE_READS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *reads
                .get_or_insert_with(HashMap::new)
                .entry(*group)
                .or_default() += 1;
        } else if let Some(code) = broken(core, group).await {
            return Some((0, code));
        }
        let mut fail = faults();
        match fail.as_mut().and_then(|m| m.get_mut(&(feed, *group))) {
            Some((n, status, code, done)) if *n > 0 => {
                *n -= 1;
                *done += 1;
                Some((*status, *code))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::frames::Value;

    fn page(rows: &[(u64, Vec<u8>)], next: u64) -> Vec<u8> {
        Value::Array(vec![
            Value::Array(
                rows.iter()
                    .map(|(rev, proof)| {
                        Value::Array(vec![
                            Value::Uint(*rev),
                            Value::Bytes(proof.clone()),
                            Value::Bytes(vec![4; 64]),
                            Value::Uint(20),
                        ])
                    })
                    .collect(),
            ),
            Value::Uint(next),
        ])
        .encode()
    }

    #[test]
    fn the_page_decoder_holds_routes_ts_bounds() {
        let ok = decode_page(&page(&[(4, vec![1]), (5, vec![2])], 5), 3, 250).unwrap();
        assert_eq!(ok.rows.len(), 2);
        assert_eq!(ok.next_revision, 5);
        assert_eq!(decode_page(&page(&[], 3), 3, 250).unwrap().rows, vec![]);
        // A gap, a cursor that does not match the rows, an empty page that moves the cursor, too many rows.
        assert!(decode_page(&page(&[(5, vec![1])], 5), 3, 250).is_err());
        assert!(decode_page(&page(&[(4, vec![1])], 6), 3, 250).is_err());
        assert!(decode_page(&page(&[], 4), 3, 250).is_err());
        assert!(decode_page(&page(&[(1, vec![1]), (2, vec![1])], 2), 0, 1).is_err());
    }

    /// Review fix (round 2): transient feed failures keep the retry; every other one is terminal and becomes the
    /// channel's state.
    #[test]
    fn feed_failures_are_sorted_for_the_retry() {
        let api = |status, code: &str| SyncError::Api(ApiError::local(status, code, ""));
        for transient in [
            api(0, "E_NETWORK"),
            api(0, "E_OUTCOME_UNKNOWN"),
            api(0, "E_DEVICE_LIST_STALE"),
            api(503, "E_UNAVAILABLE"),
            api(500, "E_INTERNAL"),
            api(429, "E_RATE_LIMITED"),
            SyncError::Stopped,
        ] {
            assert!(
                matches!(classify(&transient), FeedFailure::Transient(_)),
                "{transient:?}"
            );
        }
        assert_eq!(
            classify(&api(403, "E_FORBIDDEN")),
            FeedFailure::Terminal(TimelineUnavailable::FeedRefused {
                status: 403,
                code: "E_FORBIDDEN".into()
            })
        );
        assert!(matches!(
            classify(&api(404, "E_NOT_FOUND")),
            FeedFailure::Terminal(TimelineUnavailable::FeedRefused { status: 404, .. })
        ));
        assert_eq!(
            classify(&feed_error("revision gap")),
            FeedFailure::Terminal(TimelineUnavailable::FeedInvalid {
                code: "E_REMOVAL_FEED".into()
            })
        );
        let core = SyncError::Core(dilla_core::client::ClientError {
            code: "E_CORE_INPUT",
            detail: "removal feed revision gap".into(),
        });
        assert_eq!(
            classify(&core),
            FeedFailure::Terminal(TimelineUnavailable::FeedInvalid {
                code: "E_CORE_INPUT".into()
            })
        );
        let store = SyncError::Core(dilla_core::client::ClientError {
            code: "E_CORE_STORAGE",
            detail: "disk full".into(),
        });
        assert_eq!(
            classify(&store),
            FeedFailure::Transient("E_CORE_STORAGE".into())
        );
    }

    /// Review fix (round 3): every status-0 code the client raises with a literal (`ApiError::local(0, "E_..")`,
    /// `Self::local(0, "E_..")`, or an `ApiError { status: 0, code: "E_..".. }` literal, anywhere in `src/`) is sorted,
    /// so a new transport code cannot fall to terminal by default; each sorted code classifies as listed.
    #[test]
    fn local_codes_are_all_sorted() {
        fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(dir).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    walk(&p, out);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    out.push(p);
                }
            }
        }
        let mut files = Vec::new();
        walk(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut files,
        );
        let mut found = std::collections::BTreeSet::new();
        for f in files {
            let text = std::fs::read_to_string(&f).unwrap();
            for call in ["ApiError::local(", "Self::local("] {
                for (i, _) in text.match_indices(call) {
                    let rest = text[i + call.len()..].trim_start();
                    let Some(rest) = rest.strip_prefix('0') else {
                        continue;
                    };
                    let rest = rest.trim_start().trim_start_matches(',').trim_start();
                    if let Some(code) = rest.strip_prefix('"').and_then(|r| r.split('"').next()) {
                        found.insert(code.to_owned());
                    }
                }
            }
            // `ApiError { status: 0, code: "E_..".into(), .. }`: a literal with status 0 and a literal code.
            for (i, _) in text.match_indices("ApiError {") {
                let body = &text[i..text[i..].find('}').map_or(text.len(), |j| i + j)];
                let compact: String = body.split_whitespace().collect();
                if !compact.contains("status:0,") {
                    continue;
                }
                if let Some(code) = compact
                    .split("code:\"")
                    .nth(1)
                    .and_then(|r| r.split('"').next())
                {
                    found.insert(code.to_owned());
                }
            }
        }
        // Only real codes (`E_` and upper case): the doc comments' `"E_.."` placeholders are not.
        found.retain(|c| {
            c.len() > 2
                && c.starts_with("E_")
                && c[2..]
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        });
        assert!(found.contains("E_NETWORK"), "the scan found {found:?}");
        let unsorted: Vec<_> = found
            .iter()
            .filter(|c| {
                !TRANSIENT_LOCAL.contains(&c.as_str()) && !TERMINAL_LOCAL.contains(&c.as_str())
            })
            .collect();
        assert!(
            unsorted.is_empty(),
            "sort these status-0 codes in classify: {unsorted:?}"
        );
        for code in TRANSIENT_LOCAL {
            let e = SyncError::Api(ApiError::local(0, code, ""));
            assert!(matches!(classify(&e), FeedFailure::Transient(_)), "{code}");
        }
        for code in TERMINAL_LOCAL {
            let e = SyncError::Api(ApiError::local(0, code, ""));
            assert!(matches!(classify(&e), FeedFailure::Terminal(_)), "{code}");
        }
    }

    #[test]
    fn a_revision_gap_refuses_publication() {
        // removals.test.ts "refuses to publish when the feed has a revision gap": a page that skips revision 1.
        let gap = RemovalPage {
            rows: vec![RemovalFeedEntry {
                revision: 2,
                proof: vec![1],
                signature: [4; 64],
                accepted_at: 20,
            }],
            next_revision: 2,
        };
        let err = check_page(&gap, 0).unwrap_err();
        assert_eq!(err.code(), "E_REMOVAL_FEED");
        assert!(err.to_string().contains("revision range"), "{err}");
        let empty_moved = RemovalPage {
            rows: vec![],
            next_revision: 1,
        };
        assert!(check_page(&empty_moved, 0).is_err());
    }
}
