//! The sharer (Part C wave 4, Task 25): answers a newcomer's history request when every check passes.
//!
//! A request reaches this device by op 22 `history_wanted` ([`on_wanted`]) or, for a device that was offline, by
//! `GET /v1/history/requests` after a ready ([`on_ready`]). Each request is checked in this order; the first "no" drops it
//! silently, with its [`Outcome`] counted in diagnostics only:
//!
//! 1. this device may answer: `share_history` in a community channel (the role view, else the instance's own answer
//!    for the channel), participation in a DM or group DM (ruling R76: no permission bit there);
//! 2. the joiner's device is listed, unrevoked, in the joiner's signed device list this device trusts
//!    (`trusted_device_list`), read again from the instance first; a served list the core refused for one of the
//!    joiner's leaves (the trust refresh's unlisted users) or could not read fails this check too, because the core
//!    keeps the last list it accepted;
//! 3. the joiner's trust state is neither pending (never pinned, or a failed leaf) nor a changed key;
//! 4. the channel's policy depth is not 0 (off), and is one this client knows;
//! 5. in a DM or group DM only, every current member (the participants and every user holding a leaf of the group) has
//!    a history opt-in that is on (`history_opt_ins`, which fails closed). The joiner is exempt only when the core saw
//!    a commit add their device at the join epoch, the joiner holding no earlier leaf (`history_joined_at`): the
//!    instance names the joiner, and could otherwise name an existing member who opted out (`JOINER_NOT_NEW`);
//! 6. this device holds rows inside the depth (the bundle builds).
//!
//! Then, in order: claim, build, `PUT` every part as a history blob, read the group up to the joiner's join epoch, read
//! the opt-ins again as the last step (5: a withdrawal stops a share not yet sent), queue the type 7, wait until the
//! instance stored it, and report the request done. A withdrawal also fails a type 7 that is queued but not yet sent
//! (the "off" fails it in the core call that queues it), and the share counts as withdrawn. A 429 anywhere (the claim,
//! a part, the type 7) drops the request until the next signal or ready pass: nothing sleeps and nothing retries. Any
//! failure past the claim leaves the claim to lapse, and a share whose parts were not all stored never queues a type 7.
//! A request parked after its claim (its group held meanwhile) is answered again under this device's own claim while it
//! is live: the instance refuses a second claim of it then. Its claim is kept too while such a request, refused on that
//! replay for its joiner's list, waits for the list.
//!
//! Part keys stay in the core's zeroized answer and are never decoded here; errors and diagnostics carry codes only.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dilla_core::cbor::{Decoder, Encoder, decode_strict};
use dilla_core::client::ClientCore;
use dilla_core::identity::DeviceList;
use dilla_core::ids::DeviceId;
use zeroize::Zeroizing;

use crate::client::Inner;
use crate::features::roles::{perm, viewer_channel_bits};
use crate::features::server_admin::history_depth_of;
use crate::gateway::frames::{HistoryWantedFrame, Value};
use crate::http::routes::{self as r, NoBody, Raw};
use crate::state::dms::{OptIn, decode_opt_ins};
use crate::state::messages::{OutboxRow, decode_outbox};
use crate::state::{ChannelId, UserId, hex};
use crate::sync::GroupRow;
use crate::sync::api::{Identity, with_core};
use crate::sync::requests::random_idem;
use crate::sync::value::{Rows, at_least, bin16, uint};

/// The most groups of one channel a bundle names (the core's own bound).
const MAX_CHANNEL_GROUPS: usize = 64;
/// The longest a share waits for its type 7 to be stored when the claim's expiry is unknown or already near.
const STORE_WAIT_FLOOR: Duration = Duration::from_secs(5);

/// Why a request was answered or dropped: the only thing that leaves this module, as a code and a count.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Outcome {
    /// Every check passed, the type 7 was stored and the request reported done.
    Shared,
    /// Check 1, a community channel: this account does not hold `share_history` there.
    NoShareHistory,
    /// Check 1, a DM or group DM: this account is not one of its participants.
    NotAParticipant,
    /// This device holds no active text group of the channel.
    NoGroup,
    /// The channel's group may not show its stored messages yet (its removal feed is not read,
    /// [`crate::client::Inner::stored_access`]): nothing of it is shared, so no removed message leaves this device.
    RemovalsUnread,
    /// The group could not be read up to the joiner's join epoch.
    EpochBehind,
    /// Check 2: this device trusts no signed list of the joiner.
    JoinerListUntrusted,
    /// Check 2: the joiner's signed list does not name the joiner's device.
    JoinerDeviceUnlisted,
    /// Check 2: the joiner's signed list revokes the joiner's device.
    JoinerDeviceRevoked,
    /// Checks 2 and 3: the joiner's key changed and is not verified again.
    JoinerKeyChanged,
    /// Check 3: the joiner was never pinned, or a leaf of theirs failed its check.
    JoinerUntrusted,
    /// Check 4: the channel shares no history.
    PolicyOff,
    /// Check 4: the channel's depth is not one this client knows.
    PolicyUnknown,
    /// Check 5: a current member has no history opt-in that is on.
    OptInMissing,
    /// Check 5: a member's opt-in is not on, and the joiner the instance named is not one this device saw a commit add
    /// at the join epoch (an existing member, or a join from before this device recorded leaves): the joiner stayed
    /// among the members whose opt-in is needed.
    JoinerNotNew,
    /// Check 6: this device holds no row inside the depth that may go (an edit goes only with its message).
    NoRows,
    /// The claim was refused: another device holds it, or the request is done or expired.
    ClaimConflict,
    /// The claim was refused: this device may not answer it.
    ClaimForbidden,
    /// The claim was refused for the channel's or this sharer's limits.
    ClaimRateLimited,
    /// The request or its channel is gone.
    ClaimGone,
    /// The claim failed otherwise (the network, an undecodable answer).
    ClaimFailed,
    /// The bundle did not build.
    BuildFailed,
    /// A part was refused for this sharer's daily volume.
    UploadRateLimited,
    /// A part was not stored.
    UploadFailed,
    /// Check 5 again, after the parts: a member withdrew their opt-in before the type 7 was sent.
    OptInWithdrawn,
    /// The type 7 was not queued, or not stored.
    SendFailed,
    /// The type 7 was stored, but the request was not reported done.
    DoneFailed,
}

impl Outcome {
    /// The stable code the diagnostics slice counts the outcome under.
    pub fn code(self) -> &'static str {
        match self {
            Self::Shared => "SHARED",
            Self::NoShareHistory => "NO_SHARE_HISTORY",
            Self::NotAParticipant => "NOT_A_PARTICIPANT",
            Self::NoGroup => "NO_GROUP",
            Self::RemovalsUnread => "REMOVALS_UNREAD",
            Self::EpochBehind => "EPOCH_BEHIND",
            Self::JoinerListUntrusted => "JOINER_LIST_UNTRUSTED",
            Self::JoinerDeviceUnlisted => "JOINER_DEVICE_UNLISTED",
            Self::JoinerDeviceRevoked => "JOINER_DEVICE_REVOKED",
            Self::JoinerKeyChanged => "JOINER_KEY_CHANGED",
            Self::JoinerUntrusted => "JOINER_UNTRUSTED",
            Self::PolicyOff => "POLICY_OFF",
            Self::PolicyUnknown => "POLICY_UNKNOWN",
            Self::OptInMissing => "OPT_IN_MISSING",
            Self::JoinerNotNew => "JOINER_NOT_NEW",
            Self::NoRows => "NO_ROWS",
            Self::ClaimConflict => "CLAIM_CONFLICT",
            Self::ClaimForbidden => "CLAIM_FORBIDDEN",
            Self::ClaimRateLimited => "CLAIM_RATE_LIMITED",
            Self::ClaimGone => "CLAIM_GONE",
            Self::ClaimFailed => "CLAIM_FAILED",
            Self::BuildFailed => "BUILD_FAILED",
            Self::UploadRateLimited => "UPLOAD_RATE_LIMITED",
            Self::UploadFailed => "UPLOAD_FAILED",
            Self::OptInWithdrawn => "OPT_IN_WITHDRAWN",
            Self::SendFailed => "SEND_FAILED",
            Self::DoneFailed => "DONE_FAILED",
        }
    }
}

/// One history request, as op 22 or `GET /v1/history/requests` named it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Wanted {
    pub request_id: [u8; 16],
    pub channel_id: [u8; 16],
    pub joiner_user: [u8; 16],
    pub joiner_device: [u8; 16],
    pub join_epoch: u64,
    /// The channel's depth on the wire, when the list named it; op 22 does not, so the policy is read.
    pub depth_wire: Option<u64>,
}

impl From<HistoryWantedFrame> for Wanted {
    fn from(f: HistoryWantedFrame) -> Self {
        Self {
            request_id: f.request_id,
            channel_id: f.channel_id,
            joiner_user: f.joiner_user,
            joiner_device: f.joiner_device,
            join_epoch: f.join_epoch,
            depth_wire: None,
        }
    }
}

/// `GET /v1/history/requests`: `[[request_id, channel_id, joiner_user, joiner_device, join_epoch, depth_days]]`. A row
/// that does not read is skipped, never guessed at.
pub(crate) fn decode_requests(raw: &[u8]) -> Vec<Wanted> {
    let Ok(rows) = Rows::of(raw) else {
        return Vec::new();
    };
    rows.iter()
        .filter_map(|row| {
            let a = at_least(row, 6).ok()?;
            Some(Wanted {
                request_id: bin16(&a[0]).ok()?,
                channel_id: bin16(&a[1]).ok()?,
                joiner_user: bin16(&a[2]).ok()?,
                joiner_device: bin16(&a[3]).ok()?,
                join_epoch: uint(&a[4]).ok()?,
                depth_wire: Some(uint(&a[5]).ok()?),
            })
        })
        .collect()
}

/// The joiner's row of the core's `trust_state`: a changed key and a stored block code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TrustRow {
    pub changed: bool,
    pub blocked: Option<String>,
}

/// `user`'s row of the core's `trust_state` (`[[user, umk, first_seen, verified, changed_umk|null, block|null]]`);
/// `Err` when the answer does not read (the caller fails closed).
fn trust_row(raw: &[u8], user: &[u8; 16]) -> Result<Option<TrustRow>, ()> {
    let rows = Rows::of(raw).map_err(|_| ())?;
    for row in rows.iter() {
        let a = at_least(row, 6).map_err(|_| ())?;
        if bin16(&a[0]).map_err(|_| ())? != *user {
            continue;
        }
        let changed = !matches!(a[4], Value::Null);
        let blocked = match &a[5] {
            Value::Null => None,
            Value::Text(code) => Some(code.clone()),
            _ => return Err(()),
        };
        return Ok(Some(TrustRow { changed, blocked }));
    }
    Ok(None)
}

/// What the checks read, gathered before they run (so the order and the verdicts are one pure function).
pub(crate) struct Facts<'a> {
    /// The channel is a DM or group DM.
    pub dm: bool,
    /// A community channel: this account's bits there, `None` when unknown (fails closed).
    pub bits: Option<u64>,
    /// A DM or group DM: this account is a participant.
    pub participant: bool,
    pub joiner_device: [u8; 16],
    /// The joiner's signed list this device trusts (`trusted_device_list`). It is the last list the core accepted: a
    /// newer list the core refused for one of the joiner's leaves stays out of it, so the two flags below say so.
    pub list: Option<&'a DeviceList>,
    /// The trust refresh just read the joiner's served list and the core refused it with a leaf verdict (unlisted,
    /// revoked, a bad credential or tier): the served list no longer vouches for a leaf of theirs.
    pub list_refused: bool,
    /// The trust refresh could not read the joiner's served list, or the core never accepted one.
    pub list_pending: bool,
    /// The joiner's trust row; `None` when the core never pinned them.
    pub trust: Option<&'a TrustRow>,
    /// The channel's depth (`-1` all, `0` off, a day count); `None` when unknown.
    pub depth: Option<i64>,
    /// A DM or group DM: the core saw a commit add the joiner's device at the join epoch, the joiner holding no earlier
    /// leaf (`history_joined_at`). Only then is the joiner left out of `required`.
    pub joiner_new: bool,
    /// A DM or group DM: the users whose opt-in must be on.
    pub required: &'a BTreeSet<[u8; 16]>,
    pub opt_ins: &'a [OptIn],
}

