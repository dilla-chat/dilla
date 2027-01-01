//! The pictures' runtime (wire 9): setting and removing this account's picture and a server's icon, delivering the
//! own record (op 0 into every assets group, a class-1 type 9 into every DM this account posted in), resending it
//! after a crash, restoring it from `avatar.record`, asking for the records of the people on screen (op 4) and
//! answering such requests (op 5), re-reading lists on op 54, and fetching, opening, checking, caching and decoding
//! the pictures themselves.
//!
//! Every flow is written over [`Ports`], the seam to the instance, the core and the publisher, so the tests drive the
//! flows with a fake and count what they do; [`InnerPorts`] is the client's own. Nothing here logs a user id, a
//! community id, a blob id, a key, a name or a path: a failure is its step and its code.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use dilla_core::assets::{
    AAD_AVATAR, AAD_ICON, AssetRecord, MAX_PICTURE_STORED, OwnerRef, PictureMeta,
};
use dilla_core::client::AvatarSend;

use super::cache::{Cached, DecodedLru, ImageCache};
use super::fetch::{
    PictureFetch, RequestBook, Reread, RereadAt, answer_delay, backoff_after, fetch_plan,
    random_draw,
};
use super::image::{Crop, Picture, PictureRefused, Processed};
use super::{AvatarError, AvatarTarget, FetchPriority};
use crate::client::Inner;
use crate::gateway::frames::Value;
use crate::state::avatars::{AvatarState, OwnPicture, PictureRef, SaveStep};
use crate::state::{CommunityId, UserId};
use crate::sync::api::{ApiError, try_core};
use crate::sync::value::{arr, bin16, bin32, uint};

/// The synced setting that carries the own record (protocol/06, ruling R2: sealed under K_backup).
pub(crate) const AVATAR_RECORD: &str = "avatar.record";
/// The most wants held; the oldest go first.
const MAX_WANTS: usize = 1024;
/// How often the picture cache drops what no picture in the state names.
const HOUSEKEEPING: Duration = Duration::from_secs(60 * 60);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Now, on tokio's clock (a test's paused clock moves it).
fn now() -> Instant {
    tokio::time::Instant::now().into_std()
}

// ---- what the core answers ------------------------------------------------------------------------------------------

/// A picture's record as the core answers it (`avatar_of`, `icon_of`): `[blob_id, key, nonce, size, meta_cbor]`.
pub(crate) struct Sealed {
    pub blob: [u8; 32],
    pub key: [u8; 32],
    pub nonce: [u8; 12],
    pub size: u64,
    pub meta: PictureMeta,
}

/// Never prints the blob, the key or the nonce.
impl std::fmt::Debug for Sealed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sealed")
            .field("size", &self.size)
            .field("animated", &self.meta.animated)
            .finish_non_exhaustive()
    }
}

pub(crate) fn sealed_of(raw: &[u8]) -> Option<Sealed> {
    let v = Value::decode(raw).ok()?;
    let a = arr(&v, 5).ok()?;
    let size = uint(&a[3]).ok()?;
    Some(Sealed {
        blob: bin32(&a[0]).ok()?,
        key: bin32(&a[1]).ok()?,
        nonce: a[2].as_bytes()?.try_into().ok()?,
        size,
        meta: PictureMeta::decode(a[4].as_bytes()?, size).ok()?,
    })
}

/// An owner's reference list, `[[blob_id, confirmed_ts, created_ts]]` (protocol/09 § Profile pictures); a list that
/// does not decode is empty.
pub(crate) fn owner_refs(list: &[u8]) -> Vec<OwnerRef> {
    let Ok(Value::Array(rows)) = Value::decode(list) else {
        return Vec::new();
    };
    rows.iter()
        .filter_map(|r| {
            let a = arr(r, 3).ok()?;
            Some(OwnerRef {
                blob_id: bin32(&a[0]).ok()?,
                confirmed_ts: uint(&a[1]).ok()?,
                created_ts: uint(&a[2]).ok()?,
            })
        })
        .collect()
}

/// What to delete when the own `PUT` meets the two-reference cap (review focus 5): every pending reference but the
/// one being uploaded (a crashed upload's), and every confirmed one that is not the current picture.
pub(crate) fn stale_refs(refs: &[OwnerRef], uploading: &[u8; 32]) -> Vec<[u8; 32]> {
    let current = dilla_core::assets::current_avatar(refs).map(|r| r.blob_id);
    refs.iter()
        .filter(|r| r.blob_id != *uploading && (r.confirmed_ts == 0 || Some(r.blob_id) != current))
        .map(|r| r.blob_id)
        .collect()
}

/// `avatar_take_changes`: `[changed, needs_list, needs_history, [[community, seq, [user…]]], answered]`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Changes {
    pub changed: Vec<UserId>,
    pub needs_list: Vec<UserId>,
    pub needs_history: Vec<UserId>,
    pub requests: Vec<(CommunityId, Vec<UserId>)>,
    pub answered: Vec<UserId>,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

pub(crate) fn changes_of(raw: &[u8]) -> Option<Changes> {
    let v = Value::decode(raw).ok()?;
    let a = arr(&v, 5).ok()?;
    let users = |v: &Value| -> Option<Vec<UserId>> {
        v.as_array()?
            .iter()
            .map(|u| bin16(u).ok().map(UserId))
            .collect()
    };
    let requests = a[3]
        .as_array()?
        .iter()
        .map(|r| {
            let r = arr(r, 3).ok()?;
            Some((CommunityId(bin16(&r[0]).ok()?), users(&r[2])?))
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Changes {
        changed: users(&a[0])?,
        needs_list: users(&a[1])?,
        needs_history: users(&a[2])?,
        requests,
        answered: users(&a[4])?,
    })
}

/// The `blob_id` of an own record as `avatar_own_export` writes it (unpadded base64url of the record's CBOR).
pub(crate) fn export_blob(value: &str) -> Option<[u8; 32]> {
    AssetRecord::decode(&base64url(value)?)
        .ok()
        .map(|r| r.blob_id)
}

/// Unpadded base64url, strictly (no padding, no other alphabet).
fn base64url(s: &str) -> Option<Vec<u8>> {
    let sextet = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            _ => return None,
        } as u32)
    };
    if s.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    for chunk in s.as_bytes().chunks(4) {
        let mut acc = 0u32;
        for (i, c) in chunk.iter().enumerate() {
            acc |= sextet(*c)? << (18 - 6 * i);
        }
        let bytes = acc.to_be_bytes();
        out.extend_from_slice(&bytes[1..chunk.len()]);
    }
    Some(out)
}

// ---- errors ----------------------------------------------------------------------------------------------------------

/// A step's refusal by the instance.
pub(crate) fn api_error(e: &ApiError) -> AvatarError {
    match e.status {
        0 => AvatarError::Offline,
        409 => AvatarError::Limit,
        413 => AvatarError::TooLarge,
        403 => AvatarError::Forbidden,
        _ => AvatarError::Failed,
    }
}

/// A step's refusal by the core.
pub(crate) fn core_error(code: &str) -> AvatarError {
    match code {
        "E_CORE_LIMIT" => AvatarError::TooLarge,
        _ => AvatarError::Failed,
    }
}

// ---- the seam --------------------------------------------------------------------------------------------------------

/// A job the ports run on the client's runtime.
pub(crate) type Job = Pin<Box<dyn Future<Output = ()> + Send + 'static>>;

/// Everything the flows reach beyond the runtime's own state: the app state, the instance, the core and the
/// publisher. [`InnerPorts`] is the client's; the tests' fake counts and scripts each call.
#[async_trait::async_trait]
pub(crate) trait Ports: Send + Sync {
    fn me(&self) -> Option<UserId>;
    fn online(&self) -> bool;
    fn cache(&self) -> &ImageCache;
    /// Applies `f` to the published [`AvatarState`].
    fn publish(&self, f: Box<dyn FnOnce(&mut AvatarState) + Send>);
    fn spawn(&self, job: Job);
    /// Appearance › Motion is "on": an animation is decoded as its still only.
    fn still_only(&self) -> bool;
    /// The communities this account is in.
    fn communities(&self) -> Vec<CommunityId>;
    /// The communities `user` shares with this account, the one shown (or the call's) first.
    fn shared_communities(&self, user: UserId) -> Vec<CommunityId>;
    fn members_of(&self, community: CommunityId) -> Vec<UserId>;
    /// The MLS groups of this account's DMs.
    async fn dm_groups(&self) -> Vec<[u8; 16]>;
    /// The image pipeline, off the async workers.
    async fn process(&self, src: Vec<u8>, crop: Crop) -> Result<Processed, PictureRefused>;

