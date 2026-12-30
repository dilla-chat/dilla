//! The custom emoji's runtime (wire 10): the catalogs as the UI draws them, the images fetched, opened, checked, cached
//! and decoded for the emoji the UI asks for, adding and removing an emoji, and the two synced settings (`emoji.tone`,
//! `emoji.recent`).
//!
//! It is the avatars' runtime in small: wants, a plan of at most four downloads at once on the avatars' backoff, and the
//! decoded LRU; the picture cache is the avatars' (`avatar_images`, keyed by `blob_id`). Every flow is written over
//! [`Ports`], the seam to the instance, the core and the publisher, so the tests drive them with a fake and count what
//! they do; [`InnerPorts`] is the client's own. An emoji's `asset_id` is derived from its blob, so a new record is a new
//! id: a blob marked bad is never fetched again, and the emoji that replaces it is a different one.
//!
//! Nothing here logs a community id, an emoji name, an `asset_id`, a blob id, a key or a path: a failure is its step and
//! its code.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use dilla_core::assets::{AAD_EMOJI, ASSET_KIND_EMOJI, EmojiMeta, PictureMeta, emoji_name_ok};
use dilla_emoji::Tone;

use super::EmojiError;
use super::image::{MAX_EMOJI_STORED, ProcessedEmoji, process_emoji};
use super::recent::{decode_recent, encode_recent, push_recent};
use crate::client::Inner;
use crate::features::avatars::cache::{Cached, DecodedLru, ImageCache};
use crate::features::avatars::fetch::{backoff_after, fetch_plan};
use crate::features::avatars::image::{
    Picture, PictureRefused, decode_stored, decode_stored_still,
};
use crate::features::avatars::runtime::{Sealed, sealed_of};
use crate::features::avatars::{AvatarTarget, FetchPriority};
use crate::features::soundboard::failed_add_frees_name;
use crate::features::sync::write_recorded;
use crate::gateway::frames::Value;
use crate::prefs::PrefsError;
use crate::state::emoji::{AddStep, CustomEmoji, EmojiState, RecentEntry};
use crate::state::{CommunityId, UserId};
use crate::sync::api::ApiError;
use crate::sync::assets::upload_of;
use crate::sync::value::{Rows, arr, bin16, text, uint};

/// The synced setting of the default skin tone: `1` to `5`, cleared for none.
pub(crate) const KEY_TONE: &str = "emoji.tone";
/// The synced setting of the recently picked emoji ([`super::recent`]).
pub(crate) const KEY_RECENT: &str = "emoji.recent";
/// The most wants held; the oldest go first.
const MAX_WANTS: usize = 512;
/// How much decoded pixel data the LRU holds (32 MiB: 128 x 128 frames).
const DECODED_BUDGET: usize = 32 * 1024 * 1024;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Now, on tokio's clock (a test's paused clock moves it).
fn now() -> Instant {
    tokio::time::Instant::now().into_std()
}

// ---- what the core answers ------------------------------------------------------------------------------------------

/// One row of the core's `custom_emoji`: `[asset_id, name, animated, uploader_user, created_ts, suffix]`.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Row {
    pub id: [u8; 16],
    pub name: String,
    pub animated: bool,
    pub uploader: UserId,
    /// 0, or the place among the emoji sharing this one's case-folded name, from 2.
    pub suffix: u64,
}

/// The rows of a `custom_emoji` answer; `None` when it does not decode.
pub(crate) fn rows_of(raw: &[u8]) -> Option<Vec<Row>> {
    Rows::of(raw)
        .ok()?
        .iter()
        .map(|v| {
            let a = arr(v, 6).ok()?;
            Some(Row {
                id: bin16(&a[0]).ok()?,
                name: text(&a[1]).ok()?,
                animated: uint(&a[2]).ok()? == 1,
                uploader: UserId(bin16(&a[3]).ok()?),
                suffix: uint(&a[5]).ok()?,
            })
        })
        .collect()
}

/// The name an emoji is shown and typed by: its own, or `name~N` for the Nth of equal case-folded names.
fn shown_of(name: &str, suffix: u64) -> String {
    if suffix == 0 {
        name.to_owned()
    } else {
        format!("{name}~{suffix}")
    }
}

/// The most bytes a download of an emoji whose plaintext is `size` bytes may take: the sealed size (`size` plus the tag),
/// or `None` past [`MAX_EMOJI_STORED`], the cap every emoji is prepared under.
pub(crate) fn emoji_cap(size: u64) -> Option<u64> {
    let stored = size.checked_add(dilla_core::attachment::TAG_LEN as u64)?;
    (stored <= MAX_EMOJI_STORED as u64).then_some(stored)
}

// ---- errors ----------------------------------------------------------------------------------------------------------

/// A step's refusal by the instance.
pub(crate) fn api_error(e: &ApiError) -> EmojiError {
    match e.status {
        0 => EmojiError::Offline,
        409 => EmojiError::Limit,
        403 => EmojiError::Forbidden,
        _ => EmojiError::Failed,
    }
}

// ---- the seam --------------------------------------------------------------------------------------------------------