/// Checks 1 to 5, in order: the depth to build at, or the first "no".
pub(crate) fn eligible(f: &Facts<'_>) -> Result<i64, Outcome> {
    // 1. Who may answer.
    if f.dm {
        if !f.participant {
            return Err(Outcome::NotAParticipant);
        }
    } else if f
        .bits
        .is_none_or(|b| b & u64::from(perm::SHARE_HISTORY) == 0)
    {
        return Err(Outcome::NoShareHistory);
    }
    // 2. The joiner's device in the joiner's signed list.
    let Some(list) = f.list else {
        return Err(if f.trust.is_some_and(|t| t.changed) {
            Outcome::JoinerKeyChanged
        } else {
            Outcome::JoinerListUntrusted
        });
    };
    if f.trust.is_some_and(|t| t.changed) {
        return Err(Outcome::JoinerKeyChanged);
    }
    if f.list_refused {
        return Err(Outcome::JoinerDeviceUnlisted);
    }
    if f.list_pending {
        return Err(Outcome::JoinerListUntrusted);
    }
    match list.lookup(&DeviceId::from_bytes(f.joiner_device)) {
        None => return Err(Outcome::JoinerDeviceUnlisted),
        Some(entry) if entry.revoked_at.is_some() => return Err(Outcome::JoinerDeviceRevoked),
        Some(_) => {}
    }
    // 3. The joiner's trust state: pinned, not changed, nothing blocked.
    match f.trust {
        None => return Err(Outcome::JoinerUntrusted),
        Some(t) if t.changed || t.blocked.as_deref() == Some("E_UMK_CHANGED") => {
            return Err(Outcome::JoinerKeyChanged);
        }
        Some(t) if t.blocked.is_some() => return Err(Outcome::JoinerUntrusted),
        Some(_) => {}
    }
    // 4. The policy.
    let depth = match f.depth {
        None => return Err(Outcome::PolicyUnknown),
        Some(0) => return Err(Outcome::PolicyOff),
        Some(d) => d,
    };
    // 5. Every current member opted in (DMs and group DMs only).
    if f.dm && !all_opted_in(f.required, f.opt_ins) {
        // A joiner the core never saw join is kept among the required members: when that leaves the set short of an
        // opt-in, the instance named someone who is not new (or this device cannot tell), and nothing is shared.
        return Err(if f.joiner_new {
            Outcome::OptInMissing
        } else {
            Outcome::JoinerNotNew
        });
    }
    Ok(depth)
}

/// Every user of `required` has an opt-in that is on; an empty set is never "all" (fail closed).
pub(crate) fn all_opted_in(required: &BTreeSet<[u8; 16]>, opt_ins: &[OptIn]) -> bool {
    !required.is_empty()
        && required
            .iter()
            .all(|u| opt_ins.iter().any(|o| o.user.0 == *u && o.on))
}

/// The requests kept for their joiners' lists ([`Sharer::wait_for_list`]).
#[derive(Default)]
struct ForLists {
    /// Each request that may be answered again, with how often it was kept. At most [`PARKED_MAX`].
    waiting: HashMap<[u8; 16], (Wanted, u8)>,
    /// The requests that spent their [`LIST_REPLAYS`] this start: dropped from `waiting`, never kept again. A request
    /// is kept only while `waiting` and `spent` together hold fewer than [`SPENT_MAX`], so every kept one has room here.
    spent: HashSet<[u8; 16]>,
}

/// The sharer's memory: the requests being worked on, and what waits for a group's outbox to change.
#[derive(Default)]
pub(crate) struct Sharer {
    busy: Mutex<HashSet<[u8; 16]>>,
    /// Requests stopped only because their group's stored messages could not be read yet (the start's feed read, a
    /// feed retry: [`Outcome::RemovalsUnread`]), by request: answered again, every check run anew, when the gate
    /// releases a group ([`on_released`]). At most [`PARKED_MAX`].
    parked: Mutex<HashMap<[u8; 16], Wanted>>,
    /// Requests refused only because the joiner's signed list could not be read or was never accepted yet
    /// ([`Outcome::JoinerListUntrusted`]), by request, with how often: answered again, every check run anew, once a
    /// trust pass takes that joiner's list ([`on_lists_taken`]), at most [`LIST_REPLAYS`] times a start. At most
    /// [`PARKED_MAX`]. One that spent its replays is dropped and remembered as spent (at most [`SPENT_MAX`] a start), so
    /// a later refusal does not start it again.
    for_list: Mutex<ForLists>,
    /// The newest request of each channel that came while the lists are the last start's ([`on_wanted`]). At most
    /// [`PARKED_MAX`].
    early: Mutex<HashMap<[u8; 16], Wanted>>,
    /// This device's own claims, by request: the claim's expiry (unix seconds by the instance's clock), recorded from
    /// the instance's `200` to this device's claim and nothing else. A request parked after its claim
    /// ([`still_readable`]) is answered again under it ([`claim_once`]): the instance refuses a second claim while this
    /// one is live (409). Forgotten on every outcome but a park or a wait for the joiner's list ([`Sharer::settle`]),
    /// and once it lapsed; one near its expiry is waited out before the request is claimed again.
    claimed: Mutex<HashMap<[u8; 16], u64>>,
    /// Woken whenever a group's rows or outbox changed: a share waiting for its type 7 to be stored looks again.
    changed: tokio::sync::Notify,
    #[cfg(feature = "testing")]
    hold: HoldSlot,
    /// Feature `testing`: a share whose type 7 was stored waits here before it reports the request done.
    #[cfg(feature = "testing")]
    done_hold: HoldSlot,
}

/// This device's kept claim of a request ([`Sharer::own_claim`]), each with its expiry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OwnClaim {
    /// Live past [`STORE_WAIT_FLOOR`]: the share goes on under it.
    Live(u64),
    /// Still live, but within [`STORE_WAIT_FLOOR`] of its expiry: too near to finish under, and the instance answers a
    /// second claim 409 until it lapses.
    Lapsing(u64),
    None,
}

impl Sharer {
    fn begin(&self, request: [u8; 16]) -> bool {
        self.busy
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(request)
    }

    fn end(&self, request: [u8; 16]) {
        self.busy
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&request);
    }

    /// Keeps `w` until this start's lists are read, in place of an older one of its channel. Whether it is the first: then
    /// somebody has to wait for the lists.
    fn keep_early(&self, w: Wanted) -> bool {
        let mut early = self
            .early
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let first = early.is_empty();
        if early.len() < PARKED_MAX || early.contains_key(&w.channel_id) {
            early.insert(w.channel_id, w);
        }
        first
    }

    fn take_early(&self) -> Vec<Wanted> {
        let mut early = self
            .early
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        std::mem::take(&mut *early).into_values().collect()
    }

    /// Keeps `w` to answer again once its group may be read (`park`), or forgets it (any other outcome).
    /// Kept without the depth the request named: a moderator may narrow the channel's history while it waits, so the
    /// replay reads the policy again ([`policy`], which fails closed as `PolicyUnknown` when it does not read).
    /// Whether it was kept (none is past [`PARKED_MAX`]).
    fn park(&self, w: Wanted, park: bool) -> bool {
        let mut parked = self
            .parked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !park {
            parked.remove(&w.request_id);
            return false;
        }
        if parked.len() >= PARKED_MAX && !parked.contains_key(&w.request_id) {
            return false;
        }
        parked.insert(
            w.request_id,
            Wanted {
                depth_wire: None,
                ..w
            },
        );
        true
    }

    /// Keeps `w` to answer again once a trust pass takes its joiner's list (`wait`), up to [`LIST_REPLAYS`] times a
    /// start, or forgets it (any other outcome). One refused a further time once its replays are spent is dropped and
    /// remembered as spent; a spent one is never kept again this start. A new one is kept only while there is room
    /// among the waiting ([`PARKED_MAX`]) and the spent ([`SPENT_MAX`]). Whether it was kept.
    fn wait_for_list(&self, w: Wanted, wait: bool) -> bool {
        let mut lists = self
            .for_list
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let ForLists { waiting, spent } = &mut *lists;
        if !wait {
            waiting.remove(&w.request_id);
            return false;
        }
        if spent.contains(&w.request_id) {
            return false;
        }
        let tries = match waiting.get(&w.request_id) {
            Some((_, n)) => *n,
            None if waiting.len() >= PARKED_MAX || waiting.len() + spent.len() >= SPENT_MAX => {
                return false;
            }
            None => 0,
        };
        if tries >= LIST_REPLAYS {
            waiting.remove(&w.request_id);
            spent.insert(w.request_id);
            return false;
        }
        let kept = Wanted {
            depth_wire: None,
            ..w
        };
        waiting.insert(w.request_id, (kept, tries + 1));
        true
    }

    /// The requests that wait for the list of one of `users`, copied to be answered again. They stay kept until their
    /// replay settles ([`Sharer::settle`]): a refusal for the same reason counts one more try
    /// ([`Sharer::wait_for_list`]), any other outcome forgets them. A replay that finds the request already being
    /// worked on ([`answer`]) does nothing: that lists-taken signal is lost for it. If the running task is refused for
    /// the list, the request waits for a later trust pass that takes the list, or for the next ready; nothing is shared
    /// meanwhile (fails closed).
    fn take_for_lists(&self, users: &HashSet<[u8; 16]>) -> Vec<Wanted> {
        let lists = self
            .for_list
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        lists
            .waiting
            .values()
            .map(|(w, _)| *w)
            .filter(|w| users.contains(&w.joiner_user))
            .collect()
    }

    /// What `outcome` leaves of `w`: kept, with its claim, when it is parked ([`Outcome::RemovalsUnread`]) or kept for
    /// its joiner's list ([`Outcome::JoinerListUntrusted`]); else the request and its claim are forgotten.
    ///
    /// A first try is refused for the list before it claims, but a request parked after its claim is answered again on
    /// the release with every check, and that replay may be refused for the list (the trust refresh finds the joiner's
    /// list not read yet). It then waits for the list instead of the gate, and its claim goes with it: the instance
    /// answers a second claim of this device's own live one 409, so claiming again on the list replay would end it as
    /// `ClaimConflict`. It is not kept parked too: a release would answer it again, refused for the list each time,
    /// past [`LIST_REPLAYS`]. Spent, or not kept for want of room, it forgets its claim (the claim lapses at the
    /// instance).
    fn settle(&self, w: Wanted, outcome: Outcome) {
        let waits = self.wait_for_list(w, outcome == Outcome::JoinerListUntrusted);
        if !self.park(w, outcome == Outcome::RemovalsUnread) && !waits {
            self.claimed
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&w.request_id);
        }
    }

    /// This device's claim of `request` while it is live at `now` past [`STORE_WAIT_FLOOR`]: its expiry.
    #[cfg(test)]
    fn live_claim(&self, request: [u8; 16], now: u64) -> Option<u64> {
        match self.own_claim(request, now) {
            OwnClaim::Live(expires) => Some(expires),
            OwnClaim::Lapsing(_) | OwnClaim::None => None,
        }
    }

    /// This device's kept claim of `request` at `now`: live past [`STORE_WAIT_FLOOR`], live but within it (kept: the
    /// instance refuses a second claim until it lapses), or none (a lapsed claim is forgotten).
    fn own_claim(&self, request: [u8; 16], now: u64) -> OwnClaim {
        let mut claimed = self
            .claimed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(&expires) = claimed.get(&request) else {
            return OwnClaim::None;
        };
        if expires > now.saturating_add(STORE_WAIT_FLOOR.as_secs()) {
            return OwnClaim::Live(expires);
        }
        if expires > now {
            return OwnClaim::Lapsing(expires);
        }
        claimed.remove(&request);
        OwnClaim::None
    }

    /// The instance answered this device's claim of `request` with `expires`.
    fn claimed_now(&self, request: [u8; 16], expires: u64) {
        self.claimed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(request, expires);
    }

    /// The parked requests, taken out (each is parked again if it is still blocked).
    fn take_parked(&self) -> Vec<Wanted> {
        self.parked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .drain()
            .map(|(_, w)| w)
            .collect()
    }

    #[cfg(test)]
    fn claims(&self) -> Vec<([u8; 16], u64)> {
        self.claimed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .map(|(r, e)| (*r, *e))
            .collect()
    }

    #[cfg(test)]
    fn parked(&self) -> Vec<[u8; 16]> {
        self.parked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .keys()
            .copied()
            .collect()
    }

    /// A group's rows or outbox changed (the engine's hook).
    pub(crate) fn group_changed(&self) {
        self.changed.notify_waiters();
    }

    #[cfg(feature = "testing")]
    pub(crate) fn hold(&self) -> Hold {
        self.hold.set()
    }

    #[cfg(feature = "testing")]
    pub(crate) fn hold_done(&self) -> Hold {
        self.done_hold.set()
    }
}