    // The core.
    async fn prepare(
        &self,
        plain: Vec<u8>,
        meta: PictureMeta,
    ) -> Result<([u8; 32], Vec<u8>), String>;
    async fn confirmed(&self, blob: [u8; 32], confirmed_ts: u64) -> Result<(), String>;
    async fn cleared(&self) -> Result<(), String>;
    /// `avatar_refs_ingest`: `(changed, needs_history)`.
    async fn refs_ingest(&self, user: UserId, list: Vec<u8>) -> Result<(bool, bool), String>;
    /// Reads `user`'s device-list history and gives it to `avatar_history_ingest`.
    async fn history_ingest(&self, user: UserId);
    async fn picture_of(&self, target: AvatarTarget) -> Option<Sealed>;
    async fn own_export(&self) -> Option<String>;
    /// The `blob_id` of the own record [`Ports::own_export`] answers.
    async fn own_blob(&self) -> Option<[u8; 32]>;
    async fn own_restore(&self, value: String) -> Result<(), String>;
    /// The `avatar.record` synced setting's value.
    async fn synced_record(&self) -> Option<String>;
    /// Records `avatar.record` (`None` its tombstone).
    async fn record_setting(&self, value: Option<String>);
    async fn pending_places(&self, places: Vec<[u8; 16]>) -> Vec<[u8; 16]>;
    async fn delivered(&self, place: [u8; 16], blob: Option<[u8; 32]>);
    async fn take_changes(&self) -> Option<Vec<u8>>;

    // Sending: `Ok(false)` when there was nothing to send.
    /// `avatar_send(community, send)`, posted into the community's assets group (class 5).
    async fn send_community(
        &self,
        community: CommunityId,
        send: AvatarSend,
    ) -> Result<bool, String>;
    /// `avatar_dm_request` through the DM group's outbox (a class-1 type 9).
    async fn send_dm(&self, group: [u8; 16]) -> Result<bool, String>;

    // The instance.
    async fn put_avatar(&self, blob: [u8; 32], stored: Vec<u8>) -> Result<(), ApiError>;
    async fn confirm_avatar(&self, blob: [u8; 32]) -> Result<(), ApiError>;
    async fn delete_avatar(&self, blob: [u8; 32]) -> Result<(), ApiError>;
    /// `GET /v1/users/{id}/avatar`; a `404` is the empty list.
    async fn list_avatar(&self, user: UserId) -> Result<Vec<u8>, ApiError>;
}

// ---- the runtime's state ---------------------------------------------------------------------------------------------

/// A record's picture as the runtime keeps it: its blob and meta (the key stays in the core).
type Record = ([u8; 32], PictureMeta);

#[derive(Default)]
struct RtState {
    /// What the UI wants drawn, oldest want first.
    wants: Vec<(AvatarTarget, FetchPriority)>,
    /// Each looked-up target's record (`None`: none counts).
    records: HashMap<AvatarTarget, Option<Record>>,
    metas: HashMap<[u8; 32], PictureMeta>,
    /// The users whose list was read since the last ready, and whether it held a reference.
    lists: HashMap<UserId, bool>,
    listing: HashSet<UserId>,
    /// The users whose list was asked for again while a read of it was under way: read once more after it.
    list_again: HashSet<UserId>,
    requests: RequestBook,
    reread: Reread,
    /// Blobs whose cache status is known: held (plaintext cached) or bad.
    held: HashSet<[u8; 32]>,
    bad: HashSet<[u8; 32]>,
    in_flight: HashSet<[u8; 32]>,
    backoff: HashMap<[u8; 32], (u32, Instant)>,
    decoding: HashSet<[u8; 32]>,
    /// Blobs whose LRU entry holds only the still of an animation.
    stills: HashSet<[u8; 32]>,
    /// When another device was last seen answering for each user (op 5).
    answered: HashMap<UserId, Instant>,
    /// The community of the channel the UI shows.
    focus: Option<CommunityId>,
}

/// A download the plan claimed: one slot of [`super::fetch::MAX_PICTURE_DOWNLOADS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Download {
    pub target: AvatarTarget,
    pub blob: [u8; 32],
}

/// The pictures' per-client state ([`Inner`] holds one).
#[derive(Default)]
pub(crate) struct Runtime {
    st: Mutex<RtState>,
    lru: Mutex<DecodedLru>,
    pump_queued: AtomicBool,
    take_queued: AtomicBool,
    /// Feature `testing`: while set, no own record leaves this client (a crash between the confirm and the sends).
    #[cfg(feature = "testing")]
    hold_sends: AtomicBool,
}

impl Runtime {
    /// Records a want; answers whether anything is to be done for it (a new want, or a higher priority).
    pub(crate) fn want(&self, target: AvatarTarget, priority: FetchPriority) -> bool {
        let mut st = lock(&self.st);
        let (was, pos) = match st.wants.iter().position(|(t, _)| *t == target) {
            Some(i) => (Some(st.wants[i].1), Some(i)),
            None => (None, None),
        };
        let keep = was.map_or(priority, |p| p.min(priority));
        if let Some(i) = pos {
            st.wants.remove(i);
        }
        st.wants.push((target, keep));
        if st.wants.len() > MAX_WANTS {
            st.wants.remove(0);
        }
        was != Some(keep)
    }

    pub(crate) fn set_focus(&self, community: Option<CommunityId>) {
        lock(&self.st).focus = community;
    }

    fn focus(&self) -> Option<CommunityId> {
        lock(&self.st).focus
    }

    fn wanted_users(&self) -> Vec<UserId> {
        lock(&self.st)
            .wants
            .iter()
            .filter_map(|(t, _)| match t {
                AvatarTarget::User(u) => Some(*u),
                AvatarTarget::Community(_) => None,
            })
            .collect()
    }

    /// A new connection: every list is read again as it is wanted.
    pub(crate) fn session_reset(&self) {
        let mut st = lock(&self.st);
        st.lists.clear();
        st.records.clear();
    }

    /// `user`'s list is to be read again (op 54, a record that waits for it).
    fn unread(&self, user: UserId) {
        lock(&self.st).lists.remove(&user);
    }

    /// Whether a read of `user`'s list may start now; if one is under way, it is asked to read once more after it.
    fn begin_list(&self, user: UserId) -> bool {
        let mut st = lock(&self.st);
        if st.listing.insert(user) {
            return true;
        }
        st.list_again.insert(user);
        false
    }

    /// A read of `user`'s list ended (`has_refs`: what it found, `None` when it failed). Whether to read it once more: an
    /// ask came while it was under way ([`Runtime::begin_list`]). Then the read stays under way.
    fn end_list(&self, user: UserId, has_refs: Option<bool>) -> bool {
        let mut st = lock(&self.st);
        if let Some(has) = has_refs {
            st.lists.insert(user, has);
        }
        if st.list_again.remove(&user) {
            return true;
        }
        st.listing.remove(&user);
        false
    }

    /// The cache status of `blob`, read from the cache once.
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

    /// `target`'s record looked up: answers its [`PictureRef`] for the state.
    fn set_record(
        &self,
        target: AvatarTarget,
        record: Option<Record>,
        cache: &ImageCache,
    ) -> Option<PictureRef> {
        let r = record.map(|(blob, meta)| {
            let (held, _) = self.status(&blob, cache);
            PictureRef {
                blob,
                animated: meta.animated,
                ready: held,
            }
        });
        let mut st = lock(&self.st);
        if let Some((blob, meta)) = record {
            st.metas.insert(blob, meta);
            if let AvatarTarget::User(u) = target {
                st.requests.forget(u);
            }
        }
        st.records.insert(target, record);
        r
    }

