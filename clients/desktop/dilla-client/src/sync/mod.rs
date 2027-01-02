//! The sync engine: a port of `packages/client-core/src/sync/{engine,channel,send,joinall}.ts` over
//! `dilla_core::client::ClientCore`. The core decides and persists (decryption, seq order, de-duplication, the outbox);
//! the engine transports, in the same order and with the same recoveries as the TS engine:
//!
//! - **Live frames** (ops 16 and 19) are applied in seq order on the group's lane: a seq below the group's `next_seq`
//!   is a duplicate and dropped, a seq above it is a gap and starts a catch-up instead, and only the expected seq is
//!   applied. A frame for a group still registering or joining is held (at most 512) until it is active.
//! - **Catch-up** reads messages and handshakes from `next_seq` in pages and applies them up to [`timeline::through_of`],
//!   until both pages come back short. It runs on every ready for every active group (after the heal check) and on
//!   every gap, so a device that was away gets exactly what it missed, once, in order.
//! - **Sends** go through the core's outbox (`send_prepare` → `send_encrypt` → `POST message` → `send_confirm`), one
//!   at a time per group, with send.ts's answers to a lost response (catch up, then wait for the echo before a resend),
//!   429 (slow mode), 425 (a commit is due), 422 at a stale epoch (re-frame once), 403 (resync) and 401. A leaf verdict
//!   (`E_DEVICE_UNLISTED`, ...) at queueing or sealing reads the group's device lists again and tries once more.
//! - **Membership**: Welcomes (ready, op 20, before every join), external joins of every expected group (join-all) and
//!   of an opened channel, registration of a channel's first group, resync of a lost group.
//! - **Commits** of pending proposals on `commit.needed` (op 17) or after the instance's backoff when this device
//!   volunteers.
//!
//! Every heavy step (MLS, SQLCipher) runs on the blocking pool ([`api::with_core`]); the gateway's event loop
//! ([`Engine::run_events`]) only decodes and hands work to lanes, so a slow decrypt never stalls the event stream (the
//! gateway tears a connection down when an event is left untaken for its ack timeout).
//!
//! - **Moderation removals** ([`removals`]): a community group's signed removal feed is read before the group is
//!   reported changed (every apply), on every `message.deleted`, when its channel is opened, and after every ready.
//! - **Failure**: every job the engine spawns is watched; one that panics stops the engine and is reported
//!   ([`SyncHooks::failed`]), never lost silently with its lane.
//!
//! Not ported here: attachments (`beforeSend`), DMs, calls and Bot groups (the screens plan's areas).

pub mod api;
pub mod assets;
pub mod file_removals;
pub mod lanes;
pub mod removals;
pub mod requests;
pub mod route;
mod second_look;
pub mod timeline;
pub mod trust;
pub mod value;

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dilla_core::client::ClientError as CoreError;
use tokio::sync::mpsc;
use tokio::task::AbortHandle;
use tokio::time::Instant;

use crate::account::keypackages::RETRY_MAX_MS;
use crate::gateway::frames::{self, Frame, Op, Value};
use crate::gateway::{ReadyInfo, WsGateway};
use crate::seams::GatewayEvent;
use crate::state::hex;

use api::{Api, ApiError, CoreHandle, InstanceInfo, with_core};
use lanes::Lanes;
use timeline::{
    ApplyResult, HANDSHAKE_PAGE, MESSAGE_PAGE, PageInfo, live_row, through_of, welcome_page,
};
use value::{DecodeError, Rows, arr, bin16, opt, u53, uint};

type BoxFut<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;
type Gid = [u8; 16];

/// The outbox error of a type 7 (history share) failed because this account withdrew its DM history opt-in
/// ([`fail_queued_shares`]): the sharer counts it as a withdrawal, not a failed send.
pub(crate) const SHARE_WITHDRAWN: &str = "withdrawn";

/// Fails every type 7 (history share) of `g` still queued (state 0) on this device, with [`SHARE_WITHDRAWN`].
///
/// It runs in the core call that queues the opt-in "off", under the prepare gate ([`Engine::send_opt_out`]), so no
/// type 7 is written between the two: the sharer's last check (`queue_history`, under the same gate) reads the "off".
/// A drain that already picked the row is refused by `send_encrypt` (`E_CORE_STATE`), because the row is no longer
/// queued, so it never leaves the device. A row in flight (state 1) cannot be recalled: the instance may already hold
/// it, so it is left alone, and that share completes or fails on its own. A failed row whose sharer is gone (the app
/// restarted between the queue and the withdrawal) stays failed and unsent: a type 7 has no timeline item.
/// Another device of this account that already queued a share is not withdrawn: it withdraws only the shares it queues
/// after it reads this "off".
fn fail_queued_shares(c: &mut dilla_core::client::ClientCore, g: &Gid) -> Result<(), CoreError> {
    let rows = crate::state::messages::decode_outbox(&c.outbox(g)?).map_err(|_| CoreError {
        code: "E_CORE_STORAGE",
        detail: "outbox".to_owned(),
    })?;
    for row in rows.iter().filter(|r| r.kind == 7 && r.state == 0) {
        c.send_fail(&row.msg_id, SHARE_WITHDRAWN)?;
    }
    Ok(())
}

/// engine.ts `SYNC`.
pub const COMMIT_RETRY_MAX: u32 = 5;
pub const COMMIT_JITTER_MS: u64 = 400;
pub const MEMBERSHIP_WAIT: Duration = Duration::from_millis(2000);
/// How often an open whose external join was refused 425 `E_COMMIT_REQUIRED` reads the group's epoch while it waits for
/// a member's commit to end the freeze (the Bot's `musicCallUnfrozenPoll`). The wait itself is bounded by the instance's
/// `retry_after_ms` (its commit deadline), never past [`MEMBERSHIP_WAIT`].
pub const UNFROZEN_POLL: Duration = Duration::from_millis(100);
pub const ECHO_WAIT: Duration = Duration::from_millis(5000);
pub const REGISTER_RETRY_MAX: u32 = 3;
pub const CURSOR_DEBOUNCE: Duration = Duration::from_millis(30_000);
pub const JOIN_ALL_RETRY: Duration = Duration::from_millis(60_000);
/// engine.ts `HELD_MAX`: frames held per group while it registers or joins.
pub const HELD_MAX: usize = 512;
/// How many groups' backlogs are retried at once ([`Engine::retry_backlog`]): an outage fails many together.
const BACKLOG_RETRIES: usize = 4;
/// How long one of them keeps its turn at most: a retry that only waits (for its lane, or for an answer) goes on without.
const BACKLOG_TURN: Duration = Duration::from_secs(10);
/// Within what time a refused rejoin is tried again once there is a reason to ([`Engine::resync_sooner`]).
const RESYNC_SPREAD_MS: u64 = 3_000;
/// How far a call's pause between retries grows (other groups': 5 min): its people do not hear each other meanwhile.
const CALL_RETRY_MAX_MS: u64 = 30_000;

/// errors.ts `LEAF_VERDICTS`: one list, the trust refresh's.
use trust::LEAF_VERDICTS;
/// errors.ts `FAILED_LEAF`.
const FAILED_LEAF: &[&str] = &[
    "E_DEVICE_UNLISTED",
    "E_DEVICE_REVOKED",
    "E_CREDENTIAL",
    "E_TIER_MISMATCH",
    "E_UMK_CHANGED",
];

/// Why a sync step failed.
#[derive(Debug, Clone, thiserror::Error)]
pub enum SyncError {
    #[error("{0}")]
    Api(ApiError),
    #[error("{0}")]
    Core(CoreError),
    #[error("{0}")]
    Decode(DecodeError),
    #[error("E_SYNC_STOPPED")]
    Stopped,
    #[error("E_REGISTER_RACE")]
    RegisterRace,
    #[error("E_CHANNEL_GONE")]
    ChannelGone,
}

impl SyncError {
    /// The stable code (channel.ts `codeOf`).
    pub fn code(&self) -> String {
        match self {
            Self::Api(e) => e.code.clone(),
            Self::Core(e) => e.code.to_owned(),
            Self::Decode(_) => "E_CORE_DECODE".into(),
            Self::Stopped => "E_SYNC_STOPPED".into(),
            Self::RegisterRace => "E_REGISTER_RACE".into(),
            Self::ChannelGone => "E_CHANNEL_GONE".into(),
        }
    }

    pub(crate) fn api(&self) -> Option<&ApiError> {
        match self {
            Self::Api(e) => Some(e),
            _ => None,
        }
    }

    /// How long the instance asked to be left alone, in ms ([`trust::asked_ms`]).
    fn asked_ms(&self) -> u64 {
        trust::asked_ms(self.api().and_then(|e| e.retry_after_ms))
    }
}

impl From<ApiError> for SyncError {
    fn from(e: ApiError) -> Self {
        Self::Api(e)
    }
}
impl From<CoreError> for SyncError {
    fn from(e: CoreError) -> Self {
        Self::Core(e)
    }
}
impl From<DecodeError> for SyncError {
    fn from(e: DecodeError) -> Self {
        Self::Decode(e)
    }
}

/// core-port.ts `GroupInfo`: `[group_id, kind, community_id|null, target_id, state, epoch, next_seq, proposals_pending,
/// pending_commit]`. States: 0 registering, 1 joining, 2 active, 3 needs resync, 4 gone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupRow {
    pub group_id: Gid,
    pub kind: u64,
    pub community_id: Option<Gid>,
    pub target_id: Gid,
    pub state: u8,
    pub epoch: u64,
    pub next_seq: u64,
    pub proposals_pending: u64,
    pub pending_commit: bool,
}

impl GroupRow {
    fn read(v: &Value) -> Result<Self, DecodeError> {
        let a = arr(v, 9)?;
        let state = u53(&a[4])?;
        if state > 4 {
            return Err(DecodeError("group state"));
        }
        Ok(Self {
            group_id: bin16(&a[0])?,
            kind: u53(&a[1])?,
            community_id: opt(&a[2], bin16)?,
            target_id: bin16(&a[3])?,
            state: state as u8,
            epoch: uint(&a[5])?,
            next_seq: uint(&a[6])?,
            proposals_pending: u53(&a[7])?,
            pending_commit: uint(&a[8])? == 1,
        })
    }

    pub fn decode_all(raw: &[u8]) -> Result<Vec<Self>, DecodeError> {
        Rows::of(raw)?.iter().map(Self::read).collect()
    }

    pub fn decode_one(raw: &[u8]) -> Result<Option<Self>, DecodeError> {
        match value::decode(raw)? {
            Value::Null => Ok(None),
            v => Self::read(&v).map(Some),
        }
    }
}

/// core-port.ts `ExpectedGroup`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExpectedGroup {
    pub group_id: Gid,
    pub community_id: Option<Gid>,
    pub channel_id: Gid,
    pub policy_version: u64,
}

fn encode_expected(list: &[ExpectedGroup]) -> Vec<u8> {
    Value::Array(
        list.iter()
            .map(|e| {
                Value::Array(vec![
                    Value::Bytes(e.group_id.to_vec()),
                    e.community_id
                        .map_or(Value::Null, |c| Value::Bytes(c.to_vec())),
                    Value::Bytes(e.channel_id.to_vec()),
                    Value::Uint(e.policy_version),
                ])
            })
            .collect(),
    )
    .encode()
}

/// What a membership report says (engine.ts `onMembership`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Membership {
    Resyncing,
    NotMember,
    /// Not a member, and the rejoin is tried again: it can succeed once another member's device has committed
    /// ([`needs_member`]).
    Waiting,
    Member,
}

/// What the engine tells the client model (engine.ts `SyncDeps` callbacks). Each must return at once: the model does
/// its own reads elsewhere.
pub trait SyncHooks: Send + Sync {
    /// A group's rows or its outbox changed (`onGroupChanged`, `onOutboxChanged`).
    fn group_changed(&self, group: Gid);
    /// `onMembership`.
    fn membership(&self, group: Gid, status: Membership);
    /// A leaf's trust verdict may have changed (`onTrustChanged`).
    fn trust_changed(&self);
    /// The gateway's ready, its loss and its refusals.
    fn connection(&self, event: ConnectionEvent);
    /// `community.changed` (op 54): the community's structure changed; the model reads it again.
    fn community_changed(&self, community: Gid);
    /// `account_changed` (op 13, Part C wave 2): another device of this account wrote an account section, or (kind 255)
    /// changed how the account signs in, or (kind 1) the account's own device list changed; `version` is the frame's.
    fn account_changed(&self, _kind: u8, _version: u64) {}
    /// A trust pass cached the account's own device list at `version`, newer than the one the core accepted (a leaf of
    /// a device added since, on an instance that sends no op 13 kind 1): the client reads its own list again.
    fn own_list_cached(&self, _version: u64) {}
    /// The core took the newest signed lists of `users` (a trust pass, or a removal feed's read): what waited for one of
    /// them may go on. Each must return at once.
    fn lists_taken(&self, _users: &std::collections::HashSet<[u8; 16]>) {}
    /// `history_wanted` (op 22, Part C wave 4): a device gained a channel and wants its history; the sharer decides.
    fn history_wanted(&self, _wanted: frames::HistoryWantedFrame) {}
    /// A frame the engine does not consume, for the area [`route::route`] names (presence, typing, voice state, rings,
    /// AFK, the app build, the Bot's frames). The client hands it to that area's feature.
    fn area_frame(&self, _area: crate::features::Area, _frame: Frame) {}
    /// A job of the engine panicked without poisoning the core (a bug in the engine, not the store): the engine has
    /// stopped, and the client is to report itself failed rather than carry on with a lane that silently lost a job.
    fn failed(&self) {}
    /// A community group's removal feed was read to its end (the core holds every tombstone the instance has): its
    /// timeline may be published ([`Engine::recover_removals_all`] lists those whose read failed). `let_go` says whether
    /// it was held or waited until now ([`RemovalsOwed::read`]).
    fn removals_read(&self, _group: Gid, _let_go: bool) {}
    /// A community group's removal feed could not be read on an apply (its rows are stored): its timeline stays hidden
    /// until a later read of the feed succeeds ([`SyncHooks::removals_read`]), which the client retries unless `why` is
    /// final.
    fn removals_unread(&self, _group: Gid, _why: removals::FeedFailure) {}
    /// engine.ts `onUnexpectedWelcome`: a Welcome for a group this device does not expect was kept (a DM another person
    /// just opened). Once per group until the expected set changes; the client reads its DM list again.
    fn unexpected_welcome(&self, _group: Gid) {}
    /// An own outbox row of `group` was stored at `seq` (engine.ts `onPosted`): its kind (3 and 4 are a reaction
    /// added and removed), the message it folds onto and its body. The role panels area offers a reaction to the
    /// instance as a panel action.
    fn posted(&self, _group: Gid, _kind: u8, _target: Option<Gid>, _body: &str, _seq: u64) {}
    /// The instance refused the own outbox row `msg` of `group` for good (send.ts `drainOne`'s catch-all: the row is
    /// failed): its kind, the message it folds onto and the refusal's code. The messages area repairs a delete refused
    /// because its own copy of the member's timeout was stale ([`crate::features::messages`]).
    fn fold_refused(&self, _group: Gid, _msg: Gid, _kind: u8, _target: Option<Gid>, _code: &str) {}
    /// Wire 8: an assets group's apply changed its community's catalog (entries accepted, a remove hint, parked records
    /// waiting for an uploader's device-list history). The soundboard area reads the catalog again.
    fn assets_applied(&self, _assets: timeline::AssetsApply) {}
    /// Wire 8: a call group's apply accepted a play or a stop, from a live frame or a catch-up page (`source`). The
    /// soundboard area's gate decides whether it plays (spec § 6 rules 1 to 5).
    fn sound_play(&self, _group: Gid, _play: timeline::PlayRow, _source: Source) {}
    /// Wire 10: a call group's apply accepted a call state (a screen share's quality), from a live frame or a catch-up
    /// page (`source`); the share quality area takes it ([`crate::features::share_quality`]).
    fn call_state(&self, _group: Gid, _row: timeline::CallStateRow, _source: Source) {}
}

/// The gateway's lifecycle as the model sees it.
#[derive(Clone, Debug)]
pub enum ConnectionEvent {
    Ready(Box<ReadyInfo>),
    Down,
    /// The gateway stopped for good, with the close code (or 401 for a refused upgrade).
    Refused(crate::gateway::Refusal, u16),
}

#[derive(Default)]
struct JoinAllState {
    running: bool,
    again: bool,
    retry: Option<AbortHandle>,
}

#[derive(Default)]
struct St {
    ready: Option<ReadyInfo>,
    /// The readies this engine had, counted as each comes in (before the client hears of it).
    ready_gen: u64,
    /// The ready whose catch-ups [`Self::backlog_waiting`] lists (it equals [`Self::ready_gen`] once the ready's job
    /// listed them).
    swept_gen: u64,
    /// The groups whose backlog the last ready's catch-up has not finished reading (see [`Engine::backlog_pending`]).
    /// Any catch-up of a group that ends takes it off ([`Engine::backlog_done`]), whatever started it: it read to the
    /// end then (or gave up), which is all the list waits for.
    backlog_waiting: HashSet<Gid>,
    /// The groups to be read until a catch-up does ([`Engine::retry_backlog`]): those of the last ready, and each whose
    /// catch-up failed since. A failed heal check or catch-up is retried on a backoff, so what is missing never waits
    /// for the group's next live frame.
    backlog_owed: HashMap<Gid, BacklogOwed>,
    /// Tests: the last ready whose job ran to its end ([`Engine::ready_job_done`]).
    #[cfg(feature = "testing")]
    ready_job_done: u64,
    /// The hello's backoff (volunteer commits wait it out).
    backoff: (u64, u64),
    expected: Vec<ExpectedGroup>,
    opened: HashMap<Gid, ExpectedGroup>,
    /// The channels that this start's first own lists named, when it began with those of the last one
    /// ([`Engine::lists_read`]).
    listed: HashSet<Gid>,
    held: HashMap<Gid, Vec<Frame>>,
    heal_blocked: HashSet<Gid>,
    echo_wait: HashMap<Gid, (Gid, AbortHandle)>,
    epoch_wait: HashMap<Gid, AbortHandle>,
    slow_wait: HashMap<Gid, (AbortHandle, Instant)>,
    slowed: HashSet<Gid>,
    queued: Vec<Gid>,
    count425: HashMap<Gid, u32>,
    reframed_once: HashSet<(Gid, Gid)>,
    trust_retried: HashMap<(Gid, Gid), bool>,
    /// Groups whose removal recovery already reset the trust memory for a moderator this ready (once per group per
    /// ready, as `trust_retried` bounds a send's trust retry).
    removal_trust_tried: HashSet<Gid>,
    /// The same bound for the removal feed an apply reads ([`Engine::apply_hook`]), apart from the ready's own feed
    /// read, which otherwise uses the one retry up before a catch-up's apply needs it.
    apply_trust_tried: HashSet<Gid>,
    /// The same bound for the feed of removed files.
    file_trust_tried: HashSet<Gid>,
    /// The feeds that wait before an entry for their group's backlog ([`Engine::behind`]).
    feed_waits: HashSet<(removals::Feed, Gid)>,
    file_retries: file_removals::Retries,
    second_look: second_look::SecondLook,
    /// The groups whose rejoin was tried since the last ready, and whether it may be tried again.
    resync_tried: HashMap<Gid, ResyncTried>,
    recovery_generation: HashMap<Gid, u64>,
    quiet: HashSet<Gid>,
    lost_reported: HashSet<Gid>,
    /// Unexpected groups already reported ([`SyncHooks::unexpected_welcome`]); cleared when the expected set changes.
    unexpected_reported: HashSet<Gid>,
    volunteer: HashMap<Gid, AbortHandle>,
    cursor_timer: HashMap<Gid, AbortHandle>,
    timers: Vec<AbortHandle>,
    /// The trust pass armed for the earliest failed leaf's retry ([`Engine::arm_trust_retry`]), and when it runs.
    trust_retry: Option<(Instant, AbortHandle)>,
    /// The groups whose pass for a held message runs ([`Engine::refresh_held_trust`]): `true` once another such
    /// message came meanwhile, which asks for one pass more.
    held_passes: HashMap<Gid, bool>,
    /// Tests: how many of those passes started.
    #[cfg(test)]
    held_passes_run: usize,
    join_all: JoinAllState,
    /// Wire 8: the assets groups this engine knows (from `GET …/assets-group`), each with its community.
    assets_groups: HashMap<Gid, Gid>,
}

/// A rejoin tried since the last ready ([`St::resync_tried`]). There is one per ready, unless it was refused for a
/// reason that can pass ([`can_pass`]): that one is tried again on the backoff of the group's backlog
/// ([`Engine::retry_backlog`]), which a new epoch and the instance's word bring forward ([`Engine::resync_sooner`]).
#[derive(Default)]
struct ResyncTried {
    /// The highest epoch known of the group: the one the refusal came at, or one a frame named since.
    epoch: u64,
    again: Again,
    /// A refusal said that another member's device has to commit first ([`needs_member`]), and none since was final.
    needs_member: bool,
}

/// Whether a rejoin is tried again before the next ready.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Again {
    /// It runs, it succeeded, or its refusal is final.
    #[default]
    No,
    /// Not before the backoff's turn.
    Waits,
    /// The next catch-up that asks for it tries it.
    Due,
}

impl St {
    /// Whether no rejoin of `g` is to be tried now.
    fn resync_spent(&self, g: &Gid) -> bool {
        self.resync_tried
            .get(g)
            .is_some_and(|t| t.again != Again::Due)
    }

    /// Whether `g`'s refused rejoin waits to be tried again.
    fn resync_waits(&self, g: &Gid) -> bool {
        self.resync_tried
            .get(g)
            .is_some_and(|t| t.again == Again::Waits)
    }
}

/// Whose one trust retry per ready a removal feed read takes ([`Engine::recover_removals_with`]).
#[derive(Clone, Copy)]
enum TrustRetry {
    /// A ready's, an open's, a removal frame's or the publisher's retry of the feed.
    Read,
    /// An apply's ([`Engine::apply_hook`]).
    Apply,
}

/// How many removal feeds are read at once ([`Engine::recover_removals_of`]): what a person asks for meanwhile gets a
/// turn at the instance and at the store.
const FEEDS_AT_ONCE: usize = 4;

/// How long a feed read keeps its place among the [`FEEDS_AT_ONCE`]. A read that takes longer goes on, and the next one
/// starts beside it: an instance that does not answer costs the time of one
/// request, with its repeats, not that for every four groups.
const FEED_PLACE_HELD: Duration = Duration::from_secs(2);

/// How many feed reads are out at most, slow ones and those of a retry among them: half of what the connection takes, so
/// that what a person does never waits for feeds that do not answer.
const FEEDS_OUT: usize = requests::MAX_IN_FLIGHT / 2;

/// How long after a ready the other feeds wait for the one of the channel a person looks at
/// ([`Engine::recover_removals_all`]). A slow one goes on beside them.
const OPEN_FEED_ALONE: Duration = Duration::from_secs(1);

/// One group's backlog still to be read ([`St::backlog_owed`]).
#[derive(Default)]
struct BacklogOwed {
    /// The last ready owes it ([`Engine::behind`]); otherwise a catch-up after it failed.
    by_ready: bool,
    /// The instance's `next_seq` from the last heal check: a catch-up that read to the end below it still owes.
    target: Option<u64>,
    /// The last retry's wait ([`trust::retry_wait_ms`]: 5 s doubling to 5 min, or longer when the instance asked).
    delay_ms: u64,
    /// When the armed retry is due, and its timer, if one is.
    timer: Option<(Instant, AbortHandle)>,
}

/// The community text groups (kind 0 with a community) whose stored history may not be shown yet: each turned active,
/// or left gone (state 4, whose row keeps its history: an external join stages it joining, then the join's round trip
/// runs), and its removal feed has not been read since. A group is marked in the same core call that moves it
/// (`welcomes_apply`, `group_join_external`, `group_joined`, `group_registered`), under the core's lock, so no read of
/// the rows finds it moved before it is marked. The mark is taken off only by a feed read of the group that started
/// after it was set and succeeded ([`Engine::recover_removals_with`]), or by a read that finds the group has no feed
/// ([`Engine::feed_read`]). The publisher and every reader of stored messages show nothing of a marked group.
///
/// So is a group whose feed could not be read ([`Engine::feed_failed`]).
///
/// It also knows the groups whose feed was read to its end since the last ready
/// ([`RemovalsOwed::read_since_ready`]): of no other community text group is anything stored read or shown.
///
/// The files of a marked group wait, too, for a feed of their own ([`file_removals::FileGate`]).
#[derive(Clone, Debug, Default)]
pub struct RemovalsOwed {
    marks: Arc<Mutex<OwedMarks>>,
    files: file_removals::FileGate,
}

#[derive(Debug, Default)]
struct OwedMarks {
    /// Each mark's tick: a feed read that started before it does not take it off.
    marks: HashMap<Gid, u64>,
    clock: u64,
    /// Counts the readies. 0: there was none yet (the start, offline).
    ready: u64,
    /// The groups whose feed was read to its end by a read that started after the `ready`th ready.
    read: HashSet<Gid>,
    /// Tests that are not about the feeds: every group counts as read until the next ready.
    #[cfg(test)]
    all_read: bool,
}

/// When a feed read started ([`RemovalsOwed::read_started`]).
#[derive(Clone, Copy, Debug)]
pub(crate) struct FeedReadStart {
    clock: u64,
    ready: u64,
}

impl RemovalsOwed {
    fn lock(&self) -> std::sync::MutexGuard<'_, OwedMarks> {
        self.marks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Whether `group`'s stored history waits for its removal feed (it moved, and its feed has not been read since).
    pub fn contains(&self, group: &Gid) -> bool {
        self.lock().marks.contains_key(group)
    }

    /// Runs `f`, a core call that may move groups, and marks every community text group it moved out of gone (to any
    /// state) or into active ([`owed_after`]); answers `f`'s answer and the groups marked. It runs inside the core
    /// call's closure, so the core's lock is held throughout. A row read that fails before the call marks every
    /// community group not gone after it; one that fails after it marks every group of the call's `scope` (the groups
    /// `f`'s answer names): both fail closed.
    pub(crate) fn activating<T>(
        &self,
        c: &mut dilla_core::client::ClientCore,
        scope: impl FnOnce(&T) -> Vec<Gid>,
        f: impl FnOnce(&mut dilla_core::client::ClientCore) -> T,
    ) -> (T, Vec<Gid>) {
        let before = community_states(c);
        let out = f(c);
        let turned = match community_states(c) {
            Some(after) => owed_after(before.as_ref(), &after),
            None => scope(&out),
        };
        self.mark(&turned);
        (out, turned)
    }

    fn mark(&self, groups: &[Gid]) {
        self.files.activated(groups);
        let mut owed = self.lock();
        for g in groups {
            owed.clock += 1;
            let at = owed.clock;
            owed.marks.insert(*g, at);
            owed.read.remove(g);
        }
    }

    /// A ready came: whatever was read before it may lack a removal made since. Called before anybody hears of the ready.
    pub(crate) fn ready(&self) {
        let mut owed = self.lock();
        owed.ready += 1;
        owed.read.clear();
        #[cfg(test)]
        {
            owed.all_read = false;
        }
    }

