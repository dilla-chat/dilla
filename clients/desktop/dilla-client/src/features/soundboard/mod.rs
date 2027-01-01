//! The soundboard (soundboard plan Task 8; spec `2026-12-13-server-assets-and-soundboard-design.md` §§ 3, 4 and 6): the
//! client layer between the core's catalog and the desktop's picker and player.
//!
//! - **The assets group's lifecycle.** On every ready, on op 54 (`community_changed`) and whenever a community appears,
//!   [`reconcile`] makes this device a member of the community's assets group ([`crate::sync::Engine::ensure_assets_group`]:
//!   created when the community has none, joined by Welcome or by external commit, so a new member of the community and
//!   a newly enrolled device, which get no Add from the instance, join it themselves), reads the reference list
//!   (`GET …/assets?kind=0` → `asset_refs_ingest`), reads the sounds' edits (`GET …/asset-edits?kind=0` →
//!   `asset_edits_ingest`), which give a sound its new name and icon, and publishes the catalog.
//! - **Histories.** The device-list history of an uploader or editor the core cannot judge a parked record or an edit
//!   without (`asset_history_ingest`) is fetched beside all that, one at a time ([`want_histories`]).
//! - **A 1 s tick** runs the core's `assets_due` for each community and acts on what is due (a snapshot request, an
//!   answer, a re-announce, an unsent add retried, a reference deleted). A request from a device that is not joining
//!   backs off ([`RequestBackoff`]).
//! - **The prefetcher** ([`prefetch`]) is the only thing that downloads a sound: every catalog entry not cached and not
//!   bad, at most [`MAX_DOWNLOADS`] at a time, each on its own backoff, in catalog order. A play never starts, reorders
//!   or retries a fetch (protocol/04 § Play payload rule 5, Task 1 ruling I2).
//! - **Plays.** The core hands up every play it accepted; [`gate::PlayGate`] applies rules 1 to 5, and a stop matches
//!   its sender **and** its `play_id`. What plays reaches the app as a [`SoundEvent`] ([`crate::Client::sound_events`]).
//! - **Commands** ([`Soundboard`]): add, edit, remove, play, stop, favourites and the volume.
//!
//! Nothing here logs a name, an icon, an `asset_id`, a `blob_id`, a `play_id`, a key or a clip: a failure is its route
//! and code.

pub mod clip;
pub mod clips;
pub mod gate;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use tokio::sync::broadcast;
#[cfg(any(test, feature = "testing"))]
use tokio::sync::oneshot;

use crate::client::{Client, Inner};
use crate::gateway::frames::Value;
use crate::read_order::ReadOrder;
use crate::state::soundboard::{Catalog, PlayNotice, Playing, SoundEntry};
use crate::state::{CommunityId, DeviceId, ListedServer, UserId, hex};
use crate::sync::Source;
use crate::sync::api::{ApiError, try_core};
use crate::sync::assets::{Upload, decode_uploads, upload_of};
use crate::sync::timeline::{AssetsApply, PlayRow};
use crate::sync::trust::ReadFailure;
use crate::sync::value::{Rows, arr, at_least, bin16, bin32, opt, text, uint};
use clips::ClipStore;
use gate::{ClockOffset, PlayCandidate, PlayGate};

pub use dilla_core::assets::{name_key, normalise_name};

/// A sound's id: derived from the community and the sealed blob (protocol/04 § Asset envelope), never chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AssetId(pub [u8; 16]);

/// A press's id: random per press; a stop names the play it stops.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PlayId(pub [u8; 16]);

/// A sound to add: the canonical clip (a WAV file, PCM 16-bit, mono, 48 kHz, [`clip::canonical_wav`]), its name, its
/// icon and its length.
#[derive(Clone, Debug)]
pub struct NewSound {
    pub clip: Vec<u8>,
    pub name: String,
    pub icon: String,
    pub duration_ms: u32,
}

/// Why an add did not land. The dialog shows the spec's line for the first three.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddError {
    /// `409 E_ASSET_LIMIT`: "This server already has 48 sounds."
    Limit,
    /// `413 E_TOO_LARGE`, or a clip whose ciphertext would pass 2 MiB: "This sound is too large to add."
    TooLarge,
    /// `403`: "You can no longer add sounds here."
    Forbidden,
    /// `E_ASSET_NAME_TAKEN`: the catalog already holds the name (after NFC, trimming and case folding).
    NameTaken,
    /// The assets group's send gate refused (a member leaf with a failed or changed-key verdict), with its code. The
    /// reference and the unsent add are deleted (final review M4), so nothing appears later.
    Blocked(&'static str),
    /// `E_ASSET_CLOCK`: every other member would refuse this device's record under the strict key-time rule, most
    /// often because this device's clock ran ahead when it signed in. Nothing was added: the reference is deleted.
    Clock,
    Other,
}

/// Why a remove did not land.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoveError {
    /// `403`: neither the uploader nor a holder of Manage sounds, or under a timeout.
    Forbidden,
    Other,
}

/// Why an edit did not land.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum EditError {
    /// Another sound shows the name (after NFC, trimming and case folding).
    NameTaken,
    /// There is no connection. Nothing was sent, and nothing will be.
    Offline,
    /// `403`, or the server was left: "You can no longer edit sounds here."
    Forbidden,
    /// `403` while this account is under a timeout: it passes.
    TimedOut,
    /// The sound is gone; `by` when a remove hint said who removed it.
    Removed { by: Option<UserId> },
    /// Another edit came first, or at once after this one, and the catalog shows it by now. `by: None`: this device has
    /// not taken that edit, so the old name still shows. It may wait for its editor's history and show a moment later.
    Changed { by: Option<UserId> },
    /// Anything else, an older instance and an edit no member would take among it. The sound shows as before.
    Other,
}

/// Names nobody: whether somebody is known, not who.
impl std::fmt::Debug for EditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (what, by) = match self {
            Self::NameTaken => return f.write_str("NameTaken"),
            Self::Offline => return f.write_str("Offline"),
            Self::Forbidden => return f.write_str("Forbidden"),
            Self::TimedOut => return f.write_str("TimedOut"),
            Self::Other => return f.write_str("Other"),
            Self::Removed { by } => ("Removed", by),
            Self::Changed { by } => ("Changed", by),
        };
        f.debug_struct(what).field("known", &by.is_some()).finish()
    }
}

/// Why a press played nothing. Each cause is its own variant, with codes only (never an id, a name or content), so a
/// log or a test failure tells the instance's refusal from the core's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayRefused {
    /// `429 E_RATE_LIMITED`: the 3 s cooldown; `retry_after_ms` is the instance's.
    Cooldown { retry_after_ms: u64 },
    /// `403` from the instance: its rules refused the play (Use soundboard, a server mute or deafen, a timeout, a
    /// call that ended, a leaf no longer in the group).
    Forbidden,
    /// The core built no play: its code ([`PLAY_CORE_CODES`], else `E_CORE_OTHER`). The call's own gate refusing a
    /// leaf, or `E_CORE_STATE` while a proposal of the call is pending.
    Core(&'static str),
    /// The instance refused the play otherwise: its status and its code ([`PLAY_API_CODES`], else `E_OTHER`); status 0
    /// when no answer came. `422 E_COMMIT_INVALID` is a play built for an epoch the call group has left, after its
    /// one rebuild.
    Refused { status: u16, code: &'static str },
    /// This device is not in a community voice channel's call.
    NotInCall,
}

/// What the player hears of the soundboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoundEvent {
    /// Another device's play passed the gate: play `asset` as `sound:<user>`, replacing that user's sound.
    Play {
        community: CommunityId,
        user: UserId,
        device: DeviceId,
        asset: AssetId,
        play_id: PlayId,
    },
    /// The play `play_id` of `user` stopped (its sender stopped it, or its sound was removed here).
    Stop { user: UserId, play_id: PlayId },
    /// A moderator muted or deafened `user`: whatever they play stops at once.
    StopUser(UserId),
    /// This device's own press went out: play it locally.
    Own { asset: AssetId, play_id: PlayId },
    /// This device's own sound stopped.
    OwnStop,
}

/// The most downloads the prefetcher runs at once (spec § 4, Prefetch).
pub const MAX_DOWNLOADS: usize = 4;
/// The prefetcher's first wait after a failed download; it doubles per failure up to [`FETCH_BACKOFF_MAX`].
pub const FETCH_BACKOFF_MIN: Duration = Duration::from_secs(5);
pub const FETCH_BACKOFF_MAX: Duration = Duration::from_secs(600);
/// How long the press notice stays under the grid.
pub const NOTICE_FOR: Duration = Duration::from_secs(3);
/// The tick.
pub const TICK: Duration = Duration::from_secs(1);
/// The local preference of the soundboard slider (not synced).
pub const KEY_VOLUME: &str = "soundboard.volume";
/// The synced favourite keys' prefix (protocol/06 § Section bodies).
pub const FAV_PREFIX: &str = "soundboard.fav.";
/// Repeat requests (carried item f): a device not joining sends its snapshot requests at this interval first, doubling
/// up to [`REQUEST_BACKOFF_MAX`], and back to this on any change of its catalog.
pub const REQUEST_BACKOFF_MIN: Duration = Duration::from_secs(60);
pub const REQUEST_BACKOFF_MAX: Duration = Duration::from_secs(30 * 60);
/// A device that joined the assets group this long ago or less is joining: its requests are not backed off (the
/// core's own 30 s wait and once-a-minute repeat apply).
pub const JOIN_GRACE: Duration = Duration::from_secs(10 * 60);
/// How long a community whose assets group was not joined waits before it is reconciled again.
pub const JOIN_RETRY: Duration = Duration::from_secs(10);
pub const JOIN_RETRY_MAX: Duration = Duration::from_secs(10 * 60);
/// A sound's clip, in seconds of play, when the catalog cannot say (never longer than the 10 s cap).
const DEFAULT_PLAY: Duration = Duration::from_secs(10);

/// The favourite key of `asset` in `community`: `soundboard.fav.<community hex>.<asset_id hex>` (80 bytes).
pub fn favourite_key(community: CommunityId, asset: AssetId) -> String {
    format!("{FAV_PREFIX}{}.{}", community.hex(), hex(&asset.0))
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn now_ms() -> u64 {
    crate::features::sync::now_ms()
}

fn random16() -> [u8; 16] {
    let mut b = [0u8; 16];
    let _ = getrandom::fill(&mut b);
    b
}

// ---- error mapping -------------------------------------------------------------------------------------------------

/// The leaf verdicts the assets group's send gate answers (`trust::send_block`), as `'static` codes.
const BLOCK_CODES: &[&str] = &[
    "E_UMK_CHANGED",
    "E_DEVICE_UNLISTED",
    "E_DEVICE_REVOKED",
    "E_CREDENTIAL",
    "E_TIER_MISMATCH",
];

fn block_code(code: &str) -> Option<&'static str> {
    BLOCK_CODES.iter().copied().find(|c| *c == code)
}

/// An add step's refusal by the instance.
pub fn add_error_of_api(e: &ApiError) -> AddError {
    match e.status {
        409 if e.code == "E_ASSET_LIMIT" => AddError::Limit,
        413 => AddError::TooLarge,
        403 => AddError::Forbidden,
        _ => match block_code(&e.code) {
            Some(c) => AddError::Blocked(c),
            None => AddError::Other,
        },
    }
}

/// An add step's refusal by the core.
pub fn add_error_of_core(code: &str) -> AddError {
    match code {
        "E_ASSET_NAME_TAKEN" => AddError::NameTaken,
        "E_ASSET_CLOCK" => AddError::Clock,
        "E_CORE_LIMIT" => AddError::TooLarge,
        c => match block_code(c) {
            Some(c) => AddError::Blocked(c),
            None => AddError::Other,
        },
    }
}

/// The core's refusals of a play that [`PlayRefused::Core`] names; any other is `E_CORE_OTHER`.
pub const PLAY_CORE_CODES: &[&str] = &[
    "E_DEVICE_LIST_STALE",
    "E_CORE_STATE",
    "E_CORE_POISONED",
    "E_UMK_CHANGED",
    "E_DEVICE_UNLISTED",
    "E_DEVICE_REVOKED",
    "E_CREDENTIAL",
    "E_TIER_MISMATCH",
];

/// The instance's refusals of a play that [`PlayRefused::Refused`] names; any other is `E_OTHER`.
pub const PLAY_API_CODES: &[&str] = &[
    "E_COMMIT_INVALID",
    "E_COMMIT_REQUIRED",
    "E_COMMITMENT_INVALID",
    "E_NOT_FOUND",
    "E_GROUP_CLOSED",
];

fn known(codes: &[&'static str], code: &str, other: &'static str) -> &'static str {
    codes.iter().copied().find(|c| *c == code).unwrap_or(other)
}

/// A press's refusal by the instance.
pub fn play_refused_of_api(e: &ApiError) -> PlayRefused {
    match e.status {
        429 => PlayRefused::Cooldown {
            retry_after_ms: e.retry_after_ms.unwrap_or(3_000),
        },
        403 => PlayRefused::Forbidden,
        status => PlayRefused::Refused {
            status,
            code: known(PLAY_API_CODES, &e.code, "E_OTHER"),
        },
    }
}

/// A press's refusal by the core: not in a call for a group it has no call row of, else its code.
pub fn play_refused_of_core(code: &str) -> PlayRefused {
    match code {
        "E_CORE_INPUT" | "E_CORE_NOT_FOUND" => PlayRefused::NotInCall,
        c => PlayRefused::Core(known(PLAY_CORE_CODES, c, "E_CORE_OTHER")),
    }
}

/// Whether the call's gate refused a play for a leaf it has not judged yet (`E_DEVICE_LIST_STALE`: a joiner's device
/// list not read yet) or judged on a list that may be out of date (a leaf verdict): reading the group's leaves again
/// may pass it. The core alone decides the second answer.
pub fn play_gate_pending(code: &str) -> bool {
    code == "E_DEVICE_LIST_STALE" || crate::sync::trust::LEAF_VERDICTS.contains(&code)
}