/// Why the add's send into the assets group did not land.
pub(crate) enum SendFail {
    /// The core refused (a stable code): nothing went out.
    Core(String),
    /// The instance refused the upload.
    Api(ApiError),
}

#[async_trait::async_trait]
pub(crate) trait Ports: Send + Sync {
    fn online(&self) -> bool;
    fn cache(&self) -> &ImageCache;
    fn publish(&self, f: Box<dyn FnOnce(&mut EmojiState) + Send>);
    /// Reduce Motion is on: only an animation's still is decoded.
    fn still_only(&self) -> bool;
    /// The names (as typed) of `community`'s published catalog.
    fn names(&self, community: CommunityId) -> Vec<String>;
    async fn process(&self, src: Vec<u8>) -> Result<ProcessedEmoji, PictureRefused>;
    /// Seals the emoji into the asset outbox: `(asset_id, blob_id, stored)`, or the core's code.
    async fn prepare(
        &self,
        community: CommunityId,
        plain: Vec<u8>,
        meta: EmojiMeta,
    ) -> Result<([u8; 16], [u8; 32], Vec<u8>), String>;
    async fn put(
        &self,
        community: CommunityId,
        blob: [u8; 32],
        stored: Vec<u8>,
    ) -> Result<(), ApiError>;
    async fn confirm(&self, community: CommunityId, blob: [u8; 32]) -> Result<(), ApiError>;
    async fn delete(&self, community: CommunityId, blob: [u8; 32]) -> Result<(), ApiError>;
    /// Drops the unsent add of `asset`, so nothing sends it later.
    async fn discard(&self, asset: [u8; 16]);
    /// The add (op 0) sealed into the assets group, sent and confirmed.
    async fn send_add(&self, community: CommunityId, asset: [u8; 16]) -> Result<(), SendFail>;
    /// The remove hint (op 1) sent; the core drops its entry.
    async fn send_remove(&self, community: CommunityId, asset: [u8; 16]) -> Result<(), SendFail>;
    /// The community's reference lists read again and its catalog published.
    async fn refresh(&self, community: CommunityId);
    async fn rows(&self, community: CommunityId) -> Option<Vec<Row>>;
    async fn sealed(&self, community: CommunityId, id: [u8; 16]) -> Option<Sealed>;
    async fn fetch(
        &self,
        community: CommunityId,
        blob: [u8; 32],
        cap: u64,
    ) -> Result<Option<Vec<u8>>, ApiError>;
}

// ---- the state -------------------------------------------------------------------------------------------------------

type Key = (CommunityId, [u8; 16]);

#[derive(Default)]
struct RtState {
    /// What the UI wants drawn, oldest want first.
    wants: Vec<Key>,
    /// Each looked-up emoji's blob and meta.
    blobs: HashMap<Key, ([u8; 32], PictureMeta)>,
    /// Blobs whose cache status is known: held (plaintext cached) or bad.
    held: HashSet<[u8; 32]>,
    bad: HashSet<[u8; 32]>,
    in_flight: HashSet<[u8; 32]>,
    backoff: HashMap<[u8; 32], (u32, Instant)>,
    decoding: HashSet<[u8; 32]>,
    /// Blobs whose LRU entry holds only the still of an animation.
    stills: HashSet<[u8; 32]>,
    /// The emoji whose held or bad state the UI was told.
    announced: HashSet<Key>,
    /// Raised when a community is forgotten: a download started before keeps nothing after.
    generation: HashMap<CommunityId, u64>,
}

/// A download the plan claimed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Download {
    pub community: CommunityId,
    pub id: [u8; 16],
    pub blob: [u8; 32],
    generation: u64,
}

/// The emoji's per-client state ([`Inner`] holds one).
pub(crate) struct Runtime {
    st: Mutex<RtState>,
    lru: Mutex<DecodedLru>,
    pump_queued: AtomicBool,
    /// Serialises a pick's read, change and write of `emoji.recent`.
    recent: Mutex<()>,
}

impl Default for Runtime {
    fn default() -> Self {
        Self {
            st: Mutex::default(),
            lru: Mutex::new(DecodedLru::with_budget(DECODED_BUDGET)),
            pump_queued: AtomicBool::new(false),
            recent: Mutex::new(()),
        }
    }
}

impl Runtime {
    /// Records a want; answers whether anything is to be done for it (a new want).
    pub(crate) fn want(&self, community: CommunityId, id: [u8; 16]) -> bool {
        let mut st = lock(&self.st);
        let key = (community, id);
        if let Some(at) = st.wants.iter().position(|k| *k == key) {
            // Already wanted: only a newer want moves up the order.
            if at + 1 != st.wants.len() {
                let k = st.wants.remove(at);
                st.wants.push(k);
            }
            return false;
        }
        st.wants.push(key);
        if st.wants.len() > MAX_WANTS {
            st.wants.remove(0);
        }
        true
    }

    fn wants(&self) -> Vec<Key> {
        lock(&self.st).wants.clone()
    }

    #[cfg(test)]
    pub(crate) fn wants_of(&self, community: CommunityId) -> Vec<[u8; 16]> {
        lock(&self.st)
            .wants
            .iter()
            .filter(|k| k.0 == community)
            .map(|k| k.1)
            .collect()
    }