    /// Whether `group`'s feed was read to its end, by a read that started after the last ready.
    pub(crate) fn read_since_ready(&self, group: &Gid) -> bool {
        let owed = self.lock();
        #[cfg(test)]
        if owed.all_read {
            return true;
        }
        owed.read.contains(group)
    }

    /// For tests that are not about the feeds: every group counts as read, until the next ready.
    #[cfg(test)]
    pub(crate) fn read_all_for_test(&self) {
        self.lock().all_read = true;
    }

    /// A feed read starts now ([`RemovalsOwed::read`]).
    pub(crate) fn read_started(&self) -> FeedReadStart {
        let owed = self.lock();
        FeedReadStart {
            clock: owed.clock,
            ready: owed.ready,
        }
    }

    /// `group`'s feed was read to its end by a read that began at `started`: its mark is taken off, unless it was set
    /// after, and the group counts as read, unless a ready came after or its mark stays. Before the first ready nothing
    /// counts. Answers whether that let the group go: it was held or waited until now.
    pub(crate) fn read(&self, group: &Gid, started: FeedReadStart) -> bool {
        let unmarked = self.no_feed(group, started);
        let mut owed = self.lock();
        let counts =
            started.ready != 0 && started.ready == owed.ready && !owed.marks.contains_key(group);
        (counts && owed.read.insert(*group)) || unmarked
    }

    /// `group` has no feed to read, as a look that began at `started` found: only its mark is taken off, unless it was
    /// set after. Answers whether one was.
    fn no_feed(&self, group: &Gid, started: FeedReadStart) -> bool {
        let mut owed = self.lock();
        if owed.marks.get(group).is_some_and(|at| *at <= started.clock) {
            owed.marks.remove(group);
            true
        } else {
            false
        }
    }
}

/// Each community text group's state in the core's rows, or `None` when they cannot be read.
fn community_states(c: &dilla_core::client::ClientCore) -> Option<HashMap<Gid, u8>> {
    let raw = c.groups().ok()?;
    let rows = GroupRow::decode_all(&raw).ok()?;
    Some(
        rows.into_iter()
            .filter(|r| r.kind == 0 && r.community_id.is_some())
            .map(|r| (r.group_id, r.state))
            .collect(),
    )
}

/// The community groups a core call moved so that their stored history waits for the feed: out of gone (to any state),
/// or into active from any other state (a new row included). With no `before` (its read failed), every group not gone
/// after the call.
fn owed_after(before: Option<&HashMap<Gid, u8>>, after: &HashMap<Gid, u8>) -> Vec<Gid> {
    after
        .iter()
        .filter(|(g, now)| match before {
            None => **now != 4,
            Some(before) => {
                let was = before.get(*g).copied();
                (was == Some(4) && **now != 4) || (**now == 2 && was != Some(2))
            }
        })
        .map(|(g, _)| *g)
        .collect()
}

/// The groups a `welcomes_apply` answer names (its outcomes `[id, group, outcome, ..]`): the scope of its mark when the
/// rows cannot be read after it ([`RemovalsOwed::activating`]).
fn welcome_groups(answer: &Result<Vec<u8>, CoreError>) -> Vec<Gid> {
    let Ok(raw) = answer else {
        return Vec::new();
    };
    let Ok(rows) = Rows::of(raw) else {
        return Vec::new();
    };
    rows.iter()
        .filter_map(|o| arr(o, 4).ok().and_then(|a| bin16(&a[1]).ok()))
        .collect()
}

/// The sync engine of one client.
pub struct Engine {
    /// This engine, for the timers a `&self` method arms ([`Engine::arm_trust_retry`]).
    me: std::sync::Weak<Engine>,
    core: CoreHandle,
    api: Arc<Api>,
    lanes: Arc<Lanes>,
    hooks: Arc<dyn SyncHooks>,
    instance: InstanceInfo,
    st: Mutex<St>,
    stopped: AtomicBool,
    trust: tokio::sync::Mutex<trust::TrustMemory>,
    /// The single-flight trust refresh and its revision (Task 13, `trust::TrustPass`).
    trust_pass: trust::TrustPass,
    /// What a pass nobody waits for waits for itself ([`trust::PageWait`]).
    page: trust::PageWait,
    gateway: Mutex<Option<Arc<WsGateway>>>,
    /// The channel a person looks at ([`Engine::looks_at`]).
    looked_at: Mutex<Option<[u8; 16]>>,
    /// The turns of the feed reads ([`FEEDS_OUT`]).
    feeds_out: Arc<tokio::sync::Semaphore>,
    /// The turns of the backlog retries ([`BACKLOG_RETRIES`], [`BACKLOG_TURN`]).
    backlog_turns: Arc<tokio::sync::Semaphore>,
    /// How many sends a leaf verdict refused and [`Engine::send_with_trust_retry`] queued again (tests read it).
    trust_retries: std::sync::atomic::AtomicU64,
    /// How many own rows the instance refused for good and [`SyncHooks::fold_refused`] was told of (tests read it).
    fold_refusals: std::sync::atomic::AtomicU64,
    /// Held over a send's `send_prepare` and the push of its id onto `queued`, and over a drain's outbox read and the
    /// `queued` it ranks by ([`Engine::queue_prepared`], [`Engine::outbox_in_queue_order`]): local core calls only.
    prepare_gate: tokio::sync::Mutex<()>,
    /// The community groups turned active whose removal feed is still owed (the publisher's gate reads it).
    removals_owed: RemovalsOwed,
    /// When each group's leaves were last read again for a send or the voice loop ([`Engine::refresh_group_trust_once`]).
    leaf_refreshes: Mutex<LeafRefreshes>,
    /// The send catch-up queued on each group's lane and not started yet, with its id and its answer to come
    /// ([`Engine::catch_up_detached`]): a later ask waits for it instead of queuing another.
    send_catch_ups: Mutex<SendCatchUps>,
    /// Feature `testing` ([`Engine::hold_trust_passes`]): while held, a trust pass (and a commit's Add check) waits
    /// before it reads anything; the readers already past that wait are counted.
    #[cfg(feature = "testing")]
    trust_hold: tokio::sync::watch::Sender<TrustHoldState>,
}

/// Feature `testing`: [`Engine::hold_trust_passes`]'s state.
#[cfg(feature = "testing")]
#[derive(Default)]
struct TrustHoldState {
    /// The trust passes and Add checks wait.
    held: bool,
    /// The trust passes and Add checks reading now (each past its wait).
    reading: u32,
}

/// Feature `testing`: one reader counted by [`Engine::trust_pass_held`], until dropped.
#[cfg(feature = "testing")]
pub(crate) struct TrustReading<'a>(&'a tokio::sync::watch::Sender<TrustHoldState>);

#[cfg(feature = "testing")]
impl Drop for TrustReading<'_> {
    fn drop(&mut self) {
        self.0.send_modify(|h| h.reading -= 1);
    }
}

/// A heal check that failed, by its status and code only (never a group id): it holds the group's backlog and drains
/// until the retry reads it.
fn log_heal_failed(e: &SyncError) {
    log::warn!(
        "sync: a heal check failed: status {} code {}",
        e.api().map_or(0, |a| a.status),
        e.code()
    );
}

/// [`Engine::feed_read`]'s answer for a row whose feed is not read now, or `None` for one it reads (an active, settled
/// community group). A group that is not a community text group has no feed (Ok). Jonas (2026-11-13), stricter than
/// the web: a community group that is registering, joining or waiting for a resync keeps its history hidden until its
/// feed is read. Nothing is requested now (the core cannot ingest into it); the retry reads it once the group is
/// active again. A gone row (state 4) is not held: no timeline is read for it, and the core call that turns it active
/// again marks it owed ([`RemovalsOwed`]) until its feed is read. Holding it would keep the publisher's one backoff at
/// 5 min for every other held group, as long as the row stays gone.
pub(crate) fn feed_unreadable(row: &GroupRow) -> Option<Result<(), removals::FeedFailure>> {
    use removals::FeedFailure;
    if row.kind != 0 || row.community_id.is_none() || row.state == 4 {
        return Some(Ok(()));
    }
    if row.state != 2 {
        return Some(Err(FeedFailure::Transient("E_GROUP_NOT_ACTIVE".into())));
    }
    if row.pending_commit {
        return Some(Err(FeedFailure::Transient("E_COMMIT_PENDING".into())));
    }
    None
}

fn key(g: &Gid) -> String {
    format!("g:{}", hex(g))
}

fn now_s() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn random_below(max: u64) -> u64 {
    let mut b = [0u8; 8];
    let _ = getrandom::fill(&mut b);
    u64::from_le_bytes(b) % max.max(1)
}