    fn held(&self, blob: [u8; 32], meta: PictureMeta) {
        let mut st = lock(&self.st);
        st.held.insert(blob);
        st.bad.remove(&blob);
        st.metas.insert(blob, meta);
        st.backoff.remove(&blob);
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

    /// The wanted users whose list was not read since the last ready (and is not being read now).
    fn lists_to_read(&self) -> Vec<UserId> {
        let st = lock(&self.st);
        st.wants
            .iter()
            .filter_map(|(t, _)| match t {
                AvatarTarget::User(u) => Some(*u),
                AvatarTarget::Community(_) => None,
            })
            .filter(|u| !st.lists.contains_key(u) && !st.listing.contains(u))
            .collect()
    }

    /// The wanted targets whose record was not looked up yet.
    fn unlooked(&self) -> Vec<AvatarTarget> {
        let st = lock(&self.st);
        st.wants
            .iter()
            .map(|(t, _)| *t)
            .filter(|t| !st.records.contains_key(t))
            .collect()
    }

    /// The users to ask for (op 4) at `now`: wanted, not this account, their list holding a reference and no record of
    /// theirs counting here; each at most once a minute, at most 48.
    fn to_ask(&self, me: Option<UserId>, now: Instant) -> Vec<UserId> {
        let mut st = lock(&self.st);
        let candidates: Vec<UserId> = st
            .wants
            .iter()
            .rev()
            .filter_map(|(t, _)| match t {
                AvatarTarget::User(u) => Some(*u),
                AvatarTarget::Community(_) => None,
            })
            .filter(|u| {
                Some(*u) != me
                    && st.lists.get(u) == Some(&true)
                    && matches!(st.records.get(&AvatarTarget::User(*u)), Some(None))
            })
            .collect();
        st.requests.take(&candidates, now)
    }

    /// The downloads to start at `now`, claimed.
    fn claim(&self, now: Instant, cache: &ImageCache) -> Vec<Download> {
        let wants: Vec<(AvatarTarget, FetchPriority, [u8; 32])> = {
            let st = lock(&self.st);
            st.wants
                .iter()
                .filter_map(|(t, p)| match st.records.get(t) {
                    Some(Some((blob, _))) => Some((*t, *p, *blob)),
                    _ => None,
                })
                .collect()
        };
        for (_, _, blob) in &wants {
            self.status(blob, cache);
        }
        let mut st = lock(&self.st);
        let backoff: HashMap<[u8; 32], Instant> = st
            .backoff
            .iter()
            .map(|(b, (_, next))| (*b, *next))
            .collect();
        let plan = fetch_plan(&wants, &st.held, &st.bad, &st.in_flight, &backoff, now);
        plan.into_iter()
            .filter(|(_, blob)| st.in_flight.insert(*blob))
            .map(|(target, blob)| Download { target, blob })
            .collect()
    }

    /// Notes that another device answered for `users` at `now`.
    fn answered(&self, users: &[UserId], now: Instant) {
        let mut st = lock(&self.st);
        for u in users {
            st.answered.insert(*u, now);
        }
    }

    /// Of `users` asked for at `asked`, those nobody answered for since.
    fn unanswered(&self, users: &[UserId], asked: Instant) -> Vec<UserId> {
        let st = lock(&self.st);
        users
            .iter()
            .filter(|u| st.answered.get(u).is_none_or(|t| *t < asked))
            .copied()
            .collect()
    }

    fn reread_notice(&self, community: CommunityId, at: Instant) -> RereadAt {
        lock(&self.st).reread.notice(community, at)
    }

    fn reread_due(&self, community: CommunityId, at: Instant) {
        lock(&self.st).reread.due(community, at);
    }

    /// The decoded picture of `blob`, when the LRU holds a decode good for `still_only`.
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

    /// Marks a decode of `blob` started; `false` when one runs already.
    fn begin_decode(&self, blob: [u8; 32]) -> bool {
        lock(&self.st).decoding.insert(blob)
    }

    fn end_decode(&self, blob: &[u8; 32]) {
        lock(&self.st).decoding.remove(blob);
    }

    fn meta(&self, blob: &[u8; 32]) -> Option<PictureMeta> {
        lock(&self.st).metas.get(blob).copied()
    }

    fn is_held(&self, blob: &[u8; 32]) -> bool {
        lock(&self.st).held.contains(blob)
    }

    /// The picture cache dropped everything but `named`.
    fn retained(&self, named: &HashSet<[u8; 32]>) {
        let mut st = lock(&self.st);
        st.held.retain(|b| named.contains(b));
        st.bad.retain(|b| named.contains(b));
    }
}

/// Decodes a stored picture as the UI needs it: only the still when `still_only` (Reduce Motion "on"), else every
/// frame of an animation.
fn decode_for(
    plain: &[u8],
    meta: &PictureMeta,
    still_only: bool,
) -> Result<Picture, PictureRefused> {
    if still_only && meta.animated {
        return Ok(Picture {
            still: super::image::decode_stored_still(plain, meta)?,
            frames: None,
        });
    }
    super::image::decode_stored(plain, meta)
}

// ---- the flows ---------------------------------------------------------------------------------------------------------

fn set_own_state(p: &dyn Ports, own: OwnPicture) {
    p.publish(Box::new(move |s| s.own = own));
}

/// Sets this account's picture (the brief's Set flow): offline is refused before anything is processed.
pub(crate) async fn set_own_with(
    rt: &Runtime,
    p: &dyn Ports,
    src: Vec<u8>,
    crop: Crop,
) -> Result<(), AvatarError> {
    set_own_input(rt, p, Input::Source(src, crop)).await
}

/// What a set starts from: a chosen file and its crop, or (tests only) a picture already made.
pub(crate) enum Input {
    Source(Vec<u8>, Crop),
    #[cfg(feature = "testing")]
    Made(Processed),
}

async fn set_own_input(rt: &Runtime, p: &dyn Ports, input: Input) -> Result<(), AvatarError> {
    if !p.online() {
        return Err(AvatarError::Offline);
    }
    let Some(me) = p.me() else {
        return Err(AvatarError::Failed);
    };
    set_own_state(p, OwnPicture::Saving(SaveStep::Processing));
    let out = set_steps(rt, p, me, input).await;
    match out {
        Ok(r) => {
            p.publish(Box::new(move |s| {
                s.own = OwnPicture::Set(r);
                s.users.insert(me, r);
            }));
            Ok(())
        }
        Err(e) => {
            log::info!("avatars: the picture was not set: {}", e.key());
            set_own_state(p, OwnPicture::Failed(e.key()));
            Err(e)
        }
    }
}

async fn set_steps(
    rt: &Runtime,
    p: &dyn Ports,
    me: UserId,
    input: Input,
) -> Result<PictureRef, AvatarError> {
    let Processed { plain, meta } = match input {
        Input::Source(src, crop) => p.process(src, crop).await.map_err(AvatarError::Refused)?,
        #[cfg(feature = "testing")]
        Input::Made(made) => made,
    };
    let (blob, stored) = p
        .prepare(plain.clone(), meta)
        .await
        .map_err(|code| core_error(&code))?;
    set_own_state(p, OwnPicture::Saving(SaveStep::Uploading));
    put_own(p, me, blob, stored).await?;
    if let Err(e) = p.confirm_avatar(blob).await {
        log::info!(
            "avatars: the confirm was refused: status {} code {}",
            e.status,
            e.code
        );
        let _ = p.delete_avatar(blob).await;
        return Err(api_error(&e));
    }
    // The confirmed reference, read back: its instance time makes the record current (and the core judges its own
    // record against the list exactly as every receiver will). A step that fails here is tried once more; when it
    // fails again the new reference is deleted, so the instance's current picture stays the old one, whose record
    // everyone holds. Were that delete to fail too, the next ready adopts the confirmed blob ([`adopt_confirmed`]).
    let (list, refs) = match confirm_record(p, me, blob).await {
        Ok(found) => found,
        Err(first) => {
            log::info!("avatars: the confirmed picture was not recorded, trying once more");
            match confirm_record(p, me, blob).await {
                Ok(found) => found,
                Err(_) => {
                    if let Err(e) = p.delete_avatar(blob).await {
                        log::info!(
                            "avatars: the unrecorded picture was not deleted: status {} code {}",
                            e.status,
                            e.code
                        );
                    }
                    return Err(first);
                }
            }
        }
    };
    if let Err(code) = p.refs_ingest(me, list).await {
        log::info!("avatars: the own list was not ingested: {code}");
    }
    // The uploader holds its own picture: it never downloads it.
    p.cache().put(&blob, &plain);
    rt.held(blob, meta);
    set_own_state(p, OwnPicture::Saving(SaveStep::Sending));
    deliver(p).await;
    // The old picture goes only once the new record is out (spec: confirm, send, then delete).
    for old in refs
        .iter()
        .filter(|r| r.blob_id != blob && r.confirmed_ts > 0)
    {
        if let Err(e) = p.delete_avatar(old.blob_id).await {
            log::info!(
                "avatars: the old picture was not deleted: status {} code {}",
                e.status,
                e.code
            );
        }
    }
    p.record_setting(p.own_export().await).await;
    rt.unread(me);
    refresh_user(rt, p, me).await;
    Ok(PictureRef {
        blob,
        animated: meta.animated,
        ready: true,
    })
}

/// Reads the own list back and gives the core the confirmed `blob`'s instance time (`avatar_confirmed`). Answers the
/// list and its references.
async fn confirm_record(
    p: &dyn Ports,
    me: UserId,
    blob: [u8; 32],
) -> Result<(Vec<u8>, Vec<OwnerRef>), AvatarError> {
    let list = p.list_avatar(me).await.map_err(|e| api_error(&e))?;
    let refs = owner_refs(&list);
    let confirmed_ts = refs
        .iter()
        .find(|r| r.blob_id == blob)
        .map(|r| r.confirmed_ts)
        .filter(|ts| *ts > 0)
        .ok_or(AvatarError::Failed)?;
    p.confirmed(blob, confirmed_ts)
        .await
        .map_err(|code| core_error(&code))?;
    Ok((list, refs))
}

/// The instance's current own picture (the newest confirmed reference in `list`) adopted when this device prepared it
/// but never recorded its confirmation (a crash, or a failed step after the confirm): without it every viewer would
/// hold no record that counts. A blob this device never prepared (another device's) answers `E_CORE_NOT_FOUND` and is
/// left alone. Answers whether a record was adopted; the caller delivers it.
pub(crate) async fn adopt_confirmed(p: &dyn Ports, list: &[u8]) -> bool {
    let refs = owner_refs(list);
    let Some(current) = dilla_core::assets::current_avatar(&refs).copied() else {
        return false;
    };
    if p.own_blob().await == Some(current.blob_id) {
        return false;
    }
    match p.confirmed(current.blob_id, current.confirmed_ts).await {
        Ok(()) => {
            log::info!("avatars: a confirmed own picture was recorded after the fact");
            p.record_setting(p.own_export().await).await;
            true
        }
        Err(code) if code == "E_CORE_NOT_FOUND" => false,
        Err(code) => {
            log::info!("avatars: a confirmed own picture was not recorded: {code}");
            false
        }
    }
}

/// The own `PUT`. At the two-reference cap (`409`) the own list is read once: a stale pending reference (a crashed
/// upload's) and a confirmed one that is not the current picture are deleted, then the `PUT` is tried once more.
async fn put_own(
    p: &dyn Ports,
    me: UserId,
    blob: [u8; 32],
    stored: Vec<u8>,
) -> Result<(), AvatarError> {
    match p.put_avatar(blob, stored.clone()).await {
        Ok(()) => return Ok(()),
        Err(e) if e.status == 409 => {}
        Err(e) => {
            log::info!(
                "avatars: the upload was refused: status {} code {}",
                e.status,
                e.code
            );
            return Err(api_error(&e));
        }
    }
    let list = p.list_avatar(me).await.map_err(|e| api_error(&e))?;
    let stale = stale_refs(&owner_refs(&list), &blob);
    if stale.is_empty() {
        return Err(AvatarError::Limit);
    }
    for b in stale {
        p.delete_avatar(b).await.map_err(|e| api_error(&e))?;
    }
    match p.put_avatar(blob, stored).await {
        Ok(()) => Ok(()),
        Err(e) if e.status == 409 => Err(AvatarError::Limit),
        Err(e) => Err(api_error(&e)),
    }
}

/// Removes this account's picture (the brief's Remove flow): the references go, then the remove goes to every place,
/// then `avatar.record` is tombstoned.
pub(crate) async fn remove_own_with(rt: &Runtime, p: &dyn Ports) -> Result<(), AvatarError> {
    if !p.online() {
        return Err(AvatarError::Offline);
    }
    let Some(me) = p.me() else {
        return Err(AvatarError::Failed);
    };
    let list = p.list_avatar(me).await.map_err(|e| api_error(&e))?;
    let mut blobs: Vec<[u8; 32]> = owner_refs(&list)
        .into_iter()
        .filter(|r| r.confirmed_ts > 0)
        .map(|r| r.blob_id)
        .collect();
    if let Some(b) = p.own_blob().await
        && !blobs.contains(&b)
    {
        blobs.push(b);
    }
    for b in blobs {
        p.delete_avatar(b).await.map_err(|e| api_error(&e))?;
    }
    match p.cleared().await {
        Ok(()) => {}
        // Nothing known to remove: the references are gone all the same.
        Err(code) if code == "E_CORE_NOT_FOUND" => {}
        Err(code) => return Err(core_error(&code)),
    }
    deliver(p).await;
    p.record_setting(None).await;
    rt.unread(me);
    refresh_user(rt, p, me).await;
    p.publish(Box::new(move |s| {
        s.own = OwnPicture::None;
        s.users.remove(&me);
    }));
    Ok(())
}

/// Sends the own record (or after a clear, its remove) to every place still owed it: each community's assets group
/// (op 0 or op 1, class 5) and each DM this account posted in (a class-1 type 9). Answers how many went.
pub(crate) async fn deliver(p: &dyn Ports) -> usize {
    let communities = p.communities();
    let mut places: Vec<[u8; 16]> = communities.iter().map(|c| c.0).collect();
    places.extend(p.dm_groups().await);
    deliver_to(p, &communities, places).await
}

async fn deliver_to(p: &dyn Ports, communities: &[CommunityId], places: Vec<[u8; 16]>) -> usize {
    let pending = p.pending_places(places).await;
    if pending.is_empty() {
        return 0;
    }
    // Owed places exist only for a confirmed own record (its add) or after a clear (its remove).
    let blob = p.own_blob().await;
    let mut sent = 0;
    for place in pending {
        let community = CommunityId(place);
        let out = if communities.contains(&community) {
            let send = if blob.is_some() {
                AvatarSend::Current
            } else {
                AvatarSend::Remove
            };
            p.send_community(community, send).await
        } else {
            p.send_dm(place).await
        };
        match out {
            Ok(true) => {
                p.delivered(place, blob).await;
                sent += 1;
            }
            Ok(false) => {}
            Err(code) => log::info!("avatars: the own record was not delivered: {code}"),
        }
    }
    sent
}

/// A start or a ready: the own record resent where it is owed (crash recovery), restored from `avatar.record` when
/// this device holds none, and the own list read.
pub(crate) async fn recover(rt: &Runtime, p: &dyn Ports) {
    let Some(me) = p.me() else {
        return;
    };
    rt.session_reset();
    if p.own_export().await.is_none()
        && let Some(value) = p.synced_record().await
        && let Err(code) = p.own_restore(value).await
    {
        log::info!("avatars: avatar.record was not restored: {code}");
    }
    // A picture the instance confirmed but this device never recorded (a crash after the confirm).
    match p.list_avatar(me).await {
        Ok(list) => {
            adopt_confirmed(p, &list).await;
        }
        Err(e) => log::info!(
            "avatars: the own list was not read: status {} code {}",
            e.status,
            e.code
        ),
    }
    refresh_user(rt, p, me).await;
    deliver(p).await;
}

/// Another device changed `avatar.record`: a record it names replaces this device's (the newest write wins), and the
/// own list is read again.
pub(crate) async fn record_synced(rt: &Runtime, p: &dyn Ports, value: Option<String>) {
    let Some(me) = p.me() else {
        return;
    };
    if let Some(value) = value
        && let Err(code) = p.own_restore(value).await
    {
        log::info!("avatars: avatar.record was not restored: {code}");
    }
    rt.unread(me);
    refresh_user(rt, p, me).await;
}

/// Reads `user`'s list, gives it to the core (and the device-list history it needs), then publishes the picture.
pub(crate) async fn refresh_user(rt: &Runtime, p: &dyn Ports, user: UserId) {
    // One read of a user's list at a time. An ask while one is under way is not dropped: that read may have read the
    // list before what the ask is for (a removal), so the list is read once more after it ([`Runtime::end_list`]).
    if !rt.begin_list(user) {
        return;
    }
    loop {
        let has = match p.list_avatar(user).await {
            Ok(list) => {
                let has = !owner_refs(&list).is_empty();
                match p.refs_ingest(user, list).await {
                    Ok((_, true)) => p.history_ingest(user).await,
                    Ok((_, false)) => {}
                    Err(code) => log::info!("avatars: a list was not ingested: {code}"),
                }
                Some(has)
            }
            Err(e) => {
                log::info!(
                    "avatars: a list was not read: status {} code {}",
                    e.status,
                    e.code
                );
                None
            }
        };
        let again = rt.end_list(user, has);
        publish_target(rt, p, AvatarTarget::User(user)).await;
        if !again {
            return;
        }
    }
}

/// Publishes `target`'s current picture as the core holds it.
pub(crate) async fn publish_target(rt: &Runtime, p: &dyn Ports, target: AvatarTarget) {
    let record = p.picture_of(target).await.map(|s| (s.blob, s.meta));
    let r = rt.set_record(target, record, p.cache());
    let me = p.me();
    p.publish(Box::new(move |s| match target {
        AvatarTarget::User(u) => {
            match r {
                Some(r) => s.users.insert(u, r),
                None => s.users.remove(&u),
            };
            if Some(u) == me && !matches!(s.own, OwnPicture::Saving(_)) {
                s.own = r.map_or(OwnPicture::None, OwnPicture::Set);
            }
        }
        AvatarTarget::Community(c) => {
            match r {
                Some(r) => s.icons.insert(c, r),
                None => s.icons.remove(&c),
            };
        }
    }));
}

/// The wants looked at again: lists read, records looked up, the missing records asked for (op 4), and the downloads
/// to start answered (claimed).
pub(crate) async fn pump(rt: &Runtime, p: &dyn Ports) -> Vec<Download> {
    for u in rt.lists_to_read() {
        refresh_user(rt, p, u).await;
    }
    for t in rt.unlooked() {
        publish_target(rt, p, t).await;
    }
    let at = now();
    let ask = rt.to_ask(p.me(), at);
    let mut by_community: Vec<(CommunityId, Vec<UserId>)> = Vec::new();
    for u in ask {
        let Some(c) = p.shared_communities(u).into_iter().next() else {
            continue;
        };
        match by_community.iter_mut().find(|(k, _)| *k == c) {
            Some((_, users)) => users.push(u),
            None => by_community.push((c, vec![u])),
        }
    }
    for (c, users) in by_community {
        let n = users.len();
        let users = users.into_iter().map(|u| u.0).collect();
        if let Err(code) = p.send_community(c, AvatarSend::Request(users)).await {
            log::info!("avatars: a records request of {n} was not sent: {code}");
        }
    }
    rt.claim(at, p.cache())
}

/// One download: fetched, opened under its record's key (`AAD_AVATAR` or `AAD_ICON`), checked by a decode, then kept
/// in the cache and the LRU; a picture that fails to open or decode is marked bad, a failed fetch backs off.
pub(crate) async fn run_download(
    rt: &Runtime,
    p: &dyn Ports,
    fetcher: &dyn PictureFetch,
    d: Download,
) {
    fetch_one(rt, p, fetcher, d).await;
    rt.done(&d.blob);
}

/// The most bytes a download of a picture whose plaintext is `size` bytes may take: the sealed size (`size` plus the
/// tag), or `None` past [`MAX_PICTURE_STORED`], the cap every picture is prepared under.
pub(crate) fn download_cap(size: u64) -> Option<u64> {
    let stored = size.checked_add(dilla_core::attachment::TAG_LEN as u64)?;
    (stored <= MAX_PICTURE_STORED as u64).then_some(stored)
}

async fn fetch_one(rt: &Runtime, p: &dyn Ports, fetcher: &dyn PictureFetch, d: Download) {
    // The record may have moved on since the plan: only the blob it still names is fetched.
    let Some(sealed) = p.picture_of(d.target).await.filter(|s| s.blob == d.blob) else {
        return;
    };
    // The size comes from the picture's owner: a record naming more than a picture may hold is never fetched.
    let Some(cap) = download_cap(sealed.size) else {
        log::info!("avatars: a record names an oversized picture and is marked bad");
        rt.mark_bad(d.blob, p.cache());
        republish_ready(p, d.target, d.blob, false);
        return;
    };
    let stored = match fetcher.get(d.target, d.blob, cap).await {
        Ok(Some(b)) => b,
        Ok(None) => {
            rt.failed(d.blob);
            return;
        }
        Err(e) => {
            log::debug!(
                "avatars: a download failed: status {} code {}",
                e.status,
                e.code
            );
            rt.failed(d.blob);
            return;
        }
    };
    let aad = match d.target {
        AvatarTarget::User(_) => AAD_AVATAR,
        AvatarTarget::Community(_) => AAD_ICON,
    };
    let Ok(plain) = dilla_core::assets::open_picture(
        aad,
        &sealed.key,
        &sealed.nonce,
        &sealed.blob,
        sealed.size,
        &stored,
    ) else {
        log::info!("avatars: a picture did not open and is marked bad");
        rt.mark_bad(d.blob, p.cache());
        republish_ready(p, d.target, d.blob, false);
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
            p.cache().put(&d.blob, &plain);
            rt.held(d.blob, meta);
            rt.keep_decoded(d.blob, picture, still_only && meta.animated);
            republish_ready(p, d.target, d.blob, true);
        }
        Ok((_, Err(_))) => {
            log::info!("avatars: a picture did not decode and is marked bad");
            rt.mark_bad(d.blob, p.cache());
            republish_ready(p, d.target, d.blob, false);
        }
        Err(_) => rt.failed(d.blob),
    }
}