    fn unwant(&self, key: &Key) {
        lock(&self.st).wants.retain(|k| k != key);
    }

    fn blob_of(&self, key: &Key) -> Option<[u8; 32]> {
        lock(&self.st).blobs.get(key).map(|(b, _)| *b)
    }

    fn set_blob(&self, key: Key, blob: [u8; 32], meta: PictureMeta) {
        lock(&self.st).blobs.insert(key, (blob, meta));
    }

    /// Whether `blob` is held or bad, from what is known or else from the cache.
    fn status(&self, blob: &[u8; 32], cache: &ImageCache) -> (bool, bool) {
        {
            let st = lock(&self.st);
            if st.held.contains(blob) || st.bad.contains(blob) {
                return (st.held.contains(blob), st.bad.contains(blob));
            }
        }
        let got = cache.get(blob);
        let mut st = lock(&self.st);
        match got {
            Cached::Plain(_) => {
                st.held.insert(*blob);
                (true, false)
            }
            Cached::Bad => {
                st.bad.insert(*blob);
                (false, true)
            }
            Cached::Absent => (false, false),
        }
    }

    fn held(&self, blob: [u8; 32]) {
        let mut st = lock(&self.st);
        st.held.insert(blob);
        st.bad.remove(&blob);
        st.backoff.remove(&blob);
    }

    /// A held blob whose cache row is gone: fetched again.
    fn unheld(&self, blob: &[u8; 32]) {
        let mut st = lock(&self.st);
        st.held.remove(blob);
        let RtState {
            announced, blobs, ..
        } = &mut *st;
        announced.retain(|k| blobs.get(k).map(|(b, _)| b) != Some(blob));
    }

    fn mark_bad(&self, blob: [u8; 32], cache: &ImageCache) {
        cache.mark_bad(&blob);
        let mut st = lock(&self.st);
        st.bad.insert(blob);
        st.held.remove(&blob);
        st.backoff.remove(&blob);
    }

    fn failed(&self, blob: [u8; 32]) {
        let mut st = lock(&self.st);
        let failures = st.backoff.get(&blob).map_or(0, |(f, _)| *f) + 1;
        st.backoff
            .insert(blob, (failures, now() + backoff_after(failures)));
    }

    fn done(&self, blob: &[u8; 32]) {
        lock(&self.st).in_flight.remove(blob);
    }

    fn generation(&self, community: CommunityId) -> u64 {
        lock(&self.st)
            .generation
            .get(&community)
            .copied()
            .unwrap_or(0)
    }

    /// The downloads to start at `at`, claimed: at most four in flight in all, each blob once, none held, bad or waiting
    /// out its backoff, the newest want first.
    fn claim(&self, at: Instant) -> Vec<Download> {
        let mut st = lock(&self.st);
        let mut by_blob: HashMap<[u8; 32], (Key, u64)> = HashMap::new();
        let mut wants = Vec::new();
        for key in &st.wants {
            if let Some((blob, _)) = st.blobs.get(key) {
                let generation = st.generation.get(&key.0).copied().unwrap_or(0);
                by_blob.entry(*blob).or_insert((*key, generation));
                wants.push((
                    AvatarTarget::Community(key.0),
                    FetchPriority::Visible,
                    *blob,
                ));
            }
        }
        let backoff: HashMap<[u8; 32], Instant> = st
            .backoff
            .iter()
            .map(|(b, (_, next))| (*b, *next))
            .collect();
        let plan = fetch_plan(&wants, &st.held, &st.bad, &st.in_flight, &backoff, at);
        let mut out = Vec::new();
        for (_, blob) in plan {
            if let Some(((community, id), generation)) = by_blob.get(&blob).copied()
                && st.in_flight.insert(blob)
            {
                out.push(Download {
                    community,
                    id,
                    blob,
                    generation,
                });
            }
        }
        out
    }

    /// The wanted emoji whose held or bad state was not told to the UI yet, with it: `(key, blob, held, bad)`.
    fn to_announce(&self, cache: &ImageCache) -> Vec<(Key, [u8; 32], bool, bool)> {
        let known: Vec<(Key, [u8; 32])> = {
            let st = lock(&self.st);
            st.wants
                .iter()
                .filter(|k| !st.announced.contains(*k))
                .filter_map(|k| Some((*k, st.blobs.get(k)?.0)))
                .collect()
        };
        let mut out = Vec::new();
        for (key, blob) in known {
            let (held, bad) = self.status(&blob, cache);
            if held || bad {
                lock(&self.st).announced.insert(key);
                out.push((key, blob, held, bad));
            }
        }
        out
    }

    fn decoded(&self, blob: &[u8; 32], still_only: bool) -> Option<Arc<Picture>> {
        let partial = lock(&self.st).stills.contains(blob);
        if partial && !still_only {
            return None;
        }
        lock(&self.lru).get(blob)
    }

    fn keep_decoded(&self, blob: [u8; 32], picture: Picture, still: bool) {
        {
            let mut st = lock(&self.st);
            if still {
                st.stills.insert(blob);
            } else {
                st.stills.remove(&blob);
            }
        }
        lock(&self.lru).insert(blob, Arc::new(picture));
    }