#[cfg(feature = "testing")]
struct HoldState {
    reached: tokio::sync::watch::Sender<u32>,
    open: tokio::sync::watch::Sender<bool>,
}

/// Feature `testing`: where a task may be held until a test releases it ([`Hold`]).
#[cfg(feature = "testing")]
#[derive(Default)]
pub(crate) struct HoldSlot(Mutex<Option<Arc<HoldState>>>);

#[cfg(feature = "testing")]
impl HoldSlot {
    /// From now on, a task reaching [`Self::wait`] waits until the answered hold is released.
    pub(crate) fn set(&self) -> Hold {
        let state = Arc::new(HoldState {
            reached: tokio::sync::watch::channel(0).0,
            open: tokio::sync::watch::channel(false).0,
        });
        *self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(state.clone());
        Hold(state)
    }

    /// Waits while a hold is set and not released.
    pub(crate) async fn wait(&self) {
        let held = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if let Some(state) = held {
            let mut open = state.open.subscribe();
            state.reached.send_modify(|n| *n += 1);
            let _ = open.wait_for(|o| *o).await;
        }
    }
}

/// Feature `testing`: holds a task at a fixed point until released: a share between its uploaded parts and its last
/// opt-in read ([`super::History::hold_before_send`]), a share between its stored type 7 and its `done`
/// ([`super::History::hold_before_done`]), a newcomer's import before it reads the request
/// ([`super::History::hold_before_receive`]).
#[cfg(feature = "testing")]
pub struct Hold(Arc<HoldState>);

#[cfg(feature = "testing")]
impl Hold {
    /// Waits until a share reached the hold.
    pub async fn reached(&self) {
        let mut rx = self.0.reached.subscribe();
        let _ = rx.wait_for(|n| *n > 0).await;
    }

    /// Lets every held share, and every later one, go on.
    pub fn release(&self) {
        self.0.open.send_replace(true);
    }
}

/// Counts `outcome` in the diagnostics slice.
fn record(inner: &Inner, outcome: Outcome) {
    let code = outcome.code();
    inner.publish(move |s| {
        *s.diagnostics
            .history_shares
            .entry(code.to_owned())
            .or_default() += 1;
    });
}

/// op 22: one request, answered on its own task.
/// While the lists are the last start's it waits for this start's, with the newest of the other channels. One left out
/// is asked for with every open request by the ready's own work, which waits too ([`on_ready`]). The instance names 100 of
/// them at most: one beyond waits for the next ready, or for another device.
pub(crate) fn on_wanted(inner: &Arc<Inner>, wanted: HistoryWantedFrame) {
    let inner2 = inner.clone();
    if inner.socket_requests().only_names() {
        if inner.sharer().keep_early(wanted.into()) {
            drop(inner.spawn(async move {
                inner2.socket_requests().confirmed().await;
                for wanted in inner2.sharer().take_early() {
                    answer(&inner2, wanted).await;
                }
                Ok::<(), crate::ClientError>(())
            }));
        }
        return;
    }
    drop(inner.spawn(async move {
        answer(&inner2, wanted.into()).await;
        Ok::<(), crate::ClientError>(())
    }));
}

/// How long to wait before the open requests are read again when the instance failed to answer.
const READ_AGAIN: [std::time::Duration; 2] = [
    std::time::Duration::from_secs(5),
    std::time::Duration::from_secs(30),
];

/// After a ready: the open requests this device may answer, one at a time.
pub(crate) fn on_ready(inner: &Arc<Inner>) {
    let inner2 = inner.clone();
    drop(inner.spawn(async move {
        let mut again = READ_AGAIN.iter();
        let raw = loop {
            match socket(&inner2, "GET", "/v1/history/requests".to_owned(), None).await {
                Some((200, raw)) => break raw,
                None | Some((500.., _)) => match again.next() {
                    Some(wait) => tokio::time::sleep(*wait).await,
                    None => return Ok(()),
                },
                _ => return Ok(()),
            }
        };
        for wanted in decode_requests(&raw) {
            answer(&inner2, wanted).await;
        }
        Ok::<(), crate::ClientError>(())
    }));
}

/// The most requests kept for a group that cannot be read yet ([`Sharer::park`]); more are left to the next ready.
const PARKED_MAX: usize = 64;
/// How often in a start a request refused for its joiner's list is answered again when that list is taken.
const LIST_REPLAYS: u8 = 3;
/// The most requests a start remembers as spent ([`Sharer::wait_for_list`]).
const SPENT_MAX: usize = 4 * PARKED_MAX;

/// The gate released a group ([`crate::client::Inner::removals_released`] moved): every request parked as
/// [`Outcome::RemovalsUnread`] is answered again, one at a time, with every check.
pub(crate) fn on_released(inner: &Arc<Inner>) {
    let parked = inner.sharer().take_parked();
    if parked.is_empty() {
        return;
    }
    let inner2 = inner.clone();
    drop(inner.spawn(async move {
        for wanted in parked {
            answer(&inner2, wanted).await;
        }
        Ok::<(), crate::ClientError>(())
    }));
}

/// A trust pass took the signed lists of `users`: the requests refused only because one of their lists was not
/// trusted yet are answered again, every check run anew ([`Sharer::wait_for_list`]).
pub(crate) fn on_lists_taken(inner: &Arc<Inner>, users: &HashSet<[u8; 16]>) {
    let waiting = inner.sharer().take_for_lists(users);
    if waiting.is_empty() {
        return;
    }
    let inner2 = inner.clone();
    drop(inner.spawn(async move {
        for wanted in waiting {
            answer(&inner2, wanted).await;
        }
        Ok::<(), crate::ClientError>(())
    }));
}

/// One request, start to end, unless another task is already on it. A request stopped only because its group cannot
/// be read yet is parked for the next release ([`on_released`]).
async fn answer(inner: &Arc<Inner>, wanted: Wanted) {
    let sharer = inner.sharer().clone();
    if !sharer.begin(wanted.request_id) {
        return;
    }
    // Whether this account may share is asked of this start's own lists, and no claim leaves before them: the request
    // waits for them, as one refused now would be forgotten until the next ready.
    inner.socket_requests().confirmed().await;
    let outcome = share(inner, &sharer, &wanted).await;
    sharer.settle(wanted, outcome);
    sharer.end(wanted.request_id);
    record(inner, outcome);
}

/// One socket request: its status and body, `None` when it was not answered.
pub(super) async fn socket(
    inner: &Inner,
    method: &'static str,
    route: String,
    body: Option<Vec<u8>>,
) -> Option<(u16, Vec<u8>)> {
    let idem = if method == "GET" {
        None
    } else {
        Some(random_idem()?)
    };
    let answer = inner
        .socket_requests()
        .request(
            method,
            route,
            Zeroizing::new(body.unwrap_or_default()),
            idem,
        )
        .await
        .ok()?;
    Some((answer.status, answer.body))
}

/// The checks, then the share: the outcome to count.
async fn share(inner: &Arc<Inner>, sharer: &Sharer, w: &Wanted) -> Outcome {
    let engine = inner.engine().clone();
    let channel = ChannelId(w.channel_id);
    let held: Vec<GroupRow> = engine
        .groups()
        .await
        .into_iter()
        .filter(|g| g.kind == 0 && g.target_id == w.channel_id)
        .collect();
    let Some(active) = held.iter().find(|g| g.state == 2).cloned() else {
        return Outcome::NoGroup;
    };
    if inner.stored_access(&active) != crate::client::StoredAccess::Read {
        return Outcome::RemovalsUnread;
    }
    let g = active.group_id;
    let dm = active.community_id.is_none();

    // Check 1 first: nothing is read from the instance for a request this device may not answer.
    let (bits, participant) = if dm {
        (None, participant(inner, channel).await)
    } else {
        (channel_bits(inner, channel).await, false)
    };
    if dm && !participant {
        return Outcome::NotAParticipant;
    }
    if !dm && bits.is_none_or(|b| b & u64::from(perm::SHARE_HISTORY) == 0) {
        return Outcome::NoShareHistory;
    }

    // The joiner's leaf is in the group from its join epoch on; read up to it, then the group's signed lists again.
    if !reached(&engine, g, w.join_epoch).await {
        return Outcome::EpochBehind;
    }
    engine.refresh_group_trust(g).await;
    let depth = match w.depth_wire {
        Some(wire) => history_depth_of(wire),
        None => policy(inner, channel).await,
    };
    // What the refresh just learnt of the joiner's served list (the core keeps the last list it accepted).
    let memory = crate::sync::trust::annotations_of(&engine).await;
    let Ok(facts) = read_facts(inner, g, w, dm).await else {
        return Outcome::JoinerUntrusted;
    };
    // A DM's opt-ins that do not read (this device's outbox or its own identity included) withdraw nothing less than
    // an "off" does: they are counted as one, never as a fact about the joiner.
    let Ok(opt_ins) = facts.opt_ins else {
        return Outcome::OptInWithdrawn;
    };
    let required = if dm {
        required_members(
            inner,
            channel,
            &facts.leaf_users,
            w.joiner_user,
            facts.joiner_new,
        )
    } else {
        BTreeSet::new()
    };
    let depth = match eligible(&Facts {
        dm,
        bits,
        participant,
        joiner_device: w.joiner_device,
        list: facts.list.as_ref(),
        list_refused: memory.unlisted.contains(&w.joiner_user),
        list_pending: memory.pending.contains(&w.joiner_user),
        trust: facts.trust.as_ref(),
        depth,
        joiner_new: facts.joiner_new,
        required: &required,
        opt_ins: &opt_ins,
    }) {
        Ok(depth) => depth,
        Err(no) => return no,
    };

    // Check 6: the rows inside the depth that may go (a build that finds none is E_CORE_NOT_FOUND). Its bundle is
    // dropped: the one sent is built after the claim (claim, then build).
    let Some(max_part) = max_part(inner).await else {
        return Outcome::BuildFailed;
    };
    let groups = group_list(&held);
    match build(inner, w.request_id, &groups, depth, max_part).await {
        Ok(_) => {}
        Err("E_CORE_NOT_FOUND") => return Outcome::NoRows,
        Err(_) => return Outcome::BuildFailed,
    }

    // Claim.
    let expires = match claim_once(inner, sharer, w.request_id).await {
        Ok(expires) => expires,
        Err(no) => return no,
    };
    // The group may have been held since the first check (a feed read failed, it moved): nothing is built of it. And
    // once more in the core call that queues the type 7 ([`crate::client::StoredCheck::readable_in`]).
    let check = match still_readable(inner, g).await {
        Ok(check) => check,
        Err(no) => return no,
    };
    // Build. From here on any failure leaves the claim to lapse.
    let built = match build(inner, w.request_id, &groups, depth, max_part).await {
        Ok(built) => built,
        Err("E_CORE_NOT_FOUND") => return Outcome::NoRows,
        Err(_) => return Outcome::BuildFailed,
    };
    // Every part is stored before the type 7 exists: the drain may send it at once.
    let parts_bytes = match upload(inner, w, &built).await {
        Ok(bytes) => bytes,
        Err(no) => return no,
    };

    #[cfg(feature = "testing")]
    sharer.hold.wait().await;

    // The joiner holds the group from its join epoch on: the type 7 is sealed at or after it. This may read the group
    // on, applying newer opt-ins, so it runs before the last opt-in read.
    if !reached(&engine, g, w.join_epoch).await {
        return Outcome::EpochBehind;
    }
    // Check 5 again, the last step before the type 7 is queued: a member who withdrew stops a share not yet sent, this
    // account's withdrawal included while it still waits in the outbox.
    if dm {
        let Ok(again) = read_facts(inner, g, w, true).await else {
            return Outcome::OptInWithdrawn;
        };
        let required = required_members(
            inner,
            channel,
            &again.leaf_users,
            w.joiner_user,
            again.joiner_new,
        );
        if !again
            .opt_ins
            .is_ok_and(|rows| all_opted_in(&required, &rows))
        {
            return Outcome::OptInWithdrawn;
        }
        // The opt-ins once more, in the core call that writes the type 7: a withdrawal queued since the read above is
        // seen there, and one queued after it is ordered after the type 7.
        let gate = move |c: &ClientCore| {
            check.readable_in(c, &g)
                && opt_ins_now(c, &g).is_ok_and(|rows| all_opted_in(&required, &rows))
        };
        return match engine
            .queue_history(g, w.request_id, w.joiner_device, built, gate)
            .await
        {
            Ok(Some(msg)) => finish(inner, sharer, g, w, msg, expires, parts_bytes).await,
            Ok(None) => Outcome::OptInWithdrawn,
            Err(_) => Outcome::SendFailed,
        };
    }
    let msg = match engine
        .queue_history(g, w.request_id, w.joiner_device, built, move |c| {
            check.readable_in(c, &g)
        })
        .await
    {
        Ok(Some(msg)) => msg,
        Ok(None) | Err(_) => return Outcome::SendFailed,
    };
    finish(inner, sharer, g, w, msg, expires, parts_bytes).await
}