/// Whether the instance refused a play for its epoch alone (`422 E_COMMIT_INVALID`, rule `"epoch"`): the call group
/// moved on (a commit, such as another member's join, that this device has not applied yet). The play was not stored
/// (nor its cooldown kept), so it may be built again once the group is read to its end.
pub fn play_epoch_refused(e: &ApiError) -> bool {
    e.is(422, "E_COMMIT_INVALID") && e.extra.first().and_then(Value::as_text) == Some("epoch")
}

/// Whether a failed add drops its unsent outbox row (so its name is free again): only when no reference can be left
/// behind. `put_status` is the PUT's refusal (`None`: the PUT landed and the confirm failed); `deleted` whether the
/// DELETE of the reference that may be left answered `Ok` (`None`: none was sent). Otherwise the row stays, so the
/// outbox's 24 h deadline deletes the reference (`assets_due` action 4).
pub(crate) fn failed_add_frees_name(put_status: Option<u16>, deleted: Option<bool>) -> bool {
    matches!(put_status, Some(400..=499)) || deleted == Some(true)
}

/// The wait before a community whose assets group was not joined is reconciled again: [`JOIN_RETRY`], doubling up to
/// [`JOIN_RETRY_MAX`].
pub(crate) fn next_join_retry(prev: Option<Duration>) -> Duration {
    prev.map_or(JOIN_RETRY, |d| d.saturating_mul(2).min(JOIN_RETRY_MAX))
}

/// How many times one reconcile reads the lists before it gives up (until the next ready or op 54).
pub(crate) const LIST_TRIES: u32 = 3;

/// What one pass over the lists came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Read {
    /// Every list was read and ingested, or need not be read again.
    Done,
    /// A list failed in a way that may pass: tried again, up to [`LIST_TRIES`].
    Retry,
    /// The instance refused a list (`403`/`404`): no more tries until the next ready or op 54.
    Final,
}

/// One list's step: `Ok`, or the HTTP status it failed with (`None`: it was read but not ingested).
pub(crate) type ListStep = Result<(), Option<u16>>;

/// The outcome of the list steps: [`Read::Done`] if none failed, [`Read::Final`] if one was refused, else
/// [`Read::Retry`].
pub(crate) fn read_outcome(steps: &[ListStep]) -> Read {
    let mut out = Read::Done;
    for step in steps {
        match step {
            Ok(()) => {}
            Err(Some(status)) if join_error_terminal(*status) => return Read::Final,
            Err(_) => out = Read::Retry,
        }
    }
    out
}

/// Runs `read` until it is not [`Read::Retry`], at most [`LIST_TRIES`] times, waiting [`next_join_retry`]'s backoff
/// between tries with `wait`. Answers the last read.
pub(crate) async fn read_until_complete<R, RF, W, WF>(mut read: R, mut wait: W) -> Read
where
    R: FnMut() -> RF,
    RF: std::future::Future<Output = Read>,
    W: FnMut(Duration) -> WF,
    WF: std::future::Future<Output = ()>,
{
    let mut backoff = None;
    let mut last = Read::Retry;
    for attempt in 0..LIST_TRIES {
        last = read().await;
        if last != Read::Retry {
            break;
        }
        if attempt + 1 < LIST_TRIES {
            let d = next_join_retry(backoff);
            backoff = Some(d);
            wait(d).await;
        }
    }
    last
}

/// Whether a join's refusal is final until the next ready or op 54: the instance refused it (`403`) or has no such
/// community or group (`404`).
pub(crate) fn join_error_terminal(status: u16) -> bool {
    matches!(status, 403 | 404)
}

// ---- the catalog ---------------------------------------------------------------------------------------------------

/// One row of the core's `assets_catalog`, as the client reads it (key material left in the core).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CatalogRow {
    pub asset: AssetId,
    pub blob: [u8; 32],
    pub size: u64,
    pub name: String,
    pub icon: String,
    pub duration_ms: u32,
    pub uploader: UserId,
    pub suffix: u8,
    pub edit_rev: u64,
    pub editor: Option<UserId>,
}

/// The core's `assets_catalog`: `[[asset_id, blob_id, key, nonce, size, name, icon, duration_ms, uploader_user,
/// created_ts, suffix, edit_rev, editor_user]]`, the name and icon as an edit left them.
pub(crate) fn catalog_rows(raw: &[u8]) -> Result<Vec<CatalogRow>, crate::sync::value::DecodeError> {
    Rows::of(raw)?
        .iter()
        .map(|v| {
            let a = arr(v, 13)?;
            Ok(CatalogRow {
                asset: AssetId(bin16(&a[0])?),
                blob: bin32(&a[1])?,
                size: uint(&a[4])?,
                name: text(&a[5])?,
                icon: text(&a[6])?,
                duration_ms: u32::try_from(uint(&a[7])?).unwrap_or(u32::MAX),
                uploader: UserId(bin16(&a[8])?),
                suffix: u8::try_from(uint(&a[10])?).unwrap_or(u8::MAX),
                edit_rev: uint(&a[11])?,
                editor: opt(&a[12], bin16)?.map(UserId),
            })
        })
        .collect()
}

/// A sound's `(key, nonce, blob_id, size)` as the core holds it.
type Sealing = ([u8; 32], [u8; 12], [u8; 32], u64);

/// A community's catalog in order, as the prefetcher reads it: `(asset, blob_id, size)`.
pub(crate) type PlanRows = BTreeMap<CommunityId, Vec<(AssetId, [u8; 32], u64)>>;

/// The core's key and nonce of `asset` in `raw` (`assets_catalog`), for the one download that opens it.
fn sealing_of(raw: &[u8], asset: AssetId) -> Option<Sealing> {
    let rows = Rows::of(raw).ok()?;
    rows.iter().find_map(|v| {
        let a = arr(v, 13).ok()?;
        if bin16(&a[0]).ok()? != asset.0 {
            return None;
        }
        let key = bin32(&a[2]).ok()?;
        let nonce: [u8; 12] = a[3].as_bytes()?.try_into().ok()?;
        Some((key, nonce, bin32(&a[1]).ok()?, uint(&a[4]).ok()?))
    })
}

/// The catalog's entries as the picker shows them.
pub(crate) fn entries_of(
    rows: &[CatalogRow],
    cached: &HashSet<AssetId>,
    bad: &HashSet<AssetId>,
    favourite: impl Fn(AssetId) -> bool,
) -> Vec<SoundEntry> {
    rows.iter()
        .map(|r| SoundEntry {
            asset: r.asset,
            name: r.name.clone(),
            icon: r.icon.clone(),
            duration_ms: r.duration_ms,
            uploader: r.uploader,
            suffix: r.suffix,
            edit_rev: r.edit_rev,
            editor: r.editor,
            cached: cached.contains(&r.asset),
            bad: bad.contains(&r.asset),
            favourite: favourite(r.asset),
        })
        .collect()
}

/// `asset_refs_ingest`'s report: `[dropped_asset_ids, needs_history_users, complete]`.
fn report_of(raw: &[u8]) -> Option<(Vec<AssetId>, Vec<[u8; 16]>)> {
    let v = Value::decode(raw).ok()?;
    let a = arr(&v, 3).ok()?;
    let dropped = a[0]
        .as_array()?
        .iter()
        .map(|d| bin16(d).ok().map(AssetId))
        .collect::<Option<Vec<_>>>()?;
    Some((dropped, ids_of(&a[1])?))
}

fn ids_of(v: &Value) -> Option<Vec<[u8; 16]>> {
    v.as_array()?.iter().map(|u| bin16(u).ok()).collect()
}

/// The users a moderation list read newly mutes or deafens (`old` → `new`), among those `playing`: their sounds stop
/// at once (spec § 6, Moderation mid-sound).
pub(crate) fn newly_moderated(
    old: Option<&BTreeMap<UserId, u8>>,
    new: &BTreeMap<UserId, u8>,
    playing: impl Iterator<Item = UserId>,
) -> Vec<UserId> {
    playing
        .filter(|u| {
            let now = new.get(u).copied().unwrap_or(0);
            let before = old.and_then(|o| o.get(u)).copied().unwrap_or(0);
            now & !before != 0
        })
        .collect()
}

// ---- the prefetcher ------------------------------------------------------------------------------------------------

/// The download route, a seam so the prefetcher (and the rule that nothing else downloads) is tested without an
/// instance.
#[async_trait::async_trait]
pub(crate) trait AssetFetch: Send + Sync {
    async fn get(
        &self,
        community: CommunityId,
        blob: [u8; 32],
        cap: u64,
    ) -> Result<Option<Vec<u8>>, ApiError>;
}

struct InstanceAssets(Weak<Inner>);

#[async_trait::async_trait]
impl AssetFetch for InstanceAssets {
    async fn get(
        &self,
        community: CommunityId,
        blob: [u8; 32],
        cap: u64,
    ) -> Result<Option<Vec<u8>>, ApiError> {
        let api = match self.0.upgrade() {
            Some(inner) => inner.api().clone(),
            None => return Err(ApiError::local(0, "E_SYNC_STOPPED", "")),
        };
        api.get_asset(&community.0, &blob, cap).await
    }
}

/// One sound's download backoff.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FetchBackoff {
    failures: u32,
    next: Instant,
}

/// The order the prefetcher downloads in: each community's catalog in its own order (communities by id), skipping
/// what is cached, bad, downloading now or waiting out its backoff at `now`.
pub(crate) fn prefetch_plan(
    rows: &PlanRows,
    held: &HashSet<AssetId>,
    in_flight: &HashSet<AssetId>,
    backoff: &HashMap<AssetId, FetchBackoffView>,
    now: Instant,
) -> Vec<(CommunityId, AssetId, [u8; 32], u64)> {
    rows.iter()
        .flat_map(|(c, entries)| entries.iter().map(move |(a, b, s)| (*c, *a, *b, *s)))
        .filter(|(_, a, _, _)| {
            !held.contains(a)
                && !in_flight.contains(a)
                && backoff.get(a).is_none_or(|b| now >= b.next)
        })
        .collect()
}

/// A sound's backoff as the plan reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FetchBackoffView {
    pub next: Instant,
}

// ---- repeat requests -----------------------------------------------------------------------------------------------

/// Carried item (f): while a reference without an add lives, the catalog never completes and the core repeats its
/// snapshot request once a minute, each answered with a whole snapshot. A device that is not joining sends them at
/// [`REQUEST_BACKOFF_MIN`], then doubling up to [`REQUEST_BACKOFF_MAX`]; a catalog change resets it. Every send stays
/// within the spec's "at most once a minute".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RequestBackoff {
    next: Option<Instant>,
    interval: Duration,
}

impl Default for RequestBackoff {
    fn default() -> Self {
        Self {
            next: None,
            interval: REQUEST_BACKOFF_MIN,
        }
    }
}

impl RequestBackoff {
    /// Whether a request due at `now` goes out; `joining` ones always do and change nothing.
    pub fn allow(&mut self, now: Instant, joining: bool) -> bool {
        if joining {
            return true;
        }
        if self.next.is_some_and(|n| now < n) {
            return false;
        }
        if self.next.is_some() {
            self.interval = (self.interval * 2).min(REQUEST_BACKOFF_MAX);
        }
        self.next = Some(now + self.interval);
        true
    }

    /// The catalog changed: the next request goes out when the core says it is due.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

// ---- the runtime ---------------------------------------------------------------------------------------------------

/// What this device plays in its call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct OwnPlay {
    play_id: PlayId,
    asset: AssetId,
    group: [u8; 16],
}

#[derive(Default)]
struct RtState {
    /// The communities reconciled since the last ready (or op 54 for them), and those reconciling now.
    reconciled: HashSet<CommunityId>,
    reconciling: HashSet<CommunityId>,
    /// The communities whose assets group this device holds active.
    active: HashSet<CommunityId>,
    /// When this device joined each community's assets group (this session).
    joined_at: HashMap<CommunityId, Instant>,
    /// Each community's live references (pending or confirmed), as last read.
    live_refs: HashMap<CommunityId, u32>,
    /// Each community's catalog in order, for the prefetcher: `(asset, blob, size)`.
    plan_rows: PlanRows,
    /// Each community's catalog as last published (asset ids and live references), to see a change.
    signature: HashMap<CommunityId, (Vec<AssetId>, u32)>,
    requests: HashMap<CommunityId, RequestBackoff>,
    fetch: HashMap<AssetId, FetchBackoff>,
    in_flight: HashSet<AssetId>,
    /// Who plays what now, by user: the stop rule's `(play_id, asset)`.
    playing: HashMap<UserId, (PlayId, AssetId)>,
    own: Option<OwnPlay>,
    /// Each community's generation, raised when it is forgotten: a download started before keeps nothing after.
    generation: HashMap<CommunityId, u64>,
    /// The communities this account is in, once the list was read (`None` before).
    known: Option<HashSet<CommunityId>>,
    /// The next wait of each community whose assets group was not joined (doubling; cleared on ready and op 54).
    join_retry: HashMap<CommunityId, Duration>,
    /// Whether the instance has the edit routes, once its edit list was asked for ([`Runtime::edits_known`]).
    edits: Option<bool>,
}

/// A user whose device-list history something waits for, and the version of their list this device trusts, if any.
type Awaited = ([u8; 16], Option<u64>);

/// Whose device-list histories are fetched, and when ([`want_histories`]). One worker for the client fetches them, one
/// after the other, so whatever members do costs this device one fetch at a time.
#[derive(Default)]
struct Histories {
    /// The communities to look at: something in them began to wait, or may be settled now.
    wanted: Vec<CommunityId>,
    /// The worker runs.
    running: bool,
    /// The users whose history was fetched in vain, with the version of their list trusted then: an editor who left
    /// before this device joined has none, and never will. They are not asked for again until that version is another.
    in_vain: HashMap<[u8; 16], Option<u64>>,
}

impl Histories {
    /// `community` is to be looked at. Answers whether the worker is to be started.
    fn want(&mut self, community: CommunityId) -> bool {
        if !self.wanted.contains(&community) {
            self.wanted.push(community);
        }
        !std::mem::replace(&mut self.running, true)
    }

    /// The community the worker looks at next; at `None` it ends.
    fn next(&mut self) -> Option<CommunityId> {
        self.running = !self.wanted.is_empty();
        self.running.then(|| self.wanted.remove(0))
    }