impl Engine {
    pub fn new(
        core: CoreHandle,
        api: Arc<Api>,
        hooks: Arc<dyn SyncHooks>,
        instance: InstanceInfo,
    ) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            me: me.clone(),
            core,
            api,
            lanes: Arc::default(),
            hooks,
            instance,
            st: Mutex::new(St {
                backoff: (300, 300),
                ..St::default()
            }),
            stopped: AtomicBool::new(false),
            trust: tokio::sync::Mutex::default(),
            trust_pass: trust::TrustPass::default(),
            page: trust::PageWait::default(),
            trust_retries: std::sync::atomic::AtomicU64::new(0),
            fold_refusals: std::sync::atomic::AtomicU64::new(0),
            prepare_gate: tokio::sync::Mutex::const_new(()),
            removals_owed: RemovalsOwed::default(),
            leaf_refreshes: Mutex::default(),
            send_catch_ups: Mutex::default(),
            gateway: Mutex::new(None),
            looked_at: Mutex::new(None),
            feeds_out: Arc::new(tokio::sync::Semaphore::new(FEEDS_OUT)),
            backlog_turns: Arc::new(tokio::sync::Semaphore::new(BACKLOG_RETRIES)),
            #[cfg(feature = "testing")]
            trust_hold: tokio::sync::watch::channel(TrustHoldState::default()).0,
        })
    }

    fn st(&self) -> std::sync::MutexGuard<'_, St> {
        self.st
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The community groups turned active whose removal feed is still owed: the publisher's gate holds their timelines.
    pub fn removals_owed(&self) -> RemovalsOwed {
        self.removals_owed.clone()
    }

    /// Stopped by [`Engine::stop`], or for good because the core's lock is poisoned (a core call panicked).
    pub fn stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire) || self.core.is_poisoned()
    }

    /// engine.ts `stop`: every timer is cancelled and nothing new starts; jobs already running see `stopped()`.
    pub fn stop(&self) {
        if self.stopped.swap(true, Ordering::AcqRel) {
            return;
        }
        self.page.end();
        let mut st = self.st();
        for t in st.timers.drain(..) {
            t.abort();
        }
        for (_, (_, t)) in st.echo_wait.drain() {
            t.abort();
        }
        for (_, t) in st.epoch_wait.drain() {
            t.abort();
        }
        for (_, (t, _)) in st.slow_wait.drain() {
            t.abort();
        }
        st.file_retries.stop();
        st.second_look.stop();
        for (_, t) in st.volunteer.drain() {
            t.abort();
        }
        for (_, t) in st.cursor_timer.drain() {
            t.abort();
        }
        if let Some(t) = st.join_all.retry.take() {
            t.abort();
        }
        if let Some((_, t)) = st.trust_retry.take() {
            t.abort();
        }
        for (_, owed) in st.backlog_owed.drain() {
            if let Some((_, t)) = owed.timer {
                t.abort();
            }
        }
    }

    pub fn api(&self) -> &Arc<Api> {
        &self.api
    }

    pub fn core(&self) -> &CoreHandle {
        &self.core
    }

    pub fn instance(&self) -> InstanceInfo {
        self.instance
    }

    /// `job`, watched: a panic in it stops the engine and is reported through [`SyncHooks::failed`] (a panic that
    /// poisoned the core is the publisher's own `Failed` already). Every job the engine spawns runs through this.
    pub(crate) fn watched<F>(self: &Arc<Self>, job: F) -> impl Future<Output = ()> + Send + 'static
    where
        F: Future<Output = ()> + Send + 'static,
    {
        use futures_util::FutureExt;
        let this = Arc::clone(self);
        async move {
            if std::panic::AssertUnwindSafe(job)
                .catch_unwind()
                .await
                .is_err()
            {
                this.panicked();
            }
        }
    }

    /// [`Engine::watched`] for a job with an answer: `None` when it panicked.
    async fn watched_value<T>(self: &Arc<Self>, job: impl Future<Output = T>) -> Option<T> {
        use futures_util::FutureExt;
        match std::panic::AssertUnwindSafe(job).catch_unwind().await {
            Ok(v) => Some(v),
            Err(_) => {
                self.panicked();
                None
            }
        }
    }

    /// A job panicked: nothing more runs, and the client is told.
    fn panicked(&self) {
        self.stop();
        self.hooks.failed();
    }

    /// The engine's lanes, for a test that holds one (a job parked on a lane keeps the jobs after it waiting).
    #[cfg(test)]
    pub(crate) fn lanes_for_test(&self) -> Arc<Lanes> {
        Arc::clone(&self.lanes)
    }

    /// [`Lanes::spawn`] of a watched job.
    fn lane_spawn<F>(self: &Arc<Self>, key: &str, job: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        self.lanes.spawn(key, self.watched(job));
    }

    /// [`Lanes::coalesce`] of a watched job.
    fn lane_coalesce<F>(self: &Arc<Self>, key: &str, tag: &'static str, job: F) -> bool
    where
        F: Future<Output = ()> + Send + 'static,
    {
        self.lanes.coalesce(key, tag, self.watched(job))
    }

    /// `tokio::spawn` of a watched job.
    fn spawn_watched<F>(self: &Arc<Self>, job: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        tokio::spawn(self.watched(job));
    }

    fn arm<F, Fut>(self: &Arc<Self>, after: Duration, f: F) -> AbortHandle
    where
        F: FnOnce(Arc<Self>) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let this = Arc::clone(self);
        let handle = tokio::spawn(self.watched(async move {
            tokio::time::sleep(after).await;
            if !this.stopped() {
                f(this).await;
            }
        }))
        .abort_handle();
        let mut st = self.st();
        st.timers.retain(|t| !t.is_finished());
        st.timers.push(handle.clone());
        handle
    }

    // ---- reads of the core ----

    /// Whether `g`'s backlog may still come in: before the first ready, or until the last ready's catch-up of `g` read
    /// to the end (or gave up). A group the ready did not catch up (not active then, joined since) has none pending.
    pub fn backlog_pending(&self, g: Gid) -> bool {
        let st = self.st();
        st.ready_gen == 0 || st.swept_gen != st.ready_gen || st.backlog_waiting.contains(&g)
    }

    /// Tests: whether the last ready's job (heal checks, catch-up requests, joins, the trust pass) ran to its end.
    #[cfg(feature = "testing")]
    pub fn ready_job_done(&self) -> bool {
        let st = self.st();
        st.ready_gen > 0 && st.ready_job_done == st.ready_gen
    }

    /// `g`'s backlog waits no longer: a group that was waiting is reported changed, so the client looks at it again (a
    /// focused channel holding its read marker for the backlog lets it go, also when the backlog brought nothing).
    fn backlog_done(&self, g: Gid) {
        let mut st = self.st();
        if st.backlog_waiting.remove(&g) {
            // Under the lock: whoever finds the backlog done finds the change already reported.
            self.hooks.group_changed(g);
        }
    }

    /// Read by the publisher too: a poisoned core answers nothing here instead of unwinding its caller.
    pub async fn groups(&self) -> Vec<GroupRow> {
        self.try_groups().await.unwrap_or_default()
    }

    /// [`Self::groups`] for a reader that says when the store could not be read: `None` then.
    pub(crate) async fn try_groups(&self) -> Option<Vec<GroupRow>> {
        let raw = api::try_core(&self.core, |c| c.groups()).await.ok()?.ok()?;
        GroupRow::decode_all(&raw).ok()
    }

    pub async fn row(&self, g: Gid) -> Option<GroupRow> {
        self.try_row(g).await.flatten()
    }

    /// [`Self::row`] for a reader that tells a row that could not be read (`None`) from one that does not exist.
    async fn try_row(&self, g: Gid) -> Option<Option<GroupRow>> {
        let raw = with_core(&self.core, move |c| c.group_row(&g)).await.ok()?;
        GroupRow::decode_one(&raw).ok()
    }

    async fn state_of(&self, g: Gid) -> Option<u8> {
        self.row(g).await.map(|r| r.state)
    }

    pub(crate) async fn outbox(&self, g: Gid) -> Vec<crate::state::messages::OutboxRow> {
        with_core(&self.core, move |c| c.outbox(&g))
            .await
            .ok()
            .and_then(|raw| crate::state::messages::decode_outbox(&raw).ok())
            .unwrap_or_default()
    }

    /// A not-member report of a group whose rejoin waits for a member says that ([`Membership::Waiting`]).
    fn report_membership(&self, g: Gid, mut status: Membership) {
        {
            let mut st = self.st();
            if status == Membership::NotMember {
                st.lost_reported.insert(g);
            } else {
                st.lost_reported.remove(&g);
            }
            if let Some(tried) = st.resync_tried.get_mut(&g) {
                match status {
                    Membership::NotMember if tried.needs_member => status = Membership::Waiting,
                    Membership::Member => tried.needs_member = false,
                    _ => {}
                }
            }
        }
        self.hooks.membership(g, status);
    }

    // ---- the expected groups ----

    /// engine.ts `setExpected`: a set that gained a group starts a join-all pass (once there is a ready).
    pub fn set_expected(self: &Arc<Self>, groups: Vec<ExpectedGroup>) {
        let gained = {
            let mut st = self.st();
            let before: HashSet<Gid> = st.expected.iter().map(|g| g.group_id).collect();
            let gained = groups.iter().any(|g| !before.contains(&g.group_id));
            let after: HashSet<Gid> = groups.iter().map(|g| g.group_id).collect();
            // engine.ts `setExpected`: any change lets a kept unexpected Welcome be reported once more.
            if before != after {
                st.unexpected_reported.clear();
            }
            st.expected = groups;
            gained && st.ready.is_some()
        };
        if gained && !self.stopped() {
            self.request_join_all();
        }
    }

    /// Tells the socket which of the groups are of direct messages: they go on while a server's list is still an earlier
    /// start's ([`SocketRequests::keep_to_names`]).
    pub(crate) async fn let_direct_all(&self) {
        for r in self.groups().await {
            self.let_direct_row(&r);
        }
    }

    /// [`Engine::let_direct_all`] for one group.
    pub(crate) async fn let_direct(&self, g: Gid) {
        if self.api.socket().only_names()
            && let Some(row) = self.row(g).await
        {
            self.let_direct_row(&row);
        }
    }

    fn let_direct_row(&self, r: &GroupRow) {
        if r.kind <= 1 && r.community_id.is_none() {
            self.api.socket().let_direct(&r.group_id, &r.target_id);
        }
    }

    /// This start's own lists are shown, with the channels `listed`, in place of the kept ones
    /// ([`SocketRequests::keep_to_names`]): from now on they permit what a person asks for, and what was written meanwhile
    /// goes out. A post for a channel that is not listed any more stays unsent, with that reason.
    pub(crate) async fn lists_read(self: &Arc<Self>, listed: &HashSet<Gid>) {
        if !self.api.socket().only_names() {
            return;
        }
        let groups = self.groups().await;
        let gone = |r: &&GroupRow| {
            r.kind == 0 && r.community_id.is_some() && !listed.contains(&r.target_id)
        };
        for r in groups.iter().filter(gone) {
            let g = r.group_id;
            let rows = self.outbox(g).await;
            let queued: Vec<Gid> = rows
                .iter()
                .filter(|x| x.state == 0)
                .map(|x| x.msg_id)
                .collect();
            if queued.is_empty() {
                continue;
            }
            let _ = with_core(&self.core, move |c| {
                queued
                    .iter()
                    .try_for_each(|msg| c.send_fail(msg, "E_CHANNEL_GONE"))
            })
            .await;
            self.hooks.group_changed(g);
        }
        self.st().listed.clone_from(listed);
        self.api.socket().lists_confirmed();
        // A pass that began before this moment joined nothing.
        self.request_join_all();
        for r in groups.iter().filter(|r| r.state == 2) {
            self.request_drain(r.group_id);
        }
    }

    fn expected(&self) -> Vec<ExpectedGroup> {
        let st = self.st();
        let mut by: Vec<ExpectedGroup> = Vec::new();
        for g in st.expected.iter().chain(st.opened.values()) {
            if let Some(at) = by.iter().position(|e| e.group_id == g.group_id) {
                by[at] = *g;
            } else {
                by.push(*g);
            }
        }
        by
    }

    /// A place among the messages written in `channel`; the message is queued when its turn comes, and then it is dropped.
    pub(crate) fn send_place(&self, channel: Gid) -> Option<lanes::Place<Arc<Lanes>>> {
        self.lanes.place(&format!("s:{}", hex(&channel)))
    }

    /// Whether the channels a caller finds in the state are the last start's. Asked before the state is read: this
    /// start's own are published before they are confirmed.
    pub(crate) fn lists_kept(&self) -> bool {
        self.api.socket().only_names()
    }

    /// Waits for this start's own lists, for one request's time at most.
    pub(crate) async fn lists_are_in(&self) -> Result<(), SyncError> {
        self.api.socket().when_confirmed().await;
        if self.api.socket().only_names() {
            return Err(lists_not_read().into());
        }
        Ok(())
    }

    /// For who found `channel` in a kept list: waits for this start's own, for one request's time at most, and asks them
    /// anew. The channel's text group as they name it, or that it has none yet.
    pub(crate) async fn listed_after_all(&self, channel: Gid) -> Result<Option<Gid>, SyncError> {
        self.lists_are_in().await?;
        let st = self.st();
        if !st.listed.contains(&channel) {
            return Err(SyncError::ChannelGone);
        }
        let of = st.expected.iter().find(|g| g.channel_id == channel);
        Ok(of.map(|g| g.group_id))
    }

    fn add_expected(&self, g: ExpectedGroup) {
        self.st().opened.insert(g.group_id, g);
    }

    // ---- the gateway's events ----

    /// Drains the gateway's events until it ends. Nothing here waits on the core or the network: a response frame goes
    /// to the request transport, a group frame to its lane, and everything else to its own task.
    pub async fn run_events(
        self: Arc<Self>,
        gateway: Arc<WsGateway>,
        mut events: mpsc::Receiver<GatewayEvent>,
    ) {
        while let Some(event) = events.recv().await {
            self.on_event(&gateway, event);
        }
    }

    /// The gateway the client runs from now on (`None`: none). Set before the gateway's events are read, so only its
    /// events are acted on.
    pub fn set_gateway(&self, gateway: Option<Arc<WsGateway>>) {
        *self
            .gateway
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = gateway;
    }

    /// Whether `gateway` is the one the client runs now: a replaced gateway's late events (its `Disconnected` after a
    /// reconnect) must not touch the new connection's requests or state.
    fn is_current(&self, gateway: &Arc<WsGateway>) -> bool {
        self.gateway
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, gateway))
    }

    /// One event, handled without blocking.
    pub fn on_event(self: &Arc<Self>, gateway: &Arc<WsGateway>, event: GatewayEvent) {
        if !self.is_current(gateway) {
            return;
        }
        match event {
            GatewayEvent::Connected { session } => {
                let Ok(info) = ReadyInfo::from_frame(&session) else {
                    return;
                };
                let hello = gateway.hello();
                let incarnation = format!(
                    "{}:{}:{}",
                    hello
                        .as_ref()
                        .map(|h| hex(&h.instance_id))
                        .unwrap_or_default(),
                    info.generation,
                    hex(&info.boot_id)
                );
                if let Some(h) = &hello {
                    use crate::gateway::bounded_server_wait;
                    self.st().backoff = (
                        bounded_server_wait(h.backoff_ms),
                        bounded_server_wait(h.backoff_jitter_ms),
                    );
                }
                self.api.socket().on_ready(incarnation);
                // Before the client hears of the ready: from now on every group's backlog is pending until the ready's
                // job lists the catch-ups it starts.
                let readies = {
                    let mut st = self.st();
                    st.ready_gen += 1;
                    st.ready_gen
                };
                self.page.ready(readies);
                self.removals_owed.ready();
                self.hooks
                    .connection(ConnectionEvent::Ready(Box::new(info.clone())));
                self.on_ready(info);
            }
            GatewayEvent::Frame(bytes) => {
                if frames::is_response_frame_head(&bytes) {
                    self.api.socket().on_response(&bytes);
                    return;
                }
                let Ok(frame) = frames::decode(&bytes) else {
                    return;
                };
                self.on_frame(gateway, frame);
            }
            GatewayEvent::Disconnected { reason } => match gateway.refusal() {
                Some(refusal) => {
                    let code = match refusal {
                        crate::gateway::Refusal::Revoked
                        | crate::gateway::Refusal::SecondFactorRequired => {
                            ApiError::local(401, "E_UNAUTHENTICATED", "the session was revoked")
                        }
                        crate::gateway::Refusal::InstanceSignerChanged => ApiError::local(
                            0,
                            "E_CORE_STATE",
                            "the instance's signer key is not the pinned one",
                        ),
                        _ => ApiError::local(
                            426,
                            "E_UPGRADE_REQUIRED",
                            "the instance refused this client's version",
                        ),
                    };
                    self.api.socket().on_stopped(code);
                    let code = match reason {
                        crate::seams::DisconnectReason::Server(code) => code,
                        _ => 0,
                    };
                    self.hooks
                        .connection(ConnectionEvent::Refused(refusal, code));
                }
                None => {
                    self.api.socket().on_down();
                    self.hooks.connection(ConnectionEvent::Down);
                }
            },
        }
    }

    fn on_frame(self: &Arc<Self>, gateway: &Arc<WsGateway>, f: Frame) {
        if self.stopped() {
            return;
        }
        // What the engine does not consume goes to its area (route.rs), or nowhere.
        if !route::SYNC_CONSUMED.contains(&f.op) {
            if let Some(area) = route::route(f.op) {
                self.hooks.area_frame(area, f);
            }
            return;
        }
        if f.op == Op::COMMUNITY_CHANGED {
            if let Ok(c) = frames::community_changed_of(&f) {
                self.hooks.community_changed(c);
            }
            return;
        }
        if f.op == Op::ACCOUNT_CHANGED {
            if let Ok((kind, version)) = frames::account_changed_of(&f) {
                self.hooks.account_changed(kind, version);
            }
            return;
        }
        if f.op == Op::HISTORY_WANTED {
            if let Ok(wanted) = frames::history_wanted_of(&f) {
                self.hooks.history_wanted(wanted);
            }
            return;
        }
        let Some(g) = f.group_id else { return };
        match f.op {
            Op::COMMIT_NEEDED => {
                let Some(round) = f.payload.get(3).and_then(Value::as_uint) else {
                    return;
                };
                // The Remove a refused rejoin waited for has landed, says an instance that asks a device outside of the
                // group. On the lane: a try that runs now may still have met it.
                let this = Arc::clone(self);
                self.lane_spawn(&key(&g), async move { this.resync_sooner(g) });
                let this = Arc::clone(self);
                let gateway = gateway.clone();
                self.spawn_watched(async move {
                    if this.state_of(g).await != Some(2) {
                        return;
                    }
                    let ack = Frame {
                        op: Op::COMMIT_ACK,
                        n: 0,
                        group_id: Some(g),
                        payload: vec![Value::Uint(round)],
                    };
                    if let Ok(bytes) = frames::encode(&ack) {
                        let _ = gateway.send_now(bytes);
                    }
                    this.disarm_volunteer(g);
                    this.st().quiet.remove(&g);
                    this.request_commit(g, Attempts::default());
                });
            }
            Op::HANDSHAKE | Op::MESSAGE_CT => {
                #[cfg(feature = "testing")]
                if let Some(device) = self.st().ready.as_ref().map(|r| r.device_id)
                    && crate::client::read_faults::frame_lost(device, g)
                {
                    return;
                }
                let this = Arc::clone(self);
                self.lane_spawn(&key(&g), async move { this.frame_job(f).await });
            }
            Op::MESSAGE_DELETED => {
                let this = Arc::clone(self);
                self.lane_spawn(&key(&g), async move { this.deleted_job(f).await });
            }
            Op::FILES_REMOVED => self.files_removed(g),
            Op::WELCOME => {
                let this = Arc::clone(self);
                self.lane_spawn("w", async move { this.welcome_frame(f).await });
            }
            _ => {}
        }
    }

    /// engine.ts `onEvent` ready: the Welcome step first, then every active group's heal check, catch-up and drain,
    /// every lost group's resync, then a join-all pass.
    fn on_ready(self: &Arc<Self>, info: ReadyInfo) {
        if self.stopped() {
            return;
        }
        let generation = self.st().ready_gen;
        {
            let mut st = self.st();
            st.ready = Some(info.clone());
            st.quiet.clear();
            st.resync_tried.clear();
            st.heal_blocked.clear();
            st.removal_trust_tried.clear();
            st.apply_trust_tried.clear();
            st.file_trust_tried.clear();
        }
        self.files_ready();
        self.second_look_ready();
        let this = Arc::clone(self);
        self.lane_spawn("w", async move {
            // controller.ts `onReady`: the leaves already read are read again on a new connection; what the passes
            // concluded about users (unlisted, history pending, an own leaf under another key) stays until a pass
            // concludes otherwise. Cleared here, in the job whose last step asks for the refresh; a pass that runs now
            // settles nothing it read before ([`trust::TrustMemory`]).
            this.trust.lock().await.forget_read_leaves();
            let groups = this.groups().await;
            {
                let mut st = this.st();
                for g in groups.iter().filter(|g| g.state == 2) {
                    st.heal_blocked.insert(g.group_id);
                }
                // A newer ready lists its own.
                if st.ready_gen == generation {
                    st.backlog_waiting = groups
                        .iter()
                        .filter(|g| g.state == 2)
                        .map(|g| g.group_id)
                        .collect();
                    st.swept_gen = generation;
                    for (_, owed) in st.backlog_owed.drain() {
                        if let Some((_, t)) = owed.timer {
                            t.abort();
                        }
                    }
                    st.backlog_owed = groups
                        .iter()
                        .filter(|g| g.state == 2)
                        .map(|g| {
                            let owed = BacklogOwed {
                                by_ready: true,
                                ..BacklogOwed::default()
                            };
                            (g.group_id, owed)
                        })
                        .collect();
                }
            }
            for d in &info.groups {
                if d.proposals_outstanding > 0
                    && groups
                        .iter()
                        .any(|g| g.group_id == d.group_id && g.state == 2)
                {
                    this.arm_volunteer(d.group_id);
                }
            }
            this.welcome_step().await;
            if this.stopped() {
                return;
            }
            let mut left: Vec<&GroupRow> = groups.iter().collect();
            while let Some(g) = this.next_to_heal(&mut left) {
                let id = g.group_id;
                if g.state == 2 {
                    match this.ensure_group_healed(g, info.generation).await {
                        Ok(target) => {
                            this.owe_through(id, target);
                            this.st().heal_blocked.remove(&id);
                            if !this.stopped() && this.state_of(id).await == Some(2) {
                                this.request_catch_up(id);
                                this.request_drain(id);
                            } else {
                                this.backlog_done(id);
                                this.backlog_settled(id);
                            }
                        }
                        // A 404 catch-up can still find a removed member; any other failed repair holds the group.
                        Err(e) if e.api().is_some_and(|a| a.status == 404) && !this.stopped() => {
                            this.request_catch_up(id)
                        }
                        // Held, and tried again on the backoff: nothing else reads this backlog before the group's
                        // next live frame.
                        Err(e) => {
                            log_heal_failed(&e);
                            this.backlog_done(id);
                            this.retry_backlog(id, e.asked_ms()).await;
                        }
                    }
                } else if g.state == 3 {
                    // One refused since this ready came lost its backoff to the sweep above.
                    this.resync_due(id);
                    if !this.st().resync_spent(&id) {
                        let t = Arc::clone(&this);
                        this.lane_coalesce(&key(&id), "resync", async move {
                            t.resync(id).await;
                        });
                    }
                }
            }
            if !this.stopped() {
                this.request_join_all();
            }
            // Leaves this device has not judged yet (a new member's) are read too, not only when a send needs them. Not on
            // this lane: the read waits for the page and takes long, and a join and the next ready need the lane.
            let pass = Arc::clone(&this);
            this.spawn_watched(async move {
                pass.refresh_trust().await;
                #[cfg(feature = "testing")]
                {
                    let mut st = pass.st();
                    st.ready_job_done = st.ready_job_done.max(generation);
                }
            });
        });
    }

    /// Takes the next group of a ready out of `left`: the one of the channel a person looks at now, else the first. What
    /// its author deleted while this device was away comes with the messages, so that page is right the soonest.
    fn next_to_heal<'a>(&self, left: &mut Vec<&'a GroupRow>) -> Option<&'a GroupRow> {
        let open = *self.looked_at();
        let at = left
            .iter()
            .position(|g| g.kind == 0 && Some(g.target_id) == open)
            .unwrap_or(0);
        (!left.is_empty()).then(|| left.remove(at))
    }

    /// engine.ts `ensureGroupHealed`. Answers the instance's `next_seq` of the group: the backlog's end.
    async fn ensure_group_healed(
        &self,
        group: &GroupRow,
        generation: u64,
    ) -> Result<u64, SyncError> {
        let g = group.group_id;
        let status = self.api.get_group_heal_state(&g).await?;
        if status.generation != generation {
            return Err(SyncError::Api(ApiError::local(
                0,
                "E_SYNC_HEAL_GENERATION",
                "",
            )));
        }
        if !status.needs_heal {
            return Ok(status.next_seq);
        }
        let snapshot = with_core(&self.core, move |c| c.group_heal_snapshot(&g)).await?;
        {
            let v = value::decode(&snapshot)?;
            let a = arr(&v, 3)?;
            if a[0].as_bytes().is_none() || a[1].as_array().is_none() || a[2].as_bytes().is_none() {
                return Err(SyncError::Decode(DecodeError("heal snapshot")));
            }
        }
        let (epoch, next_seq) = self.api.post_group_heal(&g, snapshot).await?;
        let mismatch = || SyncError::Api(ApiError::local(0, "E_SYNC_HEAL_MISMATCH", ""));
        let current = self.row(g).await;
        if current
            .as_ref()
            .is_none_or(|r| r.state != 2 || r.epoch != epoch || r.next_seq != next_seq)
        {
            return Err(mismatch());
        }
        let confirmed = self.api.get_group_heal_state(&g).await?;
        if confirmed.generation != generation
            || confirmed.needs_heal
            || confirmed.epoch != epoch
            || confirmed.next_seq != next_seq
        {
            return Err(mismatch());
        }
        Ok(confirmed.next_seq)
    }

    /// `g`'s backlog that is still to be read ends at `next_seq` (its heal check's answer).
    fn owe_through(&self, g: Gid, next_seq: u64) {
        if let Some(owed) = self.st().backlog_owed.get_mut(&g) {
            owed.target = Some(next_seq);
        }
    }

    /// `g`'s backlog is owed no longer (read, or the group is no longer active): its retry is cancelled.
    fn backlog_settled(&self, g: Gid) {
        if let Some((_, t)) = self.st().backlog_owed.remove(&g).and_then(|o| o.timer) {
            t.abort();
        }
    }

    /// Arms the retry of `g`'s owed backlog: 5 s after the first failure, doubling to 5 min (a call's to 30 s), or
    /// after the `asked_ms` the instance asked for if that is longer; cancelled by [`Engine::stop`] with the other
    /// timers. A group that is owed nothing is left, and so is an armed retry, unless the instance now asked for a wait
    /// past it.
    async fn retry_backlog(self: &Arc<Self>, g: Gid, asked_ms: u64) {
        let call = self.row(g).await.is_some_and(|r| r.kind == 1);
        if self.stopped() {
            return;
        }
        let now = Instant::now();
        let wait = {
            let mut st = self.st();
            let Some(owed) = st.backlog_owed.get_mut(&g) else {
                return;
            };
            let wait_ms = match &owed.timer {
                Some((due, _)) if *due < now + Duration::from_millis(asked_ms) && asked_ms > 0 => {
                    asked_ms
                }
                Some(_) => return,
                None => {
                    let cap = if call {
                        CALL_RETRY_MAX_MS
                    } else {
                        RETRY_MAX_MS
                    };
                    owed.delay_ms = trust::retry_wait_ms(owed.delay_ms, cap, asked_ms);
                    owed.delay_ms
                }
            };
            requests::spread(Duration::from_millis(wait_ms))
        };
        self.arm_backlog(g, wait, call);
    }

    /// Arms the retry of `g`'s owed backlog in `wait`, in place of the one that is armed.
    fn arm_backlog(self: &Arc<Self>, g: Gid, wait: Duration, call: bool) {
        let now = Instant::now();
        let handle = self.arm(wait, move |this| async move {
            let (running, ended) = tokio::sync::oneshot::channel::<()>();
            // A call waits for no other group.
            if !call {
                // Waited for before the lane is taken: a group that waits for its turn holds none of its frames back.
                let Ok(turn) = Arc::clone(&this.backlog_turns).acquire_owned().await else {
                    return;
                };
                this.spawn_watched(async move {
                    let _turn = turn;
                    let _ = tokio::time::timeout(BACKLOG_TURN, ended).await;
                });
            }
            if let Some(owed) = this.st().backlog_owed.get_mut(&g) {
                owed.timer = None;
            }
            let t = Arc::clone(&this);
            this.lane_coalesce(&key(&g), "backlog", async move {
                let _running = running;
                t.backlog_retry(g).await;
            });
        });
        let replaced = match self.st().backlog_owed.get_mut(&g) {
            Some(owed) => owed.timer.replace((now + wait, handle)).map(|(_, t)| t),
            None => Some(handle),
        };
        if let Some(t) = replaced {
            t.abort();
        }
    }

    /// The retry [`Engine::retry_backlog`] armed, on `g`'s lane: the heal check again, then the catch-up (whose end
    /// arms the next retry or settles the backlog). It is the turn of a refused rejoin too: the catch-up asks for it, or
    /// it is tried at once for a group that needs it before it can read anything. Any other group no longer active is
    /// owed nothing.
    fn backlog_retry(self: Arc<Self>, g: Gid) -> BoxFut<()> {
        Box::pin(async move {
            if self.stopped() || !self.st().backlog_owed.contains_key(&g) {
                return;
            }
            let due = self.resync_due(g);
            let row = self.row(g).await;
            if due && row.as_ref().is_some_and(|r| r.state == 3) {
                if !self.clone().resync(g).await && !self.st().resync_waits(&g) {
                    self.backlog_settled(g);
                }
                return;
            }
            let Some(row) = row.filter(|r| r.state == 2) else {
                self.backlog_settled(g);
                return;
            };
            let Some(generation) = self.st().ready.as_ref().map(|r| r.generation) else {
                return;
            };
            match self.ensure_group_healed(&row, generation).await {
                Ok(target) => {
                    self.owe_through(g, target);
                    self.st().heal_blocked.remove(&g);
                    if self.stopped() {
                        return;
                    }
                    self.clone().catch_up_ended(g, Source::CatchUp).await;
                    self.request_drain(g);
                }
                Err(e) if e.api().is_some_and(|a| a.status == 404) && !self.stopped() => {
                    self.clone().catch_up_ended(g, Source::CatchUp).await;
                }
                Err(e) => {
                    log_heal_failed(&e);
                    self.retry_backlog(g, e.asked_ms()).await;
                }
            }
        })
    }

    /// A catch-up of `g` read to the end: the backlog it is owed is settled, unless the group is still below
    /// its heal check's `next_seq` (retried then), and a removal feed that waited for it is read again. A call's group is
    /// settled either way: from server 0.7.0 on, its messages are deleted without a word when the call ends, so what is
    /// missing below that number does not come.
    async fn backlog_read(self: &Arc<Self>, g: Gid) {
        let target = match self.st().backlog_owed.get(&g) {
            Some(owed) => owed.target,
            None => return,
        };
        let row = self.row(g).await.filter(|r| r.state == 2);
        match (row, target) {
            (Some(r), Some(target)) if r.next_seq < target && r.kind != 1 => {
                log::warn!("sync: a catch-up ended below the heal target: E_SYNC_BACKLOG_SHORT");
                self.retry_backlog(g, 0).await;
            }
            (row, target) => {
                if row.is_some_and(|r| target.is_some_and(|t| r.next_seq < t)) {
                    log::debug!("sync: a call's group is settled below the heal target");
                }
                self.backlog_settled(g);
            }
        }
        // The removal feed waited for the members this backlog brought.
        if !self.behind(g) {
            let waited = |feed| self.st().feed_waits.remove(&(feed, g));
            let (messages, files) = (
                waited(removals::Feed::Messages),
                waited(removals::Feed::Files),
            );
            if messages {
                self.request_removal_read(g);
            }
            if files {
                self.request_file_read(g);
            }
        }
    }

    /// engine.ts `frameJob`: the ordering rule. Below `next_seq`: a duplicate, dropped. Above it: a gap, caught up
    /// instead. Equal: applied.
    fn frame_job(self: Arc<Self>, f: Frame) -> BoxFut<()> {
        Box::pin(async move {
            let Some(g) = f.group_id else { return };
            if self.stopped() {
                return;
            }
            #[cfg(test)]
            tests::slow_apply(&self.core).await;
            let Some(r) = self.row(g).await else { return };
            let row = live_row(&f);
            if let Ok(row) = &row {
                self.resync_heard(g, row.epoch);
            }
            if r.state == 3 || r.state == 4 {
                return;
            }
            if r.state == 0 || r.state == 1 {
                let mut st = self.st();
                let held = st.held.entry(g).or_default();
                held.push(f);
                #[cfg(feature = "testing")]
                probes::frame_held(g, r.state);
                if held.len() > HELD_MAX {
                    held.remove(0);
                }
                return;
            }
            let Ok(row) = row else {
                self.request_catch_up(g);
                return;
            };
            if row.seq < r.next_seq {
                return;
            }
            if row.seq > r.next_seq {
                self.clone().catch_up_now(g, Source::CatchUp).await;
                return;
            }
            let (hs, ms, seq) = (row.handshakes, row.messages, row.seq);
            let applied = with_core(&self.core, move |c| c.group_apply(&g, &hs, &ms, seq)).await;
            match applied
                .map_err(SyncError::from)
                .and_then(|raw| Ok(ApplyResult::decode(&raw)?))
            {
                Ok(result) => {
                    let active = result.state == 2;
                    match self.clone().apply_hook(g, result, Source::Frame).await {
                        Ok(()) if active => self.arm_cursor(g),
                        Ok(()) => {}
                        // engine.ts frameJob: a core refusal reports what the core holds and catches up (a removal
                        // feed's failure is the hook's own: it reports the group unread and answers Ok).
                        Err(SyncError::Core(_)) => {
                            self.report_current(g);
                            self.request_catch_up(g);
                        }
                        Err(_) => {}
                    }
                }
                Err(_) => {
                    // A core refusal may have quarantined earlier rows atomically before it answered.
                    self.report_current(g);
                    self.request_catch_up(g);
                }
            }
        })
    }

    /// engine.ts `deletedJob`: `message.deleted` `[seq, by]`.
    async fn deleted_job(self: Arc<Self>, f: Frame) {
        let Some(g) = f.group_id else { return };
        if self.stopped() {
            return;
        }
        let Some(seq) = (f.payload.len() == 2 && f.payload[1].as_uint().is_some())
            .then(|| f.payload[0].as_uint())
            .flatten()
        else {
            return;
        };
        if self.row(g).await.is_none_or(|r| r.state == 4) {
            return;
        }
        let mut changed = match with_core(&self.core, move |c| c.message_deleted(&g, seq)).await {
            Ok(raw) => ApplyResult::decode(&raw).is_ok_and(|r| !r.new_seqs.is_empty()),
            Err(_) => true,
        };
        // A removal frame (screens plan, Task 2): the signed feed entry behind a moderator's removal is ingested now,
        // on this lane, so the tombstone is the core's durable record and not only this frame's.
        if self.is_community_group(g).await
            && let Ok(n) = self.recover_removals(g).await
        {
            changed |= n > 0;
        }
        if changed {
            self.report_current(g);
        }
    }

    fn report_current(&self, g: Gid) {
        self.hooks.group_changed(g);
    }

    fn arm_cursor(self: &Arc<Self>, g: Gid) {
        if self.st().cursor_timer.contains_key(&g) {
            return;
        }
        let handle = self.arm(CURSOR_DEBOUNCE, move |this| async move {
            this.st().cursor_timer.remove(&g);
            let t = Arc::clone(&this);
            this.lane_spawn(&key(&g), async move { t.cursor_step(g).await });
        });
        self.st().cursor_timer.insert(g, handle);
    }

    fn disarm_cursor(&self, g: Gid) {
        if let Some(t) = self.st().cursor_timer.remove(&g) {
            t.abort();
        }
    }

    /// engine.ts `cursorStep`: acknowledge what this device holds, so the instance can prune behind it.
    async fn cursor_step(&self, g: Gid) {
        if self.stopped() || self.state_of(g).await != Some(2) {
            return;
        }
        let Ok(body) = with_core(&self.core, move |c| c.cursor_body(&g)).await else {
            return;
        };
        let Ok(v) = value::decode(&body) else { return };
        let Ok([seq, epoch]) = arr(&v, 2).map(|a| [a[0].as_uint(), a[1].as_uint()]) else {
            return;
        };
        let (Some(seq), Some(epoch)) = (seq, epoch) else {
            return;
        };
        if self.api.post_cursor(&g, body).await.is_ok() && !self.stopped() {
            let _ = with_core(&self.core, move |c| c.cursor_acked(&g, seq, epoch)).await;
        }
    }

    /// Feature `testing`: whether nothing is queued or running on `g`'s lane.
    #[cfg(feature = "testing")]
    pub(crate) fn lane_idle(&self, g: Gid) -> bool {
        self.lanes.idle(&key(&g))
    }

    /// [`Self::catch_up`] as a job of its own on `g`'s lane: it runs to its end (the apply hook's work, the cursor armed
    /// again) whoever waits for it, and the answer comes on the receiver (`None` until then; closed if the job was
    /// dropped). A caller that stops waiting (a send that gives up) cuts nothing. Asks are merged: while one is queued
    /// and not started, a later ask shares its answer, since it reads everything the later ask needs.
    pub(crate) fn catch_up_detached(
        self: &Arc<Self>,
        g: Gid,
    ) -> tokio::sync::watch::Receiver<Option<bool>> {
        let mut pending = guard(&self.send_catch_ups);
        let (tx, rx) = tokio::sync::watch::channel(None);
        pending.0 += 1;
        let id = pending.0;
        let this = Arc::clone(self);
        let job = async move {
            // Started: a later ask is no longer covered by this one. Only this job's own entry goes.
            {
                let mut pending = guard(&this.send_catch_ups);
                if pending.1.get(&g).is_some_and(|(at, _)| *at == id) {
                    pending.1.remove(&g);
                }
            }
            let read = this.catch_up_now(g, Source::CatchUp).await;
            tx.send_replace(Some(read));
        };
        // Under the lock: a queued job cannot start (and take its entry out) between this check and the read below.
        if self.lane_coalesce(&key(&g), "send-catch-up", job) {
            pending.1.insert(g, (id, rx.clone()));
            return rx;
        }
        match pending.1.get(&g) {
            Some((_, queued)) => queued.clone(),
            // Not reachable while the entry is kept under this lock; a closed receiver answers "not read".
            None => rx,
        }
    }

    /// Reads `g` to the end after what its lane holds now, for a task that is on no lane; answers as
    /// [`Self::catch_up_now`].
    pub async fn catch_up(self: &Arc<Self>, g: Gid) -> bool {
        let job = self.clone().catch_up_now(g, Source::CatchUp);
        self.lanes.run(&key(&g), job).await
    }

    /// engine.ts `catchUpNow`: true only when it read the group to the end with the group still active. For a job on the
    /// group's lane; any other task asks for [`Self::catch_up`].
    fn catch_up_now(self: Arc<Self>, g: Gid, source: Source) -> BoxFut<bool> {
        Box::pin(async move { self.catch_up_ended(g, source).await == CatchUpEnd::Read })
    }

    /// [`Self::catch_up_now`], saying how it ended: read to the end, refused because this device holds no leaf of the
    /// group (`engine.ts` `membershipLost`), or ended otherwise.
    pub fn catch_up_ended(self: Arc<Self>, g: Gid, source: Source) -> BoxFut<CatchUpEnd> {
        Box::pin(async move {
            #[cfg(feature = "testing")]
            let device = self.st().ready.as_ref().map(|r| r.device_id);
            #[cfg(feature = "testing")]
            if let Some(device) = device {
                crate::client::read_faults::catch_up(device).await;
            }
            self.disarm_cursor(g);
            let mut carry: Option<u64> = None;
            let result: Result<(), SyncError> = async {
                #[cfg(feature = "testing")]
                if device.is_some_and(|d| crate::client::read_faults::catch_up_fails(d, g)) {
                    return Err(SyncError::Api(ApiError::local(503, "E_UNAVAILABLE", "")));
                }
                loop {
                    if self.stopped() {
                        return Err(SyncError::Stopped);
                    }
                    let Some(r) = self.row(g).await.filter(|r| r.state == 2) else {
                        return Err(SyncError::Stopped);
                    };
                    let from = r.next_seq;
                    let ms = self.api.get_messages(&g, from, MESSAGE_PAGE).await?;
                    if self.stopped() {
                        return Err(SyncError::Stopped);
                    }
                    let hs = self.api.get_handshakes(&g, from, HANDSHAKE_PAGE).await?;
                    if self.stopped() {
                        return Err(SyncError::Stopped);
                    }
                    let through = through_of(
                        PageInfo {
                            count: ms.count,
                            last_seq: ms.last,
                        },
                        PageInfo {
                            count: hs.count,
                            last_seq: hs.last,
                        },
                        carry,
                    );
                    if through >= from {
                        let (h, m) = (hs.raw.clone(), ms.raw.clone());
                        let raw =
                            with_core(&self.core, move |c| c.group_apply(&g, &h, &m, through))
                                .await?;
                        let result = ApplyResult::decode(&raw)?;
                        self.clone().apply_hook(g, result, source).await?;
                    }
                    carry = hs.last;
                    if self.state_of(g).await != Some(2) {
                        return Err(SyncError::Stopped);
                    }
                    if ms.count < MESSAGE_PAGE
                        && hs.count < HANDSHAKE_PAGE
                        && hs.last.is_none_or(|h| h <= through)
                    {
                        return Ok(());
                    }
                }
            }
            .await;
            // Read to the end or given up: either way this ready's backlog of the group waits no longer.
            self.backlog_done(g);
            match result {
                Ok(()) => {
                    // The DS answered every read: this device holds its leaf, whatever an earlier refusal reported.
                    if self.st().lost_reported.contains(&g) {
                        self.report_membership(g, Membership::Member);
                    }
                    // So a refused rejoin is needed no more.
                    self.st()
                        .resync_tried
                        .retain(|id, tried| *id != g || tried.again == Again::No);
                    self.settle_commit(g).await;
                    self.backlog_read(g).await;
                    self.cursor_step(g).await;
                    #[cfg(feature = "testing")]
                    if let Some(device) = device {
                        crate::client::read_faults::caught_up(device, g);
                    }
                    CatchUpEnd::Read
                }
                Err(e) => {
                    // Visible, by the failure's status and code only (never a group id): a catch-up that keeps failing
                    // leaves the group behind its members' commits (a call's keys at an old epoch) with no other trace.
                    // A group no longer active (forgotten, removed, lost) or a stopped engine ends it quietly.
                    if matches!(e, SyncError::Stopped) {
                        log::debug!("sync: a catch-up ended: E_SYNC_STOPPED");
                    } else {
                        log::warn!(
                            "sync: a catch-up failed: status {} code {}",
                            e.api().map_or(0, |a| a.status),
                            e.code()
                        );
                    }
                    if matches!(e, SyncError::Core(_)) {
                        self.report_current(g);
                    }
                    let lost = self.membership_lost(g, &e).await;
                    let pruned = e.api().is_some_and(|a| a.is(410, "E_PRUNED"));
                    if pruned {
                        // Wire 8: a pruned assets group's catalog is judged incomplete until the list is read again.
                        self.assets_pruned(g).await;
                    }
                    if (lost || pruned) && !self.st().resync_spent(&g) {
                        self.clone().resync(g).await;
                    } else if lost {
                        self.relost(g);
                    }
                    // Tried again by itself, whatever asked for it: a quiet group brings no frame that would. Not a
                    // device that is out or whose rows are gone, which only a rejoin helps, unless a ready owes it or that
                    // rejoin is to be tried again.
                    if lost || pruned {
                        if !self.behind(g) && !self.st().resync_waits(&g) {
                            self.backlog_settled(g);
                        }
                    } else if !matches!(e, SyncError::Stopped) {
                        self.st().backlog_owed.entry(g).or_default();
                    }
                    // A group no longer active settles it then.
                    self.retry_backlog(g, e.asked_ms()).await;
                    if lost {
                        CatchUpEnd::NotMember
                    } else {
                        CatchUpEnd::Failed
                    }
                }
            }
        })
    }

    /// engine.ts `membershipLost`: 404 E_NOT_FOUND on a group read of an active group (this device holds no leaf).
    async fn membership_lost(&self, g: Gid, e: &SyncError) -> bool {
        e.api().is_some_and(|a| a.is(404, "E_NOT_FOUND")) && self.state_of(g).await == Some(2)
    }

    fn relost(&self, g: Gid) {
        if !self.st().lost_reported.contains(&g) {
            self.report_membership(g, Membership::NotMember);
        }
    }

    /// engine.ts `applyHook`. A community group's removal feed is reconciled first (removals.rs): until it is, the
    /// group is not reported changed, so a removed message's plaintext is never published. A failed reconciliation does
    /// not end the hook (a catch-up reads its remaining pages): the group is reported unread instead
    /// ([`SyncHooks::removals_unread`]), so the publisher keeps its timeline hidden and retries the feed.
    fn apply_hook(
        self: Arc<Self>,
        g: Gid,
        r: ApplyResult,
        source: Source,
    ) -> BoxFut<Result<(), SyncError>> {
        Box::pin(async move {
            // controller.ts `onGroupChanged`: a new epoch may have put another device at a leaf already read (a blank
            // leaf a Remove left, taken by the user's next device while this device still caches the list it read for
            // the old one). The pass keys a leaf by (group, index, user, cached version, reason), which that device's
            // leaf repeats exactly, so the group's leaves are forgotten here and the refresh below reads them again.
            if r.epoch_changed {
                self.trust.lock().await.forget_group(&g);
            }
            let unread = match self.has_feed(g).await {
                // A commit of this device may still wait for its end: the core takes no feed until then.
                Some(false) => self
                    .row(g)
                    .await
                    .filter(|r| r.state == 2)
                    .and_then(|r| feed_unreadable(&r)?.err()),
                Some(true) => match self.recover_removals_with(g, TrustRetry::Apply).await {
                    Ok(_) => None,
                    Err(e) => {
                        log::warn!(
                            "sync: a removal feed read on apply failed: status {} code {}",
                            e.api().map_or(0, |a| a.status),
                            e.code()
                        );
                        // A lost leaf is resynced by the retry ([`Engine::feed_read`]).
                        Some(if self.membership_lost(g, &e).await {
                            removals::not_read_yet()
                        } else {
                            removals::classify(&e)
                        })
                    }
                },
                // The retry finds out whether there is a feed to read.
                None => Some(removals::not_read_yet()),
            };
            let feed_read = unread.is_none();
            if let Some(why) = unread {
                self.feed_failed(g, why);
            }
            if feed_read {
                self.hooks.group_changed(g);
            }
            // Wire 8: an assets group's catalog changes, and a call group's plays and stops.
            if let Some(assets) = r.assets.clone() {
                self.hooks.assets_applied(assets);
            }
            for play in r.plays.iter().flatten() {
                self.hooks.sound_play(g, *play, source);
            }
            for state in r.call_states.iter().flatten() {
                self.hooks.call_state(g, state.clone(), source);
            }
            if r.own_adopted {
                let rows = self.outbox(g).await;
                let held: HashSet<Gid> = rows.iter().map(|x| x.msg_id).collect();
                let resume = {
                    let mut st = self.st();
                    st.count425.retain(|m, _| held.contains(m));
                    st.reframed_once.retain(|(gg, m)| {
                        *gg != g || rows.iter().any(|x| x.msg_id == *m && x.state != 2)
                    });
                    match st.echo_wait.get(&g) {
                        Some((msg, _))
                            if !rows.iter().any(|x| x.msg_id == *msg && x.state == 1) =>
                        {
                            if let Some((_, t)) = st.echo_wait.remove(&g) {
                                t.abort();
                            }
                            true
                        }
                        _ => false,
                    }
                };
                if resume {
                    self.request_drain(g);
                }
            }
            if r.epoch_changed {
                let waited = self.st().epoch_wait.remove(&g);
                if let Some(t) = waited {
                    t.abort();
                    self.request_drain(g);
                } else if !self.st().echo_wait.contains_key(&g)
                    && self.outbox(g).await.iter().any(|x| x.state == 0)
                {
                    self.request_drain(g);
                }
            }
            if r.state == 3 && !self.st().resync_spent(&g) {
                self.clone().resync(g).await;
            }
            if source != Source::Commit && r.state == 2 {
                if r.proposals_pending > 0 {
                    self.arm_volunteer(g);
                } else {
                    self.disarm_volunteer(g);
                }
            }
            // A leaf the core cannot judge yet holds its rows: read its signed list now.
            if r.epoch_changed || !r.new_seqs.is_empty() {
                let this = Arc::clone(&self);
                let members_changed = r.epoch_changed;
                let seqs = r.new_seqs;
                self.spawn_watched(async move {
                    // Somebody waits for these, so the group is read at once, not after the page: a running call is
                    // silent until its new member is judged, and a new message held for its sender's list is not shown
                    // (nor told of). Each such read makes the pass of everything step aside.
                    let call_member =
                        members_changed && this.row(g).await.is_some_and(|row| row.kind == 1);
                    if call_member {
                        this.refresh_joining_trust(g).await;
                    } else if this.held_for_list(g, &seqs).await {
                        this.refresh_held_trust(g).await;
                    }
                    this.refresh_trust().await;
                });
            }
            Ok(())
        })
    }

    /// The trust memory's step before a removal feed is read again for an unjudged moderator: every leaf is read again
    /// (controller.ts `onReady`'s `fetchedLeaves.clear()`, which is what the web relies on here), and the annotations
    /// (unlisted, history pending, refused own leaves) are kept until a pass reads those users again.
    pub(crate) async fn forget_before_removal_retry(&self) {
        self.trust.lock().await.forget_read_leaves();
    }

    /// [`removals::recover_group`] for `g`. The core verifies a removal only against a moderator whose user key this
    /// device pinned (a trust refresh of the moderator's leaf). A moderator this device has not judged yet (no message
    /// from them read, a refresh that has not run since the ready) is reported `E_CORE_INPUT`: the pending leaves are
    /// read (the leaf refresh controller.ts runs on every ready) and the feed is read on. What still cannot be checked
    /// then, whatever the reason (the moderator left, a device's times disagree), hides its own message only. Two things
    /// are no such reason, and the feed waits before the entry as after a failed read: the moderator's list could not be
    /// read for now, and the group's own backlog is not read, which may bring the moderator in
    /// ([`Engine::backlog_read`] reads the feed again then). The first of the two has an end
    /// ([`crate::account::keypackages::LIST_WAIT_MAX_MS`]). The caller reports `g` once its feed is in; the refresh may
    /// report every group changed, and the publisher's gate holds those whose feed is not.
    ///
    /// The read leaves are forgotten once per group per ready (the annotations kept), and a list whose wait ends is asked
    /// for once more. A success is reported ([`SyncHooks::removals_read`]).
    async fn recover_removals(&self, g: Gid) -> Result<u64, SyncError> {
        self.recover_removals_with(g, TrustRetry::Read).await
    }

    /// [`Engine::recover_removals`], its one trust retry per ready counted for `retry`'s caller.
    async fn recover_removals_with(&self, g: Gid, retry: TrustRetry) -> Result<u64, SyncError> {
        let started = self.removals_owed.read_started();
        let read = self
            .follow_feed(removals::Feed::Messages, g, |st| match retry {
                TrustRetry::Read => st.removal_trust_tried.insert(g),
                TrustRetry::Apply => st.apply_trust_tried.insert(g),
            })
            .await;
        if let Ok(ingested) = read {
            // Taken off before the publisher hears of the read: once it releases the group, the mark is gone too.
            let let_go = self.removals_owed.read(&g, started);
            self.hooks.removals_read(g, let_go);
            if let Some(this) = self.me.upgrade() {
                this.feed_was_read(g, ingested).await;
            }
        }
        read
    }

    /// [`Engine::recover_removals`]'s two steps for either feed of `g`. `first_try` says whether the read leaves were not
    /// forgotten for it since the ready, and that they are now.
    async fn follow_feed(
        &self,
        feed: removals::Feed,
        g: Gid,
        first_try: impl FnOnce(&mut St) -> bool + Send,
    ) -> Result<u64, SyncError> {
        use removals::Unchecked;
        let recover = |behind, unchecked| {
            let (core, api, trust) = (&self.core, &self.api, &self.trust);
            removals::recover_group(feed, core, api, trust, g, behind, unchecked)
        };
        match recover(self.behind(g), Unchecked::Report).await {
            Err(SyncError::Core(e)) if e.code == "E_CORE_INPUT" && !self.stopped() => {
                if first_try(&mut self.st()) {
                    self.forget_before_removal_retry().await;
                }
                if !self.behind(g) {
                    let mut trust = self.trust.lock().await;
                    trust.ask_again_for_ended_waits(&g, Instant::now());
                }
                // Of every group: the moderator's key may be known by another one, and an entry nobody can check is
                // hidden for good. At once: the page waits for this feed.
                self.refresh_trust_for(trust::Scope::All, Some((feed, g)))
                    .await;
                let behind = self.behind(g);
                if behind {
                    self.st().feed_waits.insert((feed, g));
                }
                let unanswered = self.trust.lock().await.unanswered();
                let known_later = match unanswered {
                    Some(users) if !behind => removals::KnownLater::Members(users),
                    _ => removals::KnownLater::Anyone,
                };
                recover(behind, Unchecked::Hide { known_later }).await
            }
            other => other,
        }
    }

    /// [`trust::TrustMemory::age_list_waits`].
    #[cfg(feature = "testing")]
    pub(crate) async fn age_list_waits(&self, by: Duration) -> bool {
        self.trust.lock().await.age_list_waits(by)
    }

    /// A read of `g`'s feed failed. The group is marked before the publisher hears of it: until it takes the report from its
    /// queue, whoever asks finds the group held by the mark. The next read that succeeds takes it off
    /// ([`RemovalsOwed::read`]), as it does the publisher's hold.
    fn feed_failed(&self, g: Gid, why: removals::FeedFailure) {
        self.removals_owed.mark(&[g]);
        self.hooks.removals_unread(g, why);
    }

    /// Whether the last ready still owes `g`'s backlog: the group's members may not be the ones this device knows.
    fn behind(&self, g: Gid) -> bool {
        let st = self.st();
        st.ready_gen != 0
            && (st.swept_gen != st.ready_gen || st.backlog_owed.get(&g).is_some_and(|o| o.by_ready))
    }

    /// An active, settled group bound to a community (kind 0 with a community id, no commit of its own pending): the
    /// groups whose removal feed the core can ingest. A row that cannot be read may be one: its feed is asked for, so
    /// the failure is met there and the group is not taken for one without removals.
    async fn is_community_group(&self, g: Gid) -> bool {
        self.has_feed(g).await.unwrap_or(true)
    }

    /// [`Engine::is_community_group`], `None` when the row cannot be read.
    async fn has_feed(&self, g: Gid) -> Option<bool> {
        self.try_row(g).await.map(|row| {
            row.is_some_and(|r| {
                r.kind == 0 && r.state == 2 && r.community_id.is_some() && !r.pending_commit
            })
        })
    }

    /// Reads every active community group's removal feed, each on its own lane, and answers once all of them have run:
    /// each success is reported as it comes ([`SyncHooks::removals_read`]). A failure is left for the next apply, ready
    /// or open. The feeds of removed files are read after them all, and nothing waits for those. `None` when the groups
    /// themselves could not be read, or the engine stopped: which feeds are unread is not known, so nothing may be shown.
    ///
    /// The feed of `open`, the channel a person looks at, is read first and alone, for [`OPEN_FEED_ALONE`] at most, and
    /// its failure is reported at once ([`SyncHooks::removals_unread`]), not in the answer.
    pub async fn recover_removals_all(
        self: &Arc<Self>,
        open: Option<Gid>,
    ) -> Option<HashMap<Gid, removals::FeedFailure>> {
        if self.stopped() {
            return None;
        }
        let rows = self.try_groups().await?;
        let (first, others): (Vec<_>, Vec<_>) = rows
            .into_iter()
            .filter(|r| r.kind == 0 && r.community_id.is_some() && r.state != 4)
            .partition(|r| Some(r.target_id) == open);
        let ids = |rows: &[GroupRow]| rows.iter().map(|r| r.group_id).collect::<Vec<Gid>>();
        let files: Vec<Gid> = ids(&first).into_iter().chain(ids(&others)).collect();
        let first = async {
            for (g, why) in self.recover_removals_of(ids(&first)).await {
                self.feed_failed(g, why);
            }
        };
        let mut first = std::pin::pin!(first);
        let alone = tokio::time::timeout(OPEN_FEED_ALONE, &mut first).await;
        let others = self.recover_removals_of(ids(&others));
        let unread = match alone {
            Ok(()) => others.await,
            Err(_) => futures_util::future::join(first, others).await.1,
        };
        for g in files {
            self.request_file_read(g);
        }
        Some(unread)
    }

    /// Reads the removal feed of each of `groups` on its own lane, [`FEEDS_AT_ONCE`] at a time (a slow one lets the next
    /// begin after [`FEED_PLACE_HELD`], [`FEEDS_OUT`] are out in all); answers those whose feed is still unread, with why
    /// ([`removals::FeedFailure`]). A group that is not active (registering, joining, waiting for a resync) is not read now
    /// and stays held back (a transient failure, retried); its channel shows that state. A group with a commit of its own
    /// pending is a transient failure (the core ingests only a settled group). A lost leaf (404 on an active group) is resynced and its feed
    /// read once more (engine.ts `openChannel`). Each group read is reported changed.
    pub async fn recover_removals_of(
        self: &Arc<Self>,
        groups: Vec<Gid>,
    ) -> HashMap<Gid, removals::FeedFailure> {
        let (asked, alone) = (groups.clone(), groups.len() == 1);
        let places = Arc::new(tokio::sync::Semaphore::new(FEEDS_AT_ONCE));
        let jobs: Vec<_> = groups
            .into_iter()
            .map(|g| {
                let this = Arc::clone(self);
                let places = Arc::clone(&places);
                async move {
                    let place = places.acquire_owned().await;
                    // One by itself is the open channel's: it waits for no other.
                    let _out = match alone {
                        true => None,
                        false => Arc::clone(&this.feeds_out).acquire_owned().await.ok(),
                    };
                    let (lane, name) = (Arc::clone(&this.lanes), key(&g));
                    let read = lane.run(&name, this.clone().feed_read(g));
                    let mut read = std::pin::pin!(read);
                    let soon = tokio::time::timeout(FEED_PLACE_HELD, &mut read).await;
                    drop(place);
                    let read = match soon {
                        Ok(read) => read,
                        Err(_) => read.await,
                    };
                    read.err().map(|why| (g, why))
                }
            })
            .collect();
        // A read that panicked answers every group unread (never released without a read).
        match self
            .watched_value(futures_util::future::join_all(jobs))
            .await
        {
            Some(answers) => answers.into_iter().flatten().collect(),
            None => asked
                .into_iter()
                .map(|g| (g, removals::FeedFailure::Transient("E_PANICKED".into())))
                .collect(),
        }
    }

    /// One group's read for [`Engine::recover_removals_of`], on its lane.
    async fn feed_read(self: Arc<Self>, g: Gid) -> Result<(), removals::FeedFailure> {
        use removals::FeedFailure;
        if self.stopped() {
            return Err(FeedFailure::Transient("E_SYNC_STOPPED".into()));
        }
        let started = self.removals_owed.read_started();
        let Some(row) = self.try_row(g).await else {
            return Err(FeedFailure::Transient("E_CORE_STORAGE".into()));
        };
        let Some(row) = row else {
            // No row: nothing stored to show.
            if self.removals_owed.no_feed(&g, started) {
                self.hooks.removals_read(g, true);
            }
            return Ok(());
        };
        if let Some(answer) = feed_unreadable(&row) {
            if row.kind != 0 || row.community_id.is_none() {
                // No feed (a mark set for the scope of a call whose rows could not be read). Its readers are told: the
                // mark held them.
                if self.removals_owed.no_feed(&g, started) {
                    self.hooks.removals_read(g, true);
                }
            }
            return answer;
        }
        let read = match self.recover_removals(g).await {
            Err(e) if self.membership_lost(g, &e).await => {
                // engine.ts openChannel: a device that rejoined before its catch-up noticed its Remove is refused the
                // member-only feed with the 404 of a lost leaf; one resync, then the feed is read again.
                if !self.clone().resync_group(g, true).await {
                    return Err(removals::classify(&e));
                }
                self.st().heal_blocked.remove(&g);
                self.recover_removals(g).await
            }
            other => other,
        };
        match read {
            Ok(_) => {
                // Reported whatever was ingested: a trust refresh on the way may have released held rows.
                self.hooks.group_changed(g);
                Ok(())
            }
            Err(e) => Err(removals::classify(&e)),
        }
    }

    pub fn request_catch_up(self: &Arc<Self>, g: Gid) {
        if self.stopped() {
            return;
        }
        let this = Arc::clone(self);
        self.lane_coalesce(&key(&g), "catch-up", async move {
            this.catch_up_now(g, Source::CatchUp).await;
        });
    }

    pub fn request_drain(self: &Arc<Self>, g: Gid) {
        if self.stopped() || self.st().heal_blocked.contains(&g) {
            return;
        }
        let this = Arc::clone(self);
        self.lane_coalesce(&key(&g), "drain", async move { this.drain_one(g).await });
    }

    fn request_commit(self: &Arc<Self>, g: Gid, attempt: Attempts) {
        if self.stopped() {
            return;
        }
        let this = Arc::clone(self);
        self.lane_coalesce(&key(&g), "commit", async move {
            this.commit_now(g, attempt).await;
        });
    }

    /// engine.ts `commitNow`.
    fn commit_now(self: Arc<Self>, g: Gid, attempt: Attempts) -> BoxFut<bool> {
        Box::pin(async move {
            let Some(row) = self.row(g).await.filter(|r| r.state == 2) else {
                return false;
            };
            if self.stopped() {
                return false;
            }
            let mut built = false;
            let result: Result<(), SyncError> = async {
                #[cfg(feature = "testing")]
                faults::commit_gate(&g).await;
                let proposals = self.api.get_proposals(&g).await?;
                if self.stopped() {
                    return Err(SyncError::Stopped);
                }
                let active = Rows::of(&proposals)?
                    .iter()
                    .any(|p| arr(p, 5).ok().and_then(|a| a[4].as_uint()) == Some(0));
                if !active && row.proposals_pending == 0 {
                    return Err(SyncError::Stopped);
                }
                let p = proposals.clone();
                let adds = with_core(&self.core, move |c| c.proposed_adds(&g, &p)).await?;
                for candidate in Rows::of(&adds)?.iter() {
                    let a = arr(candidate, 3)?;
                    let (index, user, cached) = (uint(&a[0])?, bin16(&a[1])?, uint(&a[2])?);
                    // The Add check reads and ingests the candidate's list, as a trust pass does: the test hold parks
                    // it too, or a new device's Add into an assets group would cache its list under the hold. It counts
                    // as reading until this candidate's ingest is done.
                    #[cfg(feature = "testing")]
                    let _reading = self.trust_pass_held().await;
                    let Ok((head, history)) =
                        trust::read_device_list_history(&self.api, &user, cached).await
                    else {
                        return Err(SyncError::Api(ApiError::local(
                            0,
                            "E_DEVICE_LIST_STALE",
                            "",
                        )));
                    };
                    if self.stopped() {
                        return Err(SyncError::Stopped);
                    }
                    let head_list = trust::signed_head_list(&head).map_err(|_| {
                        SyncError::Api(ApiError::local(0, "E_DEVICE_LIST_STALE", ""))
                    })?;
                    if let Ok(Some(att)) = trust::head_attestation(&head) {
                        let _ = with_core(&self.core, move |c| c.account_kind_ingest(&user, &att))
                            .await;
                    }
                    let p = proposals.clone();
                    let now = now_s();
                    let ingested = with_core(&self.core, move |c| {
                        c.device_list_ingest_add(&g, &p, index, &user, &history, &head_list, now)
                    })
                    .await;
                    // A candidate whose leaf fails is left out of this commit by the core, never a refusal that stalls
                    // this device's commits.
                    if let Err(e) = ingested
                        && !FAILED_LEAF.contains(&e.code)
                    {
                        return Err(e.into());
                    }
                    self.hooks.trust_changed();
                }
                let p = proposals.clone();
                let body = with_core(&self.core, move |c| c.commit_build(&g, &p)).await?;
                built = true;
                #[cfg(feature = "testing")]
                let resend = {
                    let (api, body) = (self.api.clone(), body.clone());
                    move || async move { api.post_commit(&g, body).await }
                };
                let sent = self.api.post_commit(&g, body);
                #[cfg(feature = "testing")]
                let sent = faults::commit_sent(&g, sent, resend);
                sent.await?;
                if self.stopped() {
                    return Err(SyncError::Stopped);
                }
                let raw = with_core(&self.core, move |c| c.commit_confirm(&g)).await?;
                let result = ApplyResult::decode(&raw)?;
                self.clone().apply_hook(g, result, Source::Commit).await?;
                // Wire 8: the committer of an Add into an assets group owes the devices it added one snapshot.
                if row.kind == 4 {
                    self.after_assets_commit(g).await;
                }
                Ok(())
            }
            .await;
            match result {
                Ok(()) => {
                    self.disarm_volunteer(g);
                    self.st().quiet.remove(&g);
                    self.request_drain(g);
                    true
                }
                Err(e) => {
                    // Codes only: the instance's from a fixed list, with a refusal's rule (no group, device or user).
                    log::debug!(
                        "sync: a commit was not taken: status {} code {}{}",
                        e.api().map_or(0, |a| a.status),
                        commit_refusal_code(&e),
                        e.api()
                            .and_then(commit_timing_rule)
                            .map_or(String::new(), |r| format!(" rule {r}"))
                    );
                    // A refusal that answers a commit's timing (another commit won the epoch, or a proposal came after
                    // it was built): built again on the group as it is now ([`Self::settle_refused`]).
                    let rebuild = e.api().and_then(rebuild_after);
                    // Only a commit this attempt built (a pending call-rotation commit is left alone). It may have landed,
                    // and one with a path can be read by this device only while it is staged: so the log is read first,
                    // and its end drops the commit ([`Self::settle_commit`]), now or, if it cannot be read now, later.
                    // Only a device that is out reads no log; its commit was refused. An own commit that landed and was
                    // dropped cannot be read any more, which ends a call as removed: only a refusal that proves the
                    // commit did not land drops it before the log is read.
                    if built {
                        if e.api().is_some_and(|a| a.is(403, "E_LEAF_NOT_CURRENT"))
                            || self.membership_lost(g, &e).await
                        {
                            let _ = with_core(&self.core, move |c| c.commit_abort(&g)).await;
                        } else if let Some(rebuild) = rebuild {
                            // A 422 for its timing proves the commit did not land (the instance refuses before it stores
                            // anything): it is dropped before the log is read, or a call's group, whose log end settles
                            // no staged commit, would keep it and refuse the rebuild (`E_CORE_STATE`). A 409 proves
                            // nothing of the kind: [`Self::settle_refused`] reads the log first.
                            if rebuild.cause == Cause::Timing {
                                let _ = with_core(&self.core, move |c| c.commit_abort(&g)).await;
                            }
                            self.clone()
                                .settle_refused(g, row.epoch, attempt, rebuild, 0)
                                .await;
                        } else {
                            self.clone().catch_up_now(g, Source::Commit).await;
                        }
                    }
                    // A rebuild cause was settled above (or is, once a read reaches the end).
                    if rebuild.is_none()
                        && let Some(a) = e.api()
                    {
                        // Any other 422 judges the commit itself, and would only be refused again.
                        if a.status == 422 {
                            self.st().quiet.insert(g);
                        } else if (a.is(403, "E_LEAF_NOT_CURRENT")
                            || self.membership_lost(g, &e).await)
                            && !self.st().resync_spent(&g)
                        {
                            self.clone().resync(g).await;
                        } else if self.membership_lost(g, &e).await {
                            self.relost(g);
                        }
                    }
                    self.request_drain(g);
                    false
                }
            }
        })
    }

    /// After a refused commit of `g` (`rebuild`, built at epoch `built_at`, on the group's lane): the log is read to its
    /// end; the refused commit still staged after a conflict lost to another device's and is dropped (one that landed was
    /// taken by the read); then it is built
    /// again within its cause's bound ([`Self::commit_again`]). Only a read that reached the end tells: one that fails
    /// partway may not have reached an own commit that landed, so the commit stays staged and the read is tried again
    /// after a wait, up to [`SETTLE_READS`] times, carrying the rebuild with it (the read owed after a failed one applies
    /// nothing when nothing new came, and would start no commit). Past them the instance's next election decides.
    fn settle_refused(
        self: Arc<Self>,
        g: Gid,
        built_at: u64,
        attempt: Attempts,
        rebuild: Rebuild,
        reads: u32,
    ) -> BoxFut<()> {
        Box::pin(async move {
            if !self.clone().catch_up_now(g, Source::Commit).await {
                if reads < SETTLE_READS && !self.stopped() {
                    let wait = SETTLE_WAIT * 2u32.pow(reads);
                    self.arm(wait, move |this| async move {
                        let job = Arc::clone(&this).settle_refused(
                            g,
                            built_at,
                            attempt,
                            rebuild,
                            reads + 1,
                        );
                        this.lane_spawn(&key(&g), job);
                    });
                }
                return;
            }
            #[cfg(feature = "testing")]
            faults::settle_read(&self.core, &g).await;
            // Only the refused commit: one built on the epoch it was built on (`built_at`). A commit staged since (a
            // call's rotation stages its own off the lane, and sends it) is at a later epoch, and is not this one to
            // drop: dropped, one that lands could no longer be taken, and the call would end as removed. In a call's
            // group the refused commit leaves staging only by being applied (which moves the epoch) or dropped here.
            if rebuild.cause == Cause::Conflict
                && self
                    .row(g)
                    .await
                    .is_some_and(|r| r.pending_commit && r.epoch == built_at)
            {
                let _ = with_core(&self.core, move |c| c.commit_abort(&g)).await;
            }
            self.commit_again(g, attempt, rebuild).await;
        })
    }

    /// The commit of `g` that [`rebuild_after`] says to build again, after `attempt`: while proposals are still pending
    /// (read just now), by this device, which the instance asked (its next election waits for the watchdog's interval,
    /// and a call shows a leaver until then). Past the cause's bound the group goes quiet until the instance asks again.
    async fn commit_again(self: &Arc<Self>, g: Gid, attempt: Attempts, rebuild: Rebuild) {
        if !self.row(g).await.is_some_and(|r| r.proposals_pending > 0) {
            return;
        }
        let next = attempt.after(rebuild.cause);
        if attempt.of(rebuild.cause) >= rebuild.tries {
            self.st().quiet.insert(g);
        } else if rebuild.jitter {
            let wait = Duration::from_millis(random_below(COMMIT_JITTER_MS));
            self.arm(
                wait,
                move |this| async move { this.request_commit(g, next) },
            );
        } else {
            self.request_commit(g, next);
        }
    }

    /// `g`'s log was read to its end on its lane, where its commits are made too: a commit of this device that is still
    /// staged did not land (its answer was lost, or the app was closed before it came). It is dropped, and what waited
    /// for it goes on. One that landed in an assets group owes its snapshot, as after an answer. A call's commits are the
    /// call's own (`calls::controller`).
    async fn settle_commit(self: &Arc<Self>, g: Gid) {
        let Some(row) = self.row(g).await else {
            return;
        };
        if row.kind == 4 && !row.pending_commit {
            self.after_assets_commit(g).await;
        }
        if row.pending_commit
            && matches!(row.kind, 0 | 4)
            && with_core(&self.core, move |c| c.commit_abort(&g))
                .await
                .is_ok()
        {
            self.request_removal_read(g);
            self.request_drain(g);
        }
    }

    fn arm_volunteer(self: &Arc<Self>, g: Gid) {
        let (base, jitter) = {
            let st = self.st();
            if st.volunteer.contains_key(&g) || st.quiet.contains(&g) {
                return;
            }
            st.backoff
        };
        let wait = Duration::from_millis(base + random_below(jitter));
        let handle = self.arm(wait, move |this| async move {
            this.st().volunteer.remove(&g);
            this.request_commit(g, Attempts::default());
        });
        self.st().volunteer.insert(g, handle);
    }

    fn disarm_volunteer(&self, g: Gid) {
        if let Some(t) = self.st().volunteer.remove(&g) {
            t.abort();
        }
    }

    /// engine.ts `activate`: the group is active now; its held frames are applied in seq order, then a catch-up and a
    /// drain are queued behind them.
    fn activate(self: Arc<Self>, g: Gid) -> BoxFut<()> {
        Box::pin(async move {
            // A community group's stored history (a gone row keeps it, and a re-add turns it active again with no
            // rejoin hold) is held before the group is first reported changed: no stored message is shown before its
            // removal feed is read. The read below (or an apply's) releases it ([`SyncHooks::removals_read`]); a
            // failed one leaves it held and retried. The core call that turned the group active marked it owed
            // ([`RemovalsOwed`]); with the mark gone, a feed read since has released it already.
            self.hold_owed(g);
            self.hooks.group_changed(g);
            let frames = self.st().held.remove(&g).unwrap_or_default();
            let mut ordered: Vec<(u64, Frame)> = Vec::new();
            for f in frames {
                match f.payload.first().and_then(Value::as_uint) {
                    Some(seq) => ordered.push((seq, f)),
                    None => self.request_catch_up(g),
                }
            }
            ordered.sort_by_key(|(seq, _)| *seq);
            for (_, f) in ordered {
                self.clone().frame_job(f).await;
            }
            self.request_catch_up(g);
            self.request_drain(g);
            // A community group gated while it was not active (registering, joining, waiting for a resync) is read now,
            // not at the publisher's next backoff tick.
            self.request_removal_read(g);
            self.request_file_read(g);
        })
    }

    /// A call group the call controller has just made active (`group_registered` or `group_joined`, calls/join.rs): it
    /// is activated as the engine activates a text group ([`Self::activate`]), on the group's lane. A frame of another
    /// member's commit that arrived while the row was still registering or joining was held (`frame_job`); it is applied
    /// now, in seq order and under the engine's ordering rule, and a catch-up is queued behind it. Without this the held
    /// frame was never applied and, with no later frame to show the gap, the call's keys stayed at the first epoch.
    /// Running on the lane orders it after any `frame_job` of the group that read the row before it turned active.
    pub async fn call_group_active(self: &Arc<Self>, g: Gid) {
        if self.stopped() {
            return;
        }
        let this = Arc::clone(self);
        let lanes = Arc::clone(&self.lanes);
        lanes.run(&key(&g), this.activate(g)).await;
    }

    /// Holds `g`'s stored messages while its removal feed is owed. A read since the core call that marked it
    /// ([`RemovalsOwed`]) took the mark off and has shown them already: they are not hidden again.
    fn hold_owed(&self, g: Gid) {
        if self.removals_owed.contains(&g) {
            self.hooks.removals_unread(g, removals::not_read_yet());
        }
    }

    /// Reads `g`'s removal feed on its lane now (coalesced). A read that succeeds releases its timeline
    /// ([`SyncHooks::removals_read`]); one that fails is reported unread ([`SyncHooks::removals_unread`]), so the
    /// publisher holds the group and retries it.
    pub fn request_removal_read(self: &Arc<Self>, g: Gid) {
        if self.stopped() {
            return;
        }
        let this = Arc::clone(self);
        self.lane_coalesce(&key(&g), "removal-read", async move {
            // A read that failed holds the group (the publisher retries it), never only dropped.
            if let Err(why) = this.clone().feed_read(g).await {
                this.feed_failed(g, why);
            }
        });
    }

    /// engine.ts `rejoined`: the account is in `community` again (a kick, a lifted ban or a leave, then a join) with
    /// no reconnect. A resync is tried once per ready, and one refused while the account was out would stand as
    /// not-member until the next ready, so each of the community's text groups may resync again from here: one that
    /// last reported not-member, or still in state 3, resyncs at once on its lane; a loss no read has met yet resyncs
    /// when one does.
    pub fn rejoined(self: &Arc<Self>, community: Gid) {
        if self.stopped() {
            return;
        }
        let this = Arc::clone(self);
        self.spawn_watched(async move {
            for row in this.groups().await {
                if row.kind != 0 || row.community_id != Some(community) {
                    continue;
                }
                let g = row.group_id;
                this.st().resync_tried.remove(&g);
                // What moderators removed while the account was out came with no frame.
                this.removals_owed.files.activated(&[g]);
                this.request_file_read(g);
                if !this.lost(g).await {
                    continue;
                }
                let t = Arc::clone(&this);
                this.lane_coalesce(&key(&g), "resync", async move {
                    if t.lost(g).await && t.clone().resync_group(g, true).await {
                        t.st().heal_blocked.remove(&g);
                    }
                });
            }
        });
    }

    /// [`Self::rejoined`]'s lost group: waiting for a resync, or active but last reported not-member.
    async fn lost(&self, g: Gid) -> bool {
        match self.state_of(g).await {
            Some(3) => true,
            Some(2) => self.st().lost_reported.contains(&g),
            _ => false,
        }
    }

    /// engine.ts `resync`.
    fn resync(self: Arc<Self>, g: Gid) -> BoxFut<bool> {
        Box::pin(async move {
            if self.row(g).await.is_some_and(|r| r.kind == 1) {
                // A call group is never re-joined here: its join is the call controller's alone.
                self.resync_begins(g);
                self.report_membership(g, Membership::NotMember);
                return false;
            }
            let ok = self.clone().resync_group(g, false).await;
            if ok {
                self.st().heal_blocked.remove(&g);
            }
            ok
        })
    }

    /// Marks `g`'s rejoin as tried. Answers whether an earlier one was refused and it is tried again.
    fn resync_begins(&self, g: Gid) -> bool {
        let mut st = self.st();
        let tried = st.resync_tried.entry(g).or_default();
        std::mem::take(&mut tried.again) != Again::No
    }

    /// The turn of `g`'s refused rejoin that waits has come. Answers whether one is due.
    fn resync_due(&self, g: Gid) -> bool {
        let mut st = self.st();
        let Some(tried) = st.resync_tried.get_mut(&g) else {
            return false;
        };
        if tried.again == Again::Waits {
            tried.again = Again::Due;
        }
        tried.again == Again::Due
    }

    /// A frame of `g` named `epoch`: a refused rejoin that waits is tried sooner, if that is a new one.
    fn resync_heard(self: &Arc<Self>, g: Gid, epoch: u64) {
        let new = match self.st().resync_tried.get_mut(&g) {
            Some(tried) if epoch > tried.epoch => {
                tried.epoch = epoch;
                true
            }
            _ => false,
        };
        if new {
            self.resync_sooner(g);
        }
    }

    /// Brings the armed retry of `g`'s refused rejoin that waits forward, to a moment within [`RESYNC_SPREAD_MS`]. Not
    /// to this one: many devices may wait for the same group, and each that gets in is a new epoch for the others.
    fn resync_sooner(self: &Arc<Self>, g: Gid) {
        let soon = Instant::now() + Duration::from_millis(RESYNC_SPREAD_MS);
        let later = {
            let st = self.st();
            st.resync_waits(&g)
                && st
                    .backlog_owed
                    .get(&g)
                    .and_then(|owed| owed.timer.as_ref())
                    .is_some_and(|(due, _)| *due > soon)
        };
        // One that comes that soon already keeps its moment: drawn anew for each epoch, they would all draw near.
        if later {
            let wait = Duration::from_millis(random_below(RESYNC_SPREAD_MS));
            // A call's group is never rejoined here ([`Engine::resync`]).
            self.arm_backlog(g, wait, false);
        }
    }

    /// channel.ts `resyncGroup`.
    async fn resync_group(self: Arc<Self>, g: Gid, from_open: bool) -> bool {
        if !from_open && self.st().resync_spent(&g) {
            return false;
        }
        let Some(row) = self.row(g).await else {
            return false;
        };
        let again = self.resync_begins(g);
        #[cfg(feature = "testing")]
        {
            let device = self.st().ready.as_ref().map(|r| r.device_id);
            if let Some(device) = device {
                crate::client::read_faults::resync(device).await;
            }
        }
        self.report_membership(g, Membership::Resyncing);
        let eg = ExpectedGroup {
            group_id: g,
            community_id: row.community_id,
            channel_id: row.target_id,
            policy_version: self.instance.policy_version,
        };
        let mut staged = None;
        match self.clone().external_join(eg, &mut 0, &mut staged).await {
            Ok(()) => {
                // The rejoin ends the resync (controller.ts `onGroupChanged`: a state-2 apply ends `resyncing`; here the
                // publisher hears it as a member report, as the hooks carry no apply result).
                self.report_membership(g, Membership::Member);
                true
            }
            Err(e) => {
                self.resync_refused(g, &e, staged).await;
                // What was written before the first refusal is failed by it. A later try fails nothing the instance may
                // still take.
                if row.state == 2 && !again {
                    self.fail_outbox(g, &e.code()).await;
                }
                false
            }
        }
    }

    /// A resync the instance refused: a staged join is discarded (the row goes back to state 3), and the group is
    /// published as not-member. The refusal's status and code are logged (never the group): run 48794135767's had to
    /// be inferred from the code.
    ///
    /// A refusal before anything was staged (the GroupInfo read) finds the row still active. When it says this device
    /// is no longer a member ([`not_a_member`]), the row is marked as needing a resync, as the discard of a staged join
    /// leaves it: left active, a Welcome of a later re-add was taken for one the device already holds and deleted, and
    /// an open answered joined on the stale row (Task 5 of desktop alpha.33: a member removed while offline restarts,
    /// is refused, then re-added). Any other refusal (the instance unreachable, a frozen group) keeps it active, reported
    /// not-member: in that window a re-add's Welcome is kept on the instance, not deleted ([`Self::apply_welcome_rows`]).
    ///
    /// A refusal that can pass ([`can_pass`]) arms the next try; `staged` is the epoch of the GroupInfo it was met at. One
    /// that is final fails what is still queued, which nothing would send any more.
    async fn resync_refused(self: &Arc<Self>, g: Gid, e: &SyncError, staged: Option<u64>) {
        log::info!(
            "sync: a resync was refused ({} {})",
            e.api().map_or(0, |a| a.status),
            e.code()
        );
        #[cfg(feature = "testing")]
        probes::resync_refused(g);
        match self.state_of(g).await {
            Some(1) => {
                let _ = with_core(&self.core, move |c| c.group_discard(&g)).await;
            }
            Some(2) if not_a_member(e) => {
                if let Err(e) = with_core(&self.core, move |c| c.group_membership_lost(&g)).await {
                    log::debug!("sync: marking a lost membership failed: {}", e.code);
                }
            }
            _ => {}
        }
        self.hooks.group_changed(g);
        {
            let mut st = self.st();
            let tried = st.resync_tried.entry(g).or_default();
            tried.needs_member = can_pass(e) && (tried.needs_member || needs_member(e));
        }
        self.report_membership(g, Membership::NotMember);
        if can_pass(e) {
            {
                let mut st = self.st();
                let tried = st.resync_tried.entry(g).or_default();
                tried.epoch = tried.epoch.max(staged.unwrap_or(0));
                tried.again = Again::Waits;
                st.backlog_owed.entry(g).or_default();
            }
            self.retry_backlog(g, e.asked_ms()).await;
        } else if !matches!(e, SyncError::Stopped) {
            self.fail_outbox(g, &e.code()).await;
        }
    }

    /// channel.ts `failOutbox`.
    async fn fail_outbox(&self, g: Gid, code: &str) {
        {
            let mut st = self.st();
            if let Some((_, t)) = st.echo_wait.remove(&g) {
                t.abort();
            }
            if let Some(t) = st.epoch_wait.remove(&g) {
                t.abort();
            }
            if let Some((t, _)) = st.slow_wait.remove(&g) {
                t.abort();
            }
        }
        let mut changed = false;
        for r in self.outbox(g).await {
            if r.state == 2 {
                continue;
            }
            let (msg, code) = (r.msg_id, code.to_owned());
            let _ = with_core(&self.core, move |c| c.send_fail(&msg, &code)).await;
            let mut st = self.st();
            st.count425.remove(&msg);
            st.slowed.remove(&msg);
            st.reframed_once.remove(&(g, msg));
            changed = true;
        }
        if changed {
            self.hooks.group_changed(g);
        }
    }

    /// channel.ts `externalJoin`: GroupInfo and tree, `group_join_external`, `POST resync`, `group_joined`, activate
    /// ([`external_join_via`], over this engine's [`JoinPort`]).
    async fn external_join(
        self: Arc<Self>,
        eg: ExpectedGroup,
        joins: &mut u32,
        staged: &mut Option<u64>,
    ) -> Result<(), SyncError> {
        external_join_via(&self, eg, joins, staged).await
    }

    // ---- Welcomes ----

    /// channel.ts `welcomeStep`: every Welcome waiting for this device, in pages of 64.
    pub async fn welcome_step(self: &Arc<Self>) {
        let mut after = 0u64;
        loop {
            if self.stopped() {
                return;
            }
            let Ok(page) = self.api.get_welcomes(after).await else {
                return;
            };
            if page.count == 0 {
                return;
            }
            self.apply_welcome_rows(page.raw).await;
            match page.last {
                Some(last) if page.count >= 64 => after = last,
                _ => return,
            }
        }
    }

    async fn welcome_frame(self: Arc<Self>, f: Frame) {
        if self.stopped() {
            return;
        }
        if let Ok(body) = welcome_page(&f) {
            self.apply_welcome_rows(body).await;
        }
    }

    /// channel.ts `applyWelcomeRows` and `judgeWelcomes`.
    async fn apply_welcome_rows(self: &Arc<Self>, raw: Vec<u8>) {
        let expected = encode_expected(&self.expected());
        let page = raw.clone();
        let owed = self.removals_owed.clone();
        // A community group the page turns active is marked in the same core call (no read of the rows between finds
        // it active and unmarked), and held by the publisher's retry too, whatever its outcome.
        let (applied, turned) = with_core(&self.core, move |c| {
            owed.activating(c, welcome_groups, |c| c.welcomes_apply(&page, &expected))
        })
        .await;
        for g in turned {
            self.hold_owed(g);
        }
        let Ok(Ok(outcomes)) =
            applied.map(|raw| Rows::of(&raw).map(|rows| rows.iter().cloned().collect::<Vec<_>>()))
        else {
            return;
        };
        // Wire 8: the page's Welcomes for the assets groups this engine expects are judged as kind 4; a Welcome either
        // call kept as unexpected (outcome 3) takes the other call's outcome.
        let assets = self.apply_assets_welcomes(raw).await;
        let outcomes = merge_outcomes(outcomes, assets);
        for o in outcomes {
            let Ok(a) = arr(&o, 4) else { continue };
            let (Ok(id), Ok(g), Ok(outcome)) = (uint(&a[0]), bin16(&a[1]), uint(&a[2])) else {
                continue;
            };
            if outcome == 3 {
                // Kept for a group this device does not expect (a DM it has not listed yet): reported once (channel.ts
                // `reportUnexpected`), so the DM list is read and the group expected.
                if self.st().unexpected_reported.insert(g) {
                    self.hooks.unexpected_welcome(g);
                }
                continue;
            }
            if outcome == 1 {
                let state = self.state_of(g).await;
                // An outcome-1 Welcome (the core takes the group as held) is kept while the row is not settled: still
                // joining, or active but last reported not-member (`lost_reported`, as `lost()` reads it: a transient
                // refusal of its resync left it active). A re-add's Welcome then survives until the row is marked as
                // needing a resync (the next poll judges it 0 and applies it) or the rejoin succeeds (Member clears the
                // flag, and the next poll deletes it as held).
                if state != Some(2) || self.st().lost_reported.contains(&g) {
                    continue;
                }
            }
            let _ = self.api.delete_welcome(id).await;
            if outcome == 0 {
                let this = Arc::clone(self);
                self.lane_spawn(&key(&g), async move { this.activate(g).await });
            }
        }
    }

    /// engine.ts `pollWelcomes`.
    async fn poll_welcomes(self: &Arc<Self>) {
        let this = Arc::clone(self);
        self.lanes
            .run("w", async move { this.welcome_step().await })
            .await;
    }

    // ---- join-all (joinall.ts) ----

    fn request_join_all(self: &Arc<Self>) {
        if self.stopped() {
            return;
        }
        {
            let mut st = self.st();
            if let Some(t) = st.join_all.retry.take() {
                t.abort();
            }
            if st.join_all.running {
                st.join_all.again = true;
                return;
            }
            st.join_all.running = true;
        }
        let this = Arc::clone(self);
        self.spawn_watched(async move { this.join_all_pass().await });
    }

    async fn join_all_pass(self: Arc<Self>) {
        let mut failed = 0;
        let mut list = self.expected();
        // Channels first, then DMs.
        list.sort_by_key(|g| g.community_id.is_none());
        let mut todo = Vec::new();
        for g in list {
            if matches!(
                self.state_of(g.group_id).await,
                None | Some(0) | Some(1) | Some(4)
            ) {
                todo.push(g);
            }
        }
        if !todo.is_empty() {
            self.poll_welcomes().await;
        }
        for g in todo {
            if self.stopped() {
                break;
            }
            if !self.clone().join_one(g).await {
                failed += 1;
            }
        }
        let again = {
            let mut st = self.st();
            st.join_all.running = false;
            std::mem::take(&mut st.join_all.again)
        };
        if self.stopped() {
            return;
        }
        if failed > 0 {
            let handle = self.arm(JOIN_ALL_RETRY, |this| async move {
                this.st().join_all.retry = None;
                this.request_join_all();
            });
            self.st().join_all.retry = Some(handle);
        }
        if again {
            self.request_join_all();
        }
    }

    /// joinall.ts `joinOne`: true when joined or already held. A refusal [`join_one_again`] admits is tried again at
    /// once; any other is left to the next `join_all` (`JOIN_ALL_RETRY`). The tries spent carry over between rounds
    /// (they did not before: the lane's job took a copy of the counter, so the 409 budget never ran out).
    async fn join_one(self: Arc<Self>, eg: ExpectedGroup) -> bool {
        let g = eg.group_id;
        let mut joins = 0u32;
        loop {
            if self.stopped() {
                return true;
            }
            let this = Arc::clone(&self);
            // The lane's job owns its counters (it is moved onto the lane), so it hands them back: the tries spent and
            // the epoch its commit was staged on.
            let (result, spent, staged) = self
                .lanes
                .run(&key(&g), async move {
                    let mut joins = joins;
                    let mut staged = None;
                    let state = this.state_of(g).await;
                    if matches!(state, Some(2) | Some(3)) {
                        return (Ok(()), joins, staged);
                    }
                    if matches!(state, Some(0) | Some(1)) {
                        let _ = with_core(&this.core, move |c| c.group_discard(&g)).await;
                    }
                    let r = this
                        .clone()
                        .external_join(eg, &mut joins, &mut staged)
                        .await;
                    (r, joins, staged)
                })
                .await;
            joins = spent;
            // Wait for the jobs the join queued (the activation's catch-up) to be in line.
            self.lanes.run(&key(&g), async {}).await;
            match result {
                Ok(()) | Err(SyncError::Stopped) => return true,
                Err(e) => {
                    if !join_one_again(&self, g, &e, joins, staged).await {
                        return false;
                    }
                }
            }
        }
    }

    // ---- opening a channel (channel.ts openChannelFlow) ----

    /// channel.ts `openChannelFlow` on the channel's lane: the channel's local text group when it is active; else a
    /// Welcome or an external join of the group the instance names; else a new group registered for it.
    ///
    /// `kept`: the caller found the channel in the last start's lists ([`Self::lists_kept`]). Then `text_group` counts for
    /// nothing. A group this device holds is opened as ever; else the open waits for this start's lists, beside the
    /// channel's lane, and goes by them.
    pub async fn open_channel(
        self: &Arc<Self>,
        community: Option<Gid>,
        channel: Gid,
        text_group: Option<Gid>,
        kept: bool,
    ) -> Result<Gid, SyncError> {
        if self.stopped() {
            return Err(SyncError::Stopped);
        }
        if kept && !self.holds_text_of(channel).await {
            self.listed_after_all(channel).await?;
        }
        let this = Arc::clone(self);
        self.lanes
            .run(&format!("c:{}", hex(&channel)), async move {
                let g = this
                    .open_channel_flow(community, channel, text_group, kept)
                    .await?;
                let removals = if community.is_some() {
                    this.open_removals(g).await
                } else {
                    Ok(())
                };
                // An open catches an active group up too (coalesced on its lane): a backlog the ready's catch-up missed
                // comes in now, not with the group's next live frame.
                if this.state_of(g).await == Some(2) {
                    this.request_catch_up(g);
                }
                removals.map(|()| g)
            })
            .await
    }

    /// engine.ts `openChannel`: an opened community group's removal feed is read on its lane before the caller
    /// publishes its timeline. A device that rejoined before its catch-up noticed its Remove is refused the feed with
    /// the 404 of a lost leaf: the group is resynced once on its lane and the feed read again.
    async fn open_removals(self: &Arc<Self>, g: Gid) -> Result<(), SyncError> {
        let observed = self.st().recovery_generation.get(&g).copied().unwrap_or(0);
        let this = Arc::clone(self);
        let first = self
            .lanes
            .run(&key(&g), async move {
                if this.stopped() {
                    return Err(SyncError::Stopped);
                }
                if !this.is_community_group(g).await {
                    return Ok(());
                }
                this.recover_removals(g).await.map(|_| ())
            })
            .await;
        let Err(e) = first else { return Ok(()) };
        if !self.membership_lost(g, &e).await {
            return Err(e);
        }
        let this = Arc::clone(self);
        let resynced = self
            .lanes
            .run(&key(&g), async move {
                if this.stopped() {
                    return Err(SyncError::Stopped);
                }
                // A proposal or catch-up on this lane may have replaced the leaf after the failed read: read again.
                if this.st().recovery_generation.get(&g).copied().unwrap_or(0) != observed {
                    return Ok(true);
                }
                let joined = this.clone().resync_group(g, true).await;
                if joined {
                    this.st().heal_blocked.remove(&g);
                }
                Ok(joined)
            })
            .await?;
        if !resynced {
            return Err(e);
        }
        let this = Arc::clone(self);
        self.lanes
            .run(&key(&g), async move {
                if this.stopped() {
                    return Err(SyncError::Stopped);
                }
                if !this.is_community_group(g).await {
                    return Ok(());
                }
                this.recover_removals(g).await.map(|_| ())
            })
            .await
    }

    async fn holds_text_of(&self, channel: Gid) -> bool {
        let mut rows = self.groups().await.into_iter();
        rows.any(|r| r.target_id == channel && r.kind == 0 && matches!(r.state, 2 | 3))
    }

    async fn open_channel_flow(
        self: &Arc<Self>,
        community: Option<Gid>,
        channel: Gid,
        text_group: Option<Gid>,
        kept: bool,
    ) -> Result<Gid, SyncError> {
        // Whether this open reported the group resyncing and has not closed that report yet ([`open_row`]), and the
        // group its last join step worked on: an ending that left that report open withdraws it ([`end_open`]).
        let mut resyncing = false;
        let mut group = None;
        let steps = self
            .open_channel_steps(
                community,
                channel,
                text_group,
                kept,
                &mut resyncing,
                &mut group,
            )
            .await;
        end_open(self, steps, resyncing, group).await
    }

    /// [`Self::open_channel_flow`]'s steps. `group` is set to the group of each join step ([`open_row`],
    /// [`open_afresh`]) before it is taken, for the resyncing report `resyncing` tracks.
    #[allow(clippy::too_many_arguments)]
    async fn open_channel_steps(
        self: &Arc<Self>,
        community: Option<Gid>,
        channel: Gid,
        text_group: Option<Gid>,
        mut kept: bool,
        resyncing: &mut bool,
        group: &mut Option<Gid>,
    ) -> Result<Gid, SyncError> {
        let mut text_group = text_group.filter(|_| !kept);
        let mut joins = 0u32;
        let mut registrations = 0u32;
        let policy = self.instance.policy_version;
        let expected = |g: Gid| ExpectedGroup {
            group_id: g,
            community_id: community,
            channel_id: channel,
            policy_version: policy,
        };
        if community.is_none() && text_group.is_none() {
            text_group = self.dm_group_of(channel).await?;
        }
        if let Some(g) = text_group {
            self.add_expected(expected(g));
        }
        loop {
            if self.stopped() {
                return Err(SyncError::Stopped);
            }
            let local = self
                .groups()
                .await
                .into_iter()
                .find(|r| r.target_id == channel && r.kind == 0 && r.state != 4);
            if let Some(local) = local {
                let g = local.group_id;
                if local.state == 2 || local.state == 3 {
                    let eg = ExpectedGroup {
                        group_id: g,
                        community_id: local.community_id,
                        channel_id: local.target_id,
                        policy_version: policy,
                    };
                    *group = Some(g);
                    match open_row(self, local.state, eg, &mut joins, resyncing).await? {
                        JoinStep::Joined => return Ok(g),
                        JoinStep::Again => continue,
                    }
                }
                // A row still registering or joining once its lane is free was never finished.
                let this = Arc::clone(self);
                self.lanes
                    .run(&key(&g), async move {
                        if matches!(this.state_of(g).await, Some(0) | Some(1)) {
                            let _ = with_core(&this.core, move |c| c.group_discard(&g)).await;
                        }
                    })
                    .await;
                continue;
            }
            if std::mem::take(&mut kept) {
                text_group = self.listed_after_all(channel).await?;
                if let Some(g) = text_group {
                    self.add_expected(expected(g));
                }
            }
            if let Some(g) = text_group {
                *group = Some(g);
                match open_afresh(self, expected(g), &mut joins, resyncing).await? {
                    JoinStep::Joined => return Ok(g),
                    JoinStep::Again => continue,
                }
            }
            if registrations >= REGISTER_RETRY_MAX {
                return Err(SyncError::RegisterRace);
            }
            registrations += 1;
            let mut g = [0u8; 16];
            getrandom::fill(&mut g)
                .map_err(|_| SyncError::Api(ApiError::local(0, "E_RANDOM", "")))?;
            let this = Arc::clone(self);
            let external = self.instance.external_sender_pub;
            let registered = self
                .lanes
                .run(&key(&g), async move {
                    let body = with_core(&this.core, move |c| {
                        c.group_create(&g, community.as_ref(), &channel, policy, &external)
                    })
                    .await?;
                    let next = match this.api.post_group(body).await {
                        Ok(n) => n,
                        Err(e) => {
                            if this.state_of(g).await == Some(0) {
                                let _ = with_core(&this.core, move |c| c.group_discard(&g)).await;
                            }
                            return Err(SyncError::from(e));
                        }
                    };
                    let owed = this.removals_owed.clone();
                    let (registered, turned) = with_core(&this.core, move |c| {
                        owed.activating(c, |_| vec![g], |c| c.group_registered(&g, next))
                    })
                    .await;
                    for t in turned {
                        this.hold_owed(t);
                    }
                    registered?;
                    this.clone().activate(g).await;
                    Ok::<(), SyncError>(())
                })
                .await;
            match registered {
                Ok(()) => return Ok(g),
                Err(e) if e.api().is_some_and(|a| a.is(409, "E_GROUP_EXISTS")) => {
                    // Someone registered the channel's group first: join theirs.
                    text_group = match community {
                        None => self.dm_group_of(channel).await?,
                        Some(c) => {
                            let raw = self.api.list_channels(&c).await?;
                            let rows = crate::state::channels::decode_channels(
                                crate::state::CommunityId(c),
                                &raw,
                            )?;
                            rows.into_iter()
                                .find(|r| r.id.0 == channel)
                                .ok_or(SyncError::ChannelGone)?
                                .text_group_id
                                .map(|g| g.0)
                        }
                    };
                    if let Some(g) = text_group {
                        self.add_expected(expected(g));
                    }
                }
                Err(e) => return Err(e),
            }
        }
    }

    async fn dm_group_of(&self, channel: Gid) -> Result<Option<Gid>, SyncError> {
        match self.api.get_channel_text_group(&channel).await {
            Ok(g) => Ok(g),
            Err(e) if e.is(404, "E_NOT_FOUND") => Err(SyncError::ChannelGone),
            Err(e) => Err(e.into()),
        }
    }

    // ---- sending (send.ts) ----

    /// send.ts `sendMessage` behind controller.ts `sendWithTrustRetry`: queues a text post (type 0) in the group's
    /// outbox and asks for a drain.
    ///
    /// The core refuses to queue into a group holding a failed leaf. A device that joined before the list naming it was
    /// ingested fails against the cached list (`E_DEVICE_UNLISTED` and the other leaf verdicts) until a refresh ingests
    /// the newer one, so the group's leaves are read again and the post is queued once more; the core alone decides the
    /// second answer, which is the caller's. A changed key (`E_UMK_CHANGED`) is not retried.
    ///
    /// Wire 10: `previews` are the link previews this device made for the post (at most two; empty when previews are
    /// off or none was ready), carried as the request's sixth element; the core holds them to the envelope's limits.
    pub async fn send_text(
        self: &Arc<Self>,
        g: Gid,
        text: String,
        previews: Vec<crate::features::preview::LinkPreview>,
    ) -> Result<Gid, SyncError> {
        if previews.is_empty() {
            return self.send_request(g, 0, None, text).await;
        }
        let previews = previews
            .into_iter()
            .map(|p| {
                Value::Array(vec![
                    Value::Text(p.url),
                    Value::Text(p.title),
                    Value::Text(p.description),
                    p.image.map_or(Value::Null, Value::Bytes),
                ])
            })
            .collect();
        let request = Value::Array(vec![
            Value::Uint(0),
            Value::Null,
            Value::Text(text),
            Value::Array(Vec::new()),
            Value::Null,
            Value::Array(previews),
        ])
        .encode();
        self.send_with_trust_retry(g, zeroize::Zeroizing::new(request))
            .await
    }

    /// send.ts `sendRequest` behind controller.ts `sendWithTrustRetry` (Task 9: edits, deletes and pins go through it too,
    /// as the web's `fold`): queues an envelope of `kind` (0 post, 1 edit, 2 delete, 3 and 4 reaction, 5 pin, 6 unpin)
    /// aimed at `target` (a fold's message) in the group's outbox and asks for a drain. A leaf verdict reads the group's
    /// leaves again and queues once more (see [`Engine::send_text`]); any other refusal is answered at once.
    pub async fn send_request(
        self: &Arc<Self>,
        g: Gid,
        kind: u8,
        target: Option<Gid>,
        body: String,
    ) -> Result<Gid, SyncError> {
        let request = Value::Array(vec![
            Value::Uint(u64::from(kind)),
            target.map_or(Value::Null, |t| Value::Bytes(t.to_vec())),
            Value::Text(body),
            Value::Array(Vec::new()),
            Value::Null,
        ])
        .encode();
        self.send_with_trust_retry(g, zeroize::Zeroizing::new(request))
            .await
    }

    /// controller.ts `sendWithTrustRetry` for an encoded send request (`[type, reply_to, body, [attachments],
    /// thread_id]`, the core's `send_prepare`): every send goes through it (posts, replies, thread replies, posts with
    /// files, folds). A leaf verdict reads the group's leaves again and queues once more, once; the core alone decides
    /// the second answer. A changed key (`E_UMK_CHANGED`) and every other refusal are answered at once. The request is
    /// held zeroized (a post with files carries their keys), its copy for the retry too.
    pub async fn send_with_trust_retry(
        self: &Arc<Self>,
        g: Gid,
        request: zeroize::Zeroizing<Vec<u8>>,
    ) -> Result<Gid, SyncError> {
        self.send_retrying(g, request, false).await
    }

    /// [`Engine::send_with_trust_retry`] for a history opt-in "off" (type 8): the same core call that queues it first
    /// fails every share of `g` still queued on this device ([`fail_queued_shares`]). The leaf-verdict retry withdraws
    /// again, which changes nothing the first pass did. Between the passes the gate is released while the leaves are
    /// read; a share queued then meets the same leaf verdict, and the retry fails it if it is still queued.
    pub(crate) async fn send_opt_out(
        self: &Arc<Self>,
        g: Gid,
        request: zeroize::Zeroizing<Vec<u8>>,
    ) -> Result<Gid, SyncError> {
        self.send_retrying(g, request, true).await
    }

    async fn send_retrying(
        self: &Arc<Self>,
        g: Gid,
        request: zeroize::Zeroizing<Vec<u8>>,
        withdraw_shares: bool,
    ) -> Result<Gid, SyncError> {
        match self
            .send_prepared(g, request.clone(), withdraw_shares)
            .await
        {
            Err(SyncError::Core(e)) if LEAF_VERDICTS.contains(&e.code) => {
                self.trust_retries
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                self.refresh_group_trust(g).await;
                self.send_prepared(g, request, withdraw_shares).await
            }
            other => other,
        }
    }

    /// How many sends were queued again after a leaf verdict (feature `testing`: the tests prove the retry ran).
    #[cfg(feature = "testing")]
    pub fn trust_retries(&self) -> u64 {
        self.trust_retries
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Feature `testing`: every trust pass from now on waits before it reads the pending leaves, until
    /// [`Engine::release_trust_passes`], so a test can have a send meet a leaf whose list this device has not read yet
    /// however fast another group's change would have read it (a pass waiting holds the single flight; the requests
    /// made meanwhile run as one pass after the release). A commit's Add check, the other reader of a peer's list
    /// (`commit_now`: the instance proposes a new device's Add into each assets group), waits too.
    ///
    /// Answers once no reader that started before the hold is still reading: such a pass (or Add check) is past its wait
    /// and reads a peer's list at its own pace, so a list published after the hold could still be read by it, and the
    /// leaf it names would be judged under the hold.
    #[cfg(feature = "testing")]
    pub async fn hold_trust_passes(&self) {
        self.trust_hold.send_modify(|h| h.held = true);
        let mut rx = self.trust_hold.subscribe();
        let _ = rx.wait_for(|h| h.reading == 0).await;
    }

    /// Feature `testing`: lets the trust passes [`Engine::hold_trust_passes`] held (and later ones) go.
    #[cfg(feature = "testing")]
    pub fn release_trust_passes(&self) {
        self.trust_hold.send_modify(|h| h.held = false);
    }

    /// Feature `testing`: waits while the trust passes are held ([`Engine::hold_trust_passes`]), then counts this reader
    /// as reading until the answered guard is dropped. The check and the count are one step, so a hold either sees this
    /// reader or parks it.
    #[cfg(feature = "testing")]
    pub(crate) async fn trust_pass_held(&self) -> TrustReading<'_> {
        let mut rx = self.trust_hold.subscribe();
        loop {
            let mut entered = false;
            self.trust_hold.send_if_modified(|h| {
                entered = !h.held;
                if entered {
                    h.reading += 1;
                }
                entered
            });
            if entered {
                return TrustReading(&self.trust_hold);
            }
            let _ = rx.wait_for(|h| !h.held).await;
        }
    }

    /// How many own rows the instance refused for good, each told to [`SyncHooks::fold_refused`] (feature `testing`).
    #[cfg(feature = "testing")]
    pub fn fold_refusals(&self) -> u64 {
        self.fold_refusals
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Part C wave 4: queues the type-7 history envelope of a built bundle (the core's `history_envelope`) in `g`'s outbox
    /// and asks for a drain, as a send is queued ([`Engine::queue_prepared`]). The sharer uploads every part first: the
    /// drain may send the row at once. No leaf-verdict retry: a share the core refuses is dropped, never queued again.
    ///
    /// `may_send` runs in the same core call, right before the envelope is written, under the prepare gate: it is the
    /// sharer's last opt-in check. A type 8 queued before this step is in what it reads; one queued after it is ordered
    /// after the type 7. `Ok(None)` when it said no: nothing was written.
    pub(crate) async fn queue_history(
        self: &Arc<Self>,
        g: Gid,
        request_id: Gid,
        joiner_device: Gid,
        built: zeroize::Zeroizing<Vec<u8>>,
        may_send: impl FnOnce(&dilla_core::client::ClientCore) -> bool + Send + 'static,
    ) -> Result<Option<Gid>, SyncError> {
        if self.stopped() {
            return Err(SyncError::Stopped);
        }
        let msg = self
            .queue_prepared_if(with_core(&self.core, move |c| {
                if !may_send(c) {
                    return Ok(None);
                }
                c.history_envelope(&g, &request_id, &joiner_device, &built)
                    .map(Some)
            }))
            .await?;
        if msg.is_some() {
            self.hooks.group_changed(g);
            self.request_drain(g);
        }
        Ok(msg)
    }

    /// send.ts `sendRequest`'s queueing: the core's refusal is answered at once and nothing else runs. With
    /// `withdraw_shares`, the queued shares of `g` are failed first, in the same core call ([`fail_queued_shares`]).
    async fn send_prepared(
        self: &Arc<Self>,
        g: Gid,
        request: zeroize::Zeroizing<Vec<u8>>,
        withdraw_shares: bool,
    ) -> Result<Gid, SyncError> {
        if self.stopped() {
            return Err(SyncError::Stopped);
        }
        let now = now_s();
        let msg = self
            .queue_prepared(with_core(&self.core, move |c| {
                if withdraw_shares {
                    fail_queued_shares(c, &g)?;
                }
                c.send_prepare(&g, &request, now)
            }))
            .await?;
        self.hooks.group_changed(g);
        self.request_drain(g);
        Ok(msg)
    }

    /// Runs `prepare` (the core's `send_prepare`, which writes the row into the outbox) and queues the answered message
    /// id in `queued`, as one step under the prepare gate: a drain reads the outbox and `queued` under the same
    /// gate ([`Engine::outbox_in_queue_order`]), so it never sees the new row before its id is queued (it would rank
    /// it ahead of every older queued row). The gate spans local core calls only, never the network.
    async fn queue_prepared(
        &self,
        prepare: impl Future<Output = Result<Vec<u8>, CoreError>>,
    ) -> Result<Gid, SyncError> {
        let msg = self
            .queue_prepared_if(async { prepare.await.map(Some) })
            .await?;
        // `prepare` answers a row whenever it answers `Ok`.
        msg.ok_or(SyncError::Decode(value::DecodeError(
            "prepare answered no row",
        )))
    }

    /// [`Engine::queue_prepared`] for a `prepare` that may write nothing (`Ok(None)`): nothing is queued then.
    async fn queue_prepared_if(
        &self,
        prepare: impl Future<Output = Result<Option<Vec<u8>>, CoreError>>,
    ) -> Result<Option<Gid>, SyncError> {
        let _gate = self.prepare_gate.lock().await;
        let Some(raw) = prepare.await? else {
            return Ok(None);
        };
        let v = value::decode(&raw)?;
        let msg = bin16(&arr(&v, 1)?[0])?;
        self.st().queued.push(msg);
        Ok(Some(msg))
    }

    /// send.ts `drainOne`'s `inQueueOrder` over `read` (the group's outbox), read under the prepare gate (see
    /// [`Engine::queue_prepared`]): rows this engine queued keep their order; older rows keep the core's place ahead of
    /// them.
    async fn outbox_in_queue_order(
        &self,
        read: impl Future<Output = Vec<crate::state::messages::OutboxRow>>,
    ) -> Vec<crate::state::messages::OutboxRow> {
        let _gate = self.prepare_gate.lock().await;
        let mut rows = read.await;
        let st = self.st();
        let rank = |m: &Gid| {
            st.queued
                .iter()
                .position(|q| q == m)
                .map_or(-1, |p| p as i64)
        };
        rows.sort_by_key(|r| rank(&r.msg_id));
        rows
    }

    /// The group whose outbox holds `msg`, and the row (send.ts `owner`).
    async fn outbox_owner(&self, msg: Gid) -> Option<(Gid, crate::state::messages::OutboxRow)> {
        for g in self.groups().await {
            if let Some(row) = self
                .outbox(g.group_id)
                .await
                .into_iter()
                .find(|x| x.msg_id == msg)
            {
                return Some((g.group_id, row));
            }
        }
        None
    }

    /// send.ts `retrySend`: a failed row is queued again (the core refuses any other row), its slow-mode and reframe
    /// memories are cleared and the group's duties are asked for again, as a ready does. A row a leaf verdict failed is
    /// sealed again only after the group's leaves were read again; that refresh is its one, so a second refusal fails it.
    pub async fn retry_send(self: &Arc<Self>, msg: Gid) -> Result<(), SyncError> {
        let owner = self.outbox_owner(msg).await;
        with_core(&self.core, move |c| c.send_retry(&msg)).await?;
        {
            let mut st = self.st();
            st.count425.remove(&msg);
            st.slowed.remove(&msg);
        }
        let Some((g, failed)) = owner else {
            return Ok(());
        };
        let reframe = (g, msg);
        {
            let mut st = self.st();
            st.reframed_once.remove(&reframe);
            st.trust_retried.remove(&reframe);
            st.resync_tried.remove(&g);
            st.quiet.remove(&g);
        }
        self.hooks.group_changed(g);
        if LEAF_VERDICTS.contains(&failed.error.as_str()) {
            // Held (drain waits while the refresh is out), refreshed once, then drained again.
            self.st().trust_retried.insert(reframe, true);
            let this = Arc::clone(self);
            self.spawn_watched(async move {
                this.refresh_group_trust(g).await;
                if let Some(p) = this.st().trust_retried.get_mut(&reframe) {
                    *p = false;
                }
                if !this.stopped() {
                    this.request_drain(g);
                }
            });
            return Ok(());
        }
        self.request_drain(g);
        Ok(())
    }

    /// send.ts `discardSend`: a queued or failed row leaves the outbox. Answers the channel (the group's target) and the
    /// blob ids of the row's attachments, whose references the caller deletes (controller.ts `onDiscarded`); a message
    /// id no outbox holds calls nothing.
    pub async fn discard_send(
        self: &Arc<Self>,
        msg: Gid,
    ) -> Result<Option<(Gid, Vec<[u8; 32]>)>, SyncError> {
        let Some((g, row)) = self.outbox_owner(msg).await else {
            return Ok(None);
        };
        with_core(&self.core, move |c| c.send_discard(&msg)).await?;
        {
            let mut st = self.st();
            st.reframed_once.remove(&(g, msg));
            st.trust_retried.remove(&(g, msg));
            st.slowed.remove(&msg);
            st.queued.retain(|q| *q != msg);
        }
        self.hooks.group_changed(g);
        let target = self.row(g).await.map_or(g, |r| r.target_id);
        Ok(Some((target, row.blobs)))
    }

    /// Sends a frame on the current gateway (typing, Task 9; voice, Task 17). `false`: no connection is ready, nothing was sent.
    pub fn send_gateway_frame(&self, frame: Vec<u8>) -> bool {
        let gateway = self
            .gateway
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        gateway.is_some_and(|g| g.send_now(frame).is_ok())
    }

    /// send.ts `afterLostResponse`.
    async fn after_lost_response(self: &Arc<Self>, g: Gid, msg: Gid) {
        self.clone().catch_up_now(g, Source::CatchUp).await;
        let row = self.outbox(g).await.into_iter().find(|x| x.msg_id == msg);
        if row.as_ref().is_none_or(|r| r.state != 1) {
            self.hooks.group_changed(g);
            self.request_drain(g);
            return;
        }
        if !self.st().echo_wait.contains_key(&g) {
            self.arm_echo_wait(g, msg);
        }
    }

    /// send.ts `armEchoWait`: waits, catches up once more, and requeues the row only when that catch-up reached the
    /// server and did not see the upload; a catch-up that did not reach it proves nothing, so the wait starts again
    /// (a resend after it would store a second copy).
    fn arm_echo_wait(self: &Arc<Self>, g: Gid, msg: Gid) {
        let handle = self.arm(ECHO_WAIT, move |this| async move {
            let t = Arc::clone(&this);
            this.lane_spawn(&key(&g), async move {
                let reached = t.clone().catch_up_now(g, Source::CatchUp).await;
                let fresh = t.outbox(g).await.into_iter().find(|x| x.msg_id == msg);
                if fresh.as_ref().is_some_and(|r| r.state == 1) && !reached {
                    t.st().echo_wait.remove(&g);
                    if !t.stopped() && t.state_of(g).await == Some(2) {
                        t.arm_echo_wait(g, msg);
                    }
                    return;
                }
                if fresh.is_some_and(|r| r.state == 1) {
                    let _ = with_core(&t.core, move |c| c.send_requeue(&msg)).await;
                    t.hooks.group_changed(g);
                }
                t.st().echo_wait.remove(&g);
                t.request_drain(g);
            });
        });
        self.st().echo_wait.insert(g, (msg, handle));
    }

    /// send.ts `drainOne`: one outbox row of the group, the oldest queued (in the order this engine queued them).
    async fn drain_one(self: Arc<Self>, g: Gid) {
        // What is written to a server while the lists only name things waits here ([`Engine::lists_read`]).
        self.let_direct(g).await;
        let route = format!("/v1/groups/{}/message", hex(&g));
        if self.stopped()
            || self.api.socket().permits("POST", &route).is_err()
            || self.st().heal_blocked.contains(&g)
            || self.st().echo_wait.contains_key(&g)
        {
            return;
        }
        if self.state_of(g).await != Some(2) {
            return;
        }
        let rows = self.outbox_in_queue_order(self.outbox(g)).await;
        if let Some(in_flight) = rows.iter().find(|x| x.state == 1) {
            let msg = in_flight.msg_id;
            self.after_lost_response(g, msg).await;
            return;
        }
        let row = {
            let st = self.st();
            if st.slow_wait.contains_key(&g) {
                // foldBesideWait: only a fold (types 1..6) not itself slowed and not aimed at a queued post.
                let mut pick = None;
                for x in rows.iter().filter(|x| x.state == 0 && x.kind != 0) {
                    if st.slowed.contains(&x.msg_id) {
                        break;
                    }
                    let targets_queued = x.reply_to.is_some_and(|t| {
                        rows.iter()
                            .any(|y| y.kind == 0 && y.state == 0 && y.msg_id == t)
                    });
                    if !targets_queued {
                        pick = Some(x.clone());
                        break;
                    }
                }
                pick
            } else {
                rows.iter().find(|x| x.state == 0).cloned()
            }
        };
        let Some(row) = row else { return };
        let msg = row.msg_id;
        let reframe = (g, msg);
        if self.st().trust_retried.get(&reframe) == Some(&true) {
            return;
        }
        // The gate is not held here: a held drain never blocks a send being queued.
        #[cfg(feature = "testing")]
        {
            let device = self.st().ready.as_ref().map(|r| r.device_id);
            if let Some(device) = device {
                crate::client::read_faults::drain(device, g).await;
            }
        }
        let sealed = with_core(&self.core, move |c| c.send_encrypt(&msg)).await;
        let body = match sealed {
            Ok(raw) => match value::decode(&raw).ok().and_then(|v| {
                v.as_array()
                    .filter(|a| a.len() == 2)
                    .and_then(|a| a[1].as_bytes().map(<[u8]>::to_vec))
            }) {
                Some(body) => body,
                None => return,
            },
            Err(e) if e.code == "E_CORE_STATE" => {
                let group = self.row(g).await;
                if group.as_ref().is_some_and(|r| r.pending_commit) {
                    return;
                }
                if group.is_some_and(|r| r.proposals_pending > 0) {
                    if self.st().quiet.contains(&g) {
                        return;
                    }
                    if !self.clone().commit_now(g, Attempts::default()).await {
                        self.st().quiet.insert(g);
                    }
                    self.request_drain(g);
                }
                return;
            }
            Err(e)
                if LEAF_VERDICTS.contains(&e.code)
                    && !self.st().trust_retried.contains_key(&reframe) =>
            {
                // The leaf may be listed in a newer list than the cached one: refresh the group's trust once.
                self.st().trust_retried.insert(reframe, true);
                let this = Arc::clone(&self);
                self.spawn_watched(async move {
                    this.refresh_group_trust(g).await;
                    if let Some(p) = this.st().trust_retried.get_mut(&reframe) {
                        *p = false;
                    }
                    if !this.stopped() {
                        this.request_drain(g);
                    }
                });
                return;
            }
            Err(e) => {
                let code = e.code;
                let _ = with_core(&self.core, move |c| c.send_fail(&msg, code)).await;
                {
                    let mut st = self.st();
                    st.reframed_once.remove(&reframe);
                    st.slowed.remove(&msg);
                    st.trust_retried.remove(&reframe);
                }
                self.hooks.group_changed(g);
                self.request_drain(g);
                return;
            }
        };
        match self.api.post_message(&g, body, &msg).await {
            Ok(answer) => {
                if self.stopped() {
                    return;
                }
                // The seq the instance gave the row (engine.ts `onPosted`'s `confirmedSeq`).
                let confirmed_seq = value::decode(&answer)
                    .ok()
                    .and_then(|v| v.as_array().and_then(|a| a.first()?.as_uint()));
                if with_core(&self.core, move |c| c.send_confirm(&msg, &answer))
                    .await
                    .is_err()
                {
                    if !self
                        .outbox(g)
                        .await
                        .iter()
                        .any(|x| x.msg_id == msg && x.state != 2)
                    {
                        self.st().reframed_once.remove(&reframe);
                    }
                    self.hooks.group_changed(g);
                    self.st().count425.remove(&msg);
                    self.request_catch_up(g);
                    self.request_drain(g);
                    return;
                }
                {
                    let mut st = self.st();
                    st.reframed_once.remove(&reframe);
                    st.trust_retried.remove(&reframe);
                    st.count425.remove(&msg);
                    st.queued.retain(|q| *q != msg);
                    st.slowed.remove(&msg);
                }
                if let Some(seq) = confirmed_seq {
                    self.hooks.posted(g, row.kind, row.reply_to, &row.body, seq);
                }
                self.hooks.group_changed(g);
                self.request_drain(g);
            }
            Err(e) => {
                if self.stopped() {
                    return;
                }
                self.on_post_refused(g, &row, e).await;
            }
        }
    }

    /// send.ts `drainOne`'s refusal half.
    async fn on_post_refused(
        self: Arc<Self>,
        g: Gid,
        row: &crate::state::messages::OutboxRow,
        e: ApiError,
    ) {
        let msg = row.msg_id;
        let reframe = (g, msg);
        let requeue = |this: &Arc<Self>| {
            let core = this.core.clone();
            async move {
                let _ = with_core(&core, move |c| c.send_requeue(&msg)).await;
            }
        };
        let fail = |this: &Arc<Self>, code: String| {
            let core = this.core.clone();
            {
                let mut st = this.st();
                st.reframed_once.remove(&reframe);
                st.slowed.remove(&msg);
            }
            async move {
                let _ = with_core(&core, move |c| c.send_fail(&msg, &code)).await;
            }
        };
        let epoch_refused = e.is(422, "E_COMMIT_INVALID")
            && e.extra.first().and_then(Value::as_text) == Some("epoch");
        if epoch_refused && !self.st().reframed_once.contains(&reframe) {
            // Refused before it was stored: re-frame the same row at the current epoch, once.
            let reached = self.clone().catch_up_now(g, Source::CatchUp).await;
            let current = self.outbox(g).await.into_iter().find(|x| x.msg_id == msg);
            if !reached
                || current.as_ref().is_none_or(|r| r.state != 1)
                || self.state_of(g).await != Some(2)
            {
                if current.is_some_and(|r| r.state == 1) {
                    fail(&self, e.code.clone()).await;
                }
                self.hooks.group_changed(g);
                self.request_drain(g);
                return;
            }
            requeue(&self).await;
            self.st().reframed_once.insert(reframe);
            self.hooks.group_changed(g);
            self.request_drain(g);
            return;
        }
        match e.status {
            // A history envelope (type 7) is never held for slow mode: a 429 is its sharer's daily volume, and the share
            // fails; the request waits for its next signal or ready pass (Part C wave 4).
            429 if row.kind == 7 => {
                fail(&self, e.code.clone()).await;
                self.hooks.group_changed(g);
                self.request_drain(g);
            }
            429 => {
                // Slow mode: the row goes back, the group posts nothing until the later deadline, folds beside it go on.
                requeue(&self).await;
                self.hooks.group_changed(g);
                let wait = Duration::from_millis(e.retry_after_ms.unwrap_or(1000));
                let until = Instant::now() + wait;
                let later = {
                    let mut st = self.st();
                    st.slowed.insert(msg);
                    st.slow_wait.get(&g).is_none_or(|(_, old)| until > *old)
                };
                if later {
                    let handle = self.arm(wait, move |this| async move {
                        this.st().slow_wait.remove(&g);
                        this.request_drain(g);
                    });
                    if let Some((old, _)) = self.st().slow_wait.insert(g, (handle, until)) {
                        old.abort();
                    }
                }
                self.request_drain(g);
            }
            425 => {
                requeue(&self).await;
                self.hooks.group_changed(g);
                let n = {
                    let mut st = self.st();
                    let n = st.count425.entry(msg).or_default();
                    *n += 1;
                    *n
                };
                if n >= COMMIT_RETRY_MAX {
                    fail(&self, "E_COMMIT_REQUIRED".into()).await;
                    self.hooks.group_changed(g);
                    self.request_drain(g);
                } else {
                    let handle = self.arm(MEMBERSHIP_WAIT, move |this| async move {
                        this.st().epoch_wait.remove(&g);
                        this.request_commit(g, Attempts::default());
                        this.request_drain(g);
                    });
                    if let Some(old) = self.st().epoch_wait.insert(g, handle) {
                        old.abort();
                    }
                }
            }
            403 if e.code == "E_LEAF_NOT_CURRENT" => {
                requeue(&self).await;
                self.hooks.group_changed(g);
                if !self.st().resync_spent(&g) {
                    self.clone().resync_group(g, false).await;
                }
            }
            401 => {
                requeue(&self).await;
                self.hooks.group_changed(g);
            }
            // 502 and 504 come from a proxy and say nothing about whether the instance stored it.
            0 | 500 | 502 | 504 => self.after_lost_response(g, msg).await,
            _ => {
                fail(&self, e.code.clone()).await;
                self.hooks.group_changed(g);
                self.fold_refusals
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                self.hooks
                    .fold_refused(g, msg, row.kind, row.reply_to, &e.code);
                self.request_drain(g);
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn ready_job_done_for_test(&self) -> u64 {
        self.st().ready_job_done
    }

    // ---- trust ----

    /// From the next ready on, the trust passes nobody waits for wait for the page a person looks at
    /// ([`trust::PageWait`]). For a client, before it connects; an engine without a screen does not wait.
    pub(crate) fn expect_page(&self) {
        self.page.expect();
    }

    /// The channel a person looks at, or none: a ready's work begins with its group ([`Engine::next_to_heal`]).
    pub(crate) fn looks_at(&self, channel: Option<[u8; 16]>) {
        *self.looked_at() = channel;
    }

    /// The channel [`Engine::looks_at`] named last.
    pub(crate) fn open_channel_now(&self) -> Option<[u8; 16]> {
        *self.looked_at()
    }

    fn looked_at(&self) -> std::sync::MutexGuard<'_, Option<[u8; 16]>> {
        self.looked_at
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The page a person looks at is shown as it is since the `readies`th ready ([`Engine::expect_page`]).
    pub(crate) fn page_shown(&self, readies: u64) {
        self.page.shown(readies);
    }

    /// The controller's `refreshTrust`: reads the signed device lists of the leaves the core cannot judge yet, and
    /// releases the rows they held. After a ready it waits for the page first ([`Engine::expect_page`]): who needs the
    /// judgement of one group at once asks for that ([`Engine::refresh_group_trust`]).
    pub async fn refresh_trust(&self) {
        self.page.over().await;
        self.refresh_trust_for(trust::Scope::All, None).await;
    }

    /// Whether a row at one of `seqs` of `g` (the newest of them) waits for a read of its sender's list: this device has
    /// none yet (`E_DEVICE_LIST_STALE`), or the one it holds does not name the sending device (`E_DEVICE_UNLISTED`, a
    /// device added since), and the core releases either once a list read names it. Asked only while the passes stay
    /// back for the page ([`trust::PageWait::holds`]): else the pass that reads the list runs at once anyway. The core
    /// looks at the rows' status and reason only (`rows_wait_for_list`), never their bodies: an apply that brings no
    /// held row costs one small look, so the engine's other work (the passes, the page) keeps its pace.
    async fn held_for_list(&self, g: Gid, seqs: &[u64]) -> bool {
        if seqs.is_empty() || !self.page.holds() {
            return false;
        }
        let seqs = seqs.to_vec();
        matches!(
            with_core(&self.core, move |c| c.rows_wait_for_list(&g, &seqs)).await,
            Ok(true)
        )
    }

    /// The pass of `scope` at once, for the feed of `reading` when that is what asks. Any other feed that waited for a
    /// list this answered is read again at once.
    async fn refresh_trust_for(&self, scope: trust::Scope, reading: Option<(removals::Feed, Gid)>) {
        use removals::Feed;
        let due = trust::refresh(self, scope, now_s()).await;
        self.arm_trust_retry(due);
        let (feeds, taken) = {
            let mut trust = self.trust.lock().await;
            (trust.take_answered_feeds(), trust.take_ingested())
        };
        if let Some(this) = self.me.upgrade() {
            let of = |feed| reading.filter(|(f, _)| *f == feed).map(|(_, g)| g);
            this.lists_taken(&taken);
            this.file_lists_answered(&feeds, of(Feed::Files));
            for g in feeds.into_iter().filter(|g| Some(*g) != of(Feed::Messages)) {
                this.request_removal_read(g);
            }
        }
    }

    /// A leaf whose read or ingest failed is tried again once its backoff is due (`trust::TrustMemory::failed`): one
    /// timer, for the earliest such leaf, runs another pass then; that pass arms the next. Nothing is armed once every
    /// leaf read succeeded, or after [`Engine::stop`] (which cancels the timer).
    ///
    /// The compare (the earliest due time is kept), the stop check and the registration happen under one lock of `st`:
    /// [`Engine::stop`] sets `stopped` before it takes that lock to drain, so either this sees `stopped` and arms
    /// nothing, or `stop` drains (aborts) the timer registered here.
    fn arm_trust_retry(&self, due: Option<Instant>) {
        let Some(due) = due else {
            return;
        };
        let Some(this) = self.me.upgrade() else {
            return;
        };
        let mut st = self.st();
        if self.stopped() {
            return;
        }
        if let Some((at, t)) = &st.trust_retry
            && !t.is_finished()
            && *at <= due
        {
            return;
        }
        let after = due.saturating_duration_since(Instant::now());
        let handle = tokio::spawn(this.watched({
            let e = Arc::clone(&this);
            async move {
                tokio::time::sleep(after).await;
                if e.stopped() {
                    return;
                }
                // This timer has fired: the pass below arms the next one.
                {
                    let mut st = e.st();
                    if st.trust_retry.as_ref().is_some_and(|(at, _)| *at == due) {
                        st.trust_retry = None;
                    }
                }
                e.refresh_trust().await;
            }
        }))
        .abort_handle();
        if let Some((_, t)) = st.trust_retry.replace((due, handle)) {
            t.abort();
        }
    }

    /// Tests: when the armed trust retry runs, if one is armed.
    #[cfg(test)]
    pub(crate) fn trust_retry_due(&self) -> Option<Instant> {
        self.st()
            .trust_retry
            .as_ref()
            .filter(|(_, t)| !t.is_finished())
            .map(|(at, _)| *at)
    }

    /// Tests: [`Engine::arm_trust_retry`].
    #[cfg(test)]
    pub(crate) fn arm_trust_retry_for_test(&self, due: Instant) {
        self.arm_trust_retry(Some(due));
    }

    /// The pass of one group. It runs to its end also if its caller stops waiting (a call has a time limit): the rows it
    /// released are reported, and the reads that failed are tried again.
    async fn refresh_group_scope(&self, scope: trust::Scope) {
        let Some(this) = self.me.upgrade() else {
            return;
        };
        let engine = Arc::clone(&this);
        let pass = this.watched(async move { engine.refresh_trust_for(scope, None).await });
        let _ = tokio::spawn(pass).await;
    }

    /// [`Engine::refresh_trust`] of `g` at once, for a join of it that a leaf without a list holds up: a read of the
    /// group's leaves that failed before is tried again now, unless the instance asked to wait.
    pub(crate) async fn refresh_joining_trust(&self, g: Gid) {
        let scope = trust::Scope::Group {
            id: g,
            again: trust::Again::Failed,
        };
        self.refresh_group_scope(scope).await;
    }

    /// The pass of `g` at once, not after the page, for a new message in it held for its sender's list
    /// ([`Engine::held_for_list`]). One at a time per group: a message that comes while it runs asks for one pass more
    /// (its row may be stored after the pass read the list), and a storm of them for no more than that. The leaves'
    /// backoff stands ([`trust::Again::Due`]): a list that cannot be read now is not asked for with every message.
    async fn refresh_held_trust(&self, g: Gid) {
        {
            let mut st = self.st();
            if let Some(again) = st.held_passes.get_mut(&g) {
                *again = true;
                return;
            }
            st.held_passes.insert(g, false);
        }
        let scope = trust::Scope::Group {
            id: g,
            again: trust::Again::Due,
        };
        loop {
            #[cfg(test)]
            {
                self.st().held_passes_run += 1;
            }
            self.refresh_group_scope(scope).await;
            let mut st = self.st();
            if st.held_passes.get(&g) == Some(&true) {
                st.held_passes.insert(g, false);
            } else {
                st.held_passes.remove(&g);
                return;
            }
        }
    }

    /// Feature `testing`: whether the passes nobody waits for stay back for the page now ([`trust::PageWait::holds`]).
    #[cfg(feature = "testing")]
    pub fn passes_stay_back(&self) -> bool {
        self.page.holds()
    }

    /// The pass of everything at once, for an import of `g`'s history by `senders` whose lists this device does not hold.
    /// Not only `g`'s leaves: who wrote there may have left the group since, and is known by a leaf in another one. Reads
    /// of their lists that failed before are tried again now, unless the instance asked to wait.
    pub(crate) async fn refresh_senders_trust(
        &self,
        g: Gid,
        senders: &std::collections::BTreeSet<[u8; 16]>,
    ) {
        {
            let mut trust = self.trust.lock().await;
            trust.forget_group(&g);
            trust.ask_again_for_users(senders);
        }
        self.refresh_trust_for(trust::Scope::All, None).await;
    }

    /// [`Self::refresh_group_trust`] once per epoch and `within` ([`LeafRefreshes`]): a leaf that stays pending is not
    /// read again and again. A caller that comes while such a read runs waits for it rather than getting nothing: its
    /// send is built again on the leaves that read found. The read is a task of its own, so a caller that stops waiting
    /// cuts nothing. Answers whether the group's leaves were read at this epoch, every list they asked for with it (by
    /// this call, by the read it waited for, or by the one less than `within` ago): a read that failed is shared as one
    /// that failed, so nobody decides on what a cached list says as if the list had been read again.
    pub async fn refresh_group_trust_once(&self, g: Gid, within: Duration) -> bool {
        let epoch = self.row(g).await.map(|r| r.epoch);
        let ask = guard(&self.leaf_refreshes).ask(g, epoch, Instant::now(), within);
        let mut done = match ask {
            RefreshAsk::Fresh(read) => return read,
            RefreshAsk::Wait(done) => done,
            RefreshAsk::Start(tx) => {
                let done = tx.subscribe();
                let Some(this) = self.me.upgrade() else {
                    return false;
                };
                this.clone().spawn_watched(async move {
                    let read = this.refresh_group_trust(g).await;
                    tx.send_replace(Some(read));
                });
                done
            }
        };
        let ended = done.wait_for(Option::is_some).await;
        ended.is_ok_and(|read| *read == Some(true))
    }

    /// controller.ts `refreshGroupTrust`: forgets which leaves of `g` were already fetched and reads them again, at once
    /// and only them, for somebody who waits (a send, a call). A pass already running steps aside after the person it is
    /// at, and what it did for `g` does not count: this never returns before the group's leaves were read after the
    /// call. Answers whether every list they asked for was read ([`trust::TrustMemory::group_read`]).
    pub async fn refresh_group_trust(&self, g: Gid) -> bool {
        let scope = trust::Scope::Group {
            id: g,
            again: trust::Again::Every,
        };
        self.refresh_group_scope(scope).await;
        self.trust.lock().await.group_read(&g)
    }
}

/// The send catch-ups not started yet ([`Engine::catch_up_detached`]): the last id given, and per group the queued
/// one's id and its answer to come.
type SendCatchUps = (
    u64,
    HashMap<Gid, (u64, tokio::sync::watch::Receiver<Option<bool>>)>,
);

/// `m`, poisoned or not.
fn guard<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// How a read of a group's leaves ended: `None` while it runs, then whether every list was read.
type LeafRead = tokio::sync::watch::Receiver<Option<bool>>;

/// When each group's leaves were last read again, at which epoch, and how that read ended, if it has
/// ([`Engine::refresh_group_trust_once`]).
#[derive(Default)]
pub(crate) struct LeafRefreshes(HashMap<Gid, (Option<u64>, Instant, LeafRead)>);

/// What [`LeafRefreshes::ask`] answers.
pub(crate) enum RefreshAsk {
    /// Read them: send how the read went on it when it has ended.
    Start(tokio::sync::watch::Sender<Option<bool>>),
    /// A read of this epoch runs: wait for it to end.
    Wait(LeafRead),
    /// They were read at this epoch less than `within` ago: whether every list was.
    Fresh(bool),
}

impl LeafRefreshes {
    /// Whether `g`'s leaves are to be read again at `epoch` now, or a read of them runs, or was done at the same epoch less
    /// than `within` ago. A new epoch (somebody joined or left) and a read whose task went without ending start a read.
    /// Entries older than `within` whose read ended go.
    pub(crate) fn ask(
        &mut self,
        g: Gid,
        epoch: Option<u64>,
        now: Instant,
        within: Duration,
    ) -> RefreshAsk {
        self.0.retain(|_, (_, at, done)| {
            now.saturating_duration_since(*at) < within || done.borrow().is_none()
        });
        if let Some((e, _, done)) = self.0.get(&g)
            && *e == epoch
        {
            if let Some(read) = *done.borrow() {
                return RefreshAsk::Fresh(read);
            }
            // Still running, unless its sender went without ending it.
            if done.has_changed().is_ok() {
                return RefreshAsk::Wait(done.clone());
            }
        }
        let (tx, rx) = tokio::sync::watch::channel(None);
        self.0.insert(g, (epoch, now, rx));
        RefreshAsk::Start(tx)
    }
}

/// How a catch-up ([`Engine::catch_up_ended`]) ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CatchUpEnd {
    /// The group was read to the instance's end and is still active.
    Read,
    /// The instance refused a read of the active group 404 `E_NOT_FOUND`: this device holds no leaf of it (a Remove of
    /// its leaf was committed, which the instance no longer sends this device).
    NotMember,
    /// Any other end: a failed read or apply, a group no longer active, a stopped engine.
    Failed,
}

/// engine.ts `applyHook`'s `source`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Frame,
    CatchUp,
    Commit,
}

/// The steps of an external join and of an opened channel's join of its named group, as the engine takes them: its
/// instance routes, its core and its lanes. A seam so the retry loop ([`join_named`], [`external_join_via`]) is tested
/// against a scripted port (sync/tests.rs).
#[async_trait::async_trait]
pub(crate) trait JoinPort: Send + Sync + 'static {
    /// The engine stopped: nothing more is posted.
    fn join_stopped(&self) -> bool;
    /// Whether this device may join `eg` now: not on the word of a kept list ([`SocketRequests::keep_to_names`]). One it
    /// holds, it knows by itself.
    async fn may_join(&self, eg: &ExpectedGroup) -> bool;
    /// `GET /v1/groups/{id}/info`: `[epoch, group_info, tree_hash, next_seq]`.
    async fn read_group_info(&self, g: Gid) -> Result<Vec<u8>, ApiError>;
    /// `GET /v1/groups/{id}/tree`.
    async fn read_group_tree(&self, g: Gid) -> Result<Vec<u8>, ApiError>;
    /// The core's `group_join_external`: stages an external commit on that GroupInfo and tree (state 1), and answers
    /// the resync body.
    async fn stage_external(
        &self,
        eg: ExpectedGroup,
        info: Vec<u8>,
        tree: Vec<u8>,
    ) -> Result<Vec<u8>, CoreError>;
    /// `POST /v1/groups/{id}/resync`: `(seq, epoch)`.
    async fn post_external(&self, g: Gid, body: Vec<u8>) -> Result<(u64, u64), ApiError>;
    /// The core's `group_discard` of a staged (state 1) group; anything else is left as it is.
    async fn discard_staged(&self, g: Gid);
    /// The core's `group_joined` at the accepted seq, then the group's activation.
    async fn joined(&self, g: Gid, seq: u64) -> Result<(), SyncError>;
    /// True when the group is active (state 2).
    async fn is_active(&self, g: Gid) -> bool;
    /// Applies the Welcomes waiting for this device.
    async fn read_welcomes(&self);
    /// Runs `job` on the group's lane.
    async fn on_lane<T, F>(&self, g: Gid, job: F) -> T
    where
        T: Send,
        F: Future<Output = T> + Send;
    /// A needs-resync (state 3) row's rejoin starts ([`open_resync`]): published as resyncing.
    fn resync_started(&self, g: Gid);
    /// That rejoin ended: in the group again (`None`), or refused for good (`Some`, the refusal).
    async fn resync_ended(&self, g: Gid, refusal: Option<&SyncError>);
    /// That rejoin's open ended outside it ([`end_open`]: stopped, or ended by another arm of the open): the
    /// resyncing report is withdrawn, neither member nor refused.
    async fn resync_withdrawn(&self, g: Gid);
}

#[async_trait::async_trait]
impl JoinPort for Arc<Engine> {
    fn join_stopped(&self) -> bool {
        self.stopped()
    }

    async fn may_join(&self, eg: &ExpectedGroup) -> bool {
        eg.community_id.is_none()
            || !self.api.socket().only_names()
            || matches!(self.state_of(eg.group_id).await, Some(2 | 3))
    }

    async fn read_group_info(&self, g: Gid) -> Result<Vec<u8>, ApiError> {
        self.api.get_group_info(&g).await
    }

    async fn read_group_tree(&self, g: Gid) -> Result<Vec<u8>, ApiError> {
        self.api.get_group_tree(&g).await
    }

    async fn stage_external(
        &self,
        eg: ExpectedGroup,
        info: Vec<u8>,
        tree: Vec<u8>,
    ) -> Result<Vec<u8>, CoreError> {
        #[cfg(feature = "testing")]
        {
            let device = self.st().ready.as_ref().map(|r| r.device_id);
            if device.is_some_and(|d| crate::client::read_faults::join_refused(d, eg.group_id)) {
                return Err(CoreError {
                    code: "E_CORE_MLS",
                    detail: String::new(),
                });
            }
        }
        // Wire 8: an assets group's external join stages a kind-4 commit (its target is its community).
        if eg.community_id == Some(eg.channel_id)
            && self.assets_community_of(eg.group_id).await.is_some()
        {
            return with_core(&self.core, move |c| {
                c.group_join_assets_external(
                    &eg.group_id,
                    &eg.channel_id,
                    eg.policy_version,
                    &info,
                    &tree,
                )
            })
            .await;
        }
        // A gone row's join stages it joining (state 1) over its stored history, and stays so through the join's round
        // trip: it is marked in this core call ([`RemovalsOwed`]) and held by the publisher's retry.
        let owed = self.removals_owed.clone();
        let g = eg.group_id;
        let (staged, turned) = with_core(&self.core, move |c| {
            owed.activating(
                c,
                |_| vec![g],
                |c| {
                    c.group_join_external(
                        &eg.group_id,
                        eg.community_id.as_ref(),
                        &eg.channel_id,
                        eg.policy_version,
                        &info,
                        &tree,
                    )
                },
            )
        })
        .await;
        for t in turned {
            self.hold_owed(t);
        }
        staged
    }

    async fn post_external(&self, g: Gid, body: Vec<u8>) -> Result<(u64, u64), ApiError> {
        self.api.post_resync(&g, body).await
    }

    async fn discard_staged(&self, g: Gid) {
        if self.state_of(g).await == Some(1) {
            let _ = with_core(&self.core, move |c| c.group_discard(&g)).await;
        }
    }

    async fn joined(&self, g: Gid, seq: u64) -> Result<(), SyncError> {
        // Marked in the same core call as the join ([`RemovalsOwed`]): activate's hold is a message, and a refresh
        // before the publisher takes it would find the group active with its stored history readable.
        let owed = self.removals_owed.clone();
        let (joined, turned) = with_core(&self.core, move |c| {
            owed.activating(c, |_| vec![g], |c| c.group_joined(&g, seq))
        })
        .await;
        for t in turned {
            self.hold_owed(t);
        }
        joined?;
        *self.st().recovery_generation.entry(g).or_default() += 1;
        self.clone().activate(g).await;
        Ok(())
    }

    async fn is_active(&self, g: Gid) -> bool {
        self.state_of(g).await == Some(2)
    }

    async fn read_welcomes(&self) {
        self.poll_welcomes().await;
    }

    async fn on_lane<T, F>(&self, g: Gid, job: F) -> T
    where
        T: Send,
        F: Future<Output = T> + Send,
    {
        self.lanes.run(&key(&g), job).await
    }

    fn resync_started(&self, g: Gid) {
        self.resync_begins(g);
        self.report_membership(g, Membership::Resyncing);
    }

    async fn resync_ended(&self, g: Gid, refusal: Option<&SyncError>) {
        match refusal {
            None => self.report_membership(g, Membership::Member),
            Some(e) => self.resync_refused(g, e, None).await,
        }
    }

    /// Published as member: that drops the open's resyncing flag, so the channel reads its row again (needs resync, or
    /// none, for the next ready's join to take up) instead of showing resyncing with no open working on it.
    async fn resync_withdrawn(&self, g: Gid) {
        self.report_membership(g, Membership::Member);
    }
}

/// The outcome rows of one Welcomes page from the text call and the assets call, by Welcome: a row either call kept as
/// unexpected (outcome 3) gives way to the other call's row for the same Welcome. The two calls expect disjoint groups,
/// so at most one of them judges a Welcome otherwise.
fn merge_outcomes(text: Vec<Value>, assets: Vec<Value>) -> Vec<Value> {
    let judged = |o: &Value| -> Option<(u64, u64)> {
        let a = arr(o, 4).ok()?;
        Some((uint(&a[0]).ok()?, uint(&a[2]).ok()?))
    };
    let mut out = text;
    for o in assets {
        let Some((id, outcome)) = judged(&o) else {
            continue;
        };
        if outcome == 3 {
            continue;
        }
        match out
            .iter()
            .position(|t| judged(t).is_some_and(|(i, _)| i == id))
        {
            Some(at) => out[at] = o,
            None => out.push(o),
        }
    }
    out
}

/// channel.ts `externalJoin` over `port`: GroupInfo and tree, `group_join_external`, `POST resync`, `group_joined`,
/// activate.
///
/// `staged` is set to the epoch of the GroupInfo each try stages its commit on, so a caller handed a refusal can tell
/// whether the group has moved past the epoch the refused commit was built for ([`join_named`]'s retries). A refused
/// commit is never kept: it is discarded here, and a new try stages a fresh one on a fresh GroupInfo and tree.
async fn external_join_via<P: JoinPort>(
    port: &P,
    eg: ExpectedGroup,
    joins: &mut u32,
    staged: &mut Option<u64>,
) -> Result<(), SyncError> {
    let g = eg.group_id;
    // Every external join of the engine comes through here.
    if !port.may_join(&eg).await {
        return Err(lists_not_read().into());
    }
    loop {
        if port.join_stopped() {
            return Err(SyncError::Stopped);
        }
        let info = port.read_group_info(g).await?;
        let tree = port.read_group_tree(g).await?;
        *staged = group_info_epoch(&info);
        let body = match port.stage_external(eg, info, tree).await {
            Ok(body) => body,
            Err(e) if e.code == "E_CORE_INPUT" => {
                *joins += 1;
                if *joins < COMMIT_RETRY_MAX {
                    continue;
                }
                return Err(e.into());
            }
            Err(e) => return Err(e.into()),
        };
        *joins += 1;
        let answer = match port.post_external(g, body).await {
            Ok(a) => a,
            Err(e) => {
                port.discard_staged(g).await;
                return Err(e.into());
            }
        };
        port.joined(g, answer.0).await?;
        return Ok(());
    }
}

/// One step of an opened channel's join of the group the instance names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum JoinStep {
    /// The device holds the group, active (by a Welcome or its own external join).
    Joined,
    /// A refusal the open retries ([`join_retry`]): go round the open's loop again.
    Again,
}