/// After the claim, before the build: whether `g`'s stored messages may still be shared (a hold may have landed since
/// the first check), with the check the core call that queues the type 7 asks again.
async fn still_readable(inner: &Inner, g: [u8; 16]) -> Result<crate::client::StoredCheck, Outcome> {
    match inner.engine().row(g).await {
        Some(row) if inner.stored_access(&row) == crate::client::StoredAccess::Read => {
            Ok(inner.stored_check())
        }
        _ => Err(Outcome::RemovalsUnread),
    }
}

/// The type 7 is queued: waits until it was stored, then reports the request done.
async fn finish(
    inner: &Arc<Inner>,
    sharer: &Sharer,
    g: [u8; 16],
    w: &Wanted,
    msg: [u8; 16],
    expires: u64,
    parts_bytes: u64,
) -> Outcome {
    if let Err(no) = stored(inner, sharer, g, msg, expires).await {
        return no;
    }
    #[cfg(feature = "testing")]
    sharer.done_hold.wait().await;
    let body = Value::Array(vec![Value::Uint(parts_bytes)]).encode();
    match socket(
        inner,
        "POST",
        format!("/v1/history/requests/{}/done", hex(&w.request_id)),
        Some(body),
    )
    .await
    {
        Some((204, _)) => Outcome::Shared,
        _ => Outcome::DoneFailed,
    }
}

/// This account is a participant of the DM `channel` (the instance's DM list, read again once when it is not known).
async fn participant(inner: &Arc<Inner>, channel: ChannelId) -> bool {
    let me = |inner: &Inner| {
        let s = inner.snapshot();
        let me = s.account.user_id?;
        s.dms.get(channel).map(|d| d.members.contains(&me))
    };
    if let Some(known) = me(inner) {
        return known;
    }
    if crate::features::dms::reload(inner).await.is_err() {
        return false;
    }
    // The reload publishes its list on the publisher's loop: read the snapshot once that publish landed.
    if inner.publish_settled(|_| {}).await.is_err() {
        return false;
    }
    me(inner).unwrap_or(false)
}

/// This account's bits in the community channel: the role view, else the instance's `GET /v1/channels/{id}/permissions`.
async fn channel_bits(inner: &Inner, channel: ChannelId) -> Option<u64> {
    if let Some(bits) = viewer_channel_bits(&inner.snapshot(), channel) {
        return Some(bits);
    }
    let (status, raw) = socket(
        inner,
        "GET",
        format!("/v1/channels/{}/permissions", channel.hex()),
        None,
    )
    .await?;
    if status != 200 {
        return None;
    }
    Value::decode(&raw).ok()?.as_uint()
}

/// The channel's depth (`GET /v1/channels/{id}/history-policy` → `[depth_days]`), `None` when it is not one this client
/// knows or was not read.
async fn policy(inner: &Inner, channel: ChannelId) -> Option<i64> {
    let (status, raw) = socket(
        inner,
        "GET",
        format!("/v1/channels/{}/history-policy", channel.hex()),
        None,
    )
    .await?;
    if status != 200 {
        return None;
    }
    match Value::decode(&raw).ok()? {
        Value::Array(items) => match items.as_slice() {
            [Value::Uint(wire)] => history_depth_of(*wire),
            _ => None,
        },
        _ => None,
    }
}

/// The group is active at `epoch` or later, reading it to the end once when it is behind.
async fn reached(engine: &Arc<crate::sync::Engine>, g: [u8; 16], epoch: u64) -> bool {
    let at = |row: Option<GroupRow>| row.is_some_and(|r| r.state == 2 && r.epoch >= epoch);
    if at(engine.row(g).await) {
        return true;
    }
    engine.catch_up(g).await;
    at(engine.row(g).await)
}

/// What [`read_facts`] answers: the joiner's trusted list and trust row, and for a DM the group's opt-ins, the users
/// holding its leaves and whether the core saw a commit add the joiner at the join epoch (a newcomer).
struct FactsRead {
    list: Option<DeviceList>,
    trust: Option<TrustRow>,
    /// [`opt_ins_now`]; `Err` when it does not read (the caller counts a withdrawal), empty for a community channel.
    opt_ins: Result<Vec<OptIn>, ()>,
    leaf_users: Vec<[u8; 16]>,
    joiner_new: bool,
}

/// The core's word on the joiner (their trusted list and trust row) and, for a DM, the group's opt-ins
/// ([`opt_ins_now`]), the users holding its leaves and the joiner's proof of newness (`history_joined_at`: `[1, 0]`, a
/// commit this device applied at the join epoch added the joiner's device, the joiner holding no earlier leaf). `Err`
/// when any of the joiner's facts does not read: the caller fails closed.
async fn read_facts(inner: &Inner, g: [u8; 16], w: &Wanted, dm: bool) -> Result<FactsRead, ()> {
    let (joiner, device, epoch) = (w.joiner_user, w.joiner_device, w.join_epoch);
    let (list, trust, opt_ins, leaves, joined) = with_core(inner.engine().core(), move |c| {
        (
            c.trusted_device_list(&joiner),
            c.trust_state(),
            if dm {
                opt_ins_now(c, &g)
            } else {
                Ok(Vec::new())
            },
            dm.then(|| c.pending_leaves()),
            dm.then(|| c.history_joined_at(&g, &joiner, &device, epoch)),
        )
    })
    .await;
    let joiner_new = match joined {
        Some(raw) => joined_new(&raw.map_err(|_| ())?)?,
        None => false,
    };
    let list = list.map_err(|_| ())?;
    let trust = trust_row(&trust.map_err(|_| ())?, &joiner)?;
    let leaves = match leaves {
        Some(raw) => leaf_users(&raw.map_err(|_| ())?, &g)?,
        None => Vec::new(),
    };
    Ok(FactsRead {
        list,
        trust,
        opt_ins,
        leaf_users: leaves,
        joiner_new,
    })
}

/// Check 5's opt-ins, read in one core call: the core's `history_opt_ins`, with this account's turned off while this
/// device's outbox holds a withdrawal ([`withdraw_unsent`]). The instance storing a queued type 8 moves it from the
/// outbox to the opt-ins in one core write, so one call never misses it between the two. This account is the core's own
/// identity, read in the same call. `Err` when any of the three does not read.
fn opt_ins_now(c: &ClientCore, g: &[u8; 16]) -> Result<Vec<OptIn>, ()> {
    let mut rows = decode_opt_ins(&c.history_opt_ins(g).map_err(|_| ())?).map_err(|_| ())?;
    let outbox = decode_outbox(&c.outbox(g).map_err(|_| ())?).map_err(|_| ())?;
    let own = Identity::decode(&c.identity().map_err(|_| ())?)
        .and_then(|i| i.user_id)
        .ok_or(())?;
    withdraw_unsent(&mut rows, UserId(own), &outbox);
    Ok(rows)
}

/// This account's opt-in is off while any type 8 of this device's outbox says anything but "on", in any state (queued,
/// in flight or failed) and in any order: the outbox reads in insertion order (core `queue_seq`; rows from an older
/// client sort first), but this check stays order-free on purpose, and a failed withdrawal stays the person's word
/// until they retry or discard it. "Off" then "on", both unsent, blocks a share until the "on" is stored. A queued
/// "on" turns nothing on.
fn withdraw_unsent(opt_ins: &mut [OptIn], own: UserId, outbox: &[OutboxRow]) {
    if outbox.iter().any(|r| r.kind == 8 && r.body != "on") {
        for o in opt_ins.iter_mut().filter(|o| o.user == own) {
            o.on = false;
        }
    }
}

/// The core's `history_joined_at` answer `[added_at_epoch, held_before, joined_after]`: the joiner is new only on
/// `[1, 0, 0]` (a commit added them at the join epoch, they held no earlier leaf, and nobody joined after them).
fn joined_new(raw: &[u8]) -> Result<bool, ()> {
    match Value::decode(raw).map_err(|_| ())? {
        Value::Array(a) => match a.as_slice() {
            [Value::Uint(added), Value::Uint(before), Value::Uint(after)]
                if *added <= 1 && *before <= 1 && *after <= 1 =>
            {
                Ok(*added == 1 && *before == 0 && *after == 0)
            }
            _ => Err(()),
        },
        _ => Err(()),
    }
}

/// The users holding a current leaf of `g`, from the core's `pending_leaves` (`[[group, leaf, user, version, reason]]`,
/// every current leaf of every active group for a person's device).
fn leaf_users(raw: &[u8], g: &[u8; 16]) -> Result<Vec<[u8; 16]>, ()> {
    let rows = Rows::of(raw).map_err(|_| ())?;
    let mut out = Vec::new();
    for row in rows.iter() {
        let a = at_least(row, 3).map_err(|_| ())?;
        if bin16(&a[0]).map_err(|_| ())? == *g {
            out.push(bin16(&a[2]).map_err(|_| ())?);
        }
    }
    Ok(out)
}

/// The DM's current members whose opt-in must be on: its participants as the instance lists them and every user holding
/// a leaf of its group (either alone could leave someone out). The joiner is left out only when the core proved them
/// new (`joiner_new`): the joiner is named by the instance, and a server naming an existing member who opted out would
/// otherwise share that member's history against their opt-out.
fn required_members(
    inner: &Inner,
    channel: ChannelId,
    leaf_users: &[[u8; 16]],
    joiner: [u8; 16],
    joiner_new: bool,
) -> BTreeSet<[u8; 16]> {
    let s = inner.snapshot();
    let dm = s.dms.get(channel).map(|d| d.members.as_slice());
    required_of(leaf_users, dm.unwrap_or_default(), joiner, joiner_new)
}

/// [`required_members`] on what it read.
fn required_of(
    leaf_users: &[[u8; 16]],
    participants: &[crate::state::UserId],
    joiner: [u8; 16],
    joiner_new: bool,
) -> BTreeSet<[u8; 16]> {
    let mut users: BTreeSet<[u8; 16]> = leaf_users.iter().copied().collect();
    users.extend(participants.iter().map(|u| u.0));
    if joiner_new {
        users.remove(&joiner);
    }
    users
}

/// The channel's held text groups, as the core's `history_bundle_build` takes them: `[group_id…]`.
fn group_list(held: &[GroupRow]) -> Vec<u8> {
    let ids: Vec<&GroupRow> = held.iter().take(MAX_CHANNEL_GROUPS).collect();
    let mut e = Encoder::new();
    e.array(ids.len());
    for row in ids {
        e.bytes(&row.group_id);
    }
    e.into_vec()
}

/// `blobs.max_blob_bytes` (`GET /v1/instance/limits`, the second element): the most one part may be.
async fn max_part(inner: &Inner) -> Option<u64> {
    let Raw(raw) = inner
        .api()
        .http_call::<r::GetLimits>(&[], NoBody, true)
        .await
        .ok()?;
    match Value::decode(&raw).ok()? {
        Value::Array(items) => items.get(1)?.as_uint(),
        _ => None,
    }
}

/// The core's bundle for the request, held zeroized (it carries the part keys); `Err` the core's code.
async fn build(
    inner: &Inner,
    request: [u8; 16],
    groups: &[u8],
    depth: i64,
    max_part: u64,
) -> Result<Zeroizing<Vec<u8>>, &'static str> {
    let groups = groups.to_vec();
    let now = inner.api().server_now_s();
    with_core(inner.engine().core(), move |c| {
        c.history_bundle_build(&request, &groups, depth, now, max_part)
    })
    .await
    .map(Zeroizing::new)
    .map_err(|e| e.code)
}