    fn begin_decode(&self, blob: [u8; 32]) -> bool {
        lock(&self.st).decoding.insert(blob)
    }

    fn end_decode(&self, blob: &[u8; 32]) {
        lock(&self.st).decoding.remove(blob);
    }

    fn meta(&self, blob: &[u8; 32]) -> Option<PictureMeta> {
        lock(&self.st)
            .blobs
            .values()
            .find(|(b, _)| b == blob)
            .map(|(_, m)| *m)
    }

    fn is_held(&self, blob: &[u8; 32]) -> bool {
        lock(&self.st).held.contains(blob)
    }

    /// `community`'s catalog now holds exactly `ids`: what no longer does is no longer wanted or known.
    fn prune(&self, community: CommunityId, ids: &HashSet<[u8; 16]>) {
        let mut st = lock(&self.st);
        let live = |k: &Key| k.0 != community || ids.contains(&k.1);
        st.wants.retain(&live);
        st.blobs.retain(|k, _| live(k));
        st.announced.retain(&live);
    }

    /// `community` was left: nothing of it is wanted or known, and what runs for it keeps nothing.
    fn forget(&self, community: CommunityId) {
        let mut st = lock(&self.st);
        *st.generation.entry(community).or_default() += 1;
        st.wants.retain(|k| k.0 != community);
        st.blobs.retain(|k, _| k.0 != community);
        st.announced.retain(|k| k.0 != community);
    }

    /// Every blob a catalog named this session (the picture cache keeps these when it drops the unnamed).
    fn named(&self) -> HashSet<[u8; 32]> {
        lock(&self.st).blobs.values().map(|(b, _)| *b).collect()
    }
}

/// Decodes a stored emoji as the UI needs it: only the still when `still_only` (Reduce Motion "on"), else every frame of
/// an animation.
fn decode_for(
    plain: &[u8],
    meta: &PictureMeta,
    still_only: bool,
) -> Result<Picture, PictureRefused> {
    if still_only && meta.animated {
        return Ok(Picture {
            still: decode_stored_still(plain, meta)?,
            frames: None,
        });
    }
    decode_stored(plain, meta)
}

// ---- the catalog and the downloads -------------------------------------------------------------------------------------

/// `community`'s catalog read from the core and published (the state keeps each emoji's held or bad mark).
pub(crate) async fn refresh_catalog(rt: &Runtime, p: &dyn Ports, community: CommunityId) {
    let Some(rows) = p.rows(community).await else {
        log::info!("emoji: the catalog was not read");
        return;
    };
    let ids: HashSet<[u8; 16]> = rows.iter().map(|r| r.id).collect();
    rt.prune(community, &ids);
    let entries: Vec<CustomEmoji> = {
        let st = lock(&rt.st);
        rows.into_iter()
            .map(|r| {
                let blob = st.blobs.get(&(community, r.id)).map(|(b, _)| *b);
                CustomEmoji {
                    id: r.id,
                    shown: shown_of(&r.name, r.suffix),
                    name: r.name,
                    animated: r.animated,
                    uploader: r.uploader,
                    ready: blob.filter(|b| st.held.contains(b)),
                    bad: blob.is_some_and(|b| st.bad.contains(&b)),
                }
            })
            .collect()
    };
    p.publish(Box::new(move |s| {
        s.catalogs.insert(community, entries);
    }));
}

/// Tells the UI that `key`'s emoji is held (`ready`) or bad.
fn republish(p: &dyn Ports, key: Key, blob: [u8; 32], ready: bool, bad: bool) {
    p.publish(Box::new(move |s| {
        s.decoded = s.decoded.wrapping_add(1);
        if let Some(e) = s
            .catalogs
            .get_mut(&key.0)
            .and_then(|c| c.iter_mut().find(|e| e.id == key.1))
        {
            e.ready = ready.then_some(blob);
            e.bad = bad;
        }
    }));
}

/// Looks at the wants: the records of the new ones read, the held and bad ones told to the UI, and (online) the downloads
/// to start claimed.
pub(crate) async fn pump(rt: &Runtime, p: &dyn Ports) -> Vec<Download> {
    for key in rt.wants() {
        if rt.blob_of(&key).is_some() {
            continue;
        }
        match p.sealed(key.0, key.1).await {
            Some(s) => rt.set_blob(key, s.blob, s.meta),
            // Not in the catalog (yet, or any more): the UI asks again when it draws the emoji again.
            None => rt.unwant(&key),
        }
    }
    for (key, blob, held, bad) in rt.to_announce(p.cache()) {
        republish(p, key, blob, held, bad);
    }
    if !p.online() {
        return Vec::new();
    }
    rt.claim(now())
}

/// One download: fetched, opened under its record's key, checked by a decode, then kept in the cache and the LRU; an
/// emoji that fails to open or decode is marked bad, a failed fetch backs off.
pub(crate) async fn run_download(rt: &Runtime, p: &dyn Ports, d: Download) {
    fetch_one(rt, p, d).await;
    rt.done(&d.blob);
}