/// channel.ts `openChannelFlow`'s join of a named group, one step: Welcomes first (the commit that ended a freeze or
/// moved the epoch may have added this device), then an external join on the group's lane, then the retry policy of its
/// refusal: a step that answers [`JoinStep::Again`] has waited what the refusal asks, and the next step stages a fresh
/// commit on the group as it is then (the refused one was discarded by [`external_join_via`], never reposted). A
/// refusal not retried, or one past the budget of `joins` tries, is the answer.
async fn join_named<P: JoinPort>(
    port: &P,
    eg: ExpectedGroup,
    joins: &mut u32,
) -> Result<JoinStep, SyncError> {
    let g = eg.group_id;
    port.read_welcomes().await;
    if port.is_active(g).await {
        return Ok(JoinStep::Joined);
    }
    let mut budget = *joins;
    let mut staged = None;
    let result = port
        .on_lane(g, async {
            if port.is_active(g).await {
                return Ok(());
            }
            external_join_via(port, eg, &mut budget, &mut staged).await
        })
        .await;
    *joins = budget;
    let e = match result {
        Ok(()) => return Ok(JoinStep::Joined),
        Err(e) => e,
    };
    let epoch = || async {
        port.read_group_info(g)
            .await
            .ok()
            .and_then(|b| group_info_epoch(&b))
    };
    match join_retry(&e, *joins) {
        JoinRetry::Fail => Err(e),
        JoinRetry::Now => Ok(JoinStep::Again),
        JoinRetry::Unfrozen(bound) => {
            log::info!(
                "sync: open: the channel's group is frozen ({} {}); waiting up to {} ms for a member's commit (try {} \
                 of {COMMIT_RETRY_MAX})",
                e.api().map_or(0, |a| a.status),
                e.code(),
                bound.as_millis(),
                *joins
            );
            #[cfg(feature = "testing")]
            probes::frozen_wait(g);
            wait_unfrozen(epoch, staged, bound, || port.join_stopped()).await;
            Ok(JoinStep::Again)
        }
        JoinRetry::IfMoved => {
            if !epoch_moved(staged, epoch().await) {
                return Err(e);
            }
            log::info!(
                "sync: open: the external join was refused at a stale epoch (422 E_COMMIT_INVALID epoch); staging \
                 again (try {} of {COMMIT_RETRY_MAX})",
                *joins
            );
            Ok(JoinStep::Again)
        }
    }
}