/// `target`'s published picture, when it is still `blob`, held (`ready`) or not.
fn republish_ready(p: &dyn Ports, target: AvatarTarget, blob: [u8; 32], ready: bool) {
    let me = p.me();
    p.publish(Box::new(move |s| {
        s.decoded = s.decoded.wrapping_add(1);
        let slot = match target {
            AvatarTarget::User(u) => s.users.get_mut(&u),
            AvatarTarget::Community(c) => s.icons.get_mut(&c),
        };
        if let Some(r) = slot.filter(|r| r.blob == blob) {
            r.ready = ready;
        }
        if let (AvatarTarget::User(u), OwnPicture::Set(r)) = (target, &mut s.own)
            && Some(u) == me
            && r.blob == blob
        {
            r.ready = ready;
        }
    }));
}

/// Acts on `avatar_take_changes`: answers noted, changed pictures published, lists and histories read, requests
/// answered (the own record at once, any other after [`answer_delay`] unless someone answers first).
pub(crate) async fn apply_changes(rt: &Arc<Runtime>, p: &Arc<dyn Ports>, ch: Changes) {
    let at = now();
    rt.answered(&ch.answered, at);
    for u in &ch.changed {
        publish_target(rt, p.as_ref(), AvatarTarget::User(*u)).await;
    }
    for u in &ch.needs_list {
        rt.unread(*u);
        refresh_user(rt, p.as_ref(), *u).await;
    }
    for u in &ch.needs_history {
        p.history_ingest(*u).await;
        publish_target(rt, p.as_ref(), AvatarTarget::User(*u)).await;
    }
    let me = p.me();
    for (c, users) in ch.requests {
        let (own, others): (Vec<UserId>, Vec<UserId>) =
            users.into_iter().partition(|u| Some(*u) == me);
        if !own.is_empty() {
            answer(p.as_ref(), c, &own).await;
        }
        if others.is_empty() {
            continue;
        }
        let delay = answer_delay(false, random_draw());
        let (rt, ports) = (rt.clone(), p.clone());
        p.spawn(Box::pin(async move {
            tokio::time::sleep(delay).await;
            let left = rt.unanswered(&others, at);
            if !left.is_empty() {
                answer(ports.as_ref(), c, &left).await;
            }
        }));
    }
}

