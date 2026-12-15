//! The pure rules of fetching pictures and asking for records: which downloads start next ([`fetch_plan`]), how long a
//! failed one waits ([`backoff_after`]), how long a device waits before it answers an op 4 ([`answer_delay`]), how
//! often a user's record is asked for ([`RequestBook`]) and how often an op 54 re-reads lists ([`Reread`]). Each is
//! a plain function or a small book over [`Instant`]s, so the tests give them exact times.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use crate::state::{CommunityId, UserId};
use crate::sync::api::ApiError;

use super::{AvatarTarget, FetchPriority};

/// The most picture downloads at once (spec § Client storage and cache).
pub const MAX_PICTURE_DOWNLOADS: usize = 4;
/// A failed download's first wait; it doubles per failure up to [`FETCH_BACKOFF_MAX`] (the soundboard's backoff).
pub const FETCH_BACKOFF_MIN: Duration = Duration::from_secs(5);
pub const FETCH_BACKOFF_MAX: Duration = Duration::from_secs(600);
/// The longest wait before a device that is not the owner answers an op 4 (spec § Delivery: 0 to 5 s at random).
pub const MAX_ANSWER_DELAY: Duration = Duration::from_secs(5);
/// A user's record is asked for (op 4) at most once in this long.
pub const REQUEST_EVERY: Duration = Duration::from_secs(60);
/// An op 4 names at most this many users.
pub const REQUEST_BATCH: usize = dilla_core::assets::MAX_RECORDS_REQUEST;
/// An op 54 re-reads a community's wanted members' lists at most once in this long (ruling R4).
pub const REREAD_EVERY: Duration = Duration::from_secs(2);

/// A wanted picture: whose, how urgently, and the blob its record names.
pub(crate) type Want = (AvatarTarget, FetchPriority, [u8; 32]);

/// The downloads to start at `now`, in order: by priority ([`FetchPriority::Own`] first), then the newest want first.
/// `wants` is in the order the wants were made, oldest first, each with the blob its record names. A blob held, bad,
/// downloading or waiting out its backoff is skipped, and so is a blob already planned; the plan never takes the
/// downloads past [`MAX_PICTURE_DOWNLOADS`] with those in flight.
pub(crate) fn fetch_plan(
    wants: &[Want],
    held: &HashSet<[u8; 32]>,
    bad: &HashSet<[u8; 32]>,
    in_flight: &HashSet<[u8; 32]>,
    backoff: &HashMap<[u8; 32], Instant>,
    now: Instant,
) -> Vec<(AvatarTarget, [u8; 32])> {
    let room = MAX_PICTURE_DOWNLOADS.saturating_sub(in_flight.len());
    let mut order: Vec<(usize, &Want)> = wants.iter().enumerate().collect();
    // Priority first; within one, the newer want (the larger index) first.
    order.sort_by(|(ia, a), (ib, b)| a.1.cmp(&b.1).then(ib.cmp(ia)));
    let mut planned: HashSet<[u8; 32]> = HashSet::new();
    let mut out = Vec::new();
    for (_, (target, _, blob)) in order {
        if out.len() >= room {
            break;
        }
        let waiting = backoff.get(blob).is_some_and(|next| now < *next);
        if held.contains(blob)
            || bad.contains(blob)
            || in_flight.contains(blob)
            || waiting
            || !planned.insert(*blob)
        {
            continue;
        }
        out.push((*target, *blob));
    }
    out
}

/// The wait after a download's `failures`-th failure (1 or more): [`FETCH_BACKOFF_MIN`] doubling up to
/// [`FETCH_BACKOFF_MAX`].
pub(crate) fn backoff_after(failures: u32) -> Duration {
    FETCH_BACKOFF_MIN
        .saturating_mul(1u32 << failures.clamp(1, 11).saturating_sub(1))
        .min(FETCH_BACKOFF_MAX)
}

/// The download route of a picture: `GET /v1/users/{id}/avatar/{blob}` or `GET /v1/communities/{id}/assets/{blob}`.
/// A seam (as the soundboard's `AssetFetch`), so the fetch rules are tested without an instance. `Ok(None)` is a `404`.
#[async_trait::async_trait]
pub(crate) trait PictureFetch: Send + Sync {
    async fn get(
        &self,
        target: AvatarTarget,
        blob: [u8; 32],
        cap: u64,
    ) -> Result<Option<Vec<u8>>, ApiError>;
}

/// How long a device waits before it answers an op 4 (ruling F3: `draw` is a random `u64` the caller takes from
/// getrandom): the owner's own device at once; any other uniformly over 0 to 5 s, in whole milliseconds.
pub(crate) fn answer_delay(own: bool, draw: u64) -> Duration {
    if own {
        return Duration::ZERO;
    }
    let span = MAX_ANSWER_DELAY.as_millis() as u64 + 1;
    Duration::from_millis(draw % span)
}

/// A random `u64` from the OS (0 when it has none: the answer then goes at once, which is still within the rule).
pub(crate) fn random_draw() -> u64 {
    let mut b = [0u8; 8];
    let _ = getrandom::fill(&mut b);
    u64::from_le_bytes(b)
}

/// When each user's record was last asked for (op 4).
#[derive(Default)]
pub(crate) struct RequestBook {
    last: HashMap<UserId, Instant>,
}

impl RequestBook {
    /// Of `users` (in order, each once), the first [`REQUEST_BATCH`] not asked for in the last [`REQUEST_EVERY`],
    /// marked asked at `now`.
    pub fn take(&mut self, users: &[UserId], now: Instant) -> Vec<UserId> {
        let mut out: Vec<UserId> = Vec::new();
        for u in users {
            if out.len() >= REQUEST_BATCH {
                break;
            }
            let due = self
                .last
                .get(u)
                .is_none_or(|t| now.saturating_duration_since(*t) >= REQUEST_EVERY);
            if due && !out.contains(u) {
                out.push(*u);
            }
        }
        for u in &out {
            self.last.insert(*u, now);
        }
        out
    }

    /// `user`'s record arrived: a later want of a new picture may ask again at once.
    pub fn forget(&mut self, user: UserId) {
        self.last.remove(&user);
    }
}

/// What an op 54 for a community does now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RereadAt {
    /// Re-read now.
    Now,
    /// A re-read is due at this time: wait for it.
    At(Instant),
    /// One is already waiting: this notice is folded into it.
    Folded,
}

/// The op 54 debounce (ruling R4): a community's wanted members' lists are re-read at most once in [`REREAD_EVERY`];
/// a notice inside that window schedules one re-read at its end, and any further notice folds into it.
#[derive(Default)]
pub(crate) struct Reread {
    last: HashMap<CommunityId, Instant>,
    waiting: HashSet<CommunityId>,
}

impl Reread {
    /// A notice for `community` at `now`. [`RereadAt::Now`] is taken as the re-read's start.
    pub fn notice(&mut self, community: CommunityId, now: Instant) -> RereadAt {
        if self.waiting.contains(&community) {
            return RereadAt::Folded;
        }
        match self.last.get(&community) {
            Some(t) if now.saturating_duration_since(*t) < REREAD_EVERY => {
                self.waiting.insert(community);
                RereadAt::At(*t + REREAD_EVERY)
            }
            _ => {
                self.last.insert(community, now);
                RereadAt::Now
            }
        }
    }

    /// The re-read scheduled by [`RereadAt::At`] starts at `now`.
    pub fn due(&mut self, community: CommunityId, now: Instant) {
        self.waiting.remove(&community);
        self.last.insert(community, now);
    }
}