/// An opened channel's needs-resync (state 3) row, one step: [`join_named`]'s, so the rejoin of a member re-added to
/// the group is read from the re-add's Welcome when one waits, and a refused external join is retried by
/// [`join_retry`]'s policy within the open's `joins` budget (a frozen group waited out, a conflict or a moved epoch
/// staged again) instead of ending the open. Run 48794135767 (the alpha.31 release gate): a re-added group DM member
/// opened while the instance's Add of him was still uncommitted; his one external join was refused (the group frozen
/// on that Add) and the open ended `E_NOT_MEMBER`, where a first-time joiner would have waited for the commit.
///
/// A refusal [`join_retry`] does not retry (the instance refuses the device itself), or one past the budget, still
/// ends the open: published not-member, answered `E_NOT_MEMBER`. The staged commit of each refused try was discarded
/// by [`external_join_via`], which puts the row back in state 3 (core `group_discard` of a resync join).
async fn open_resync<P: JoinPort>(
    port: &P,
    eg: ExpectedGroup,
    joins: &mut u32,
    resyncing: &mut bool,
) -> Result<JoinStep, SyncError> {
    let g = eg.group_id;
    if !*resyncing {
        *resyncing = true;
        port.resync_started(g);
    }
    match join_named(port, eg, joins).await {
        Ok(JoinStep::Joined) => {
            *resyncing = false;
            port.resync_ended(g, None).await;
            Ok(JoinStep::Joined)
        }
        Ok(JoinStep::Again) => Ok(JoinStep::Again),
        Err(SyncError::Stopped) => Err(SyncError::Stopped),
        Err(e) => {
            *resyncing = false;
            port.resync_ended(g, Some(&e)).await;
            Err(SyncError::Api(ApiError::local(
                0,
                "E_NOT_MEMBER",
                "the resync was refused",
            )))
        }
    }
}