    /// The first of `due` to fetch: not one in `tried`, and not one in vain with the list this device has.
    fn pick(&self, due: &[Awaited], tried: &HashSet<[u8; 16]>) -> Option<Awaited> {
        due.iter()
            .find(|(user, held)| !tried.contains(user) && self.in_vain.get(user) != Some(held))
            .copied()
    }

    /// `user`'s history was refused with `code` while this device trusted version `held` of their list. Only what the
    /// history itself caused makes it one in vain: a failure here, such as a full disk, says nothing about it.
    fn refused(&mut self, user: [u8; 16], held: Option<u64>, code: &str) {
        if matches!(
            code,
            "E_DEVICE_LIST_STALE" | "E_CREDENTIAL" | "E_UMK_CHANGED" | "E_CORE_LIMIT"
        ) {
            self.in_vain.insert(user, held);
        }
    }
}

/// The two lists of a community's sounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum SoundList {
    References,
    Edits,
}

/// The soundboard's per-client state ([`Inner`] holds one).
pub(crate) struct Runtime {
    events: broadcast::Sender<SoundEvent>,
    gate: Mutex<PlayGate>,
    clock: Mutex<ClockOffset>,
    clips: ClipStore,
    /// Held across a clip write, which waits up to 10 s for the core's writes to the same database file
    /// ([`Self::keep_download`]): never taken on the UI thread.
    st: Mutex<RtState>,
    /// Which read of each community's catalog may still land ([`Self::start_read`], [`Self::end_read`]). The reads run
    /// beside each other (a ready's, an op 54's, an assets message's, a remove's); beside them a download writes the
    /// clip store ([`Self::keep_download`]) and a star is written to the prefs ([`Self::favourites_written`]). An older
    /// read ending late would put back the entries it read, show a clip as missing that was kept since, or undo the
    /// star, and nothing reads the catalog again before the next ready or op 54.
    ///
    /// Every catalog, `cached` flag and star is queued for publishing under this lock, so they queue in the order the
    /// reads and writes were counted. It is a lock of its own because a star is pressed on the UI thread: it is held
    /// only to count and to queue, never across a store call, a core call or the taking of another lock. Where the
    /// state lock is held too, that one is taken first.
    order: Mutex<HashMap<CommunityId, ReadOrder>>,
    /// Which answer of each list may still go into the core: the lists are asked for by several reads beside each other,
    /// and one asked for earlier does not go in over a later one ([`Self::list_in`]). A lock of its own, held only to
    /// count.
    lists: Mutex<HashMap<(CommunityId, SoundList), ReadOrder>>,
    /// The sounds this device listed whose reference is gone, and who removed each, where a hint said so. A lock of its
    /// own, for it is written while the core is locked: no other is taken under it.
    gone: Mutex<HashMap<(CommunityId, AssetId), Option<UserId>>>,
    histories: Mutex<Histories>,
    fetcher: Mutex<Option<Arc<dyn AssetFetch>>>,
    /// Tests and feature `testing`: the hold armed for the next read of one community's catalog
    /// ([`Soundboard::hold_next_catalog_read`]).
    #[cfg(any(test, feature = "testing"))]
    next_hold: Mutex<Option<(CommunityId, HeldRead)>>,
    /// Tests and feature `testing`: how many downloads the prefetcher started ([`Soundboard::downloads_started`]).
    #[cfg(any(test, feature = "testing"))]
    downloads: std::sync::atomic::AtomicUsize,
}

/// Tests and feature `testing`: one read of a community's catalog held once it has read what it publishes
/// ([`Soundboard::hold_next_catalog_read`]).
#[cfg(any(test, feature = "testing"))]
pub struct CatalogHold {
    /// The held read has read the catalog from the core, the clip store and the favourites, and waits.
    pub reached: oneshot::Receiver<()>,
    /// Lets it go on.
    pub release: oneshot::Sender<()>,
    /// Whether it landed, sent once any publish it makes is queued.
    pub landed: oneshot::Receiver<bool>,
}

/// The read's side of a [`CatalogHold`].
#[cfg(any(test, feature = "testing"))]
struct HeldRead {
    reached: oneshot::Sender<()>,
    release: oneshot::Receiver<()>,
    landed: oneshot::Sender<bool>,
}

/// Tests and feature `testing`: the hold one read took, if any; nothing in a shipping build.
#[cfg(any(test, feature = "testing"))]
type Hold = Option<HeldRead>;
#[cfg(not(any(test, feature = "testing")))]
type Hold = NoHold;

/// Tests and feature `testing`: where a held read tells whether it landed.
#[cfg(any(test, feature = "testing"))]
type Landed = Option<oneshot::Sender<bool>>;
#[cfg(not(any(test, feature = "testing")))]
type Landed = NoHold;

/// A shipping build's [`Hold`] and [`Landed`]: no read is ever held.
#[cfg(not(any(test, feature = "testing")))]
struct NoHold;

/// A read of a community's catalog from its start to its end: its number ([`ReadOrder::start`]) and the test hold it
/// took.
struct CatalogRead {
    seq: u64,
    hold: Hold,
}

/// Tests and feature `testing`: a held read says it got here and waits to be let go.
#[cfg(any(test, feature = "testing"))]
async fn wait_hold(hold: Hold) -> Landed {
    let hold = hold?;
    let _ = hold.reached.send(());
    let _ = hold.release.await;
    Some(hold.landed)
}

#[cfg(not(any(test, feature = "testing")))]
async fn wait_hold(_: Hold) -> Landed {
    NoHold
}

#[cfg(any(test, feature = "testing"))]
fn tell_landed(landed: Landed, lands: bool) {
    if let Some(tx) = landed {
        let _ = tx.send(lands);
    }
}

#[cfg(not(any(test, feature = "testing")))]
fn tell_landed(_: Landed, _: bool) {}

/// What [`Runtime::receive_play`] needs to know of the app beside the play: whether it arrived live, the sender's
/// moderation bits, the instance clock and the sound's length.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PlayContext {
    pub live: bool,
    pub moderated: u8,
    pub now: Instant,
    pub instance_now_ms: u64,
    /// The sound is in the call community's catalog.
    pub in_catalog: bool,
}

impl Runtime {
    pub(crate) fn new(clips: ClipStore) -> Self {
        Self {
            events: broadcast::channel(64).0,
            gate: Mutex::default(),
            clock: Mutex::default(),
            clips,
            st: Mutex::default(),
            order: Mutex::default(),
            lists: Mutex::default(),
            gone: Mutex::default(),
            histories: Mutex::default(),
            fetcher: Mutex::new(None),
            #[cfg(any(test, feature = "testing"))]
            next_hold: Mutex::new(None),
            #[cfg(any(test, feature = "testing"))]
            downloads: Default::default(),
        }
    }

    pub(crate) fn subscribe(&self) -> broadcast::Receiver<SoundEvent> {
        self.events.subscribe()
    }

    fn emit(&self, e: SoundEvent) {
        let _ = self.events.send(e);
    }

    #[cfg(test)]
    fn set_fetcher(&self, f: Arc<dyn AssetFetch>) {
        *lock(&self.fetcher) = Some(f);
    }

    /// A play or a stop the core accepted, judged: what the player is to do, if anything. A play passes the gate
    /// (rules 1 to 5; rule 5 reads the clip store and nothing else: an uncached sound is skipped, never fetched); a stop
    /// matches its sender **and** its `play_id`.
    pub(crate) fn receive_play(&self, row: &PlayRow, ctx: PlayContext) -> Option<SoundEvent> {
        let user = UserId(row.sender_user);
        let play_id = PlayId(row.play_id);
        match row.asset {
            None => {
                if !ctx.live {
                    return None;
                }
                let mut st = lock(&self.st);
                if st.playing.get(&user).is_some_and(|(p, _)| *p == play_id) {
                    st.playing.remove(&user);
                    Some(SoundEvent::Stop { user, play_id })
                } else {
                    None
                }
            }
            Some(asset) => {
                let asset = AssetId(asset);
                let c = PlayCandidate {
                    community: CommunityId(row.community),
                    user,
                    device: DeviceId(row.sender_device),
                    asset,
                    play_id,
                    recv_ts: row.recv_ts,
                };
                let ready = ctx.in_catalog && self.clips.get(asset).is_some();
                if !lock(&self.gate).admit(
                    &c,
                    ctx.live,
                    ctx.now,
                    ctx.instance_now_ms,
                    ctx.moderated,
                    ready,
                ) {
                    return None;
                }
                lock(&self.st).playing.insert(user, (play_id, asset));
                Some(SoundEvent::Play {
                    community: c.community,
                    user,
                    device: c.device,
                    asset,
                    play_id,
                })
            }
        }
    }

    /// What the prefetcher would download next, in order, at `now`.
    pub(crate) fn plan(&self, now: Instant) -> Vec<(CommunityId, AssetId, [u8; 32], u64)> {
        let st = lock(&self.st);
        let mut held = HashSet::new();
        for c in st.plan_rows.keys() {
            let (cached, bad) = self.clips.status(*c);
            held.extend(cached);
            held.extend(bad);
        }
        let backoff = st
            .fetch
            .iter()
            .map(|(a, b)| (*a, FetchBackoffView { next: b.next }))
            .collect();
        prefetch_plan(&st.plan_rows, &held, &st.in_flight, &backoff, now)
    }

    /// Takes download slots for `plan`'s sounds, at most [`MAX_DOWNLOADS`] in flight, each sound once: answers what this
    /// caller is to download, each with its community's generation.
    pub(crate) fn claim(
        &self,
        plan: Vec<(CommunityId, AssetId, [u8; 32], u64)>,
    ) -> Vec<(CommunityId, AssetId, [u8; 32], u64, u64)> {
        let mut out = Vec::new();
        let mut st = lock(&self.st);
        for (c, a, b, size) in plan {
            if st.in_flight.len() >= MAX_DOWNLOADS {
                break;
            }
            if !st.in_flight.insert(a) {
                continue;
            }
            let g = st.generation.get(&c).copied().unwrap_or(0);
            out.push((c, a, b, size, g));
        }
        #[cfg(any(test, feature = "testing"))]
        self.downloads
            .fetch_add(out.len(), std::sync::atomic::Ordering::SeqCst);
        out
    }

    /// A download of `asset` failed: the sound waits out its backoff, doubled per failure, before the plan names it
    /// again.
    fn fetch_failed(&self, asset: AssetId) {
        let mut st = lock(&self.st);
        let failures = st.fetch.get(&asset).map_or(0, |b| b.failures) + 1;
        let wait = FETCH_BACKOFF_MIN
            .saturating_mul(1u32 << failures.min(10).saturating_sub(1))
            .min(FETCH_BACKOFF_MAX);
        st.fetch.insert(
            asset,
            FetchBackoff {
                failures,
                next: Instant::now() + wait,
            },
        );
    }

    /// A read of `community`'s catalog starts, before it reads the core: its number, and the test hold if one is armed
    /// for the community.
    fn start_read(&self, community: CommunityId) -> CatalogRead {
        let seq = lock(&self.order).entry(community).or_default().start();
        #[cfg(any(test, feature = "testing"))]
        let hold = lock(&self.next_hold)
            .take_if(|(armed, _)| *armed == community)
            .map(|(_, held)| held);
        #[cfg(not(any(test, feature = "testing")))]
        let hold = NoHold;
        CatalogRead { seq, hold }
    }

    /// The read `seq` of `community`'s catalog has what it publishes. It lands only if no newer read has landed and
    /// neither the clip store nor a favourite was written since it started ([`Self::keep_download`],
    /// [`Self::favourites_written`]); then `publish` queues its catalog under the order lock, so the catalogs queue in
    /// the order they land. `publish` changes the state it is handed and must take neither lock again. Answers whether
    /// it landed.
    fn end_read(
        &self,
        community: CommunityId,
        seq: u64,
        publish: impl FnOnce(&mut RtState),
    ) -> bool {
        let mut st = lock(&self.st);
        let mut order = lock(&self.order);
        let lands = order.entry(community).or_default().lands(seq);
        if lands {
            publish(&mut st);
        }
        lands
    }

    /// `list` of `community` is about to be asked for: the number its answer goes in under.
    pub(crate) fn list_asked(&self, community: CommunityId, list: SoundList) -> u64 {
        lock(&self.lists)
            .entry((community, list))
            .or_default()
            .start()
    }

    /// Lets the answer asked for as `seq` in with `ingest`, unless one asked for later is in: then `Ok(None)`. Call it
    /// inside the core's lock, which keeps two answers from going in at once.
    pub(crate) fn list_in<T, E>(
        &self,
        community: CommunityId,
        list: SoundList,
        seq: u64,
        ingest: impl FnOnce() -> Result<T, E>,
    ) -> Result<Option<T>, E> {
        let key = (community, list);
        if lock(&self.lists).entry(key).or_default().superseded(seq) {
            return Ok(None);
        }
        let report = ingest()?;
        lock(&self.lists).entry(key).or_default().lands(seq);
        Ok(Some(report))
    }

    /// The instance answered for its edit list: it has the route, or it does not. Said in the log when it has none, once.
    fn edits_known(&self, has: bool) {
        let before = lock(&self.st).edits.replace(has);
        if !has && before != Some(false) {
            log::info!("soundboard: this instance is too old for edits of a sound: status 404");
        }
    }

    /// `community`'s reference list went into the core: it names the sounds `listed` and dropped the sounds `dropped`.
    /// Called under the core's lock, so this happens in the lists' order. Only the list says that a sound is there: a
    /// catalog read under way can still hold one that is gone.
    fn sounds_listed(
        &self,
        community: CommunityId,
        listed: &HashSet<AssetId>,
        dropped: &[AssetId],
    ) {
        let mut gone = lock(&self.gone);
        gone.retain(|(c, a), _| *c != community || !listed.contains(a));
        for a in dropped {
            gone.entry((community, *a)).or_default();
        }
    }

    /// This device removed `asset` as `by`. A reference list asked for before that may still name the sound: it does not
    /// go in any more.
    fn removed_here(&self, community: CommunityId, asset: AssetId, by: Option<UserId>) {
        let seq = self.list_asked(community, SoundList::References);
        lock(&self.lists)
            .entry((community, SoundList::References))
            .or_default()
            .lands(seq);
        let mut gone = lock(&self.gone);
        let known = gone.entry((community, asset)).or_default();
        *known = known.or(by);
    }