async fn fetch_one(rt: &Runtime, p: &dyn Ports, d: Download) {
    let key = (d.community, d.id);
    // The record may have moved on since the plan: only the blob it still names is fetched.
    let Some(sealed) = p
        .sealed(d.community, d.id)
        .await
        .filter(|s| s.blob == d.blob)
    else {
        return;
    };
    let bad = |rt: &Runtime| {
        rt.mark_bad(d.blob, p.cache());
        republish(p, key, d.blob, false, true);
    };
    // The size comes from the emoji's uploader: a record naming more than an emoji may hold is never fetched.
    let Some(cap) = emoji_cap(sealed.size) else {
        log::info!("emoji: a record names an oversized emoji and is marked bad");
        bad(rt);
        return;
    };
    let stored = match p.fetch(d.community, d.blob, cap).await {
        Ok(Some(b)) => b,
        Ok(None) => {
            rt.failed(d.blob);
            return;
        }
        Err(e) => {
            log::debug!(
                "emoji: a download failed: status {} code {}",
                e.status,
                e.code
            );
            rt.failed(d.blob);
            return;
        }
    };
    // The community was left meanwhile: nothing is kept, nothing published.
    if rt.generation(d.community) != d.generation {
        return;
    }
    let Ok(plain) = dilla_core::assets::open_picture(
        AAD_EMOJI,
        &sealed.key,
        &sealed.nonce,
        &sealed.blob,
        sealed.size,
        &stored,
    ) else {
        log::info!("emoji: an emoji did not open and is marked bad");
        bad(rt);
        return;
    };
    let meta = sealed.meta;
    let still_only = p.still_only();
    let checked = tokio::task::spawn_blocking(move || {
        let picture = decode_for(&plain, &meta, still_only);
        (plain, picture)
    })
    .await;
    match checked {
        Ok((plain, Ok(picture))) => {
            if rt.generation(d.community) != d.generation {
                return;
            }
            p.cache().put(&d.blob, &plain);
            rt.held(d.blob);
            rt.keep_decoded(d.blob, picture, still_only && meta.animated);
            lock(&rt.st).announced.insert(key);
            republish(p, key, d.blob, true, false);
        }
        Ok((_, Err(_))) => {
            log::info!("emoji: an emoji did not decode and is marked bad");
            bad(rt);
        }
        Err(_) => rt.failed(d.blob),
    }
}

// ---- adding and removing -----------------------------------------------------------------------------------------------

/// Adds `src` to `community` as `name`: refused before anything is processed when offline, when `name` is not an emoji
/// name, or when the catalog already holds it (case-folded); then processed, sealed, `PUT` as a pending reference,
/// confirmed, read back and sent into the assets group (the soundboard's four steps). A failure after the `PUT` deletes
/// the reference; the unsent add is dropped so its name is free again.
pub(crate) async fn add_with(
    p: &dyn Ports,
    community: CommunityId,
    src: Vec<u8>,
    name: String,
) -> Result<(), EmojiError> {
    let done = add_steps(p, community, src, name).await;
    let step = match done {
        Ok(()) => None,
        Err(e) => Some(AddStep::Failed(e.key())),
    };
    p.publish(Box::new(move |s| s.adding = step));
    done
}

fn step(p: &dyn Ports, step: AddStep) {
    p.publish(Box::new(move |s| s.adding = Some(step)));
}

async fn add_steps(
    p: &dyn Ports,
    community: CommunityId,
    src: Vec<u8>,
    name: String,
) -> Result<(), EmojiError> {
    if !p.online() {
        return Err(EmojiError::Offline);
    }
    if !emoji_name_ok(&name) {
        return Err(EmojiError::BadName);
    }
    if p.names(community)
        .iter()
        .any(|n| n.eq_ignore_ascii_case(&name))
    {
        return Err(EmojiError::Taken);
    }
    step(p, AddStep::Processing);
    let processed = p.process(src).await.map_err(EmojiError::Refused)?;
    let meta = EmojiMeta {
        name,
        picture: processed.picture,
    };
    let (asset, blob, stored) =
        p.prepare(community, processed.plain, meta)
            .await
            .map_err(|code| {
                log::info!("emoji: add: the emoji was not sealed: {code}");
                EmojiError::Failed
            })?;
    step(p, AddStep::Uploading);
    // The unsent add is dropped (its name free again) only when no reference can be left; otherwise it stays, and the
    // outbox's 24 h deadline deletes the reference.
    let settle = |put_status: Option<u16>, deleted: Option<bool>| async move {
        if failed_add_frees_name(put_status, deleted) {
            p.discard(asset).await;
        }
    };
    if let Err(e) = p.put(community, blob, stored).await {
        log::info!(
            "emoji: add: PUT refused: status {} code {}",
            e.status,
            e.code
        );
        // An answer that never came (or a 5xx) may have left a reference.
        let deleted = if (400..500).contains(&e.status) {
            None
        } else {
            Some(p.delete(community, blob).await.is_ok())
        };
        settle(Some(e.status), deleted).await;
        return Err(api_error(&e));
    }
    if let Err(e) = p.confirm(community, blob).await {
        log::info!(
            "emoji: add: confirm refused: status {} code {}",
            e.status,
            e.code
        );
        let deleted = p.delete(community, blob).await.is_ok();
        settle(None, Some(deleted)).await;
        return Err(api_error(&e));
    }
    // The confirmed reference, read back: the core checks its own record against the reference's `created_ts` exactly as
    // every receiver will.
    p.refresh(community).await;
    step(p, AddStep::Sending);
    match p.send_add(community, asset).await {
        Ok(()) => {}
        Err(SendFail::Core(code)) => {
            log::info!("emoji: add: the add was not sent: {code}");
            // The shown failure is true: the reference goes and, once it is gone, the unsent add with it.
            let deleted = p.delete(community, blob).await.is_ok();
            settle(None, Some(deleted)).await;
            p.refresh(community).await;
            return Err(EmojiError::Failed);
        }
        Err(SendFail::Api(e)) => {
            log::info!(
                "emoji: add: the add was refused: status {} code {}",
                e.status,
                e.code
            );
            p.refresh(community).await;
            return Err(api_error(&e));
        }
    }
    p.refresh(community).await;
    Ok(())
}