/// This device's claim of `request`: its own claim from an earlier answer of the request (parked after it) while it is
/// live past [`STORE_WAIT_FLOOR`], else a new one ([`claim`]), recorded. A claim of its own still live but within the
/// floor is waited out first (one second past it, for the clocks): the instance answers a claim before it lapsed 409
/// (`claimable()`), and that `ClaimConflict` would drop a parked request.
async fn claim_once(inner: &Inner, sharer: &Sharer, request: [u8; 16]) -> Result<u64, Outcome> {
    let now = inner.api().server_now_s();
    match sharer.own_claim(request, now) {
        OwnClaim::Live(expires) => return Ok(expires),
        OwnClaim::Lapsing(expires) => {
            let left = expires.saturating_sub(now).min(STORE_WAIT_FLOOR.as_secs());
            tokio::time::sleep(Duration::from_secs(left + 1)).await;
        }
        OwnClaim::None => {}
    }
    let expires = claim(inner, request).await?;
    sharer.claimed_now(request, expires);
    Ok(expires)
}

/// `POST /v1/history/requests/{id}/claim` → `200 [claim_expires]`.
async fn claim(inner: &Inner, request: [u8; 16]) -> Result<u64, Outcome> {
    let Some((status, raw)) = socket(
        inner,
        "POST",
        format!("/v1/history/requests/{}/claim", hex(&request)),
        None,
    )
    .await
    else {
        return Err(Outcome::ClaimFailed);
    };
    match status {
        200 => Value::decode(&raw)
            .ok()
            .and_then(|v| v.as_array()?.first()?.as_uint())
            .ok_or(Outcome::ClaimFailed),
        409 => Err(Outcome::ClaimConflict),
        403 => Err(Outcome::ClaimForbidden),
        404 => Err(Outcome::ClaimGone),
        429 => Err(Outcome::ClaimRateLimited),
        _ => Err(Outcome::ClaimFailed),
    }
}

/// The stored bytes and blob id of each part of a built bundle (`[[[part_stored, blob_id, key, nonce, size]…], lo, hi,
/// entries]`); the keys and nonces are skipped, never copied out of the zeroized answer.
fn parts(built: &[u8]) -> Option<Vec<(Vec<u8>, [u8; 32])>> {
    decode_strict(built, |d: &mut Decoder<'_>| {
        d.array(4)?;
        let n = d.array_len()?;
        let mut out = Vec::new();
        for _ in 0..n {
            d.array(5)?;
            let stored = d.bytes()?.to_vec();
            let blob = d.bytes_exact::<32>()?;
            d.skip()?;
            d.skip()?;
            d.skip()?;
            out.push((stored, blob));
        }
        d.skip()?;
        d.skip()?;
        d.skip()?;
        Ok(out)
    })
    .ok()
}

/// `PUT` every part as a history blob of the request; the stored bytes in all.
async fn upload(inner: &Inner, w: &Wanted, built: &[u8]) -> Result<u64, Outcome> {
    let parts = parts(built).ok_or(Outcome::BuildFailed)?;
    if parts.is_empty() {
        return Err(Outcome::BuildFailed);
    }
    let (channel, request) = (hex(&w.channel_id), hex(&w.request_id));
    let mut bytes = 0u64;
    for (stored, blob) in parts {
        bytes = bytes.saturating_add(stored.len() as u64);
        // No 429 is waited out: a sharer past its daily volume drops the request until its next signal.
        match inner
            .api()
            .http_call_with_headers::<r::PutHistoryBlob>(
                &[&channel, &hex(&blob), &request],
                Raw(stored),
                true,
                &[],
            )
            .await
        {
            Ok(reply) if reply.status == 200 || reply.status == 201 => {}
            Ok(_) => return Err(Outcome::UploadFailed),
            Err(e) if e.status == 429 => return Err(Outcome::UploadRateLimited),
            Err(_) => return Err(Outcome::UploadFailed),
        }
    }
    Ok(bytes)
}

/// Waits until the type 7 `msg` left `g`'s outbox stored, at most until the claim expires: `Ok` once it was stored. A
/// failed row is discarded and answers its [`failed_outcome`]; one not stored in time answers `SendFailed` (a row
/// still queued then is discarded, so it never goes out after the claim lapsed).
async fn stored(
    inner: &Inner,
    sharer: &Sharer,
    g: [u8; 16],
    msg: [u8; 16],
    expires: u64,
) -> Result<(), Outcome> {
    let engine = inner.engine();
    let left = expires.saturating_sub(inner.api().server_now_s());
    let deadline = tokio::time::Instant::now() + Duration::from_secs(left).max(STORE_WAIT_FLOOR);
    loop {
        let changed = sharer.changed.notified();
        tokio::pin!(changed);
        changed.as_mut().enable();
        match engine.outbox(g).await.into_iter().find(|r| r.msg_id == msg) {
            None => return Ok(()),
            Some(row) if row.state == 2 => {
                let _ = engine.discard_send(msg).await;
                return Err(failed_outcome(&row));
            }
            Some(_) => {}
        }
        if tokio::time::timeout_at(deadline, changed).await.is_err() {
            if engine
                .outbox(g)
                .await
                .iter()
                .any(|r| r.msg_id == msg && r.state != 1)
            {
                let _ = engine.discard_send(msg).await;
            }
            return Err(Outcome::SendFailed);
        }
    }
}