    /// Remove hints were read, and the reference list after them: the sender of the first hint for a sound that is gone
    /// is who removed it. A hint for a sound whose reference is still there names nobody and is not kept, for any member
    /// can send one. Answers whether one was learnt.
    fn hinted(&self, community: CommunityId, removes: &[([u8; 16], [u8; 16])]) -> bool {
        let mut gone = lock(&self.gone);
        let mut learnt = false;
        for (asset, sender) in removes {
            if let Some(by @ None) = gone.get_mut(&(community, AssetId(*asset))) {
                *by = Some(UserId(*sender));
                learnt = true;
            }
        }
        learnt
    }

    /// Who removed each sound of `community` that is gone, where that is known.
    fn removers(&self, community: CommunityId) -> BTreeMap<AssetId, UserId> {
        lock(&self.gone)
            .iter()
            .filter(|((c, _), _)| *c == community)
            .filter_map(|((_, a), by)| by.map(|by| (*a, by)))
            .collect()
    }

    /// Whether `asset` of `community` is gone, and who removed it if that is known.
    fn gone(&self, community: CommunityId, asset: AssetId) -> Option<Option<UserId>> {
        lock(&self.gone).get(&(community, asset)).copied()
    }

    /// A download wrote `community`'s clip store (a clip kept, a sound marked bad) and the write has returned. Every
    /// read of the catalog started so far counts as older than the write ([`ReadOrder::written`]), so one that looked at
    /// the store before it does not land over what `published` queues now, under the order lock; a read that starts
    /// after this looks at the store after the write. Answers whether such a read may be in flight: it may carry another
    /// change than this write, so the catalog is to be read again.
    fn store_written(&self, community: CommunityId, published: impl FnOnce()) -> bool {
        let mut order = lock(&self.order);
        let again = order.entry(community).or_default().written();
        published();
        again
    }

    /// A finished download's clip kept, unless its community was forgotten since (or is no longer known), and then,
    /// once the write has returned, `published` called under the order lock ([`Self::store_written`]). `None` when
    /// nothing was kept; else whether the catalog is to be read again.
    pub(crate) fn keep_download(
        &self,
        community: CommunityId,
        asset: AssetId,
        pcm: Arc<[i16]>,
        generation: u64,
        published: impl FnOnce(),
    ) -> Option<bool> {
        // Checked and kept under the state lock, so a forget cannot fall between (the lock order is state, then clips).
        // The write waits for the core's writes, so nothing on the UI thread takes this lock.
        let st = lock(&self.st);
        if st.generation.get(&community).copied().unwrap_or(0) != generation
            || st.known.as_ref().is_some_and(|k| !k.contains(&community))
        {
            return None;
        }
        self.clips.put(community, asset, pcm).ok()?;
        Some(self.store_written(community, published))
    }

    /// A favourite was written to the prefs, of `community`'s sound or (`None`) of any community's: `published` queues
    /// the stars under the order lock. A catalog read in flight may have read the prefs before that write, so every
    /// read of those communities started so far counts as older than it ([`ReadOrder::written`]) and does not land over
    /// the stars. Answers the communities that may have one in flight: such a read may carry another change, so their
    /// catalogs are to be read again.
    ///
    /// A star is pressed on the UI thread, so this takes the order lock and no other: the state lock is held across a
    /// clip write.
    fn favourites_written(
        &self,
        community: Option<CommunityId>,
        published: impl FnOnce(),
    ) -> Vec<CommunityId> {
        let mut order = lock(&self.order);
        let again = match community {
            Some(c) => {
                let read = order.entry(c).or_default().written();
                read.then_some(c).into_iter().collect()
            }
            // A community that never started a read has none in flight.
            None => order
                .iter_mut()
                .filter_map(|(c, order)| order.written().then_some(*c))
                .collect(),
        };
        published();
        again
    }

    /// A download whose blob failed to open or validate: the sound is marked bad and then, once the write has returned,
    /// `published` called under the order lock ([`Self::store_written`]). Answers whether the catalog is to be read
    /// again.
    fn mark_bad_download(
        &self,
        community: CommunityId,
        asset: AssetId,
        published: impl FnOnce(),
    ) -> bool {
        let _ = self.clips.mark_bad(community, asset);
        self.store_written(community, published)
    }

    /// The communities this account is in, read: the clips of every other community go (left while this client was
    /// closed, or on another device), and their favourite keys among `prefs_keys` are answered to tombstone.
    pub(crate) fn purge_absent(
        &self,
        present: &HashSet<CommunityId>,
        prefs_keys: &[String],
    ) -> Vec<String> {
        lock(&self.st).known = Some(present.clone());
        for c in self.clips.communities().unwrap_or_default() {
            if !present.contains(&c) {
                let _ = self.clips.delete_community(c);
            }
        }
        prefs_keys
            .iter()
            .filter(|k| {
                k.strip_prefix(FAV_PREFIX)
                    .and_then(|rest| rest.split_once('.'))
                    .is_some_and(|(c, _)| !present.iter().any(|p| p.hex() == c))
            })
            .cloned()
            .collect()
    }

    /// Forgets `community` (left, kicked, banned or deleted): its clips and bad marks, its catalog's rows, what plays
    /// from it. `removed` queues the removal of its published catalog, under the order lock: no read in flight lands
    /// after it, and a read started later (the community joined again) queues its catalog behind it. Answers the sounds
    /// it held and the favourite keys among `prefs_keys` to tombstone.
    pub(crate) fn forget_community(
        &self,
        community: CommunityId,
        prefs_keys: &[String],
        removed: impl FnOnce(),
    ) -> (HashSet<AssetId>, Vec<String>) {
        let mut gone: HashSet<AssetId> = self
            .clips
            .delete_community(community)
            .unwrap_or_default()
            .into_iter()
            .collect();
        {
            let mut st = lock(&self.st);
            if let Some(rows) = st.plan_rows.remove(&community) {
                gone.extend(rows.into_iter().map(|(a, _, _)| a));
            }
            *st.generation.entry(community).or_default() += 1;
            {
                // A read of its catalog still in flight does not land after this.
                let mut order = lock(&self.order);
                order.entry(community).or_default().written();
                removed();
            }
            st.reconciled.remove(&community);
            st.active.remove(&community);
            st.joined_at.remove(&community);
            st.join_retry.remove(&community);
            st.live_refs.remove(&community);
            st.signature.remove(&community);
            st.requests.remove(&community);
            lock(&self.gone).retain(|(c, _), _| *c != community);
            st.playing.retain(|_, (_, a)| !gone.contains(a));
            st.fetch.retain(|a, _| !gone.contains(a));
            if st.own.is_some_and(|o| gone.contains(&o.asset)) {
                st.own = None;
            }
        }
        let prefix = format!("{FAV_PREFIX}{}.", community.hex());
        let keys = prefs_keys
            .iter()
            .filter(|k| k.starts_with(&prefix))
            .cloned()
            .collect();
        (gone, keys)
    }

    /// The sounds `assets` were dropped from `community`'s catalog: their clips go; with `stop_here` (this device removed
    /// them) whatever plays them stops at once, and the stop events are answered.
    fn drop_entries(
        &self,
        community: CommunityId,
        assets: &[AssetId],
        stop_here: bool,
    ) -> Vec<SoundEvent> {
        let mut out = Vec::new();
        for a in assets {
            let _ = self.clips.delete(*a);
        }
        let mut st = lock(&self.st);
        let gone: HashSet<AssetId> = assets.iter().copied().collect();
        st.fetch.retain(|a, _| !gone.contains(a));
        if let Some(rows) = st.plan_rows.get_mut(&community) {
            rows.retain(|(a, _, _)| !gone.contains(a));
        }
        // A list read's drop: what plays plays out (spec § 6). Only the remover's own device stops it at once.
        if !stop_here {
            return out;
        }
        let stopped: Vec<(UserId, PlayId)> = st
            .playing
            .iter()
            .filter(|(_, (_, a))| gone.contains(a))
            .map(|(u, (p, _))| (*u, *p))
            .collect();
        for (u, p) in stopped {
            st.playing.remove(&u);
            out.push(SoundEvent::Stop {
                user: u,
                play_id: p,
            });
        }
        if st.own.is_some_and(|o| gone.contains(&o.asset)) {
            st.own = None;
            out.push(SoundEvent::OwnStop);
        }
        out
    }
}

// ---- the handle ----------------------------------------------------------------------------------------------------

/// The soundboard's handle: cheap to clone, no I/O on construction.
#[derive(Clone)]
pub struct Soundboard {
    inner: Arc<Inner>,
}

impl Client {
    /// The [`Soundboard`] handle.
    pub fn soundboard(&self) -> Soundboard {
        Soundboard {
            inner: self.inner().clone(),
        }
    }

    /// What the player hears: every play that passed the gate, every stop, and this device's own presses.
    pub fn sound_events(&self) -> broadcast::Receiver<SoundEvent> {
        self.inner().soundboard().subscribe()
    }
}

/// Runs `f` on the client's runtime (the desktop awaits on an executor with no Tokio reactor) and answers its value,
/// or `stopped` when the client stops first.
async fn on_runtime<T: Send + 'static>(
    inner: &Arc<Inner>,
    stopped: T,
    f: impl std::future::Future<Output = T> + Send + 'static,
) -> T {
    let rx = inner.spawn(async move { Ok(f.await) });
    match rx.await {
        Ok(Ok(v)) => v,
        _ => stopped,
    }
}

impl Soundboard {
    /// Adds `sound` to `community`: prepared (sealed, its `asset_id` derived), `PUT` as a pending reference,
    /// confirmed, then its add (op 0) sent into the assets group. A failure after the `PUT` and before the confirm
    /// deletes the unconfirmed reference; the prepared add is dropped so its name is free again.
    pub async fn add(&self, community: CommunityId, sound: NewSound) -> Result<AssetId, AddError> {
        let inner = self.inner.clone();
        on_runtime(
            &self.inner,
            Err(AddError::Other),
            add_flow(inner, community, sound),
        )
        .await
    }

    /// Removes `asset` from `community` (its uploader, or a holder of Manage sounds): the reference is deleted, then
    /// the remove hint (op 1) is sent, then the entry, its clip and its favourite are dropped here, and a playing copy
    /// stops ([`SoundEvent::Stop`], [`SoundEvent::OwnStop`]).
    pub async fn remove(&self, community: CommunityId, asset: AssetId) -> Result<(), RemoveError> {
        let inner = self.inner.clone();
        on_runtime(
            &self.inner,
            Err(RemoveError::Other),
            remove_flow(inner, community, asset),
        )
        .await
    }

    /// Gives `asset` of `community` a new name and icon, made on its edit `base_rev` ([`SoundEntry::edit_rev`]): the
    /// lists are read again, the edit is sealed and `PUT`, and the edit list read once more, by which this device takes
    /// its own edit or refuses it as every other would. What the lists said is published by the time this answers,
    /// whatever the answer. Never queued: offline it fails at once, and nothing goes out later. An unchanged name and
    /// icon are an edit too (it renews one whose editor has left).
    pub async fn edit(
        &self,
        community: CommunityId,
        asset: AssetId,
        base_rev: u64,
        name: String,
        icon: String,
    ) -> Result<(), EditError> {
        let inner = self.inner.clone();
        on_runtime(&self.inner, Err(EditError::Other), async move {
            let answer = edit_flow(&inner, community, asset, base_rev, &name, icon).await;
            // The catalog the flow queued is in the snapshot before the dialog hears of it.
            let _ = inner.publish_settled(|_| ()).await;
            answer
        })
        .await
    }

    /// Plays `asset` in this device's call: a class-3 play; on `200` it starts here ([`SoundEvent::Own`]). A refusal
    /// plays nothing and shows its notice for 3 s.
    pub async fn play(&self, asset: AssetId) -> Result<PlayId, PlayRefused> {
        let inner = self.inner.clone();
        on_runtime(
            &self.inner,
            Err(PlayRefused::NotInCall),
            play_flow(inner, asset),
        )
        .await
    }

    /// Stops this device's own sound: at once here ([`SoundEvent::OwnStop`]), then a class-4 stop to the call.
    pub async fn stop(&self) -> Result<(), PlayRefused> {
        let inner = self.inner.clone();
        on_runtime(&self.inner, Err(PlayRefused::NotInCall), stop_flow(inner)).await
    }

    /// Stars or unstars `asset`: the synced key `soundboard.fav.<community>.<asset>`, `"1"` or a tombstone.
    pub fn set_favourite(&self, community: CommunityId, asset: AssetId, on: bool) {
        let key = favourite_key(community, asset);
        let prefs = self.inner.prefs().clone();
        let k = key.clone();
        let written = crate::features::sync::write_recorded(&self.inner, &key, move || {
            if on {
                prefs.set(&k, &"1".to_owned())
            } else {
                prefs.remove(&k)
            }
        });
        if written.is_err() {
            log::warn!("soundboard: a favourite was not written: E_PREFS");
        }
        publish_favourites(&self.inner, Some(community));
    }

    /// The soundboard slider, 0 to 100 (a local preference).
    pub fn set_volume(&self, percent: u8) {
        let v = percent.min(100);
        if self.inner.prefs().set(KEY_VOLUME, &v).is_err() {
            log::warn!("soundboard: the volume was not written: E_PREFS");
        }
        self.inner.publish(move |s| s.soundboard.volume = v);
    }

    /// The validated clip of `asset`, if this device holds it.
    pub fn clip(&self, asset: AssetId) -> Option<Arc<[i16]>> {
        self.inner.soundboard().clips.get(asset)
    }