/// Removes emoji `id` from `community` (a holder of Manage server): the reference is deleted, then the
/// remove hint (op 1) sent, and the emoji is dropped here.
pub(crate) async fn remove_with(
    rt: &Runtime,
    p: &dyn Ports,
    community: CommunityId,
    id: [u8; 16],
) -> Result<(), EmojiError> {
    if !p.online() {
        return Err(EmojiError::Offline);
    }
    let Some(sealed) = p.sealed(community, id).await else {
        // Not held here: nothing to delete; the list read drops what is gone.
        p.refresh(community).await;
        return Ok(());
    };
    if let Err(e) = p.delete(community, sealed.blob).await {
        log::info!(
            "emoji: remove: DELETE refused: status {} code {}",
            e.status,
            e.code
        );
        return Err(api_error(&e));
    }
    // The hint: a lost one changes nothing (op 54 and the list are the authority).
    if let Err(SendFail::Core(code)) = p.send_remove(community, id).await {
        log::info!("emoji: remove: the hint was not sealed: {code}");
    }
    rt.unwant(&(community, id));
    p.refresh(community).await;
    Ok(())
}

// ---- the client's ports ------------------------------------------------------------------------------------------------

pub(crate) struct InnerPorts(pub Arc<Inner>);

async fn core<T: Send + 'static>(
    inner: &Arc<Inner>,
    f: impl FnOnce(&mut dilla_core::client::ClientCore) -> Result<T, dilla_core::client::ClientError>
    + Send
    + 'static,
) -> Result<T, String> {
    crate::features::soundboard::core_call(inner, f).await
}

#[async_trait::async_trait]
impl Ports for InnerPorts {
    fn online(&self) -> bool {
        self.0.snapshot().connection.status == crate::state::ConnectionStatus::Online
    }

    fn cache(&self) -> &ImageCache {
        self.0.pictures()
    }

    fn publish(&self, f: Box<dyn FnOnce(&mut EmojiState) + Send>) {
        self.0.publish(move |s| f(&mut s.emoji));
    }

    fn still_only(&self) -> bool {
        self.0.snapshot().profile.reduce_motion == crate::state::profile::MotionSetting::On
    }

    fn names(&self, community: CommunityId) -> Vec<String> {
        self.0
            .snapshot()
            .emoji
            .catalogs
            .get(&community)
            .map(|c| c.iter().map(|e| e.name.clone()).collect())
            .unwrap_or_default()
    }

    async fn process(&self, src: Vec<u8>) -> Result<ProcessedEmoji, PictureRefused> {
        tokio::task::spawn_blocking(move || process_emoji(&src))
            .await
            .unwrap_or(Err(PictureRefused::Undecodable))
    }

    async fn prepare(
        &self,
        community: CommunityId,
        plain: Vec<u8>,
        meta: EmojiMeta,
    ) -> Result<([u8; 16], [u8; 32], Vec<u8>), String> {
        let c = community.0;
        // The assets group first: the add goes into it, and a device that never joined joins now.
        let server = self.0.snapshot().listed_server(community);
        let server = server.ok_or("E_NETWORK")?;
        if let Err(e) = self.0.engine().ensure_assets_group(server).await {
            log::info!("emoji: the assets group is not held: {}", e.code());
        }
        let raw = core(&self.0, move |core| {
            core.asset_prepare_emoji(&c, &plain, &meta, crate::features::sync::now_ms())
        })
        .await?;
        let v = Value::decode(&raw).map_err(|_| "E_CORE_DECODE".to_owned())?;
        let a = arr(&v, 3).map_err(|_| "E_CORE_DECODE".to_owned())?;
        let asset = bin16(&a[0]).map_err(|_| "E_CORE_DECODE".to_owned())?;
        let blob = crate::sync::value::bin32(&a[1]).map_err(|_| "E_CORE_DECODE".to_owned())?;
        let stored = a[2].as_bytes().ok_or("E_CORE_DECODE")?.to_vec();
        Ok((asset, blob, stored))
    }

    async fn put(
        &self,
        community: CommunityId,
        blob: [u8; 32],
        stored: Vec<u8>,
    ) -> Result<(), ApiError> {
        self.0.api().put_emoji(&community.0, &blob, stored).await
    }

    async fn confirm(&self, community: CommunityId, blob: [u8; 32]) -> Result<(), ApiError> {
        self.0.api().confirm_asset(&community.0, &blob).await
    }