/// A failed type 7: this account's withdrawal failed it while it was queued ([`crate::sync::SHARE_WITHDRAWN`]), else
/// the send failed.
fn failed_outcome(row: &OutboxRow) -> Outcome {
    if row.error == crate::sync::SHARE_WITHDRAWN {
        Outcome::OptInWithdrawn
    } else {
        Outcome::SendFailed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::UserId;
    use dilla_core::identity::{DeviceEntry, DeviceListUnsigned, Tier};
    use dilla_core::ids::UserId as CoreUserId;

    const JOINER: [u8; 16] = [9; 16];
    const DEVICE: [u8; 16] = [8; 16];

    fn list(entries: Vec<DeviceEntry>) -> DeviceList {
        DeviceList {
            unsigned: DeviceListUnsigned {
                v: 1,
                user_id: CoreUserId::from_bytes(JOINER),
                version: 1,
                prev_hash: [0; 32],
                entries,
            },
            sig_ssk: [0; 64],
        }
    }

    fn entry(device: [u8; 16], revoked_at: Option<u64>) -> DeviceEntry {
        DeviceEntry {
            device_id: DeviceId::from_bytes(device),
            dsk_pub: [1; 32],
            tier: Tier::Native,
            added_at: 1,
            revoked_at,
        }
    }

    fn on(user: [u8; 16], on: bool) -> OptIn {
        OptIn {
            user: UserId(user),
            on,
            seq: 1,
        }
    }

    fn verdict(
        dm: bool,
        bits: Option<u64>,
        list: Option<&DeviceList>,
        trust: Option<&TrustRow>,
        depth: Option<i64>,
        required: &BTreeSet<[u8; 16]>,
        opt_ins: &[OptIn],
    ) -> Result<i64, Outcome> {
        eligible(&Facts {
            dm,
            bits,
            participant: true,
            joiner_device: DEVICE,
            list,
            list_refused: false,
            list_pending: false,
            trust,
            depth,
            joiner_new: true,
            required,
            opt_ins,
        })
    }

    /// Each check's "no", in the order they run: the first failing check names the outcome.
    #[test]
    fn every_check_answers_its_own_no_in_order() {
        let good = list(vec![entry(DEVICE, None)]);
        let clean = TrustRow {
            changed: false,
            blocked: None,
        };
        let none = BTreeSet::new();
        let share = Some(u64::from(perm::SHARE_HISTORY));
        // All pass: the depth to build at.
        assert_eq!(
            verdict(
                false,
                share,
                Some(&good),
                Some(&clean),
                Some(30),
                &none,
                &[]
            ),
            Ok(30)
        );
        // 1: no bit, or the bits unknown.
        let no_bit = Some(u64::from(perm::VIEW_CHANNEL | perm::READ_HISTORY));
        for bits in [no_bit, None] {
            assert_eq!(
                verdict(false, bits, None, None, Some(0), &none, &[]),
                Err(Outcome::NoShareHistory)
            );
        }
        assert_eq!(
            eligible(&Facts {
                dm: true,
                bits: None,
                participant: false,
                joiner_device: DEVICE,
                list: Some(&good),
                list_refused: false,
                list_pending: false,
                trust: Some(&clean),
                depth: Some(30),
                joiner_new: true,
                required: &none,
                opt_ins: &[],
            }),
            Err(Outcome::NotAParticipant)
        );
        // 2: the refresh's newer served list was refused for a leaf of the joiner's, or never read: the older list the
        // core still trusts does not vouch for the device.
        for (refused, pending, no) in [
            (true, false, Outcome::JoinerDeviceUnlisted),
            (false, true, Outcome::JoinerListUntrusted),
        ] {
            assert_eq!(
                eligible(&Facts {
                    dm: false,
                    bits: share,
                    participant: false,
                    joiner_device: DEVICE,
                    list: Some(&good),
                    list_refused: refused,
                    list_pending: pending,
                    trust: Some(&clean),
                    depth: Some(30),
                    joiner_new: true,
                    required: &none,
                    opt_ins: &[],
                }),
                Err(no)
            );
        }
        // 2: no trusted list, the device absent, the device revoked, a changed key.
        assert_eq!(
            verdict(false, share, None, Some(&clean), Some(30), &none, &[]),
            Err(Outcome::JoinerListUntrusted)
        );
        let changed = TrustRow {
            changed: true,
            blocked: None,
        };
        assert_eq!(
            verdict(false, share, None, Some(&changed), Some(30), &none, &[]),
            Err(Outcome::JoinerKeyChanged)
        );
        let other = list(vec![entry([7; 16], None)]);
        assert_eq!(
            verdict(
                false,
                share,
                Some(&other),
                Some(&clean),
                Some(30),
                &none,
                &[]
            ),
            Err(Outcome::JoinerDeviceUnlisted)
        );
        let revoked = list(vec![entry(DEVICE, Some(5))]);
        assert_eq!(
            verdict(
                false,
                share,
                Some(&revoked),
                Some(&clean),
                Some(30),
                &none,
                &[]
            ),
            Err(Outcome::JoinerDeviceRevoked)
        );
        // 3: never pinned, a changed-key block, any other block.
        assert_eq!(
            verdict(false, share, Some(&good), None, Some(30), &none, &[]),
            Err(Outcome::JoinerUntrusted)
        );
        let umk = TrustRow {
            changed: false,
            blocked: Some("E_UMK_CHANGED".into()),
        };
        assert_eq!(
            verdict(false, share, Some(&good), Some(&umk), Some(30), &none, &[]),
            Err(Outcome::JoinerKeyChanged)
        );
        let unlisted = TrustRow {
            changed: false,
            blocked: Some("E_DEVICE_UNLISTED".into()),
        };
        assert_eq!(
            verdict(
                false,
                share,
                Some(&good),
                Some(&unlisted),
                Some(30),
                &none,
                &[]
            ),
            Err(Outcome::JoinerUntrusted)
        );
        // 4: off, or unknown.
        assert_eq!(
            verdict(false, share, Some(&good), Some(&clean), Some(0), &none, &[]),
            Err(Outcome::PolicyOff)
        );
        assert_eq!(
            verdict(false, share, Some(&good), Some(&clean), None, &none, &[]),
            Err(Outcome::PolicyUnknown)
        );
        // "All" travels as -1.
        assert_eq!(
            verdict(
                false,
                share,
                Some(&good),
                Some(&clean),
                Some(-1),
                &none,
                &[]
            ),
            Ok(-1)
        );
    }

    /// Check 5 runs in DMs only, and only when every required member has an opt-in that is on.
    #[test]
    fn a_dm_shares_only_when_every_member_opted_in() {
        let good = list(vec![entry(DEVICE, None)]);
        let clean = TrustRow {
            changed: false,
            blocked: None,
        };
        let (a, b) = ([1; 16], [2; 16]);
        let both: BTreeSet<[u8; 16]> = [a, b].into_iter().collect();
        let dm = |opt_ins: &[OptIn], required: &BTreeSet<[u8; 16]>| {
            verdict(
                true,
                None,
                Some(&good),
                Some(&clean),
                Some(30),
                required,
                opt_ins,
            )
        };
        assert_eq!(dm(&[on(a, true), on(b, true)], &both), Ok(30));
        assert_eq!(
            dm(&[on(a, true), on(b, false)], &both),
            Err(Outcome::OptInMissing)
        );
        assert_eq!(dm(&[on(a, true)], &both), Err(Outcome::OptInMissing));
        // No member known is never "everyone opted in".
        assert_eq!(
            dm(&[on(a, true)], &BTreeSet::new()),
            Err(Outcome::OptInMissing)
        );
        // A community channel never reads opt-ins.
        assert_eq!(
            verdict(
                false,
                Some(u64::from(perm::SHARE_HISTORY)),
                Some(&good),
                Some(&clean),
                Some(7),
                &both,
                &[]
            ),
            Ok(7)
        );
    }

    /// Fix round 1 (I1): the instance names the joiner, so the joiner leaves the required members only on the core's
    /// proof that a commit added them at the join epoch. A server naming an existing member who opted out gets nothing.
    #[test]
    fn a_joiner_the_core_never_saw_join_stays_required() {
        let good = list(vec![entry(DEVICE, None)]);
        let clean = TrustRow {
            changed: false,
            blocked: None,
        };
        let (a, b, d) = ([1; 16], [2; 16], [4; 16]);
        let participants = [UserId(a), UserId(b), UserId(d)];
        // Bea (b) opted out; the server names her as the joiner.
        let opt_ins = [on(a, true), on(b, false), on(d, true)];
        let forged = required_of(&[a, b, d], &participants, b, false);
        assert!(forged.contains(&b));
        let facts = |required: &BTreeSet<[u8; 16]>, joiner_new: bool| {
            eligible(&Facts {
                dm: true,
                bits: None,
                participant: true,
                joiner_device: DEVICE,
                list: Some(&good),
                list_refused: false,
                list_pending: false,
                trust: Some(&clean),
                depth: Some(30),
                joiner_new,
                required,
                opt_ins: &opt_ins,
            })
        };
        assert_eq!(facts(&forged, false), Err(Outcome::JoinerNotNew));
        // A newcomer the core saw join (Eir, e) is exempt and needs no opt-in of her own; every other member does.
        let e = [5; 16];
        let with_eir = [UserId(a), UserId(d), UserId(e)];
        let honest = required_of(&[a, d, e], &with_eir, e, true);
        assert_eq!(honest, [a, d].into_iter().collect());
        assert_eq!(facts(&honest, true), Ok(30));
        // The same newcomer unproven stays required, and without her opt-in nothing is shared.
        let unproven = required_of(&[a, d, e], &with_eir, e, false);
        assert_eq!(facts(&unproven, false), Err(Outcome::JoinerNotNew));
        // The core's answer reads strictly: only [1, 0, 0] is new.
        let answer = |x: u64, y: u64, z: u64| {
            Value::Array(vec![Value::Uint(x), Value::Uint(y), Value::Uint(z)]).encode()
        };
        assert_eq!(joined_new(&answer(1, 0, 0)), Ok(true));
        for (x, y, z) in [(0, 0, 0), (1, 1, 0), (0, 1, 0), (1, 0, 1)] {
            assert_eq!(joined_new(&answer(x, y, z)), Ok(false));
        }
        assert!(joined_new(&answer(2, 0, 0)).is_err());
        let two = Value::Array(vec![Value::Uint(1), Value::Uint(0)]).encode();
        assert!(joined_new(&two).is_err());
        assert!(joined_new(&Value::Uint(1).encode()).is_err());
    }

    #[test]
    fn the_request_list_and_the_trust_row_decode_strictly() {
        let row = |depth: Value| {
            Value::Array(vec![
                Value::Bytes(vec![1; 16]),
                Value::Bytes(vec![2; 16]),
                Value::Bytes(vec![3; 16]),
                Value::Bytes(vec![4; 16]),
                Value::Uint(6),
                depth,
            ])
        };
        let raw =
            Value::Array(vec![row(Value::Uint(30)), row(Value::Null), Value::Uint(1)]).encode();
        assert_eq!(
            decode_requests(&raw),
            vec![Wanted {
                request_id: [1; 16],
                channel_id: [2; 16],
                joiner_user: [3; 16],
                joiner_device: [4; 16],
                join_epoch: 6,
                depth_wire: Some(30),
            }]
        );
        let trust = Value::Array(vec![
            Value::Array(vec![
                Value::Bytes(vec![1; 16]),
                Value::Bytes(vec![0; 32]),
                Value::Uint(1),
                Value::Uint(0),
                Value::Null,
                Value::Null,
            ]),
            Value::Array(vec![
                Value::Bytes(JOINER.to_vec()),
                Value::Bytes(vec![0; 32]),
                Value::Uint(1),
                Value::Uint(0),
                Value::Bytes(vec![5; 32]),
                Value::Text("E_UMK_CHANGED".into()),
            ]),
        ])
        .encode();
        assert_eq!(
            trust_row(&trust, &JOINER),
            Ok(Some(TrustRow {
                changed: true,
                blocked: Some("E_UMK_CHANGED".into()),
            }))
        );
        assert_eq!(trust_row(&trust, &[6; 16]), Ok(None));
        assert!(trust_row(&Value::Uint(1).encode(), &JOINER).is_err());
    }

    #[test]
    fn every_outcome_code_is_a_stable_code() {
        for o in [
            Outcome::Shared,
            Outcome::NoShareHistory,
            Outcome::JoinerDeviceUnlisted,
            Outcome::OptInWithdrawn,
            Outcome::DoneFailed,
        ] {
            assert_eq!(
                crate::features::diagnostics::stable_code(o.code()),
                o.code()
            );
        }
    }

    #[test]
    fn a_built_bundle_yields_its_parts_without_their_keys() {
        let mut e = Encoder::new();
        e.array(4).array(2);
        for k in 0..2u8 {
            e.array(5)
                .bytes(&[k; 20])
                .bytes(&[k + 1; 32])
                .bytes(&[k + 2; 32])
                .bytes(&[k + 3; 12])
                .uint(4);
        }
        e.uint(1).uint(9).uint(3);
        let read = parts(&e.into_vec()).expect("parts");
        assert_eq!(read, vec![(vec![0; 20], [1; 32]), (vec![1; 20], [2; 32])]);
        assert!(parts(&Value::Uint(1).encode()).is_none());
    }

    /// An outbox row of type `kind` in `state` saying `body`.
    fn outbox_row(kind: u8, state: u8, body: &str) -> OutboxRow {
        OutboxRow {
            msg_id: [0; 16],
            state,
            error: String::new(),
            created: 0,
            body: body.to_owned(),
            kind,
            reply_to: None,
            attachments: Vec::new(),
            blobs: Vec::new(),
        }
    }

    /// Whether every required member reads as opted in once `outbox` is applied, this account's core row being `me_on`.
    fn all_on_with(me_on: bool, outbox: &[OutboxRow]) -> bool {
        let (me, other) = ([1; 16], [2; 16]);
        let mut rows = vec![
            OptIn {
                user: UserId(me),
                on: me_on,
                seq: 3,
            },
            OptIn {
                user: UserId(other),
                on: true,
                seq: 4,
            },
        ];
        withdraw_unsent(&mut rows, UserId(me), outbox);
        assert!(rows[1].on, "another member's row never changes");
        all_opted_in(&[me, other].into(), &rows)
    }

    /// Review I1/I2: an "off" in this device's outbox reads as off in every state (queued, in flight, failed).
    #[test]
    fn an_unsent_off_in_any_state_reads_as_off() {
        assert!(all_on_with(true, &[]), "nothing unsent");
        assert!(all_on_with(true, &[outbox_row(0, 0, "off")]), "a post");
        for state in [0, 1, 2] {
            assert!(
                !all_on_with(true, &[outbox_row(8, state, "off")]),
                "an off in state {state}"
            );
        }
        assert!(
            !all_on_with(true, &[outbox_row(8, 0, "")]),
            "anything but \"on\" is off"
        );
    }

    /// Review I1: the outbox's order is not the order of the presses, so an "off" and an "on" read as off in either
    /// order; an unsent "on" alone turns nothing on.
    #[test]
    fn an_unsent_off_and_on_read_as_off_in_either_order() {
        let (off, on) = (outbox_row(8, 0, "off"), outbox_row(8, 1, "on"));
        assert!(!all_on_with(true, &[off.clone(), on.clone()]));
        assert!(!all_on_with(true, &[on.clone(), off]));
        assert!(
            all_on_with(true, std::slice::from_ref(&on)),
            "an unsent on keeps an on"
        );
        assert!(!all_on_with(false, &[on]), "an unsent on is not stored yet");
    }

    /// R1: a type 7 failed by this account's withdrawal counts as a withdrawal; any other failure as a failed send.
    #[test]
    fn a_withdrawn_share_counts_as_a_withdrawal() {
        let mut row = outbox_row(7, 2, "");
        row.error = crate::sync::SHARE_WITHDRAWN.to_owned();
        assert_eq!(failed_outcome(&row), Outcome::OptInWithdrawn);
        row.error = "E_FORBIDDEN".to_owned();
        assert_eq!(failed_outcome(&row), Outcome::SendFailed);
    }

    /// Check 5 fails closed: a store that does not hold the group reads no opt-ins.
    #[test]
    fn opt_ins_fail_closed_on_a_store_without_the_group() {
        let core = ClientCore::open(Arc::new(Mutex::new(
            rusqlite::Connection::open_in_memory().unwrap(),
        )))
        .unwrap();
        assert!(opt_ins_now(&core, &[7; 16]).is_err());
    }

    const OPT_GROUP: [u8; 16] = [0x41; 16];
    const OPT_ME: [u8; 16] = [0x42; 16];

    /// An in-memory store holding the group `OPT_GROUP` (when `group`) and, when `identity`, a signed-in account
    /// `OPT_ME`, with the connection the core reads through. The identity is written the way the core stores one, so
    /// the core's own reads accept it.
    fn opt_in_store(identity: bool, group: bool) -> (ClientCore, Arc<Mutex<rusqlite::Connection>>) {
        use dilla_core::identity::{CredentialIdentity, Kind, SignerTier, Tier};
        let conn = Arc::new(Mutex::new(rusqlite::Connection::open_in_memory().unwrap()));
        let core = ClientCore::open(conn.clone()).unwrap();
        let c = conn.lock().unwrap();
        if identity {
            let credential = CredentialIdentity {
                v: 1,
                umk_pub: [3; 32],
                user_id: dilla_core::ids::UserId::from_bytes(OPT_ME),
                device_id: DeviceId::from_bytes([4; 16]),
                kind: Kind::User,
                tier: Tier::Native,
                signer_tier: SignerTier::Native,
                ssk_pub: [5; 32],
                sig_umk_ssk: [6; 64],
                sig_ssk_dev: [7; 64],
            }
            .encode();
            let mut e = Encoder::new();
            e.array(13)
                .uint(2)
                .bytes(&[1; 16])
                .bytes(&OPT_ME)
                .bytes(&[4; 16])
                .bytes(&[8; 32])
                .bytes(&[3; 32])
                .bytes(&[5; 32])
                .text("me")
                .bytes(&credential)
                .bytes(&[])
                .uint(0)
                .bytes(&[])
                .uint(0);
            c.execute(
                "INSERT INTO app_meta (k, v) VALUES ('identity', ?1)",
                rusqlite::params![e.into_vec()],
            )
            .unwrap();
        }
        if group {
            c.execute(
                "INSERT INTO app_groups (group_id, kind, target_id, community_id, state, next_seq) \
                 VALUES (?1, 1, ?2, ?3, 2, 1)",
                rusqlite::params![
                    OPT_GROUP.as_slice(),
                    [9u8; 16].as_slice(),
                    [10u8; 16].as_slice()
                ],
            )
            .unwrap();
        }
        drop(c);
        (core, conn)
    }

    /// A stored type 8 saying "on" in the group, `sender` being the raw `sender_user` column.
    fn opt_in_message(conn: &Mutex<rusqlite::Connection>, seq: i64, sender: &[u8]) {
        conn.lock()
            .unwrap()
            .execute(
                "INSERT INTO app_messages (group_id, seq, epoch, recv_ts, status, sender_user, sender_device, \
                 type, body, franking_tag) VALUES (?1, ?2, 1, 1, 0, ?3, ?4, 8, 'on', ?5)",
                rusqlite::params![
                    OPT_GROUP.as_slice(),
                    seq,
                    sender,
                    [4u8; 16].as_slice(),
                    [0u8; 32].as_slice()
                ],
            )
            .unwrap();
    }

    /// The test store itself reads: with an identity and the group, a stored opt-in comes back in a list.
    #[test]
    fn opt_ins_read_on_a_complete_store() {
        let (core, conn) = opt_in_store(true, true);
        assert!(opt_ins_now(&core, &OPT_GROUP).unwrap().is_empty());
        opt_in_message(&conn, 1, &[0x43; 16]);
        let rows = opt_ins_now(&core, &OPT_GROUP).unwrap();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].on);
    }

    /// Check 5 fails closed: a store without an identity reads no opt-ins, though it holds the group and a row.
    #[test]
    fn opt_ins_fail_closed_without_an_identity() {
        let (core, conn) = opt_in_store(false, true);
        opt_in_message(&conn, 1, &[0x43; 16]);
        assert!(opt_ins_now(&core, &OPT_GROUP).is_err());
    }

    /// Check 5 fails closed: an opt-in row that does not read (a sender that is no 16-byte user id) gives `Err`, not
    /// the list of the rows around it.
    #[test]
    fn opt_ins_fail_closed_on_an_undecodable_row() {
        let (core, conn) = opt_in_store(true, true);
        opt_in_message(&conn, 1, &[0x43; 16]);
        opt_in_message(&conn, 2, &[0x44; 3]);
        assert!(opt_ins_now(&core, &OPT_GROUP).is_err());
    }

    /// Check 5 fails closed: an outbox row that does not decode gives `Err` too, though the opt-ins read.
    #[test]
    fn opt_ins_fail_closed_on_an_undecodable_outbox_row() {
        let (core, conn) = opt_in_store(true, true);
        opt_in_message(&conn, 1, &[0x43; 16]);
        assert!(opt_ins_now(&core, &OPT_GROUP).is_ok());
        conn.lock()
            .unwrap()
            .execute(
                "INSERT INTO app_outbox (msg_id, group_id, envelope, created, state) VALUES (?1, ?2, x'00', 1, 0)",
                rusqlite::params![[0x51u8; 16].as_slice(), OPT_GROUP.as_slice()],
            )
            .unwrap();
        assert!(opt_ins_now(&core, &OPT_GROUP).is_err());
    }

    /// Task 1c fix round 1: the check after the claim. A hold that lands between the claim and the build (a feed read
    /// failed meanwhile) stops the share as `RemovalsUnread`; the group read again lets it go on.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_hold_between_the_claim_and_the_build_stops_the_share() {
        use crate::client::tests::{
            SEED_GROUP, clear_removals, hold_removals, offline_inner, seeded_community_store,
            seeded_state,
        };
        let (store, _) = seeded_community_store();
        let (inner, _published, _dir) = offline_inner(store, seeded_state());
        assert!(
            still_readable(&inner, SEED_GROUP).await.is_ok(),
            "readable as claimed"
        );
        hold_removals(&inner, SEED_GROUP);
        assert!(matches!(
            still_readable(&inner, SEED_GROUP).await,
            Err(Outcome::RemovalsUnread)
        ));
        clear_removals(&inner, SEED_GROUP);
        assert!(still_readable(&inner, SEED_GROUP).await.is_ok());
        assert!(
            matches!(
                still_readable(&inner, [0x55; 16]).await,
                Err(Outcome::RemovalsUnread)
            ),
            "a group this device does not hold is not shared"
        );
    }

    /// Copilot round (PR #294): a request stopped only because its group cannot be read yet (the start's feed read)
    /// is kept, and answered again from the first check on a release ([`on_released`]); any other outcome forgets it.
    /// (Offline, a request past the gate waits on the instance, so the re-answer is shown still blocked.)
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_request_blocked_by_the_gate_is_answered_again_on_release() {
        use crate::client::tests::{
            SEED_CHANNEL, offline_inner_closed, seeded_community_store, seeded_state,
        };
        let (store, _) = seeded_community_store();
        let (inner, mut published, _dir) = offline_inner_closed(store, seeded_state());
        let wanted = Wanted {
            request_id: [0x21; 16],
            channel_id: SEED_CHANNEL,
            joiner_user: JOINER,
            joiner_device: DEVICE,
            join_epoch: 1,
            depth_wire: Some(1),
        };
        answer(&inner, wanted).await;
        let mut state = seeded_state();
        published.apply(&mut state);
        assert_eq!(
            state.diagnostics.history_shares.get("REMOVALS_UNREAD"),
            Some(&1)
        );
        assert_eq!(inner.sharer().parked(), vec![wanted.request_id], "kept");
        on_released(&inner);
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                published.apply(&mut state);
                if state.diagnostics.history_shares.get("REMOVALS_UNREAD") == Some(&2) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("answered again, every check run");
        assert_eq!(
            inner.sharer().parked(),
            vec![wanted.request_id],
            "still blocked: kept"
        );
        // Another outcome forgets it.
        assert!(!inner.sharer().park(wanted, false));
        assert!(inner.sharer().parked().is_empty());
        on_released(&inner);
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        published.apply(&mut state);
        assert_eq!(
            state.diagnostics.history_shares.get("REMOVALS_UNREAD"),
            Some(&2)
        );
    }

    /// A request that comes while the lists are the last start's is not refused and forgotten: it waits for this start's.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_request_waits_for_this_starts_own_lists() {
        use crate::client::tests::{
            SEED_CHANNEL, offline_inner_closed, seeded_community_store, seeded_state,
        };
        let (store, _) = seeded_community_store();
        let (inner, _published, _dir) = offline_inner_closed(store, seeded_state());
        inner.socket_requests().keep_to_names();
        let wanted = Wanted {
            request_id: [0x23; 16],
            channel_id: SEED_CHANNEL,
            joiner_user: JOINER,
            joiner_device: DEVICE,
            join_epoch: 1,
            depth_wire: Some(1),
        };
        let mut answered = Box::pin(answer(&inner, wanted));
        let soon = std::time::Duration::from_millis(300);
        assert!(tokio::time::timeout(soon, &mut answered).await.is_err());
        assert!(inner.sharer().parked().is_empty(), "no check was run");
        inner.socket_requests().lists_confirmed();
        let long = std::time::Duration::from_secs(10);
        tokio::time::timeout(long, answered)
            .await
            .expect("answered");
        assert_eq!(inner.sharer().parked().len(), 1, "every check was run");
    }

    /// The open requests are read again when the instance failed to answer: nothing asks for them before the next ready.
    #[tokio::test(start_paused = true)]
    async fn a_failed_read_of_the_open_requests_is_tried_again() {
        use crate::client::tests::{offline_inner, seeded_community_store, seeded_state};
        use crate::sync::requests::RequestSink;
        use crate::sync::requests::script::{Script, response};
        let (store, _) = seeded_community_store();
        let (inner, _published, _dir) = offline_inner(store, seeded_state());
        let script = Arc::new(Script::default());
        let socket = inner.socket_requests();
        socket.attach_sink(Some(script.clone() as Arc<dyn RequestSink>));
        socket.on_ready("one".into());
        on_ready(&inner);
        let (id, _) = script.request(0).await;
        socket.on_response(&response(id, 503, b""));
        tokio::time::sleep(std::time::Duration::from_secs(60)).await;
        assert!(script.written() > 1, "asked again");
        assert_eq!(script.route(1), "/v1/history/requests");
    }

    /// Of the requests that come while the lists are the last start's, the newest of each channel waits, for 64 channels at
    /// most: an instance that never answers for the lists cannot fill the memory with them.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_requests_that_wait_for_the_lists_have_a_limit() {
        use crate::client::tests::{
            SEED_CHANNEL, offline_inner_closed, seeded_community_store, seeded_state,
        };
        let (store, _) = seeded_community_store();
        let (inner, mut published, _dir) = offline_inner_closed(store, seeded_state());
        inner.socket_requests().keep_to_names();
        let wanted = |n: u8, channel_id: [u8; 16]| HistoryWantedFrame {
            request_id: [n; 16],
            channel_id,
            joiner_user: JOINER,
            joiner_device: DEVICE,
            join_epoch: 1,
        };
        for n in 1..=5 {
            on_wanted(&inner, wanted(n, SEED_CHANNEL));
        }
        for n in 100..200 {
            on_wanted(&inner, wanted(n, [n; 16]));
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        assert!(inner.sharer().busy.lock().unwrap().is_empty());
        inner.socket_requests().lists_confirmed();
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        let mut state = seeded_state();
        published.apply(&mut state);
        let shares = &state.diagnostics.history_shares;
        assert_eq!(shares.get("NO_GROUP"), Some(&63), "{shares:?}");
        assert_eq!(inner.sharer().parked(), vec![[5; 16]], "the newest");
    }

    /// Re-review of 2af19c486: a parked request forgets the depth its listing named, so its replay reads the channel's
    /// policy anew (a moderator may have narrowed it meanwhile).
    #[test]
    fn a_parked_request_reads_the_policy_again() {
        let sharer = Sharer::default();
        let wanted = Wanted {
            request_id: [0x22; 16],
            channel_id: [7; 16],
            joiner_user: JOINER,
            joiner_device: DEVICE,
            join_epoch: 1,
            depth_wire: Some(0x7fff),
        };
        assert!(sharer.park(wanted, true));
        let replayed = sharer.take_parked();
        assert_eq!(
            replayed,
            vec![Wanted {
                depth_wire: None,
                ..wanted
            }]
        );
    }

    /// An instance answering only `POST /v1/history/requests/{id}/claim`, from a script of `(status, claim_expires)`,
    /// counting the claims it was sent.
    struct ClaimSocket {
        socket: Arc<crate::sync::requests::SocketRequests>,
        script: Mutex<std::collections::VecDeque<(u64, u64)>>,
        claims: std::sync::atomic::AtomicUsize,
    }

    impl crate::sync::requests::RequestSink for ClaimSocket {
        fn send_now(&self, frame: Vec<u8>) -> Result<(), crate::seams::GatewayError> {
            use crate::gateway::frames::{self, Op};
            let f = frames::decode(&frame).expect("a request frame");
            let id = f.payload[0].as_uint().expect("an id");
            let route = f.payload[2].as_text().expect("a route").to_owned();
            assert!(route.ends_with("/claim"), "only claims are sent");
            self.claims
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let (status, expires) = self
                .script
                .lock()
                .unwrap()
                .pop_front()
                .expect("a scripted answer");
            let body = if status == 200 {
                Value::Array(vec![Value::Uint(expires)]).encode()
            } else {
                Value::Array(vec![
                    Value::Text("E_CONFLICT".into()),
                    Value::Text(String::new()),
                    Value::Null,
                ])
                .encode()
            };
            let reply = frames::encode(&frames::Frame {
                op: Op::RESPONSE,
                n: 0,
                group_id: None,
                payload: vec![Value::Uint(id), Value::Uint(status), Value::Bytes(body)],
            })
            .expect("a response frame");
            let socket = self.socket.clone();
            tokio::spawn(async move { socket.on_response(&reply) });
            Ok(())
        }
    }

    /// An offline client whose socket is a [`ClaimSocket`] answering `script`; the instance's time now.
    fn claim_client(
        script: impl FnOnce(u64) -> Vec<(u64, u64)>,
    ) -> (Arc<Inner>, Arc<ClaimSocket>, u64, tempfile::TempDir) {
        use crate::client::tests::{offline_inner, seeded_community_store, seeded_state};
        let (store, _) = seeded_community_store();
        let (inner, _published, dir) = offline_inner(store, seeded_state());
        let now = inner.api().server_now_s();
        let socket = inner.socket_requests();
        let fake = Arc::new(ClaimSocket {
            socket: socket.clone(),
            script: Mutex::new(script(now).into()),
            claims: std::sync::atomic::AtomicUsize::new(0),
        });
        socket.attach_sink(Some(fake.clone()));
        socket.on_ready("one".into());
        (inner, fake, now, dir)
    }

    fn claims_sent(fake: &ClaimSocket) -> usize {
        fake.claims.load(std::sync::atomic::Ordering::SeqCst)
    }

    const PARKED_REQUEST: Wanted = Wanted {
        request_id: [0x23; 16],
        channel_id: [7; 16],
        joiner_user: JOINER,
        joiner_device: DEVICE,
        join_epoch: 1,
        depth_wire: Some(1),
    };

    /// CI on #338: a request refused only for its joiner's list is kept for that joiner's list, and for no one else's;
    /// it is answered again at most [`LIST_REPLAYS`] times a start, and any other outcome forgets it.
    #[test]
    fn a_request_refused_for_the_joiners_list_waits_for_that_list() {
        let sharer = Sharer::default();
        let w = PARKED_REQUEST;
        let joiner = HashSet::from([JOINER]);
        sharer.settle(w, Outcome::JoinerListUntrusted);
        assert!(
            sharer
                .take_for_lists(&HashSet::from([[0x55; 16]]))
                .is_empty(),
            "another user's list"
        );
        assert_eq!(
            sharer.take_for_lists(&joiner),
            vec![Wanted {
                depth_wire: None,
                ..w
            }]
        );
        for _ in 1..LIST_REPLAYS {
            sharer.settle(w, Outcome::JoinerListUntrusted);
        }
        assert_eq!(sharer.take_for_lists(&joiner).len(), 1, "three times");
        sharer.settle(w, Outcome::JoinerListUntrusted);
        assert!(sharer.take_for_lists(&joiner).is_empty(), "not a fourth");
        sharer.settle(w, Outcome::JoinerListUntrusted);
        assert!(sharer.take_for_lists(&joiner).is_empty());
        let other = Wanted {
            request_id: [0x24; 16],
            ..w
        };
        sharer.settle(other, Outcome::JoinerListUntrusted);
        sharer.settle(other, Outcome::Shared);
        assert!(
            sharer.take_for_lists(&joiner).is_empty(),
            "shared: forgotten"
        );
    }

    /// Winter batch Task 7: a request parked after its claim ([`still_readable`] answered `RemovalsUnread`) is answered
    /// again on the release under its own claim. The instance refuses a second claim of this device while the first is
    /// live (`claimable()`: 409), so claiming again would drop it as `ClaimConflict` until the claim lapsed. Once the
    /// replay ends in any other outcome, the claim is forgotten.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_request_parked_after_its_claim_replays_without_claiming_again() {
        let (inner, fake, now, _dir) = claim_client(|now| vec![(200, now + 600), (409, 0)]);
        let sharer = inner.sharer().clone();
        let w = PARKED_REQUEST;
        assert_eq!(
            claim_once(&inner, &sharer, w.request_id).await,
            Ok(now + 600)
        );
        assert_eq!(claims_sent(&fake), 1);
        // The group was held between the claim and the build: parked, its claim kept.
        sharer.settle(w, Outcome::RemovalsUnread);
        assert_eq!(sharer.parked(), vec![w.request_id]);
        assert_eq!(sharer.claims(), vec![(w.request_id, now + 600)]);
        // The release replays it ([`on_released`] takes the parked requests): the claim it holds goes on.
        let replayed = sharer.take_parked();
        assert_eq!(replayed.len(), 1);
        assert_eq!(
            claim_once(&inner, &sharer, replayed[0].request_id).await,
            Ok(now + 600),
            "its own live claim, not a second POST"
        );
        assert_eq!(claims_sent(&fake), 1, "claimed once");
        sharer.settle(replayed[0], Outcome::Shared);
        assert!(sharer.claims().is_empty(), "forgotten once shared");
        assert!(sharer.parked().is_empty());
    }

    /// Winter batch Task 7, PR #303 review: a kept claim within [`STORE_WAIT_FLOOR`] of its expiry is not used, nor
    /// claimed again while it is live (the instance's `claimable()` answers 409, and that `ClaimConflict` would drop
    /// the parked request): the replay waits until it lapsed, then claims, and only the new answer is kept.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_claim_near_its_expiry_is_waited_out_then_claimed_again() {
        let floor = STORE_WAIT_FLOOR.as_secs();
        let (inner, fake, now, _dir) = claim_client(|now| vec![(200, now + 600)]);
        let sharer = inner.sharer().clone();
        let w = PARKED_REQUEST;
        // This device's own claim, parked with a few seconds left: the clock is in whole seconds, and one may turn at any
        // moment.
        let ends = now + 3;
        sharer.claimed_now(w.request_id, ends);
        sharer.settle(w, Outcome::RemovalsUnread);
        assert_eq!(sharer.own_claim(w.request_id, now), OwnClaim::Lapsing(ends));
        assert_eq!(
            sharer.live_claim(w.request_id, now),
            None,
            "too near to share under"
        );
        assert_eq!(
            sharer.claims(),
            vec![(w.request_id, ends)],
            "kept while live"
        );
        let replay = {
            let (inner, sharer) = (inner.clone(), sharer.clone());
            tokio::spawn(async move { claim_once(&inner, &sharer, w.request_id).await })
        };
        tokio::time::sleep(Duration::from_millis(700)).await;
        // The clock is read after the count: a claim sent since then is not held against it.
        let sent = claims_sent(&fake);
        assert!(
            sent == 0 || inner.api().server_now_s() > ends,
            "no claim while its own is live"
        );
        assert_eq!(replay.await.unwrap(), Ok(now + 600));
        assert!(
            inner.api().server_now_s() > ends,
            "claimed again only once it lapsed"
        );
        assert_eq!(claims_sent(&fake), 1, "claimed again");
        assert_eq!(sharer.claims(), vec![(w.request_id, now + 600)]);
        assert_eq!(
            sharer.parked(),
            vec![w.request_id],
            "the parked request stays"
        );
        assert_eq!(sharer.live_claim(w.request_id, now), Some(now + 600));
        assert_eq!(
            sharer.live_claim(w.request_id, now + 600 - floor),
            None,
            "lapsing within the floor"
        );
        assert_eq!(
            sharer.own_claim(w.request_id, now + 600),
            OwnClaim::None,
            "a lapsed claim is forgotten"
        );
        assert!(sharer.claims().is_empty());
    }

    /// Winter batch Task 7: another device's claim (409) is a `ClaimConflict` as before and records nothing; a request
    /// that is not parked (the parked set is full) forgets its claim with it; any other outcome forgets the claim.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn only_this_devices_claim_of_a_parked_request_is_kept() {
        let (inner, fake, now, _dir) =
            claim_client(|now| vec![(409, 0), (200, now + 600), (200, now + 600)]);
        let sharer = inner.sharer().clone();
        let w = PARKED_REQUEST;
        assert_eq!(
            claim_once(&inner, &sharer, w.request_id).await,
            Err(Outcome::ClaimConflict)
        );
        assert!(sharer.claims().is_empty(), "a refused claim is not kept");
        sharer.settle(w, Outcome::ClaimConflict);
        assert!(sharer.parked().is_empty());
        // Any outcome but a park forgets the claim.
        assert_eq!(
            claim_once(&inner, &sharer, w.request_id).await,
            Ok(now + 600)
        );
        sharer.settle(w, Outcome::BuildFailed);
        assert!(sharer.claims().is_empty());
        // A park refused for room forgets the claim too.
        for i in 0..PARKED_MAX {
            let mut other = w;
            other.request_id = [
                0x80,
                u8::try_from(i).unwrap(),
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
            ];
            assert!(sharer.park(other, true));
        }
        assert_eq!(
            claim_once(&inner, &sharer, w.request_id).await,
            Ok(now + 600)
        );
        sharer.settle(w, Outcome::RemovalsUnread);
        assert!(!sharer.parked().contains(&w.request_id), "no room");
        assert!(sharer.claims().is_empty(), "not parked: forgotten");
        assert_eq!(claims_sent(&fake), 3);
    }

    /// A request id of its own for the list tests: `tag` and `i` set its first two bytes.
    fn nth(tag: u8, i: usize) -> Wanted {
        let mut request_id = [0; 16];
        request_id[0] = tag;
        request_id[1] = u8::try_from(i).unwrap();
        Wanted {
            request_id,
            ..PARKED_REQUEST
        }
    }

    /// #338 review: a request that spent its [`LIST_REPLAYS`] is dropped from the requests waiting for a list, so the
    /// spent ones never fill [`PARKED_MAX`] for the rest of the start; it is remembered as spent, so the same request
    /// refused again in the start is not kept again.
    #[test]
    fn a_spent_request_leaves_room_and_is_not_kept_again() {
        let sharer = Sharer::default();
        let joiner = HashSet::from([JOINER]);
        for i in 0..PARKED_MAX {
            let w = nth(0x90, i);
            for _ in 0..=LIST_REPLAYS {
                sharer.settle(w, Outcome::JoinerListUntrusted);
            }
        }
        assert!(sharer.take_for_lists(&joiner).is_empty(), "all spent");
        let fresh = nth(0x91, 0);
        sharer.settle(fresh, Outcome::JoinerListUntrusted);
        assert_eq!(
            sharer.take_for_lists(&joiner),
            vec![Wanted {
                depth_wire: None,
                ..fresh
            }],
            "the spent ones leave room"
        );
        // A spent request refused again (the next ready names it) is not kept for a fourth replay.
        sharer.settle(nth(0x90, 0), Outcome::JoinerListUntrusted);
        assert_eq!(
            sharer.take_for_lists(&joiner).len(),
            1,
            "only the fresh one"
        );
    }

    /// #338 review: the spent requests are remembered up to [`SPENT_MAX`] a start; past it a new request is not kept
    /// for its list at all (it waits for the next ready), so no request can start its replays over.
    #[test]
    fn the_spent_requests_are_bounded() {
        let sharer = Sharer::default();
        let joiner = HashSet::from([JOINER]);
        for i in 0..SPENT_MAX {
            let w = nth(0xa0 + u8::try_from(i / 256).unwrap(), i % 256);
            for _ in 0..=LIST_REPLAYS {
                sharer.settle(w, Outcome::JoinerListUntrusted);
            }
        }
        sharer.settle(nth(0xb0, 0), Outcome::JoinerListUntrusted);
        assert!(sharer.take_for_lists(&joiner).is_empty(), "no room left");
    }

    /// #338 review: a request parked after its claim (`RemovalsUnread`), replayed on the release and refused there as
    /// `JoinerListUntrusted` (the trust refresh of the replay found the joiner's list not read yet), keeps its claim while
    /// it waits for the list. Without it the list replay claimed again, and the instance answered this device's own live
    /// claim 409: `ClaimConflict`, the share lost.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_parked_request_refused_for_the_list_keeps_its_claim() {
        let (inner, fake, now, _dir) = claim_client(|now| vec![(200, now + 600), (409, 0)]);
        let sharer = inner.sharer().clone();
        let w = PARKED_REQUEST;
        assert_eq!(
            claim_once(&inner, &sharer, w.request_id).await,
            Ok(now + 600)
        );
        sharer.settle(w, Outcome::RemovalsUnread);
        let released = sharer.take_parked();
        assert_eq!(released.len(), 1);
        sharer.settle(released[0], Outcome::JoinerListUntrusted);
        assert!(
            sharer.parked().is_empty(),
            "waits for the list, not the gate"
        );
        assert_eq!(sharer.claims(), vec![(w.request_id, now + 600)], "kept");
        let replayed = sharer.take_for_lists(&HashSet::from([JOINER]));
        assert_eq!(replayed.len(), 1);
        assert_eq!(
            claim_once(&inner, &sharer, replayed[0].request_id).await,
            Ok(now + 600),
            "its own live claim, not a second POST"
        );
        assert_eq!(claims_sent(&fake), 1);
        // Spent, it forgets the claim with it.
        for _ in 0..LIST_REPLAYS {
            sharer.settle(w, Outcome::JoinerListUntrusted);
        }
        assert!(sharer.take_for_lists(&HashSet::from([JOINER])).is_empty());
        assert!(sharer.claims().is_empty(), "spent: forgotten");
    }

    /// #338 review: a request parked after its claim, refused for its list on the release while the requests waiting for
    /// a list are full ([`PARKED_MAX`]), is kept nowhere: its claim is forgotten with it (it lapses at the instance).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_parked_request_with_no_room_to_wait_forgets_its_claim() {
        let (inner, fake, now, _dir) = claim_client(|now| vec![(200, now + 600)]);
        let sharer = inner.sharer().clone();
        let w = PARKED_REQUEST;
        for i in 0..PARKED_MAX {
            sharer.settle(nth(0xc0, i), Outcome::JoinerListUntrusted);
        }
        assert_eq!(
            claim_once(&inner, &sharer, w.request_id).await,
            Ok(now + 600)
        );
        assert_eq!(claims_sent(&fake), 1);
        sharer.settle(w, Outcome::RemovalsUnread);
        assert_eq!(sharer.claims(), vec![(w.request_id, now + 600)], "parked");
        let released = sharer.take_parked();
        assert_eq!(released.len(), 1);
        sharer.settle(released[0], Outcome::JoinerListUntrusted);
        assert!(sharer.parked().is_empty(), "not parked again");
        assert!(
            !sharer
                .take_for_lists(&HashSet::from([JOINER]))
                .iter()
                .any(|k| k.request_id == w.request_id),
            "no room to wait"
        );
        assert!(sharer.claims().is_empty(), "kept nowhere: forgotten");
    }
}