/// The open's step when the channel has no row to work on: the named group is joined afresh ([`join_named`]). If this
/// open reported the group resyncing ([`open_resync`]) and the row then went (gone, or never finished), that report
/// closes here: member when the fresh join took, not-member when it is refused. A stop leaves it to [`end_open`].
async fn open_afresh<P: JoinPort>(
    port: &P,
    eg: ExpectedGroup,
    joins: &mut u32,
    resyncing: &mut bool,
) -> Result<JoinStep, SyncError> {
    match join_named(port, eg, joins).await {
        Ok(JoinStep::Joined) => {
            if std::mem::take(resyncing) {
                port.resync_ended(eg.group_id, None).await;
            }
            Ok(JoinStep::Joined)
        }
        Ok(JoinStep::Again) => Ok(JoinStep::Again),
        Err(SyncError::Stopped) => Err(SyncError::Stopped),
        Err(e) => {
            if std::mem::take(resyncing) {
                port.resync_ended(eg.group_id, Some(&e)).await;
            }
            Err(e)
        }
    }
}

/// The end of an opened channel's flow, however it ends: `result` is its answer, unchanged. An open that reported
/// `group` resyncing and never closed that report (`resyncing` still set) withdraws it here, so the channel is never
/// left shown as resyncing with no open working on it until the next ready. The steps that close the report clear
/// `resyncing` as they do ([`open_row`], [`open_resync`], [`open_afresh`]); every ending outside them leaves it set: a
/// stop (inside a step, or at the top of the open's loop after a step that waited), a failed read of the channel's
/// group, `ChannelGone`, `RegisterRace`, a refused registration, or a group this open registered itself.
async fn end_open<P: JoinPort>(
    port: &P,
    result: Result<Gid, SyncError>,
    resyncing: bool,
    group: Option<Gid>,
) -> Result<Gid, SyncError> {
    if let (true, Some(g)) = (resyncing, group) {
        port.resync_withdrawn(g).await;
    }
    result
}