    /// Tests and feature `testing`: how many downloads this client has started.
    #[cfg(any(test, feature = "testing"))]
    pub fn downloads_started(&self) -> usize {
        let rt = self.inner.soundboard();
        rt.downloads.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Tests and feature `testing`: the next `answers` answers to an edit's `PUT` are lost on their way back (the
    /// instance has handled each).
    #[cfg(any(test, feature = "testing"))]
    pub fn lose_edit_answers(&self, answers: u32) {
        self.replace_edit_answers(&vec![0; answers as usize]);
    }

    /// Tests and feature `testing`: the next answers to an edit's `PUT`, one for each `status`, 0 for one that is lost.
    /// The instance has handled the request by then.
    #[cfg(any(test, feature = "testing"))]
    pub fn replace_edit_answers(&self, statuses: &[u16]) {
        *lock(&self.inner.api().faults.edit_answers) = statuses.iter().copied().collect();
    }

    /// Tests and feature `testing`: reads of `user`'s device-list history wait, as on an instance that holds the route,
    /// until this is called with `None`.
    #[cfg(any(test, feature = "testing"))]
    pub fn hold_history_of(&self, user: Option<UserId>) {
        let held = user.map(|u| u.0);
        self.inner.api().faults.held_history.send_replace(held);
    }

    /// Tests and feature `testing`: how often `user`'s device-list history was asked for.
    #[cfg(any(test, feature = "testing"))]
    pub fn history_reads(&self, user: UserId) -> u32 {
        let reads = lock(&self.inner.api().faults.history_reads);
        reads.get(&user.0).copied().unwrap_or(0)
    }

    /// Tests and feature `testing`: holds the next read of `community`'s catalog to start, once it has read what it
    /// publishes (the core, the clip store, the favourites) and before it is told whether it lands, until
    /// [`CatalogHold::release`]; [`CatalogHold::landed`] then says whether it did, once any publish it makes is queued.
    /// Later reads pass. A test lets a newer read land first, or writes something the held read has read.
    #[cfg(any(test, feature = "testing"))]
    pub fn hold_next_catalog_read(&self, community: CommunityId) -> CatalogHold {
        let (reached_tx, reached) = oneshot::channel();
        let (release, release_rx) = oneshot::channel();
        let (landed_tx, landed) = oneshot::channel();
        *lock(&self.inner.soundboard().next_hold) = Some((
            community,
            HeldRead {
                reached: reached_tx,
                release: release_rx,
                landed: landed_tx,
            },
        ));
        CatalogHold {
            reached,
            release,
            landed,
        }
    }
}

/// The favourite flags of every published entry, read again from the prefs: a favourite was just written there, of
/// `community`'s sound or (`None`) of any community's. A catalog read that read the prefs before that write does not
/// land over these stars ([`Runtime::favourites_written`]); its community's catalog is read again instead.
fn publish_favourites(inner: &Arc<Inner>, community: Option<CommunityId>) {
    let prefs = inner.prefs().clone();
    let again = inner.soundboard().favourites_written(community, || {
        inner.publish(move |s| {
            for (c, catalog) in s.soundboard.catalogs.iter_mut() {
                for e in catalog.entries.iter_mut() {
                    e.favourite =
                        prefs.get::<String>(&favourite_key(*c, e.asset)).as_deref() == Some("1");
                }
            }
        });
    });
    for c in again {
        let me = inner.clone();
        drop(inner.spawn(async move {
            reconcile_catalog(&me, c).await;
            Ok(())
        }));
    }
}

/// A synced favourite key another device changed was applied here ([`crate::features::sync`]).
pub(crate) fn favourites_changed(inner: &Arc<Inner>) {
    publish_favourites(inner, None);
}

pub(crate) async fn core_call<T: Send + 'static>(
    inner: &Arc<Inner>,
    f: impl FnOnce(&mut dilla_core::client::ClientCore) -> Result<T, dilla_core::client::ClientError>
    + Send
    + 'static,
) -> Result<T, String> {
    match try_core(inner.engine().core(), f).await {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => Err(e.code.to_owned()),
        Err(_) => Err("E_CORE_POISONED".to_owned()),
    }
}