async fn answer(p: &dyn Ports, community: CommunityId, users: &[UserId]) {
    let users = users.iter().map(|u| u.0).collect();
    if let Err(code) = p
        .send_community(community, AvatarSend::Records(users))
        .await
    {
        log::info!("avatars: a records answer was not sent: {code}");
    }
}

/// Op 54 for `community` (ruling R4): the wanted members' lists are read again, at most once in 2 s.
pub(crate) fn notice(rt: &Arc<Runtime>, p: &Arc<dyn Ports>, community: CommunityId) {
    match rt.reread_notice(community, now()) {
        RereadAt::Folded => {}
        RereadAt::Now => {
            let (rt, ports) = (rt.clone(), p.clone());
            p.spawn(Box::pin(async move {
                reread(&rt, ports.as_ref(), community).await;
            }));
        }
        RereadAt::At(at) => {
            let (rt, ports) = (rt.clone(), p.clone());
            p.spawn(Box::pin(async move {
                tokio::time::sleep_until(tokio::time::Instant::from_std(at)).await;
                rt.reread_due(community, now());
                reread(&rt, ports.as_ref(), community).await;
            }));
        }
    }
}

async fn reread(rt: &Runtime, p: &dyn Ports, community: CommunityId) {
    let members: HashSet<UserId> = p.members_of(community).into_iter().collect();
    for u in rt.wanted_users() {
        if members.contains(&u) {
            rt.unread(u);
            refresh_user(rt, p, u).await;
        }
    }
}

// ---- the client's ports ------------------------------------------------------------------------------------------------

/// The client's [`Ports`].
pub(crate) struct InnerPorts(pub Arc<Inner>);

async fn core<T: Send + 'static>(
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

fn upload_post_ok(answers: Vec<Result<Vec<u8>, ApiError>>) -> Result<bool, String> {
    match answers.into_iter().next() {
        Some(Ok(_)) => Ok(true),
        Some(Err(e)) => Err(e.code),
        None => Err("E_SYNC_STOPPED".to_owned()),
    }
}

#[async_trait::async_trait]
impl Ports for InnerPorts {
    fn me(&self) -> Option<UserId> {
        self.0.snapshot().account.user_id
    }

    fn online(&self) -> bool {
        self.0.snapshot().connection.status == crate::state::ConnectionStatus::Online
    }

    fn cache(&self) -> &ImageCache {
        self.0.pictures()
    }

    fn publish(&self, f: Box<dyn FnOnce(&mut AvatarState) + Send>) {
        self.0.publish(move |s| f(&mut s.avatars));
    }

    fn spawn(&self, job: Job) {
        drop(self.0.spawn(async move {
            job.await;
            Ok(())
        }));
    }