    async fn delete(&self, community: CommunityId, blob: [u8; 32]) -> Result<(), ApiError> {
        self.0.api().delete_asset(&community.0, &blob).await
    }

    async fn discard(&self, asset: [u8; 16]) {
        let _ = core(&self.0, move |core| core.asset_discard(&asset)).await;
    }

    async fn send_add(&self, _community: CommunityId, asset: [u8; 16]) -> Result<(), SendFail> {
        // A pending commit or proposal holds the add a moment.
        let mut tries = 0;
        let raw = loop {
            match core(&self.0, move |core| core.asset_send_add(&asset)).await {
                Ok(raw) => break raw,
                Err(code) if code == "E_CORE_STATE" && tries < 3 => {
                    tries += 1;
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
                Err(code) => return Err(SendFail::Core(code)),
            }
        };
        let upload = Value::decode(&raw)
            .ok()
            .and_then(|v| upload_of(&v).ok())
            .ok_or_else(|| SendFail::Core("E_CORE_DECODE".to_owned()))?;
        let sent = crate::features::sync::now_ms();
        match self.0.engine().post_uploads(vec![upload]).await.pop() {
            Some(Ok(resp)) => {
                crate::features::soundboard::observe_upload(&self.0, sent, &resp);
                if let Err(code) =
                    core(&self.0, move |core| core.asset_send_confirm(&asset, &resp)).await
                {
                    log::info!("emoji: add: the add's confirm failed: {code}");
                    // Every other member refuses this record under the strict key-time rule.
                    if code == "E_ASSET_CLOCK" {
                        return Err(SendFail::Core(code));
                    }
                }
                Ok(())
            }
            Some(Err(e)) => Err(SendFail::Api(e)),
            None => Err(SendFail::Core("E_SYNC_STOPPED".to_owned())),
        }
    }

    async fn send_remove(&self, community: CommunityId, asset: [u8; 16]) -> Result<(), SendFail> {
        let c = community.0;
        let raw = core(&self.0, move |core| {
            core.asset_send_remove(&c, &asset, ASSET_KIND_EMOJI)
        })
        .await
        .map_err(SendFail::Core)?;
        if let Some(upload) = Value::decode(&raw).ok().and_then(|v| upload_of(&v).ok()) {
            let sent = crate::features::sync::now_ms();
            if let Some(Ok(resp)) = self.0.engine().post_uploads(vec![upload]).await.pop() {
                crate::features::soundboard::observe_upload(&self.0, sent, &resp);
            }
        }
        Ok(())
    }

    async fn refresh(&self, community: CommunityId) {
        let _ = crate::features::soundboard::refresh_list(&self.0, community).await;
    }

    async fn rows(&self, community: CommunityId) -> Option<Vec<Row>> {
        let c = community.0;
        let raw = core(&self.0, move |core| core.custom_emoji(&c))
            .await
            .ok()?;
        rows_of(&raw)
    }

    async fn sealed(&self, community: CommunityId, id: [u8; 16]) -> Option<Sealed> {
        let c = community.0;
        let raw = core(&self.0, move |core| core.custom_emoji_of(&c, &id))
            .await
            .ok()??;
        sealed_of(&raw)
    }

    async fn fetch(
        &self,
        community: CommunityId,
        blob: [u8; 32],
        cap: u64,
    ) -> Result<Option<Vec<u8>>, ApiError> {
        self.0.api().get_asset(&community.0, &blob, cap).await
    }
}

// ---- the client's hooks -------------------------------------------------------------------------------------------------

/// Looks at the wants again (coalesced: one pump queued at a time), then starts the downloads it claimed; each finished
/// download looks again.
pub(crate) fn wake(inner: &Arc<Inner>) {
    let rt = inner.emoji();
    if rt.pump_queued.swap(true, Ordering::AcqRel) {
        return;
    }
    let me = inner.clone();
    drop(inner.spawn(async move {
        let rt = me.emoji().clone();
        rt.pump_queued.store(false, Ordering::Release);
        if me.engine().stopped() {
            return Ok(());
        }
        for d in pump(&rt, &InnerPorts(me.clone())).await {
            let (inner, rt) = (me.clone(), rt.clone());
            drop(me.spawn(async move {
                run_download(&rt, &InnerPorts(inner.clone()), d).await;
                wake(&inner);
                Ok(())
            }));
        }
        Ok(())
    }));
}

/// The decoded picture of `blob` for the UI; a miss queues its decode (once its bytes are held here).
pub(crate) fn picture(inner: &Arc<Inner>, blob: &[u8; 32]) -> Option<Arc<Picture>> {
    let rt = inner.emoji().clone();
    let still_only = InnerPorts(inner.clone()).still_only();
    if let Some(p) = rt.decoded(blob, still_only) {
        return Some(p);
    }
    let blob = *blob;
    let meta = rt.meta(&blob)?;
    if !rt.is_held(&blob) || !rt.begin_decode(blob) {
        return None;
    }
    let me = inner.clone();
    drop(inner.spawn(async move {
        let cache = me.pictures().clone();
        let decoded = tokio::task::spawn_blocking(move || match cache.get(&blob) {
            Cached::Plain(plain) => Some(decode_for(&plain, &meta, still_only)),
            Cached::Absent => None,
            Cached::Bad => Some(Err(PictureRefused::Undecodable)),
        })
        .await
        .ok()
        .flatten();
        let rt = me.emoji();
        rt.end_decode(&blob);
        match decoded {
            Some(Ok(picture)) => {
                rt.keep_decoded(blob, picture, still_only && meta.animated);
                me.publish(|s| s.emoji.decoded = s.emoji.decoded.wrapping_add(1));
            }
            Some(Err(_)) => {
                log::info!("emoji: a cached emoji did not decode and is marked bad");
                rt.mark_bad(blob, me.pictures());
                wake(&me);
            }
            // The cache dropped it: fetched again.
            None => {
                rt.unheld(&blob);
                wake(&me);
            }
        }
        Ok(())
    }));
    None
}

/// The blobs the picture cache keeps for emoji (its housekeeping drops the ones no state names).
pub(crate) fn named_blobs(inner: &Arc<Inner>) -> HashSet<[u8; 32]> {
    inner.emoji().named()
}

/// `community`'s catalog was read (or changed): published again, and the wants looked at.
pub(crate) fn catalog_changed(inner: &Arc<Inner>, community: CommunityId) {
    let me = inner.clone();
    drop(inner.spawn(async move {
        refresh_catalog(me.emoji(), &InnerPorts(me.clone()), community).await;
        wake(&me);
        Ok(())
    }));
}

/// `community` was left: its emoji are no longer shown.
pub(crate) fn community_forgotten(inner: &Arc<Inner>, community: CommunityId) {
    inner.emoji().forget(community);
    inner.publish(move |s| {
        s.emoji.catalogs.remove(&community);
    });
}

/// Adds an emoji (the handle's `add`).
pub(crate) async fn add(
    inner: &Arc<Inner>,
    community: CommunityId,
    src: Vec<u8>,
    name: String,
) -> Result<(), EmojiError> {
    add_with(&InnerPorts(inner.clone()), community, src, name).await
}

/// Removes an emoji (the handle's `remove`).
pub(crate) async fn remove(
    inner: &Arc<Inner>,
    community: CommunityId,
    id: [u8; 16],
) -> Result<(), EmojiError> {
    remove_with(inner.emoji(), &InnerPorts(inner.clone()), community, id).await
}

// ---- the synced settings ------------------------------------------------------------------------------------------------

/// The tone the prefs hold; a value that is not `1` to `5` is unset.
fn stored_tone(inner: &Inner) -> Option<Tone> {
    Tone::from_key(&inner.prefs().get::<String>(KEY_TONE)?)
}

/// The list the prefs hold; a value that does not decode is an empty list.
fn stored_recent(inner: &Inner) -> Vec<RecentEntry> {
    inner
        .prefs()
        .get::<String>(KEY_RECENT)
        .and_then(|v| decode_recent(&v))
        .unwrap_or_default()
}

/// The client started: the tone and the recent list the prefs hold are published (a value that does not decode is
/// ignored, never a crash).
pub(crate) fn start(inner: &Arc<Inner>) {
    let (tone, recent) = (stored_tone(inner), stored_recent(inner));
    inner.publish(move |s| {
        s.emoji.tone = tone;
        s.emoji.recent = recent;
    });
}

/// Writes the tone to the prefs and publishes it (a sync apply and a setter, neither recording here).
pub(crate) fn write_tone(inner: &Arc<Inner>, tone: Option<Tone>) -> Result<(), PrefsError> {
    match tone {
        Some(t) => inner.prefs().set(KEY_TONE, &t.key().to_owned())?,
        None => inner.prefs().remove(KEY_TONE)?,
    }
    inner.publish(move |s| s.emoji.tone = tone);
    Ok(())
}

/// Writes the recent list to the prefs and publishes it; an empty list clears the setting.
pub(crate) fn write_recent(inner: &Arc<Inner>, list: &[RecentEntry]) -> Result<(), PrefsError> {
    if list.is_empty() {
        inner.prefs().remove(KEY_RECENT)?;
    } else {
        inner.prefs().set(KEY_RECENT, &encode_recent(list))?;
    }
    // What was kept: the value is trimmed to its cap.
    let kept = stored_recent(inner);
    inner.publish(move |s| s.emoji.recent = kept);
    Ok(())
}

/// The setter of the default skin tone: written at once and recorded for the account.
pub(crate) fn set_tone(inner: &Arc<Inner>, tone: Option<Tone>) {
    if write_recorded(inner, KEY_TONE, || write_tone(inner, tone)).is_err() {
        log::warn!("emoji: the skin tone was not saved");
    }
}

/// `entry` was picked: moved to the front of the recent list, written and recorded for the account.
pub(crate) fn picked(inner: &Arc<Inner>, entry: RecentEntry) {
    let _one_at_a_time = lock(&inner.emoji().recent);
    let mut list = stored_recent(inner);
    push_recent(&mut list, entry);
    if write_recorded(inner, KEY_RECENT, || write_recent(inner, &list)).is_err() {
        log::warn!("emoji: the recent emoji were not saved");
    }
}