/// The add's four steps (spec § 6, Adding).
async fn add_flow(
    inner: Arc<Inner>,
    community: CommunityId,
    sound: NewSound,
) -> Result<AssetId, AddError> {
    let c = community.0;
    // The assets group first: the add goes into it, and a device that never joined joins now.
    let server = inner.snapshot().listed_server(community);
    let server = server.ok_or(AddError::Other)?;
    if let Err(e) = inner.engine().ensure_assets_group(server).await {
        log::info!("soundboard: the assets group is not held: {}", e.code());
    }
    // A clip that is not canonical never becomes a reference.
    let Ok(pcm) = clip::validate_clip(&sound.clip) else {
        return Err(AddError::Other);
    };
    let NewSound {
        clip,
        name,
        icon,
        duration_ms,
    } = sound;
    let prepared = core_call(&inner, move |core| {
        core.asset_prepare_sound(&c, &clip, &name, &icon, duration_ms, now_ms())
    })
    .await
    .map_err(|code| add_error_of_core(&code))?;
    let (asset, blob, stored) = {
        let v = Value::decode(&prepared).map_err(|_| AddError::Other)?;
        let a = arr(&v, 3).map_err(|_| AddError::Other)?;
        (
            AssetId(bin16(&a[0]).map_err(|_| AddError::Other)?),
            bin32(&a[1]).map_err(|_| AddError::Other)?,
            a[2].as_bytes().ok_or(AddError::Other)?.to_vec(),
        )
    };
    // The unsent add is dropped (its name free again) only when no reference can be left; otherwise it stays, and the
    // outbox's 24 h deadline deletes the reference (`assets_due` action 4).
    let settle = |inner: Arc<Inner>, put_status: Option<u16>, deleted: Option<bool>| async move {
        if failed_add_frees_name(put_status, deleted) {
            let _ = core_call(&inner, move |core| core.asset_discard(&asset.0)).await;
        }
    };
    let api = inner.api().clone();
    if let Err(e) = api.put_asset(&c, &blob, stored).await {
        log::info!(
            "soundboard: add: PUT refused: status {} code {}",
            e.status,
            e.code
        );
        // An answer that never came (or a 5xx) may have left a reference.
        let deleted = if (400..500).contains(&e.status) {
            None
        } else {
            Some(api.delete_asset(&c, &blob).await.is_ok())
        };
        settle(inner.clone(), Some(e.status), deleted).await;
        return Err(add_error_of_api(&e));
    }
    if let Err(e) = api.confirm_asset(&c, &blob).await {
        log::info!(
            "soundboard: add: confirm refused: status {} code {}",
            e.status,
            e.code
        );
        let deleted = api.delete_asset(&c, &blob).await.is_ok();
        settle(inner.clone(), None, Some(deleted)).await;
        return Err(add_error_of_api(&e));
    }
    // The confirmed reference, read back: the core checks its own record against the reference's `created_ts` exactly
    // as every receiver will (final review I2).
    refresh_list(&inner, community).await;
    // The add: a pending commit or proposal holds it a moment.
    let mut tries = 0;
    let upload = loop {
        match core_call(&inner, move |core| core.asset_send_add(&asset.0)).await {
            Ok(raw) => break raw,
            Err(code) if code == "E_CORE_STATE" && tries < 3 => {
                tries += 1;
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            Err(code) => {
                log::info!("soundboard: add: the add was not sealed: {code}");
                // Final review M4: the shown failure is true. The reference goes and, once it is gone, the unsent add
                // with it, so the outbox never sends it later; a DELETE that fails leaves the add for the outbox's
                // own delete of the reference (`assets_due` action 4).
                withdraw_unsent(&inner, community, asset, &blob).await;
                return Err(add_error_of_core(&code));
            }
        }
    };
    // The uploader holds the clip already: it never downloads its own sound.
    let _ = inner.soundboard().clips.put(community, asset, pcm);
    let upload = Value::decode(&upload)
        .ok()
        .and_then(|v| upload_of(&v).ok())
        .ok_or(AddError::Other)?;
    let sent = now_ms();
    let answer = inner.engine().post_uploads(vec![upload]).await.pop();
    match answer {
        Some(Ok(resp)) => {
            observe_upload(&inner, sent, &resp);
            match core_call(&inner, move |core| core.asset_send_confirm(&asset.0, &resp)).await {
                Ok(editors) => awaited(&inner, community, &editors),
                Err(code) => {
                    log::info!("soundboard: add: the add's confirm failed: {code}");
                    // Final review I2: every other member refuses this record, so the uploader does not keep it either.
                    if code == "E_ASSET_CLOCK" {
                        let _ = inner.soundboard().clips.delete(asset);
                        withdraw_unsent(&inner, community, asset, &blob).await;
                        return Err(AddError::Clock);
                    }
                }
            }
        }
        Some(Err(e)) => {
            log::info!(
                "soundboard: add: the add was refused: status {} code {}",
                e.status,
                e.code
            );
            reconcile_catalog(&inner, community).await;
            return Err(add_error_of_api(&e));
        }
        None => return Err(AddError::Other),
    }
    reconcile_catalog(&inner, community).await;
    Ok(asset)
}

/// An add that is not going out after its reference was confirmed: the reference is deleted and, once that answered
/// `Ok`, the unsent add too (its name free again). A DELETE that fails leaves the add, so the outbox deletes the
/// reference later (`assets_due` action 4).
async fn withdraw_unsent(
    inner: &Arc<Inner>,
    community: CommunityId,
    asset: AssetId,
    blob: &[u8; 32],
) {
    let c = community.0;
    let deleted = inner.api().delete_asset(&c, blob).await.is_ok();
    if failed_add_frees_name(None, Some(deleted)) {
        let _ = core_call(inner, move |core| core.asset_discard(&asset.0)).await;
    }
    reconcile_catalog(inner, community).await;
}

/// The remove's three steps (spec § 3, Removing a sound).
async fn remove_flow(
    inner: Arc<Inner>,
    community: CommunityId,
    asset: AssetId,
) -> Result<(), RemoveError> {
    let c = community.0;
    let raw = core_call(&inner, move |core| core.assets_catalog(&c))
        .await
        .map_err(|_| RemoveError::Other)?;
    let Some((_, _, blob, _)) = sealing_of(&raw, asset) else {
        // Not held here: nothing to delete; the list read drops what is gone.
        refresh_list(&inner, community).await;
        return Ok(());
    };
    if let Err(e) = inner.api().delete_asset(&c, &blob).await {
        log::info!(
            "soundboard: remove: DELETE refused: status {} code {}",
            e.status,
            e.code
        );
        return Err(match e.status {
            403 => RemoveError::Forbidden,
            _ => RemoveError::Other,
        });
    }
    // The hint: a lost one changes nothing (op 54 and the list are the authority).
    match core_call(&inner, move |core| {
        core.asset_send_remove(&c, &asset.0, dilla_core::assets::ASSET_KIND_SOUND)
    })
    .await
    {
        Ok(raw) => {
            if let Some(upload) = Value::decode(&raw).ok().and_then(|v| upload_of(&v).ok()) {
                let sent = now_ms();
                if let Some(Ok(resp)) = inner.engine().post_uploads(vec![upload]).await.pop() {
                    observe_upload(&inner, sent, &resp);
                }
            }
        }
        Err(code) => log::info!("soundboard: remove: the hint was not sealed: {code}"),
    }
    // Stopped here at once, own copy included (the tile menu's "stop it at once").
    if lock(&inner.soundboard().st)
        .own
        .is_some_and(|o| o.asset == asset)
    {
        let _ = stop_flow(inner.clone()).await;
    }
    let me = inner.snapshot().account.user_id;
    inner.soundboard().removed_here(community, asset, me);
    dropped_here(&inner, community, &[asset], true).await;
    refresh_list(&inner, community).await;
    Ok(())
}

/// How long one read of the lists may take while an edit waits for it: as long as a dialog's request may stay unsent.
const EDIT_READ_MAX: Duration = crate::sync::requests::UNSENT_DEADLINE;

/// The edit's four steps: the lists read, the edit sealed on the newest version, `PUT`, and the lists read again.
async fn edit_flow(
    inner: &Arc<Inner>,
    community: CommunityId,
    asset: AssetId,
    base_rev: u64,
    name: &str,
    icon: String,
) -> Result<(), EditError> {
    let c = community.0;
    let name = normalise_name(name).ok_or(EditError::Other)?;
    if inner.snapshot().connection.status != crate::state::ConnectionStatus::Online {
        return Err(EditError::Offline);
    }
    let me = inner.snapshot().account.user_id;
    // What the sound shows is what this edit gives it, by this account: it is saved, whichever request did it.
    let own =
        |row: &CatalogRow| me.is_some() && row.editor == me && row.name == name && row.icon == icon;
    // Read again first: the instance cannot see a name, so one taken a moment ago is found here or nowhere.
    let before = listed_now(inner, community, asset).await?;
    if before.edit_rev != base_rev {
        return if own(&before) {
            Ok(())
        } else {
            Err(EditError::Changed { by: before.editor })
        };
    }
    let (n, i) = (name.clone(), icon.clone());
    let prepared = core_call(inner, move |core| {
        core.asset_prepare_edit(&c, &asset.0, base_rev, &n, &i)
    })
    .await
    .map_err(|code| match code.as_str() {
        "E_ASSET_NAME_TAKEN" => EditError::NameTaken,
        "E_CORE_NOT_FOUND" => EditError::Removed {
            by: inner.soundboard().gone(community, asset).flatten(),
        },
        _ => EditError::Other,
    })?;
    let sealed = Value::decode(&prepared)
        .ok()
        .and_then(|v| arr(&v, 2).ok().map(|a| a[1].clone()))
        .ok_or(EditError::Other)?;
    let body = Value::Array(vec![Value::Uint(base_rev), sealed]).encode();
    let put = inner.api().put_asset_edit(&c, &before.blob, body).await;
    let put = put.map_err(|e| {
        log::info!(
            "soundboard: edit: PUT refused: status {} code {}",
            e.status,
            e.code
        );
        e.status
    });
    // The lists say what became of it, whatever the answer was: that can be the answer to a second try, the first one's
    // being lost.
    let after = listed_now(inner, community, asset).await;
    let saved = after.as_ref().is_ok_and(own);
    match put_outcome(base_rev, put, after, saved) {
        // The instance has one code for both.
        Err(EditError::Forbidden) if put == Err(403) && under_timeout(inner, community).await => {
            Err(EditError::TimedOut)
        }
        outcome => outcome,
    }
}

/// What became of an edit made on `base_rev`: `put` is the answer of its `PUT` (the number the instance gave it, or the
/// status), `after` the sound in the lists read since, and `own` whether that shows this edit's words by this account,
/// judged here as every member judges it.
fn put_outcome(
    base_rev: u64,
    put: Result<u64, u16>,
    after: Result<CatalogRow, EditError>,
    own: bool,
) -> Result<(), EditError> {
    let newer = after.as_ref().is_ok_and(|row| row.edit_rev > base_rev);
    if own && newer {
        return Ok(());
    }
    match put {
        Err(403) => return Err(EditError::Forbidden),
        // Refused for what was sent, or for how often.
        Err(400 | 413 | 415 | 426 | 429) => return Err(EditError::Other),
        // A 409 is somebody else's edit; a 404 that the sound is gone, the server left or the instance too old; no
        // answer says nothing, and a 200 not that anybody takes the edit.
        _ => {}
    }
    let after = after.map_err(|e| match e {
        // "Nothing was changed" is not known once the edit went out.
        EditError::Offline => EditError::Other,
        e => e,
    })?;
    let untaken = put == Ok(after.edit_rev) && after.editor.is_none();
    Err(if newer && !untaken {
        EditError::Changed { by: after.editor }
    } else {
        EditError::Other
    })
}

/// Whether the instance has this account under a timeout in `community`.
async fn under_timeout(inner: &Arc<Inner>, community: CommunityId) -> bool {
    let moderation = crate::features::moderation::Moderation::of(inner);
    matches!(moderation.own_timeout(community).await, Ok(Some(_)))
}

/// Reads the sounds' two lists, publishes the catalog and answers `asset` as it is listed now, or why an edit of it
/// cannot go on.
async fn listed_now(
    inner: &Arc<Inner>,
    community: CommunityId,
    asset: AssetId,
) -> Result<CatalogRow, EditError> {
    // No answer, or none in time: the connection says whether that is this device's.
    let unanswered = || match inner.snapshot().connection.status {
        crate::state::ConnectionStatus::Online => EditError::Other,
        _ => EditError::Offline,
    };
    let refused = |e: ApiError| match (e.status, e.code.as_str()) {
        (0, "E_NETWORK") => unanswered(),
        // An instance without the edit routes, not one that knows no such community.
        (404, "E_HTTP") => EditError::Other,
        (403 | 404, _) => EditError::Forbidden,
        _ => EditError::Other,
    };
    // Only the wait ends after EDIT_READ_MAX. The read goes on: cut off once the core has dropped a sound, it would leave
    // that sound's clip and star.
    let me = inner.clone();
    let read = inner.spawn(async move { Ok(read_sounds(&me, community).await) });
    let Ok(Ok(Ok(read))) = tokio::time::timeout(EDIT_READ_MAX, read).await else {
        return Err(unanswered());
    };
    // One that does not land is behind a newer read, or a star or a clip written beside it: read once more.
    for _ in 0..LIST_TRIES {
        if reconcile_catalog(inner, community).await {
            break;
        }
    }
    let read = read.map_err(refused)?;
    read.edits.map_err(refused)?;
    let c = community.0;
    let raw = core_call(inner, move |core| core.assets_catalog(&c))
        .await
        .map_err(|_| EditError::Other)?;
    let rows = catalog_rows(&raw).map_err(|_| EditError::Other)?;
    if let Some(row) = rows.into_iter().find(|r| r.asset == asset) {
        return Ok(row);
    }
    Err(match inner.soundboard().gone(community, asset) {
        Some(by) => EditError::Removed { by },
        None if !read.listed.contains(&asset) => EditError::Removed { by: None },
        // Its reference is there and its record is not.
        None => EditError::Other,
    })
}

/// The call this device is in, as a play needs it: its group and community.
fn own_call(inner: &Arc<Inner>) -> Option<([u8; 16], CommunityId)> {
    let s = inner.snapshot();
    let call = &s.voice.call;
    if call.phase != crate::calls::CallPhase::In {
        return None;
    }
    Some((call.group_id?, call.community?))
}

pub(crate) fn observe_upload(inner: &Arc<Inner>, sent_local_ms: u64, resp: &[u8]) {
    let recv = Value::decode(resp)
        .ok()
        .and_then(|v| at_least(&v, 3).ok().and_then(|a| a[2].as_uint()));
    if let Some(recv_ts) = recv {
        lock(&inner.soundboard().clock).observe(sent_local_ms, recv_ts);
    }
}

fn set_notice(inner: &Arc<Inner>, notice: PlayNotice) {
    inner.publish(move |s| s.soundboard.notice = Some((notice, Instant::now())));
}

fn duration_of(inner: &Arc<Inner>, community: CommunityId, asset: AssetId) -> Duration {
    inner
        .snapshot()
        .soundboard
        .catalogs
        .get(&community)
        .and_then(|c| c.entries.iter().find(|e| e.asset == asset))
        .map_or(DEFAULT_PLAY, |e| {
            Duration::from_millis(u64::from(e.duration_ms))
        })
}

async fn play_flow(inner: Arc<Inner>, asset: AssetId) -> Result<PlayId, PlayRefused> {
    let Some((group, community)) = own_call(&inner) else {
        return Err(PlayRefused::NotInCall);
    };
    let play_id = PlayId(random16());
    // A press just after somebody joined the call can outrun this device's take of the join: the call's gate still
    // holds the joiner's leaf pending until their device list is read (`E_DEVICE_LIST_STALE`), or the play is sealed
    // for the epoch before the join's commit (`422`, rule `"epoch"`). The voice loop waits for both before it keys the
    // joiner; a press waits for neither, so on each refusal it reads the group's leaves again (or the group to its end)
    // once and builds the play again. Nothing was posted or stored for a refused build.
    let (mut trust_again, mut epoch_again) = (true, true);
    let (sent, answer) = loop {
        let sent = now_ms();
        let built = core_call(&inner, move |core| {
            core.call_play_send(&group, 0, &play_id.0, Some(&asset.0), sent)
        })
        .await;
        let raw = match built {
            Ok(raw) => raw,
            Err(code) if trust_again && play_gate_pending(&code) => {
                trust_again = false;
                let _ = tokio::time::timeout(
                    crate::calls::session::WAIT_LIST,
                    inner.engine().refresh_group_trust(group),
                )
                .await;
                continue;
            }
            Err(code) => return Err(play_refused_of_core(&code)),
        };
        let upload: Upload = Value::decode(&raw)
            .ok()
            .and_then(|v| upload_of(&v).ok())
            .ok_or(PlayRefused::Core("E_CORE_OTHER"))?;
        match inner.engine().post_uploads(vec![upload]).await.pop() {
            Some(Err(e)) if epoch_again && play_epoch_refused(&e) => {
                epoch_again = false;
                if !inner.engine().catch_up(group).await {
                    break (sent, Some(Err(e)));
                }
            }
            answer => break (sent, answer),
        }
    };
    match answer {
        Some(Ok(resp)) => {
            observe_upload(&inner, sent, &resp);
            let own_user = inner.snapshot().account.user_id;
            {
                let mut st = lock(&inner.soundboard().st);
                st.own = Some(OwnPlay {
                    play_id,
                    asset,
                    group,
                });
                if let Some(u) = own_user {
                    st.playing.insert(u, (play_id, asset));
                }
            }
            let duration = duration_of(&inner, community, asset);
            inner.publish(move |s| {
                if let Some(u) = own_user {
                    s.soundboard.playing.insert(
                        u,
                        Playing {
                            play_id,
                            asset,
                            started: Instant::now(),
                            duration,
                        },
                    );
                }
            });
            inner.soundboard().emit(SoundEvent::Own { asset, play_id });
            Ok(play_id)
        }
        Some(Err(e)) => {
            let refused = play_refused_of_api(&e);
            set_notice(
                &inner,
                match refused {
                    PlayRefused::Cooldown { .. } => PlayNotice::Cooldown,
                    _ => PlayNotice::Forbidden,
                },
            );
            Err(refused)
        }
        None => Err(PlayRefused::Refused {
            status: 0,
            code: "E_OTHER",
        }),
    }
}

async fn stop_flow(inner: Arc<Inner>) -> Result<(), PlayRefused> {
    let own_user = inner.snapshot().account.user_id;
    let own = {
        let mut st = lock(&inner.soundboard().st);
        let own = st.own.take();
        if own.is_some()
            && let Some(u) = own_user
        {
            st.playing.remove(&u);
        }
        own
    };
    let Some(own) = own else {
        return Ok(());
    };
    // At once here; the stop then goes to the call.
    inner.soundboard().emit(SoundEvent::OwnStop);
    inner.publish(move |s| {
        if let Some(u) = own_user {
            s.soundboard.playing.remove(&u);
        }
    });
    let sent = now_ms();
    let raw = core_call(&inner, move |core| {
        core.call_play_send(&own.group, 1, &own.play_id.0, None, sent)
    })
    .await
    .map_err(|_| PlayRefused::NotInCall)?;
    let upload: Upload = Value::decode(&raw)
        .ok()
        .and_then(|v| upload_of(&v).ok())
        .ok_or(PlayRefused::Core("E_CORE_OTHER"))?;
    match inner.engine().post_uploads(vec![upload]).await.pop() {
        Some(Ok(resp)) => {
            observe_upload(&inner, sent, &resp);
            Ok(())
        }
        Some(Err(e)) => Err(play_refused_of_api(&e)),
        None => Err(PlayRefused::Refused {
            status: 0,
            code: "E_OTHER",
        }),
    }
}

// ---- the lifecycle -------------------------------------------------------------------------------------------------

/// A new connection: every community is reconciled again.
pub(crate) fn on_ready(inner: &Arc<Inner>) {
    let mut st = lock(&inner.soundboard().st);
    st.reconciled.clear();
    st.join_retry.clear();
}

/// Op 54 for `community` (or a Welcome this device did not expect): it is reconciled again at the next tick.
pub(crate) fn on_community_changed(inner: &Arc<Inner>, community: Option<CommunityId>) {
    {
        let mut st = lock(&inner.soundboard().st);
        match community {
            Some(c) => {
                st.reconciled.remove(&c);
                st.join_retry.remove(&c);
            }
            None => {
                st.reconciled.clear();
                st.join_retry.clear();
            }
        }
    }
    // Wire 9: an owner's picture may have changed (the instance sends op 54 after each avatar confirm and delete); the
    // icon list is read again by the reconcile.
    if let Some(c) = community {
        crate::features::avatars::runtime::on_community_changed(inner, c);
    }
}

/// The assets group's lifecycle, the reference list and the catalog of `community` (spec § 3, Reconciliation).
pub(crate) async fn reconcile(inner: &Arc<Inner>, server: ListedServer) {
    let community = server.id();
    let c = community.0;
    let was_active = {
        let groups = inner.engine().groups().await;
        groups
            .iter()
            .any(|g| g.kind == 4 && g.target_id == c && g.state == 2)
    };
    match inner.engine().ensure_assets_group(server).await {
        Ok(_) => {
            let mut st = lock(&inner.soundboard().st);
            st.join_retry.remove(&community);
            st.active.insert(community);
            if !was_active {
                st.joined_at.insert(community, Instant::now());
            }
        }
        Err(e) => {
            log::info!("soundboard: the assets group was not joined: {}", e.code());
            let status = e.api().map_or(0, |a| a.status);
            let wait = {
                let mut st = lock(&inner.soundboard().st);
                st.active.remove(&community);
                let wait = next_join_retry(st.join_retry.get(&community).copied());
                st.join_retry.insert(community, wait);
                wait
            };
            // A final refusal waits for the next ready or op 54; any other is tried again, backing off.
            if join_error_terminal(status) {
                let _ = refresh_list(inner, community).await;
                return;
            }
            let weak = Arc::downgrade(inner);
            drop(inner.spawn(async move {
                tokio::time::sleep(wait).await;
                if let Some(inner) = weak.upgrade() {
                    lock(&inner.soundboard().st).reconciled.remove(&community);
                }
                Ok(())
            }));
        }
    }
    // After the tries the community stays in `reconciled`: the tick re-runs every community missing from it, so
    // removing it here would read the lists again at every tick. The next ready or op 54 is the recovery.
    let weak = Arc::downgrade(inner);
    let _ = read_until_complete(
        || async {
            match weak.upgrade() {
                Some(inner) => refresh_list(&inner, community).await,
                None => Read::Done,
            }
        },
        tokio::time::sleep,
    )
    .await;
}

/// The reference lists read again (`asset_refs_ingest`: the icon's, kind 1, the custom emoji's, kind 3, then the
/// sounds', kind 0; the core judges a joiner complete only once it has read all three), then the sounds' edits, the
/// entries dropped, the catalog. The histories they need are fetched beside this ([`want_histories`]).
pub(crate) async fn refresh_list(inner: &Arc<Inner>, community: CommunityId) -> Read {
    let c = community.0;
    let mut steps: Vec<ListStep> = Vec::with_capacity(4);
    match inner.api().list_icons(&c).await {
        Ok(icons) => {
            let report = core_call(inner, move |core| {
                core.asset_refs_ingest(&c, dilla_core::assets::ASSET_KIND_ICON, &icons, now_ms())
            })
            .await;
            match report.as_deref().ok().and_then(report_of) {
                Some((_, users)) => awaited(inner, community, &users),
                None => {
                    steps.push(Err(None));
                    log::warn!("soundboard: the icon list was not ingested");
                }
            }
        }
        Err(e) => {
            steps.push(Err(Some(e.status)));
            log::warn!(
                "soundboard: the icon list was not read: status {} code {}",
                e.status,
                e.code
            );
        }
    }
    match inner.api().list_emoji(&c).await {
        Ok(emoji) => {
            let report = core_call(inner, move |core| {
                core.asset_refs_ingest(&c, dilla_core::assets::ASSET_KIND_EMOJI, &emoji, now_ms())
            })
            .await;
            match report.as_deref().ok().and_then(report_of) {
                Some((_, users)) => awaited(inner, community, &users),
                None => {
                    steps.push(Err(None));
                    log::warn!("soundboard: the emoji list was not ingested");
                }
            }
        }
        Err(e) => {
            steps.push(Err(Some(e.status)));
            log::warn!(
                "soundboard: the emoji list was not read: status {} code {}",
                e.status,
                e.code
            );
        }
    }
    match read_sounds(inner, community).await {
        Ok(SoundsRead { edits: Ok(()), .. }) => {}
        // An edit list that cannot be read holds up nothing: the names stay as they are. It is tried again with the
        // others only if another try may read it.
        Ok(SoundsRead { edits: Err(e), .. }) => {
            if matches!(e.status, 429 | 500..) || e.code == "E_NETWORK" {
                steps.push(Err(Some(e.status)));
            }
        }
        Err(e) => steps.push(Err(Some(e.status))),
    }
    reconcile_catalog(inner, community).await;
    read_outcome(&steps)
}

/// What one read of the sounds' two lists came to.
struct SoundsRead {
    /// The sounds the reference list names.
    listed: HashSet<AssetId>,
    /// Whether the edit list was read too.
    edits: Result<(), ApiError>,
}

/// The sounds' reference list and then, once it is in, the list of their edits. The histories they need are
/// fetched beside this ([`want_histories`]), and the catalog is not published. Reads run beside each other; an answer asked for earlier never goes in over a later one.
async fn read_sounds(inner: &Arc<Inner>, community: CommunityId) -> Result<SoundsRead, ApiError> {
    let c = community.0;
    let rt = inner.soundboard();
    let seq = rt.list_asked(community, SoundList::References);
    let list = inner.api().list_assets(&c).await.inspect_err(|e| {
        log::warn!(
            "soundboard: the reference list was not read: status {} code {}",
            e.status,
            e.code
        );
    })?;
    let listed: HashSet<AssetId> = Rows::of(&list)
        .map(|rows| {
            rows.iter()
                .filter_map(|v| v.as_array()?.first().and_then(|b| bin32(b).ok()))
                .map(|blob| AssetId(dilla_core::assets::derive_asset_id(&c, &blob)))
                .collect()
        })
        .unwrap_or_default();
    let live = listed.len() as u32;
    let (me, names) = (rt.clone(), listed.clone());
    let report = core_call(inner, move |core| {
        me.list_in(community, SoundList::References, seq, || {
            let kind = dilla_core::assets::ASSET_KIND_SOUND;
            let report = report_of(&core.asset_refs_ingest(&c, kind, &list, now_ms())?);
            if let Some((dropped, _)) = &report {
                me.sounds_listed(community, &names, dropped);
            }
            Ok::<_, dilla_core::client::ClientError>(report)
        })
    })
    .await;
    match report {
        Ok(None) => {}
        Ok(Some(Some((dropped, users)))) => {
            lock(&rt.st).live_refs.insert(community, live);
            if !dropped.is_empty() {
                dropped_here(inner, community, &dropped, false).await;
            }
            awaited(inner, community, &users);
        }
        _ => {
            log::warn!("soundboard: the reference list was not ingested");
            return Err(not_ingested());
        }
    }
    let edits = read_edits(inner, community).await;
    Ok(SoundsRead { listed, edits })
}

/// The list of the sounds' edits. A list that is not read or not whole changes nothing.
async fn read_edits(inner: &Arc<Inner>, community: CommunityId) -> Result<(), ApiError> {
    let c = community.0;
    let rt = inner.soundboard();
    let seq = rt.list_asked(community, SoundList::Edits);
    let list = match inner.api().list_asset_edits(&c).await {
        Ok(l) => l,
        Err(e) if e.is(404, "E_HTTP") => {
            rt.edits_known(false);
            return Err(e);
        }
        Err(e) => {
            log::warn!(
                "soundboard: the edit list was not read: status {} code {}",
                e.status,
                e.code
            );
            return Err(e);
        }
    };
    rt.edits_known(true);
    let me = rt.clone();
    let report = core_call(inner, move |core| {
        me.list_in(community, SoundList::Edits, seq, || {
            core.asset_edits_ingest(&c, &list, now_ms())
        })
    })
    .await;
    match report {
        Ok(None) => Ok(()),
        // `[changed, needs_history_users]`.
        Ok(Some(raw)) => {
            let users = Value::decode(&raw)
                .ok()
                .and_then(|v| ids_of(arr(&v, 2).ok()?.get(1)?));
            awaited(inner, community, &users.unwrap_or_default());
            Ok(())
        }
        Err(code) => {
            log::warn!("soundboard: the edit list was not ingested: {code}");
            Err(not_ingested())
        }
    }
}

/// A list that was read and that the core did not take.
fn not_ingested() -> ApiError {
    ApiError::local(0, "E_DECODE", "")
}

/// The wait between two histories: a history is two requests or more, of a budget the messages and the groups use too
/// (10 a second once it is used up).
const HISTORY_GAP: Duration = Duration::from_millis(300);
/// How long one history may take before the next one is fetched.
const HISTORY_MAX: Duration = Duration::from_secs(30);

/// The core said that records or edits of `community` wait for the histories of `users`.
fn awaited(inner: &Arc<Inner>, community: CommunityId, users: &[[u8; 16]]) {
    if !users.is_empty() {
        want_histories(inner, community);
    }
}

/// Fetches, beside whatever the caller does, the device-list histories that records and edits of `community` wait for:
/// of the uploaders and editors whose keys the core cannot judge yet. Nothing waits for this; what it settles is
/// published when it is.
fn want_histories(inner: &Arc<Inner>, community: CommunityId) {
    if !lock(&inner.soundboard().histories).want(community) {
        return;
    }
    let me = inner.clone();
    drop(inner.spawn(async move {
        loop {
            let next = lock(&me.soundboard().histories).next();
            let Some(community) = next else {
                return Ok(());
            };
            fetch_histories(&me, community).await;
        }
    }));
}

/// A trust pass took somebody's device list: it may settle what waits here, and a history fetched in vain before may be
/// a good one now.
pub(crate) fn on_lists_changed(inner: &Arc<Inner>) {
    let communities: Vec<CommunityId> = {
        let st = lock(&inner.soundboard().st);
        st.reconciled.union(&st.reconciling).copied().collect()
    };
    for community in communities {
        want_histories(inner, community);
    }
}

/// The histories `community` waits for, from version 1, one after the other and each user's once. The core is asked anew
/// after each: a record accepted by one may bring an edit whose editor is awaited next.
async fn fetch_histories(inner: &Arc<Inner>, community: CommunityId) {
    let c = community.0;
    let rt = inner.soundboard();
    let mut tried = HashSet::new();
    let mut unknown = Vec::new();
    loop {
        let due = core_call(inner, move |core| core.asset_histories_due(&c)).await;
        let Some((changed, due)) = due.ok().and_then(|raw| histories_due(&raw)) else {
            log::warn!("soundboard: the awaited histories were not read");
            return;
        };
        if changed {
            reconcile_catalog(inner, community).await;
        }
        let next = lock(&rt.histories).pick(&due, &tried);
        let Some((user, held)) = next else {
            if unknown.is_empty() {
                return;
            }
            // The trust pass reads the groups' unjudged leaves once; then each of them is offered again.
            inner.engine().refresh_trust().await;
            for (user, held, history) in std::mem::take(&mut unknown) {
                if let Err(code) = offer_history(inner, community, user, history).await {
                    history_refused(inner, user, held, &code);
                }
            }
            continue;
        };
        if !tried.is_empty() {
            tokio::time::sleep(HISTORY_GAP).await;
        }
        tried.insert(user);
        let read = crate::sync::trust::read_history(inner.api(), &user, 1);
        let history = match tokio::time::timeout(HISTORY_MAX, read).await {
            Ok(Ok((_, history))) => history,
            // The instance has none that holds together.
            Ok(Err(e @ ReadFailure::Stale)) => {
                history_refused(inner, user, held, e.code());
                continue;
            }
            // Not its last word: asked for again when a list is read next.
            Ok(Err(e)) => {
                log::info!(
                    "soundboard: a device-list history was not read: {}",
                    e.code()
                );
                continue;
            }
            Err(_) => {
                log::info!("soundboard: a device-list history was not read: E_TIMEOUT");
                continue;
            }
        };
        match offer_history(inner, community, user, history.clone()).await {
            Ok(()) => {}
            Err(code) if code == "E_DEVICE_LIST_STALE" => unknown.push((user, held, history)),
            Err(code) => history_refused(inner, user, held, &code),
        }
    }
}

/// `asset_histories_due`'s answer: whether the catalog changed, and who is awaited.
fn histories_due(raw: &[u8]) -> Option<(bool, Vec<Awaited>)> {
    let v = Value::decode(raw).ok()?;
    let a = arr(&v, 2).ok()?;
    let due = a[1].as_array()?.iter().map(|row| {
        let row = arr(row, 2).ok()?;
        let held = match &row[1] {
            Value::Null => None,
            v => Some(uint(v).ok()?),
        };
        Some((bin16(&row[0]).ok()?, held))
    });
    Some((uint(&a[0]).ok()? == 1, due.collect::<Option<_>>()?))
}

/// Offers `user`'s history to the core and publishes what it settled, or answers why the core refused it.
async fn offer_history(
    inner: &Arc<Inner>,
    community: CommunityId,
    user: [u8; 16],
    history: Vec<u8>,
) -> Result<(), String> {
    let c = community.0;
    core_call(inner, move |core| {
        core.asset_history_ingest(&c, &user, &history)
    })
    .await?;
    reconcile_catalog(inner, community).await;
    Ok(())
}

/// `user`'s history was of no use with version `held` of their list ([`Histories::refused`]).
fn history_refused(inner: &Arc<Inner>, user: [u8; 16], held: Option<u64>, code: &str) {
    log::info!("soundboard: a device-list history was refused: {code}");
    lock(&inner.soundboard().histories).refused(user, held, code);
}

/// Entries dropped from `community`'s catalog here: clips deleted, favourites tombstoned; playing copies stop only when
/// this device removed them (`stop_here`), else they play out.
async fn dropped_here(
    inner: &Arc<Inner>,
    community: CommunityId,
    assets: &[AssetId],
    stop_here: bool,
) {
    let rt = inner.soundboard();
    let events = rt.drop_entries(community, assets, stop_here);
    for e in &events {
        rt.emit(*e);
    }
    if stop_here {
        let gone: HashSet<AssetId> = assets.iter().copied().collect();
        inner.publish(move |s| s.soundboard.playing.retain(|_, p| !gone.contains(&p.asset)));
    }
    for a in assets {
        tombstone(inner, &favourite_key(community, *a));
    }
}

/// Writes the favourite `key`'s tombstone when this device holds it starred.
fn tombstone(inner: &Arc<Inner>, key: &str) {
    if inner.prefs().get::<String>(key).is_none() {
        return;
    }
    let prefs = inner.prefs().clone();
    let k = key.to_owned();
    if crate::features::sync::write_recorded(inner, key, move || prefs.remove(&k)).is_err() {
        log::warn!("soundboard: a favourite was not cleared: E_PREFS");
    }
}

/// The catalog of `community` published again from the core, with what the clip store holds; a change resets the
/// repeat-request backoff; the prefetcher looks again. Several of these run beside each other, beside the downloads
/// and beside a star being pressed: one that ends after a newer one has landed, or after the clip store or a favourite
/// was written, publishes nothing and starts nothing ([`Runtime::end_read`]): a newer read has landed, or the writer
/// reads the catalog again ([`downloaded`], [`publish_favourites`]), or the community was forgotten. Answers whether it
/// published.
pub(crate) async fn reconcile_catalog(inner: &Arc<Inner>, community: CommunityId) -> bool {
    let c = community.0;
    let rt = inner.soundboard();
    // Numbered before it reads the core: what it publishes is as old as its start.
    let read = rt.start_read(community);
    let raw = match core_call(inner, move |core| core.assets_catalog(&c)).await {
        Ok(r) => r,
        Err(code) => {
            log::info!("soundboard: the catalog was not read: {code}");
            return false;
        }
    };
    let Ok(rows) = catalog_rows(&raw) else {
        log::info!("soundboard: the catalog did not decode");
        return false;
    };
    let complete: bool = try_core(inner.engine().core(), move |core| core.assets_complete(&c))
        .await
        .unwrap_or_default();
    let (cached, bad) = rt.clips.status(community);
    let prefs = inner.prefs().clone();
    let entries = entries_of(&rows, &cached, &bad, |a| {
        prefs.get::<String>(&favourite_key(community, a)).as_deref() == Some("1")
    });
    let landed = wait_hold(read.hold).await;
    let lands = rt.end_read(community, read.seq, |st| {
        st.plan_rows.insert(
            community,
            rows.iter().map(|r| (r.asset, r.blob, r.size)).collect(),
        );
        let live_refs = st.live_refs.get(&community).copied().unwrap_or(0);
        let sig = (rows.iter().map(|r| r.asset).collect::<Vec<_>>(), live_refs);
        if st.signature.get(&community) != Some(&sig) {
            st.signature.insert(community, sig);
            st.requests.entry(community).or_default().reset();
        }
        let editable = st.edits == Some(true);
        // These rows can be older than what is known to be gone; a sound is not shown as both.
        let mut removed = rt.removers(community);
        removed.retain(|a, _| !rows.iter().any(|r| r.asset == *a));
        inner.publish(move |s| {
            s.soundboard.catalogs.insert(
                community,
                Catalog {
                    entries,
                    complete,
                    live_refs,
                    editable,
                    removed,
                },
            );
        });
    });
    tell_landed(landed, lands);
    if !lands {
        return false;
    }
    prefetch(inner);
    // Wire 9: the same catalog holds the server icon.
    crate::features::avatars::runtime::icon_changed(inner, community);
    // Wire 10: and the custom emoji (read after the kind-3 list was ingested).
    crate::features::emoji::runtime::catalog_changed(inner, community);
    true
}

/// An assets group's apply changed `assets.community`'s catalog.
pub(crate) fn on_assets_applied(inner: &Arc<Inner>, assets: AssetsApply) {
    let me = inner.clone();
    drop(inner.spawn(async move {
        let community = CommunityId(assets.community);
        if assets.hint_remove {
            refresh_list(&me, community).await;
            if me.soundboard().hinted(community, &assets.removes) {
                reconcile_catalog(&me, community).await;
            }
        } else {
            if !assets.needs_history.is_empty() {
                want_histories(&me, community);
            }
            reconcile_catalog(&me, community).await;
        }
        Ok(())
    }));
}

/// A call group's apply accepted a play or a stop of `group` from `source`.
pub(crate) fn on_play(inner: &Arc<Inner>, group: [u8; 16], row: PlayRow, source: Source) {
    let s = inner.snapshot();
    let call = &s.voice.call;
    let live = source == Source::Frame
        && call.phase == crate::calls::CallPhase::In
        && call.group_id == Some(group)
        && call.community == Some(CommunityId(row.community));
    let community = CommunityId(row.community);
    let entry = row.asset.and_then(|a| {
        s.soundboard
            .catalogs
            .get(&community)
            .and_then(|c| c.entries.iter().find(|e| e.asset == AssetId(a)))
            .cloned()
    });
    let rt = inner.soundboard();
    let now_local = now_ms();
    let instance_now_ms = {
        let clock = lock(&rt.clock);
        if clock.known() {
            clock.instance_now_ms(now_local)
        } else {
            // No own upload yet: the instance clock the HTTP answers carried.
            inner.api().server_now_s().saturating_mul(1_000)
        }
    };
    let ctx = PlayContext {
        live,
        moderated: crate::features::voice_moderation::moderated(
            &s,
            community,
            UserId(row.sender_user),
        ),
        now: Instant::now(),
        instance_now_ms,
        in_catalog: entry.as_ref().is_some_and(|e| !e.bad),
    };
    let Some(event) = rt.receive_play(&row, ctx) else {
        return;
    };
    rt.emit(event);
    match event {
        SoundEvent::Play {
            user,
            asset,
            play_id,
            ..
        } => {
            let duration = entry.map_or(DEFAULT_PLAY, |e| {
                Duration::from_millis(u64::from(e.duration_ms))
            });
            inner.publish(move |s| {
                s.soundboard.playing.insert(
                    user,
                    Playing {
                        play_id,
                        asset,
                        started: Instant::now(),
                        duration,
                    },
                );
            });
        }
        SoundEvent::Stop { user, play_id } => {
            inner.publish(move |s| {
                if s.soundboard
                    .playing
                    .get(&user)
                    .is_some_and(|p| p.play_id == play_id)
                {
                    s.soundboard.playing.remove(&user);
                }
            });
        }
        _ => {}
    }
}

/// A moderation list read for `community` (`old` → `new`): a user it newly mutes or deafens stops playing at once.
pub(crate) fn on_moderation(
    inner: &Arc<Inner>,
    community: CommunityId,
    old: Option<&BTreeMap<UserId, u8>>,
    new: &BTreeMap<UserId, u8>,
) {
    if inner.snapshot().voice.call.community != Some(community) {
        return;
    }
    let rt = inner.soundboard();
    let stopped = {
        let mut st = lock(&rt.st);
        let users: Vec<UserId> = st.playing.keys().copied().collect();
        let stopped = newly_moderated(old, new, users.into_iter());
        for u in &stopped {
            st.playing.remove(u);
        }
        // This device's own user: its sound is stopped, so a later stop() sends nothing.
        let own_user = inner.snapshot().account.user_id;
        if own_user.is_some_and(|u| stopped.contains(&u)) {
            st.own = None;
        }
        stopped
    };
    if stopped.is_empty() {
        return;
    }
    for u in &stopped {
        rt.emit(SoundEvent::StopUser(*u));
    }
    inner.publish(move |s| {
        for u in &stopped {
            s.soundboard.playing.remove(u);
        }
    });
}

/// The prefetcher: starts downloads of what the plan names, at most [`MAX_DOWNLOADS`] in flight.
pub(crate) fn prefetch(inner: &Arc<Inner>) {
    let rt = inner.soundboard();
    let plan = rt.plan(Instant::now());
    let fetcher = lock(&rt.fetcher)
        .clone()
        .unwrap_or_else(|| Arc::new(InstanceAssets(Arc::downgrade(inner))));
    for (community, asset, blob, size, generation) in rt.claim(plan) {
        let me = inner.clone();
        let fetcher = fetcher.clone();
        drop(inner.spawn(async move {
            download(&me, &*fetcher, community, asset, blob, size, generation).await;
            lock(&me.soundboard().st).in_flight.remove(&asset);
            prefetch(&me);
            Ok(())
        }));
    }
}

/// One download: fetched, opened under its key, validated, kept; or marked bad, or backed off.
async fn download(
    inner: &Arc<Inner>,
    fetcher: &dyn AssetFetch,
    community: CommunityId,
    asset: AssetId,
    blob: [u8; 32],
    size: u64,
    generation: u64,
) {
    let rt = inner.soundboard();
    let cap = size.saturating_add(16);
    let stored = match fetcher.get(community, blob, cap).await {
        Ok(Some(b)) => b,
        Ok(None) => {
            // The reference is gone: the next list read drops the entry.
            rt.fetch_failed(asset);
            return;
        }
        Err(e) => {
            log::debug!(
                "soundboard: a download failed: status {} code {}",
                e.status,
                e.code
            );
            rt.fetch_failed(asset);
            return;
        }
    };
    let c = community.0;
    let raw = match core_call(inner, move |core| core.assets_catalog(&c)).await {
        Ok(r) => r,
        Err(_) => {
            rt.fetch_failed(asset);
            return;
        }
    };
    let Some((key, nonce, held_blob, held_size)) = sealing_of(&raw, asset) else {
        return;
    };
    let opened = if held_blob == blob {
        dilla_core::assets::open_sound(&key, &nonce, &blob, held_size, &stored).ok()
    } else {
        None
    };
    let pcm = opened.and_then(|clip| clip::validate_clip(&clip).ok());
    downloaded(inner, community, asset, generation, pcm).await;
}

/// A download's end: `pcm` is its validated clip, `None` when its blob failed to open or validate. The clip is kept or
/// the sound marked bad, the entry shown as the clip store now holds it, and the catalog read again when a read of it
/// was in flight: that read does not land over this write, and it may have carried another change.
async fn downloaded(
    inner: &Arc<Inner>,
    community: CommunityId,
    asset: AssetId,
    generation: u64,
    pcm: Option<Arc<[i16]>>,
) {
    let rt = inner.soundboard();
    // The entry shown as the clip store now holds it: cached, or bad. Queued under the order lock once the store was
    // written (`keep_download`, `mark_bad_download`), where every catalog read still in flight is made older than it.
    let show = |cached: bool| {
        inner.publish(move |s| {
            if let Some(cat) = s.soundboard.catalogs.get_mut(&community)
                && let Some(e) = cat.entries.iter_mut().find(|e| e.asset == asset)
            {
                e.cached = cached;
                e.bad = !cached;
            }
        });
    };
    let again = match pcm {
        Some(pcm) => match rt.keep_download(community, asset, pcm, generation, || show(true)) {
            Some(again) => {
                lock(&rt.st).fetch.remove(&asset);
                again
            }
            None => {
                if lock(&rt.st)
                    .generation
                    .get(&community)
                    .copied()
                    .unwrap_or(0)
                    == generation
                {
                    // The store was busy (or failed): the sound waits out its backoff before it is fetched again.
                    rt.fetch_failed(asset);
                }
                // Else forgotten meanwhile: nothing is kept, nothing published.
                false
            }
        },
        None => {
            log::info!("soundboard: a sound failed validation and is shown unavailable");
            rt.mark_bad_download(community, asset, || show(false))
        }
    };
    if again {
        reconcile_catalog(inner, community).await;
    }
}

/// Starts the client's soundboard tick: reconciles each community that needs it, runs `assets_due`, ages the
/// playing sounds and the notice, and nudges the prefetcher.
pub(crate) fn start(inner: &Arc<Inner>) {
    let weak = Arc::downgrade(inner);
    let volume: u8 = inner.prefs().get::<u8>(KEY_VOLUME).unwrap_or(100).min(100);
    inner.publish(move |s| s.soundboard.volume = volume);
    drop(inner.spawn(async move {
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let Some(inner) = weak.upgrade() else {
                return Ok(());
            };
            if inner.engine().stopped() {
                return Ok(());
            }
            step(&inner).await;
        }
    }));
}