    fn still_only(&self) -> bool {
        self.0.snapshot().profile.reduce_motion == crate::state::profile::MotionSetting::On
    }

    fn communities(&self) -> Vec<CommunityId> {
        let servers = self.0.snapshot().listed_servers();
        servers.into_iter().map(|s| s.id()).collect()
    }

    fn shared_communities(&self, user: UserId) -> Vec<CommunityId> {
        let s = self.0.snapshot();
        let first = [self.0.avatars().focus(), s.voice.call.community];
        let mut out: Vec<CommunityId> = first
            .into_iter()
            .flatten()
            .filter(|c| {
                s.members
                    .get(c)
                    .is_some_and(|m| m.iter().any(|m| m.user_id == user))
            })
            .collect();
        let mut rest: Vec<CommunityId> = s
            .members
            .iter()
            .filter(|(c, m)| !out.contains(c) && m.iter().any(|m| m.user_id == user))
            .map(|(c, _)| *c)
            .collect();
        rest.sort();
        out.dedup();
        out.extend(rest);
        out
    }

    fn members_of(&self, community: CommunityId) -> Vec<UserId> {
        self.0
            .snapshot()
            .members
            .get(&community)
            .map(|m| m.iter().map(|m| m.user_id).collect())
            .unwrap_or_default()
    }

    async fn dm_groups(&self) -> Vec<[u8; 16]> {
        let dms: HashSet<[u8; 16]> = self
            .0
            .snapshot()
            .dms
            .list
            .iter()
            .flatten()
            .map(|d| d.id.0)
            .collect();
        self.0
            .engine()
            .groups()
            .await
            .into_iter()
            .filter(|g| g.kind == 0 && g.community_id.is_none() && dms.contains(&g.target_id))
            .map(|g| g.group_id)
            .collect()
    }

    async fn process(&self, src: Vec<u8>, crop: Crop) -> Result<Processed, PictureRefused> {
        tokio::task::spawn_blocking(move || super::image::process(&src, crop))
            .await
            .unwrap_or(Err(PictureRefused::Undecodable))
    }

    async fn prepare(
        &self,
        plain: Vec<u8>,
        meta: PictureMeta,
    ) -> Result<([u8; 32], Vec<u8>), String> {
        let raw = core(&self.0, move |c| c.avatar_prepare(&plain, &meta)).await?;
        let v = Value::decode(&raw).map_err(|_| "E_CORE_DECODE".to_owned())?;
        let a = arr(&v, 3).map_err(|_| "E_CORE_DECODE".to_owned())?;
        let blob = bin32(&a[1]).map_err(|_| "E_CORE_DECODE".to_owned())?;
        let stored = a[2].as_bytes().ok_or("E_CORE_DECODE")?.to_vec();
        Ok((blob, stored))
    }

    async fn confirmed(&self, blob: [u8; 32], confirmed_ts: u64) -> Result<(), String> {
        core(&self.0, move |c| c.avatar_confirmed(&blob, confirmed_ts)).await
    }

    async fn cleared(&self) -> Result<(), String> {
        core(&self.0, |c| c.avatar_cleared()).await
    }

    async fn refs_ingest(&self, user: UserId, list: Vec<u8>) -> Result<(bool, bool), String> {
        let raw = core(&self.0, move |c| c.avatar_refs_ingest(&user.0, &list)).await?;
        Ok(bool_pair(&raw))
    }

    async fn history_ingest(&self, user: UserId) {
        let u = user.0;
        let Ok((_, history)) =
            crate::sync::trust::read_device_list_history(self.0.api(), &u, 1).await
        else {
            log::info!("avatars: a device-list history was not read: E_DEVICE_LIST_STALE");
            return;
        };
        let again = history.clone();
        match core(&self.0, move |c| c.avatar_history_ingest(&u, &history)).await {
            Ok(_) => {}
            // No list of the user is trusted here yet: offered again after one trust pass.
            Err(code) if code == "E_DEVICE_LIST_STALE" => {
                self.0.engine().refresh_trust().await;
                if let Err(code) = core(&self.0, move |c| c.avatar_history_ingest(&u, &again)).await
                {
                    log::info!("avatars: a device-list history was refused: {code}");
                }
            }
            Err(code) => log::info!("avatars: a device-list history was refused: {code}"),
        }
    }

    async fn picture_of(&self, target: AvatarTarget) -> Option<Sealed> {
        let raw = match target {
            AvatarTarget::User(u) => core(&self.0, move |c| c.avatar_of(&u.0)).await,
            AvatarTarget::Community(cm) => core(&self.0, move |c| c.icon_of(&cm.0)).await,
        };
        raw.ok().flatten().as_deref().and_then(sealed_of)
    }

    async fn own_export(&self) -> Option<String> {
        core(&self.0, |c| c.avatar_own_export())
            .await
            .ok()
            .flatten()
    }

    async fn own_blob(&self) -> Option<[u8; 32]> {
        self.own_export().await.as_deref().and_then(export_blob)
    }

    async fn own_restore(&self, value: String) -> Result<(), String> {
        core(&self.0, move |c| c.avatar_own_restore(&value)).await
    }

    async fn synced_record(&self) -> Option<String> {
        core(&self.0, |c| c.sync_setting_value(AVATAR_RECORD))
            .await
            .ok()
            .flatten()
    }

    async fn record_setting(&self, value: Option<String>) {
        let at = crate::features::sync::now_ms();
        let recorded = core(&self.0, move |c| {
            crate::features::sync::record_in(c, AVATAR_RECORD, value.as_deref(), at, None)
        })
        .await;
        match recorded {
            Ok(crate::features::sync::Recorded::Yes) => {
                crate::features::sync::noted_record(&self.0);
            }
            Ok(_) => {}
            Err(code) => log::info!("avatars: avatar.record was not recorded: {code}"),
        }
    }

    async fn pending_places(&self, places: Vec<[u8; 16]>) -> Vec<[u8; 16]> {
        core(&self.0, move |c| c.avatar_pending_places(&places))
            .await
            .unwrap_or_default()
    }

    async fn delivered(&self, place: [u8; 16], blob: Option<[u8; 32]>) {
        if let Err(code) = core(&self.0, move |c| c.avatar_delivered(&place, blob.as_ref())).await {
            log::info!("avatars: a delivery was not noted: {code}");
        }
    }

    async fn take_changes(&self) -> Option<Vec<u8>> {
        core(&self.0, |c| c.avatar_take_changes()).await.ok()
    }

    async fn send_community(
        &self,
        community: CommunityId,
        send: AvatarSend,
    ) -> Result<bool, String> {
        #[cfg(feature = "testing")]
        if self.0.avatars().hold_sends.load(Ordering::Acquire) {
            return Ok(false);
        }
        let c = community.0;
        let again = send.clone();
        let sealed = match core(&self.0, move |core| core.avatar_send(&c, send)).await {
            // The assets group is not held here yet: joined, then tried once more.
            Err(code) if code == "E_CORE_NOT_FOUND" => {
                let server = self.0.snapshot().listed_server(community);
                let server = server.ok_or("E_NETWORK")?;
                if let Err(e) = self.0.engine().ensure_assets_group(server).await {
                    return Err(e.code());
                }
                core(&self.0, move |core| core.avatar_send(&c, again)).await?
            }
            other => other?,
        };
        let Some(raw) = sealed else {
            return Ok(false);
        };
        let upload = Value::decode(&raw)
            .ok()
            .and_then(|v| crate::sync::assets::upload_of(&v).ok())
            .ok_or("E_CORE_DECODE")?;
        upload_post_ok(self.0.engine().post_uploads(vec![upload]).await)
    }

    async fn send_dm(&self, group: [u8; 16]) -> Result<bool, String> {
        #[cfg(feature = "testing")]
        if self.0.avatars().hold_sends.load(Ordering::Acquire) {
            return Ok(false);
        }
        let Some(request) = core(&self.0, |c| c.avatar_dm_request()).await? else {
            return Ok(false);
        };
        // Through the DM's outbox: `send_prepare` takes a type 9 only where this account posted, as class 1.
        self.0
            .engine()
            .send_with_trust_retry(group, zeroize::Zeroizing::new(request))
            .await
            .map(|_| true)
            .map_err(|e| e.code())
    }

    async fn put_avatar(&self, blob: [u8; 32], stored: Vec<u8>) -> Result<(), ApiError> {
        self.0.api().put_avatar(&blob, stored).await
    }

    async fn confirm_avatar(&self, blob: [u8; 32]) -> Result<(), ApiError> {
        self.0.api().confirm_avatar(&blob).await
    }

    async fn delete_avatar(&self, blob: [u8; 32]) -> Result<(), ApiError> {
        self.0.api().delete_avatar(&blob).await
    }

    async fn list_avatar(&self, user: UserId) -> Result<Vec<u8>, ApiError> {
        self.0.api().list_avatar(&user.0).await
    }
}