/// The open's step over the channel's local row in `state` 2 (active) or 3 (needs resync). `resyncing` is the open's
/// own: set while it has reported the group resyncing ([`open_resync`]) and not yet closed that report. A row found
/// active on a later step (its Welcome applied in the background, as a gateway frame, while [`join_named`] waited out a
/// freeze) closes it as member: the open never leaves the group shown as resyncing after it rejoined.
async fn open_row<P: JoinPort>(
    port: &P,
    state: u8,
    eg: ExpectedGroup,
    joins: &mut u32,
    resyncing: &mut bool,
) -> Result<JoinStep, SyncError> {
    if state == 3 {
        return open_resync(port, eg, joins, resyncing).await;
    }
    debug_assert_eq!(state, 2, "open_row is for an active or a needs-resync row");
    if std::mem::take(resyncing) {
        port.resync_ended(eg.group_id, None).await;
    }
    Ok(JoinStep::Joined)
}

/// What [`Engine::open_channel_flow`] does with a refused external join of the channel's group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum JoinRetry {
    /// Give up: the refusal is the open's answer.
    Fail,
    /// 409 `E_COMMIT_CONFLICT`: another commit won the epoch; stage again at once.
    Now,
    /// 425 `E_COMMIT_REQUIRED`: the group is frozen until a member commits an outstanding instance proposal (protocol
    /// invariant 5). An external commit cannot carry that proposal (RFC 9420 §12.4.3.2: no proposals by reference), so
    /// the joiner waits at most this long for the group's epoch to move ([`wait_unfrozen`]), then stages again. 422
    /// `E_COMMIT_INVALID` under the `outstanding_proposals` clause is the same freeze, met inside the commit rather than
    /// at its door (the proposal was made, or a member came online, after the instance's freeze check: internal/ds
    /// `clause1Exempt`), and is waited out the same way.
    Unfrozen(Duration),
    /// 422 `E_COMMIT_INVALID` under the `epoch` clause (the group changed while the instance prepared this commit:
    /// internal/ds commit.go; or another commit landed between this device's GroupInfo read and its `POST resync`, which
    /// takes no epoch from the client and so answers a stale external commit under this clause before reading it:
    /// internal/ds resync.go `checkExternalCommitEpoch`): retried only when the group's epoch is known to have moved
    /// past the one the refused commit was staged on. Every other 422 clause (`external_joiner`, `structural`,
    /// `group_info*`, ...) judges the commit itself, never its timing, and is the open's answer: a device the instance
    /// refuses is never sent round to post again.
    IfMoved,
}