/// One tick.
async fn step(inner: &Arc<Inner>) {
    let s = inner.snapshot();
    let rt = inner.soundboard();
    // Ages: a sound past its length stops being shown; the notice goes after 3 s.
    let now = Instant::now();
    let expired: Vec<UserId> = s
        .soundboard
        .playing
        .iter()
        .filter(|(_, p)| now.saturating_duration_since(p.started) >= p.duration)
        .map(|(u, _)| *u)
        .collect();
    let notice_old = s
        .soundboard
        .notice
        .is_some_and(|(_, at)| now.saturating_duration_since(at) >= NOTICE_FOR);
    if !expired.is_empty() || notice_old {
        {
            let mut st = lock(&rt.st);
            for u in &expired {
                st.playing.remove(u);
            }
            if let Some(own) = st.own
                && s.account.user_id.is_some_and(|u| expired.contains(&u))
                && !st.playing.values().any(|(p, _)| *p == own.play_id)
            {
                st.own = None;
            }
        }
        inner.publish(move |s| {
            for u in &expired {
                s.soundboard.playing.remove(u);
            }
            if notice_old {
                s.soundboard.notice = None;
            }
        });
    }
    rt.clips.keep_in_memory(s.voice.call.community);
    if s.connection.status != crate::state::ConnectionStatus::Online {
        return;
    }
    // A community left: forgotten here.
    if s.communities_loaded {
        let present: HashSet<CommunityId> = s.communities.iter().map(|c| c.id).collect();
        // Communities left while this client was closed (or on another device): their clips and favourites go too.
        if lock(&rt.st).known.as_ref() != Some(&present) {
            let keys: Vec<String> = inner
                .prefs()
                .text_values()
                .into_iter()
                .map(|(k, _)| k)
                .collect();
            for k in rt.purge_absent(&present, &keys) {
                tombstone(inner, &k);
            }
        }
        let gone: Vec<CommunityId> = s
            .soundboard
            .catalogs
            .keys()
            .filter(|c| !present.contains(c))
            .copied()
            .collect();
        for c in gone {
            forget(inner, c);
        }
    }
    // Reconcile what needs it.
    let todo: Vec<ListedServer> = {
        let mut st = lock(&rt.st);
        let mut todo = s.listed_servers();
        todo.retain(|c| !st.reconciled.contains(&c.id()) && !st.reconciling.contains(&c.id()));
        for c in &todo {
            st.reconciling.insert(c.id());
            st.reconciled.insert(c.id());
        }
        todo
    };
    for c in todo {
        let me = inner.clone();
        drop(inner.spawn(async move {
            reconcile(&me, c).await;
            lock(&me.soundboard().st).reconciling.remove(&c.id());
            Ok(())
        }));
    }
    // What the core says is due.
    let active: Vec<CommunityId> = lock(&rt.st).active.iter().copied().collect();
    for c in active {
        due(inner, c).await;
    }
    prefetch(inner);
}