/// `[changed, needs_history]` (uint 0 or 1).
fn bool_pair(raw: &[u8]) -> (bool, bool) {
    Value::decode(raw)
        .ok()
        .and_then(|v| {
            let a = arr(&v, 2).ok()?;
            Some((uint(&a[0]).ok()? == 1, uint(&a[1]).ok()? == 1))
        })
        .unwrap_or((false, false))
}

/// The instance's picture downloads.
struct InstancePictures(Weak<Inner>);

#[async_trait::async_trait]
impl PictureFetch for InstancePictures {
    async fn get(
        &self,
        target: AvatarTarget,
        blob: [u8; 32],
        cap: u64,
    ) -> Result<Option<Vec<u8>>, ApiError> {
        let Some(inner) = self.0.upgrade() else {
            return Err(ApiError::local(0, "E_SYNC_STOPPED", ""));
        };
        let api = inner.api().clone();
        drop(inner);
        match target {
            AvatarTarget::User(u) => api.get_avatar(&u.0, &blob, cap).await,
            AvatarTarget::Community(c) => api.get_asset(&c.0, &blob, cap).await,
        }
    }
}

fn ports(inner: &Arc<Inner>) -> Arc<dyn Ports> {
    Arc::new(InnerPorts(inner.clone()))
}

// ---- the client's hooks -----------------------------------------------------------------------------------------------

/// Looks at the wants again (coalesced: one pump queued at a time), then starts the downloads it claimed; each
/// finished download looks again.
pub(crate) fn wake(inner: &Arc<Inner>) {
    let rt = inner.avatars();
    if rt.pump_queued.swap(true, Ordering::AcqRel) {
        return;
    }
    let me = inner.clone();
    drop(inner.spawn(async move {
        let rt = me.avatars().clone();
        rt.pump_queued.store(false, Ordering::Release);
        if me.engine().stopped() || !InnerPorts(me.clone()).online() {
            return Ok(());
        }
        let p = InnerPorts(me.clone());
        let fetcher: Arc<dyn PictureFetch> = Arc::new(InstancePictures(Arc::downgrade(&me)));
        for d in pump(&rt, &p).await {
            let (inner, rt, fetcher) = (me.clone(), rt.clone(), fetcher.clone());
            drop(me.spawn(async move {
                run_download(&rt, &InnerPorts(inner.clone()), fetcher.as_ref(), d).await;
                wake(&inner);
                Ok(())
            }));
        }
        Ok(())
    }));
}

/// The decoded picture of `blob` for the UI; a miss queues its decode (once its bytes are held here).
pub(crate) fn picture(inner: &Arc<Inner>, blob: &[u8; 32]) -> Option<Arc<Picture>> {
    let rt = inner.avatars().clone();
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
            _ => None,
        })
        .await
        .ok()
        .flatten();
        let rt = me.avatars();
        rt.end_decode(&blob);
        match decoded {
            Some(Ok(picture)) => {
                rt.keep_decoded(blob, picture, still_only && meta.animated);
                me.publish(|s| s.avatars.decoded = s.avatars.decoded.wrapping_add(1));
            }
            Some(Err(_)) => {
                log::info!("avatars: a cached picture did not decode and is marked bad");
                rt.mark_bad(blob, me.pictures());
            }
            None => {}
        }
        Ok(())
    }));
    None
}

/// The client started: the housekeeping timer (the picture cache keeps only what the state names).
pub(crate) fn start(inner: &Arc<Inner>) {
    let weak = Arc::downgrade(inner);
    drop(inner.spawn(async move {
        let mut tick = tokio::time::interval(HOUSEKEEPING);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        // The first tick is at once: the state names nothing yet, so it waits a whole period.
        tick.tick().await;
        loop {
            tick.tick().await;
            let Some(inner) = weak.upgrade() else {
                return Ok(());
            };
            if inner.engine().stopped() {
                return Ok(());
            }
            housekeeping(&inner).await;
        }
    }));
}

/// Drops every cached picture the state no longer names.
async fn housekeeping(inner: &Arc<Inner>) {
    let s = inner.snapshot();
    let a = &s.avatars;
    let mut named: HashSet<[u8; 32]> = a.users.values().map(|r| r.blob).collect();
    named.extend(a.icons.values().map(|r| r.blob));
    if let OwnPicture::Set(r) = a.own {
        named.insert(r.blob);
    }
    // The custom emoji ride the same cache: what the catalogs named this session stays.
    named.extend(crate::features::emoji::runtime::named_blobs(inner));
    let cache = inner.pictures().clone();
    let keep = named.clone();
    let _ = tokio::task::spawn_blocking(move || cache.retain(&keep)).await;
    inner.avatars().retained(&named);
}

/// A ready: the own record recovered, then the wants looked at again.
pub(crate) fn on_ready(inner: &Arc<Inner>) {
    let me = inner.clone();
    drop(inner.spawn(async move {
        let p = ports(&me);
        recover(me.avatars(), p.as_ref()).await;
        wake(&me);
        Ok(())
    }));
}

/// A group applied (or its outbox changed): the core's queue of avatar changes is taken and acted on (coalesced).
pub(crate) fn on_group_changed(inner: &Arc<Inner>) {
    let rt = inner.avatars();
    if rt.take_queued.swap(true, Ordering::AcqRel) {
        return;
    }
    let me = inner.clone();
    drop(inner.spawn(async move {
        let rt = me.avatars().clone();
        rt.take_queued.store(false, Ordering::Release);
        let p = ports(&me);
        let Some(raw) = p.take_changes().await else {
            return Ok(());
        };
        match changes_of(&raw) {
            Some(ch) if !ch.is_empty() => {
                apply_changes(&rt, &p, ch).await;
                wake(&me);
            }
            Some(_) => {}
            None => log::info!("avatars: the changes did not decode"),
        }
        Ok(())
    }));
}

/// Op 54 for `community`: the wanted members' lists are read again (at most every 2 s).
pub(crate) fn on_community_changed(inner: &Arc<Inner>, community: CommunityId) {
    let p = ports(inner);
    let rt = inner.avatars().clone();
    notice(&rt, &p, community);
}

/// `community`'s icon list or catalog was read: its icon is published again.
pub(crate) fn icon_changed(inner: &Arc<Inner>, community: CommunityId) {
    let me = inner.clone();
    drop(inner.spawn(async move {
        let p = ports(&me);
        publish_target(me.avatars(), p.as_ref(), AvatarTarget::Community(community)).await;
        // The catalog is read once the community's assets group is held, and a start's `recover` can have run before the
        // community list was known: the own record is sent to this community now when it is still owed (nothing otherwise).
        deliver_to(p.as_ref(), &[community], vec![community.0]).await;
        wake(&me);
        Ok(())
    }));
}

/// `community` was left: its icon is no longer shown.
pub(crate) fn community_forgotten(inner: &Arc<Inner>, community: CommunityId) {
    inner.publish(move |s| {
        s.avatars.icons.remove(&community);
    });
}

/// This account's own message of `kind` was stored in `group`: when it is a post (type 0) in a DM, the DM may now be
/// owed the own record (Jonas, 2026-12-15: the first post makes a DM count).
pub(crate) fn on_posted(inner: &Arc<Inner>, group: [u8; 16], kind: u8) {
    if kind != 0 {
        return;
    }
    let me = inner.clone();
    drop(inner.spawn(async move {
        // Only a DM's group: a channel's or a pairing group is never a place for a type 9.
        let p = ports(&me);
        if p.dm_groups().await.contains(&group) {
            deliver_to(p.as_ref(), &[], vec![group]).await;
        }
        Ok(())
    }));
}

/// The DM `group` was opened (the caller knows it is a DM's group): the own record goes to it when it is owed one.
/// `avatar_pending_places` never lists a DM this account has not posted in, so nothing reaches a DM someone else
/// opened until the first reply, and opening sends nothing of class 0.
pub(crate) fn dm_opened(inner: &Arc<Inner>, group: [u8; 16]) {
    let me = inner.clone();
    drop(inner.spawn(async move {
        let p = ports(&me);
        deliver_to(p.as_ref(), &[], vec![group]).await;
        Ok(())
    }));
}

/// Someone was added to a group DM (ruling F5): the own record goes to it again, so the newcomer gets it, but only
/// where this account has posted (`send_prepare` refuses a type 9 anywhere else).
pub(crate) fn dm_members_added(inner: &Arc<Inner>, group: [u8; 16]) {
    let me = inner.clone();
    drop(inner.spawn(async move {
        let p = ports(&me);
        let blob = p.own_blob().await;
        if blob.is_none() {
            return Ok(());
        }
        match p.send_dm(group).await {
            Ok(true) => p.delivered(group, blob).await,
            Ok(false) => {}
            Err(code) => log::info!("avatars: the own record was not sent to a grown DM: {code}"),
        }
        Ok(())
    }));
}