/// The instance's refusals of a commit that [`commit_refusal_code`] names; any other is `E_OTHER`.
const COMMIT_REFUSALS: &[&str] = &[
    "E_COMMIT_CONFLICT",
    "E_COMMIT_INVALID",
    "E_COMMIT_REQUIRED",
    "E_LEAF_NOT_CURRENT",
    "E_REMOVE_PENDING",
    "E_NOT_FOUND",
    "E_FORBIDDEN",
    "E_GROUP_CLOSED",
    "E_RATE_LIMITED",
    "E_NETWORK",
    "E_DEVICE_LIST_STALE",
];

/// A failed commit's code for the log: the instance's from [`COMMIT_REFUSALS`], the engine's or the core's own (fixed).
fn commit_refusal_code(e: &SyncError) -> String {
    match e {
        SyncError::Api(a) => COMMIT_REFUSALS
            .iter()
            .find(|c| **c == a.code)
            .map_or("E_OTHER", |c| c)
            .to_owned(),
        other => other.code(),
    }
}

/// The rule of a `422 E_COMMIT_INVALID` that refused a commit for its timing alone, as internal/ds documents them
/// (errors.go `errCommitInvalid`): `epoch` (another commit took the epoch while this one was prepared) or
/// `outstanding_proposals` (a proposal came after it was built). Built again on the group as it is now, it may be
/// taken; every other rule judges the commit itself.
fn commit_timing_rule(a: &ApiError) -> Option<&'static str> {
    if !a.is(422, "E_COMMIT_INVALID") {
        return None;
    }
    match a.extra.first().and_then(Value::as_text) {
        Some("epoch") => Some("epoch"),
        Some("outstanding_proposals") => Some("outstanding_proposals"),
        _ => None,
    }
}

/// Why a refused commit is built again ([`rebuild_after`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cause {
    /// Another commit won the epoch (409 `E_COMMIT_CONFLICT`): the commit may have landed (a re-sent request is
    /// answered so too), so the group is read to its end before it is dropped.
    Conflict,
    /// A 422 for its timing alone ([`commit_timing_rule`]): the instance stored nothing, so it is dropped at once.
    Timing,
}

/// How a refused commit is built again ([`Engine::commit_again`]): its cause, how many rebuilds that cause allows, and
/// whether after a random wait (commits that race each other spread out).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rebuild {
    cause: Cause,
    tries: u32,
    jitter: bool,
}

/// The rebuilds of one commit so far, by cause: each cause is held to its own bound ([`Rebuild::tries`]), so a
/// conflict's rebuild refused for its timing is still built once more.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Attempts {
    conflicts: u32,
    timing: u32,
}

impl Attempts {
    fn of(self, cause: Cause) -> u32 {
        match cause {
            Cause::Conflict => self.conflicts,
            Cause::Timing => self.timing,
        }
    }

    fn after(mut self, cause: Cause) -> Self {
        match cause {
            Cause::Conflict => self.conflicts += 1,
            Cause::Timing => self.timing += 1,
        }
        self
    }
}

/// Whether a refused commit is dropped and built again on the group as it is now, and how: another commit won the epoch
/// (409 `E_COMMIT_CONFLICT`, up to [`COMMIT_RETRY_MAX`] times, spread out), or a 422 for its timing alone
/// ([`commit_timing_rule`], once).
fn rebuild_after(a: &ApiError) -> Option<Rebuild> {
    if a.is(409, "E_COMMIT_CONFLICT") {
        return Some(Rebuild {
            cause: Cause::Conflict,
            tries: COMMIT_RETRY_MAX,
            jitter: true,
        });
    }
    commit_timing_rule(a).map(|_| Rebuild {
        cause: Cause::Timing,
        tries: 1,
        jitter: false,
    })
}

/// How often the read a refused commit asks for is tried again after it failed partway ([`Engine::settle_refused`]),
/// and the wait before the first of them (doubled each time).
const SETTLE_READS: u32 = 3;
const SETTLE_WAIT: Duration = Duration::from_secs(2);

/// What stands only in a kept list is refused as if the instance could not be reached.
fn lists_not_read() -> ApiError {
    ApiError::local(0, "E_NETWORK", "the lists were not read since the start")
}

/// The retry policy of an opened channel's external join after `joins` tries, bounded by [`COMMIT_RETRY_MAX`] as the
/// Bot's `retryMusicCallGroupJoin` and the call join's (calls/join.rs) are.
fn join_retry(e: &SyncError, joins: u32) -> JoinRetry {
    let Some(a) = e.api() else {
        return JoinRetry::Fail;
    };
    if joins >= COMMIT_RETRY_MAX {
        return JoinRetry::Fail;
    }
    if a.is(425, "E_COMMIT_REQUIRED") {
        // The instance's hint is its commit deadline (internal/ds `CommitDeadline`), the most a member may take before
        // another is elected: never waited past MEMBERSHIP_WAIT, never less than one poll.
        let hint = a
            .retry_after_ms
            .map_or(MEMBERSHIP_WAIT, Duration::from_millis);
        return JoinRetry::Unfrozen(hint.clamp(UNFROZEN_POLL, MEMBERSHIP_WAIT));
    }
    if a.is(409, "E_COMMIT_CONFLICT") {
        return JoinRetry::Now;
    }
    if a.is(422, "E_COMMIT_INVALID") {
        // The two clauses internal/ds documents as a client contract (errors.go `errCommitInvalid`).
        return match a.extra.first().and_then(Value::as_text) {
            Some("outstanding_proposals") => JoinRetry::Unfrozen(MEMBERSHIP_WAIT),
            Some("epoch") => JoinRetry::IfMoved,
            _ => JoinRetry::Fail,
        };
    }
    JoinRetry::Fail
}

/// Whether the background join (`join_all`'s [`Engine::join_one`]) tries a refused external join again at once, by the
/// open's policy ([`join_retry`]) within the same [`COMMIT_RETRY_MAX`]: 409 `E_COMMIT_CONFLICT` at once, 422
/// `E_COMMIT_INVALID` `epoch` only when the group's epoch is known to have moved past `staged` (another device's commit
/// landed while this one was staged). A frozen group (425, or `outstanding_proposals`) is not waited out here, and every
/// other refusal is final: both are left to the next `join_all`.
async fn join_one_again<P: JoinPort>(
    port: &P,
    g: Gid,
    e: &SyncError,
    joins: u32,
    staged: Option<u64>,
) -> bool {
    match join_retry(e, joins) {
        JoinRetry::Now => true,
        JoinRetry::IfMoved => {
            let now = port
                .read_group_info(g)
                .await
                .ok()
                .and_then(|b| group_info_epoch(&b));
            epoch_moved(staged, now)
        }
        JoinRetry::Unfrozen(_) | JoinRetry::Fail => false,
    }
}

/// A refusal by which the instance says this device is not a member of the group (internal/ds resync.go): 404
/// `E_NOT_FOUND` from the group's ACL, or 409 `E_REMOVE_PENDING` for a pending Remove's target. The 409 arm is
/// defensive: the instance answers it to the `POST resync`, whose refusal already discarded the staged join and left the
/// row in state 3, so [`Engine::resync_refused`] never meets it on an active row.
fn not_a_member(e: &SyncError) -> bool {
    e.api()
        .is_some_and(|a| a.is(404, "E_NOT_FOUND") || a.is(409, "E_REMOVE_PENDING"))
}

/// A refused rejoin that may be let in later, on the group as it is then: this device's core refused the group, the
/// instance could not answer or is busy, the group is frozen, another commit came first, or the Remove of this device's
/// old leaf is still to be committed. Final is what the instance refuses the device itself (no access, which is what
/// somebody who was removed meets, revoked, not the joiner its commit names), and a group that is closed or gone.
fn can_pass(e: &SyncError) -> bool {
    match e {
        SyncError::Core(_) | SyncError::Decode(_) => true,
        SyncError::Api(a) => match a.status {
            0 | 408 | 425 | 429 | 500.. => true,
            409 => matches!(a.code.as_str(), "E_COMMIT_CONFLICT" | "E_REMOVE_PENDING"),
            422 => a.extra.first().and_then(Value::as_text) != Some("external_joiner"),
            _ => false,
        },
        SyncError::Stopped | SyncError::RegisterRace | SyncError::ChannelGone => false,
    }
}

/// Whether a refused rejoin waits for another member's device: the group is frozen until one commits, the Remove of this
/// device's old leaf is still to be committed, or this device's core refuses the group as it is now. Any other refusal
/// that can pass ([`can_pass`]) is the instance's or the network's own.
fn needs_member(e: &SyncError) -> bool {
    match e {
        SyncError::Core(e) => e.code == "E_CORE_MLS",
        SyncError::Api(a) => {
            a.is(425, "E_COMMIT_REQUIRED")
                || a.is(409, "E_REMOVE_PENDING")
                || a.is(422, "E_COMMIT_INVALID")
                    && a.extra.first().and_then(Value::as_text) == Some("outstanding_proposals")
        }
        _ => false,
    }
}

/// The epoch of a `GET /v1/groups/{id}/info` body (`[epoch, group_info, tree_hash, next_seq]`).
fn group_info_epoch(body: &[u8]) -> Option<u64> {
    let v = value::decode(body).ok()?;
    let a = value::at_least(&v, 1).ok()?;
    uint(&a[0]).ok()
}

/// True when the group is known to be past the epoch a refused commit was staged on. Unknown either way is not moved: a
/// 422 is then the answer, never retried on a guess.
fn epoch_moved(staged: Option<u64>, now: Option<u64>) -> bool {
    matches!((staged, now), (Some(s), Some(n)) if n != s)
}

/// The Bot's `waitMusicCallUnfrozen`: waits out a frozen group for at most `bound`, reading its epoch every
/// [`UNFROZEN_POLL`], and returns as soon as it has moved past `staged` (a member's commit of the outstanding proposal
/// landed, so a fresh join stages on a group that takes it). A failed read is not the open's failure: the wait goes on
/// to its bound and the next try reports. Without a staged epoch it only waits the bound out. Ends early once
/// `stopped`, checked every poll.
async fn wait_unfrozen<F, Fut>(
    mut epoch: F,
    staged: Option<u64>,
    bound: Duration,
    stopped: impl Fn() -> bool,
) where
    F: FnMut() -> Fut,
    Fut: Future<Output = Option<u64>>,
{
    let mut waited = Duration::ZERO;
    while waited < bound && !stopped() {
        let step = UNFROZEN_POLL.min(bound - waited);
        tokio::time::sleep(step).await;
        waited += step;
        if let Some(staged) = staged
            && epoch_moved(Some(staged), epoch().await)
        {
            return;
        }
    }
}

/// Test-only probes (feature `testing`): what the engine did that no published state shows.
#[cfg(feature = "testing")]
pub mod probes {
    use std::collections::HashMap;
    use std::sync::Mutex;

    static REFUSED: Mutex<Option<HashMap<[u8; 16], u32>>> = Mutex::new(None);

    fn refused() -> std::sync::MutexGuard<'static, Option<HashMap<[u8; 16], u32>>> {
        REFUSED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(super) fn resync_refused(group: [u8; 16]) {
        *refused()
            .get_or_insert_with(HashMap::new)
            .entry(group)
            .or_default() += 1;
    }

    /// How many resyncs of `group` were refused so far, in this process.
    pub fn resyncs_refused(group: [u8; 16]) -> u32 {
        refused()
            .as_ref()
            .and_then(|m| m.get(&group).copied())
            .unwrap_or(0)
    }

    type HeldCounts = HashMap<([u8; 16], u8), u32>;
    static HELD: Mutex<Option<HeldCounts>> = Mutex::new(None);

    fn held() -> std::sync::MutexGuard<'static, Option<HeldCounts>> {
        HELD.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(super) fn frame_held(group: [u8; 16], state: u8) {
        *held()
            .get_or_insert_with(HashMap::new)
            .entry((group, state))
            .or_default() += 1;
    }

    /// How many frames of `group` an engine held so far, in this process, while its row was in `state` (0:
    /// registering, 1: joining).
    pub fn frames_held(group: [u8; 16], state: u8) -> u32 {
        held()
            .as_ref()
            .and_then(|m| m.get(&(group, state)).copied())
            .unwrap_or(0)
    }

    static FROZEN: Mutex<Option<HashMap<[u8; 16], u32>>> = Mutex::new(None);
    /// Moves on every frozen wait counted, so [`wait_frozen`] waits on it instead of polling.
    static FROZEN_CHANGED: std::sync::LazyLock<tokio::sync::watch::Sender<u64>> =
        std::sync::LazyLock::new(|| tokio::sync::watch::channel(0).0);

    fn frozen() -> std::sync::MutexGuard<'static, Option<HashMap<[u8; 16], u32>>> {
        FROZEN
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// An opened channel's join of `group` met it frozen and starts waiting for a member's commit ([`super::join_named`]).
    pub(super) fn frozen_wait(group: [u8; 16]) {
        *frozen()
            .get_or_insert_with(HashMap::new)
            .entry(group)
            .or_default() += 1;
        FROZEN_CHANGED.send_modify(|n| *n = n.wrapping_add(1));
    }

    /// How many times an opened channel's join of `group` waited out a frozen group so far, in this process.
    pub fn frozen_waits(group: [u8; 16]) -> u32 {
        frozen()
            .as_ref()
            .and_then(|m| m.get(&group).copied())
            .unwrap_or(0)
    }

    /// Waits up to `within` until [`frozen_waits`] of `group` reaches `n`. Answers whether it did.
    pub async fn wait_frozen(group: [u8; 16], n: u32, within: std::time::Duration) -> bool {
        let mut rx = FROZEN_CHANGED.subscribe();
        tokio::time::timeout(within, rx.wait_for(|_| frozen_waits(group) >= n))
            .await
            .is_ok_and(|r| r.is_ok())
    }
}

/// Test-only fault injection (feature `testing`): every engine in the process holds its commit of one group's pending
/// proposals until the test releases it, so a test can act while the group is frozen on an instance proposal (a re-add)
/// for as long as it needs, instead of racing the member's commit.
#[cfg(feature = "testing")]
pub mod faults {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::time::Duration;

    /// Per held group: how many commits wait at the gate now.
    static HELD: Mutex<Option<HashMap<[u8; 16], u32>>> = Mutex::new(None);
    /// Moves on every change, so tests and the gate wait on it instead of polling.
    static CHANGED: std::sync::LazyLock<tokio::sync::watch::Sender<u64>> =
        std::sync::LazyLock::new(|| tokio::sync::watch::channel(0).0);

    fn held() -> std::sync::MutexGuard<'static, Option<HashMap<[u8; 16], u32>>> {
        HELD.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn changed() {
        CHANGED.send_modify(|n| *n = n.wrapping_add(1));
    }

    /// Every engine in the process waits before it commits `group`'s pending proposals, until the answered hold is
    /// released or dropped. One hold per group at a time: a second hold of the same group resets the first.
    pub fn hold_commits(group: [u8; 16]) -> CommitHold {
        held().get_or_insert_with(HashMap::new).insert(group, 0);
        changed();
        CommitHold { group }
    }

    /// An armed [`hold_commits`]: dropping it (a test that panics included) releases it.
    pub struct CommitHold {
        group: [u8; 16],
    }

    impl CommitHold {
        /// Waits up to `within` until some commit of the group waits at the gate. Answers whether one does.
        pub async fn reached(&self, within: Duration) -> bool {
            let mut rx = CHANGED.subscribe();
            let group = self.group;
            let waiting = move || {
                held()
                    .as_ref()
                    .and_then(|m| m.get(&group).copied())
                    .is_some_and(|n| n > 0)
            };
            tokio::time::timeout(within, rx.wait_for(|_| waiting()))
                .await
                .is_ok_and(|r| r.is_ok())
        }

        /// The held commits go on.
        pub fn release(self) {}
    }

    impl Drop for CommitHold {
        fn drop(&mut self) {
            if let Some(m) = held().as_mut() {
                m.remove(&self.group);
            }
            changed();
        }
    }

    /// What becomes of a group's next commit ([`lose_commit`]).
    #[derive(Clone, Copy, PartialEq, Eq)]
    pub enum Lost {
        /// It lands; its answer does not arrive.
        Answer,
        /// It does not leave the device, and nobody is told: the app is closed at that moment.
        Unsent,
        /// It lands, and the app is closed before the answer.
        Closed,
        /// It does not leave the device, and the instance's answer is a refusal for its epoch (`422 E_COMMIT_INVALID`,
        /// rule `"epoch"`), as when another commit took the epoch first.
        RefusedForEpoch,
        /// It does not leave the device, and the instance's answer is that another commit won the epoch (`409
        /// E_COMMIT_CONFLICT`).
        RefusedAsConflict,
        /// It lands, its answer is not kept (as after a `429 E_BUSY` the instance never records, or a replay evicted),
        /// and the same commit sent again is answered by the instance itself: `409 E_COMMIT_CONFLICT`, the winner
        /// being this very commit.
        LandedThenResent,
    }

    /// Per group: what becomes of its next commits, in order, and the device whose next read of the group then fails.
    type Plans = HashMap<[u8; 16], (std::collections::VecDeque<Lost>, Option<[u8; 16]>)>;
    static LOST: Mutex<Option<Plans>> = Mutex::new(None);

    fn plans() -> std::sync::MutexGuard<'static, Option<Plans>> {
        LOST.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Every engine in the process loses its next commit of `group`, once ([`commit_lost`] says when it did).
    pub fn lose_commit(group: [u8; 16], how: Lost) {
        lose_commits(group, &[how]);
    }

    /// [`lose_commit`] for each of `group`'s next commits in turn, one outcome each.
    pub fn lose_commits(group: [u8; 16], how: &[Lost]) {
        let mut plans = plans();
        let plan = plans
            .get_or_insert_with(HashMap::new)
            .entry(group)
            .or_default();
        plan.0 = how.iter().copied().collect();
    }

    /// With [`lose_commit`]: once each of the planned commits was answered, `device`'s next read of `group` fails (the
    /// read its refusal asks for).
    pub fn then_fail_read(group: [u8; 16], device: [u8; 16]) {
        plans()
            .get_or_insert_with(HashMap::new)
            .entry(group)
            .or_default()
            .1 = Some(device);
    }

    /// Waits up to `within` until every planned commit of `group` was lost.
    pub async fn commit_lost(group: [u8; 16], within: Duration) -> bool {
        let mut rx = CHANGED.subscribe();
        let gone = move || lost(&group).is_none();
        tokio::time::timeout(within, rx.wait_for(|_| gone()))
            .await
            .is_ok_and(|r| r.is_ok())
    }

    fn lost(group: &[u8; 16]) -> Option<Lost> {
        plans()
            .as_ref()
            .and_then(|m| m.get(group))
            .and_then(|p| p.0.front().copied())
    }

    /// The commit `sent` of `group`, or what the test makes of it.
    pub(super) async fn commit_sent<T, R>(
        group: &[u8; 16],
        sent: impl Future<Output = Result<T, super::ApiError>>,
        resend: impl FnOnce() -> R,
    ) -> Result<T, super::ApiError>
    where
        R: Future<Output = Result<T, super::ApiError>>,
    {
        let Some(how) = lost(group) else {
            return sent.await;
        };
        if !matches!(
            how,
            Lost::Unsent | Lost::RefusedForEpoch | Lost::RefusedAsConflict
        ) {
            sent.await?;
        }
        let answer = match how {
            Lost::Answer => Err(super::ApiError::local(0, "E_NETWORK", "")),
            Lost::RefusedForEpoch => Err(super::ApiError {
                extra: vec![super::Value::Text("epoch".into())],
                ..super::ApiError::local(422, "E_COMMIT_INVALID", "")
            }),
            Lost::RefusedAsConflict => Err(super::ApiError::local(409, "E_COMMIT_CONFLICT", "")),
            Lost::LandedThenResent => resend().await,
            Lost::Unsent | Lost::Closed => Err(super::ApiError::local(0, "E_UNANSWERED", "")),
        };
        {
            let mut plans = plans();
            if let Some(plan) = plans.as_mut().and_then(|m| m.get_mut(group)) {
                plan.0.pop_front();
                if plan.0.is_empty() {
                    if let Some(device) = plan.1.take() {
                        crate::client::read_faults::fail_next_catch_up(device, *group, 1);
                    }
                    plans.as_mut().map(|m| m.remove(group));
                }
            }
        }
        changed();
        if matches!(how, Lost::Unsent | Lost::Closed) {
            return std::future::pending().await;
        }
        answer
    }

    /// Groups whose next settle after a refused commit stages a commit of its own once its read reached the end, as a
    /// call's rotation does off the lane ([`stage_during_settle`]); `true` once it did.
    static STAGE: Mutex<Option<HashMap<[u8; 16], bool>>> = Mutex::new(None);

    /// The next settle of a refused commit of `group` that reads to the end stages another (empty) commit right after its
    /// read, before it decides whether to drop the refused one: a rotation staged in that window
    /// ([`commit_staged_during_settle`] says when it was).
    pub fn stage_during_settle(group: [u8; 16]) {
        STAGE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get_or_insert_with(HashMap::new)
            .insert(group, false);
    }

    /// Waits up to `within` until a settle of `group` staged its commit.
    pub async fn commit_staged_during_settle(group: [u8; 16], within: Duration) -> bool {
        let mut rx = CHANGED.subscribe();
        let staged = move || {
            STAGE
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .as_ref()
                .and_then(|m| m.get(&group).copied())
                == Some(true)
        };
        tokio::time::timeout(within, rx.wait_for(|_| staged()))
            .await
            .is_ok_and(|r| r.is_ok())
    }

    pub(super) async fn settle_read(core: &super::CoreHandle, group: &[u8; 16]) {
        let armed = STAGE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .and_then(|m| m.get(group).copied())
            == Some(false);
        if !armed {
            return;
        }
        let g = *group;
        let none = super::Value::Array(Vec::new()).encode();
        let staged = super::api::with_core(core, move |c| c.commit_build(&g, &none)).await;
        if staged.is_ok() {
            if let Some(m) = STAGE
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .as_mut()
            {
                m.insert(g, true);
            }
            changed();
        }
    }

    /// A commit of `group` about to read its pending proposals waits here while the group is held.
    pub(super) async fn commit_gate(group: &[u8; 16]) {
        let mut rx = CHANGED.subscribe();
        {
            let mut held = held();
            let Some(n) = held.as_mut().and_then(|m| m.get_mut(group)) else {
                return;
            };
            *n += 1;
        }
        changed();
        let _ = rx
            .wait_for(|_| held().as_ref().is_none_or(|m| !m.contains_key(group)))
            .await;
    }
}

#[cfg(test)]
mod tests;