/// `community` left: its catalog, clips and favourite keys are dropped.
fn forget(inner: &Arc<Inner>, community: CommunityId) {
    let keys: Vec<String> = inner
        .prefs()
        .text_values()
        .into_iter()
        .map(|(k, _)| k)
        .collect();
    crate::features::avatars::runtime::community_forgotten(inner, community);
    crate::features::emoji::runtime::community_forgotten(inner, community);
    let (gone, tombstones) = inner.soundboard().forget_community(community, &keys, || {
        inner.publish(move |s| {
            s.soundboard.catalogs.remove(&community);
        });
    });
    for k in tombstones {
        tombstone(inner, &k);
    }
    inner.publish(move |s| s.soundboard.playing.retain(|_, p| !gone.contains(&p.asset)));
}

/// Acts on `assets_due` for `community` (spec § 4; the outbox's retry and deadline).
async fn due(inner: &Arc<Inner>, community: CommunityId) {
    let c = community.0;
    let raw = match core_call(inner, move |core| core.assets_due(&c, now_ms())).await {
        Ok(r) => r,
        Err(code) => {
            log::debug!("soundboard: assets_due refused: {code}");
            return;
        }
    };
    let Ok(rows) = Rows::of(&raw) else { return };
    for row in rows.iter() {
        let Ok(a) = arr(row, 3) else { continue };
        let Ok(action) = uint(&a[0]) else { continue };
        let uploads: Vec<Upload> = match &a[1] {
            Value::Null => Vec::new(),
            v => decode_uploads(&v.encode()).unwrap_or_default(),
        };
        let data = a[2].as_bytes().map(<[u8]>::to_vec);
        match action {
            // A snapshot request: backed off unless joining (carried item f).
            0 => {
                let rt = inner.soundboard();
                let go = {
                    let mut st = lock(&rt.st);
                    let joining = st
                        .joined_at
                        .get(&community)
                        .is_some_and(|t| t.elapsed() <= JOIN_GRACE);
                    st.requests
                        .entry(community)
                        .or_default()
                        .allow(Instant::now(), joining)
                };
                if go {
                    post_all(inner, uploads).await;
                }
            }
            // An answer, a re-announce.
            1 | 2 => post_all(inner, uploads).await,
            // An unsent add retried: confirmed with its answer.
            3 => {
                let Some(asset) = data.and_then(|d| <[u8; 16]>::try_from(d.as_slice()).ok()) else {
                    continue;
                };
                let sent = now_ms();
                for resp in inner
                    .engine()
                    .post_uploads(uploads)
                    .await
                    .into_iter()
                    .flatten()
                {
                    observe_upload(inner, sent, &resp);
                    let editors =
                        core_call(inner, move |core| core.asset_send_confirm(&asset, &resp)).await;
                    awaited(inner, community, &editors.unwrap_or_default());
                }
                reconcile_catalog(inner, community).await;
            }
            // An add unsent for 24 h: its reference is deleted.
            4 => {
                if let Some(blob) = data.and_then(|d| <[u8; 32]>::try_from(d.as_slice()).ok()) {
                    let _ = inner.api().delete_asset(&c, &blob).await;
                }
            }
            _ => {}
        }
    }
}

async fn post_all(inner: &Arc<Inner>, uploads: Vec<Upload>) {
    let sent = now_ms();
    for answer in inner.engine().post_uploads(uploads).await {
        match answer {
            Ok(resp) => observe_upload(inner, sent, &resp),
            Err(e) => log::info!(
                "soundboard: an asset message was not posted: status {} code {}",
                e.status,
                e.code
            ),
        }
    }
}

#[cfg(test)]
mod tests;