/// Another device changed `avatar.record` (applied by `features::sync`).
pub(crate) fn on_record_synced(inner: &Arc<Inner>, value: Option<String>) {
    let me = inner.clone();
    drop(inner.spawn(async move {
        let p = ports(&me);
        record_synced(me.avatars(), p.as_ref(), value).await;
        Ok(())
    }));
}

/// Sets this account's picture.
pub(crate) async fn set_own(
    inner: &Arc<Inner>,
    src: Vec<u8>,
    crop: Crop,
) -> Result<(), AvatarError> {
    let p = ports(inner);
    let out = set_own_with(inner.avatars(), p.as_ref(), src, crop).await;
    wake(inner);
    out
}

/// Feature `testing`: sets this account's picture from `made`, already processed (a picture the pipeline would never
/// make, such as one whose bytes do not decode).
#[cfg(feature = "testing")]
pub(crate) async fn set_own_made(inner: &Arc<Inner>, made: Processed) -> Result<(), AvatarError> {
    let p = ports(inner);
    let out = set_own_input(inner.avatars(), p.as_ref(), Input::Made(made)).await;
    wake(inner);
    out
}

/// Feature `testing`: holds (or lets go) every send of the own record.
#[cfg(feature = "testing")]
pub(crate) fn hold_sends(inner: &Arc<Inner>, hold: bool) {
    inner.avatars().hold_sends.store(hold, Ordering::Release);
}

/// Feature `testing`: whether `blob` is marked bad in the runtime.
#[cfg(feature = "testing")]
pub(crate) fn is_bad(inner: &Arc<Inner>, blob: &[u8; 32]) -> bool {
    lock(&inner.avatars().st).bad.contains(blob)
}

/// Removes this account's picture.
pub(crate) async fn remove_own(inner: &Arc<Inner>) -> Result<(), AvatarError> {
    let p = ports(inner);
    remove_own_with(inner.avatars(), p.as_ref()).await
}

// ---- server icons -------------------------------------------------------------------------------------------------------

/// Sets `community`'s icon: processed, sealed (`asset_prepare_icon`), `PUT` as a pending kind-1 reference, confirmed,
/// the icon list read again, its add (op 0) sent into the assets group; then the old icon's reference is deleted.
pub(crate) async fn set_icon(
    inner: &Arc<Inner>,
    community: CommunityId,
    src: Vec<u8>,
    crop: Crop,
) -> Result<(), AvatarError> {
    let p = InnerPorts(inner.clone());
    if !p.online() {
        return Err(AvatarError::Offline);
    }
    icon_step(&p, community, Some(SaveStep::Processing));
    let out = set_icon_steps(inner, &p, community, src, crop).await;
    icon_step(&p, community, None);
    out
}

/// Publishes where `community`'s icon save stands (`None`: it is over).
fn icon_step(p: &dyn Ports, community: CommunityId, step: Option<SaveStep>) {
    p.publish(Box::new(move |s| match step {
        Some(step) => {
            s.icon_saving.insert(community, step);
        }
        None => {
            s.icon_saving.remove(&community);
        }
    }));
}

async fn set_icon_steps(
    inner: &Arc<Inner>,
    p: &InnerPorts,
    community: CommunityId,
    src: Vec<u8>,
    crop: Crop,
) -> Result<(), AvatarError> {
    let c = community.0;
    let Processed { plain, meta } = p.process(src, crop).await.map_err(AvatarError::Refused)?;
    let server = inner.snapshot().listed_server(community);
    let server = server.ok_or(AvatarError::Offline)?;
    if let Err(e) = inner.engine().ensure_assets_group(server).await {
        log::info!("avatars: the assets group is not held: {}", e.code());
    }
    let old = p
        .picture_of(AvatarTarget::Community(community))
        .await
        .map(|s| s.blob);
    let kept = plain.clone();
    let at = crate::features::sync::now_ms();
    let prepared = core(inner, move |core| {
        core.asset_prepare_icon(&c, &plain, &meta, at)
    })
    .await
    .map_err(|code| core_error(&code))?;
    let (asset, blob, stored) = {
        let v = Value::decode(&prepared).map_err(|_| AvatarError::Failed)?;
        let a = arr(&v, 3).map_err(|_| AvatarError::Failed)?;
        (
            bin16(&a[0]).map_err(|_| AvatarError::Failed)?,
            bin32(&a[1]).map_err(|_| AvatarError::Failed)?,
            a[2].as_bytes().ok_or(AvatarError::Failed)?.to_vec(),
        )
    };
    let api = inner.api().clone();
    let withdraw = |deleted: bool| async move {
        if deleted {
            let _ = core(inner, move |core| core.asset_discard(&asset)).await;
        }
    };
    icon_step(p, community, Some(SaveStep::Uploading));
    if let Err(e) = api.put_icon(&c, &blob, stored).await {
        log::info!(
            "avatars: the icon upload was refused: status {} code {}",
            e.status,
            e.code
        );
        let deleted = (400..500).contains(&e.status) || api.delete_asset(&c, &blob).await.is_ok();
        withdraw(deleted).await;
        return Err(api_error(&e));
    }
    if let Err(e) = api.confirm_asset(&c, &blob).await {
        log::info!(
            "avatars: the icon confirm was refused: status {} code {}",
            e.status,
            e.code
        );
        let deleted = api.delete_asset(&c, &blob).await.is_ok();
        withdraw(deleted).await;
        return Err(api_error(&e));
    }
    let _ = crate::features::soundboard::refresh_list(inner, community).await;
    icon_step(p, community, Some(SaveStep::Sending));
    let mut tries = 0;
    let upload = loop {
        match core(inner, move |core| core.asset_send_add(&asset)).await {
            Ok(raw) => break raw,
            Err(code) if code == "E_CORE_STATE" && tries < 3 => {
                tries += 1;
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            Err(code) => {
                log::info!("avatars: the icon's add was not sealed: {code}");
                let deleted = api.delete_asset(&c, &blob).await.is_ok();
                withdraw(deleted).await;
                return Err(core_error(&code));
            }
        }
    };
    p.cache().put(&blob, &kept);
    inner.avatars().held(blob, meta);
    let upload = Value::decode(&upload)
        .ok()
        .and_then(|v| crate::sync::assets::upload_of(&v).ok())
        .ok_or(AvatarError::Failed)?;
    match inner.engine().post_uploads(vec![upload]).await.pop() {
        Some(Ok(resp)) => {
            if let Err(code) = core(inner, move |core| core.asset_send_confirm(&asset, &resp)).await
            {
                log::info!("avatars: the icon's add was not confirmed: {code}");
            }
        }
        Some(Err(e)) => {
            log::info!(
                "avatars: the icon's add was refused: status {} code {}",
                e.status,
                e.code
            );
            return Err(api_error(&e));
        }
        None => return Err(AvatarError::Failed),
    }
    if let Some(old) = old.filter(|o| *o != blob)
        && let Err(e) = api.delete_asset(&c, &old).await
    {
        log::info!(
            "avatars: the old icon was not deleted: status {} code {}",
            e.status,
            e.code
        );
    }
    let _ = crate::features::soundboard::refresh_list(inner, community).await;
    Ok(())
}

/// Removes `community`'s icon: its reference deleted, then the remove hint (op 1, kind 1) sent, then the list read.
pub(crate) async fn remove_icon(
    inner: &Arc<Inner>,
    community: CommunityId,
) -> Result<(), AvatarError> {
    let p = InnerPorts(inner.clone());
    if !p.online() {
        return Err(AvatarError::Offline);
    }
    let c = community.0;
    let Some(blob) = p
        .picture_of(AvatarTarget::Community(community))
        .await
        .map(|s| s.blob)
    else {
        let _ = crate::features::soundboard::refresh_list(inner, community).await;
        return Ok(());
    };
    if let Err(e) = inner.api().delete_asset(&c, &blob).await {
        log::info!(
            "avatars: the icon was not deleted: status {} code {}",
            e.status,
            e.code
        );
        return Err(api_error(&e));
    }
    let asset = dilla_core::assets::derive_asset_id(&c, &blob);
    match core(inner, move |core| {
        core.asset_send_remove(&c, &asset, dilla_core::assets::ASSET_KIND_ICON)
    })
    .await
    {
        Ok(raw) => {
            if let Some(upload) = Value::decode(&raw)
                .ok()
                .and_then(|v| crate::sync::assets::upload_of(&v).ok())
            {
                let _ = inner.engine().post_uploads(vec![upload]).await;
            }
        }
        Err(code) => log::info!("avatars: the icon's remove was not sealed: {code}"),
    }
    let _ = crate::features::soundboard::refresh_list(inner, community).await;
    Ok(())
}
