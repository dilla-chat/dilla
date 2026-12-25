//! Self-service role panels (Task 28 wave 2, lane B): a member with Manage Roles has the community's Bot post a panel
//! (sealed app operation 31, SelfRolesSection.tsx `publishPanel`), registers its mappings (`register_role_panel`), and
//! every member's confirmed reaction on a message the community's Bot authored is offered to the instance as a panel
//! action (controller.ts `onPosted` → `applyRolePanelReaction`); the instance grants or revokes only for a registered
//! panel. A reaction on any other message is never sent outside its MLS group (w2-bot-review I-B2, "Bot messages only").
//!
//! The action is durable: written to the store's settings (`rolePanel.pending.<group>.<panel seq>.<emoji>`) before it is
//! sent, deleted once the instance answers it definitively, retried with a backoff while the answer may still change
//! ([`Fate`]), then slowly ([`SLOW_RETRY`]), and sent again at every gateway ready (controller.ts
//! `retryPendingRolePanelActions`). Only this account's and this device's own actions are ever sent, and in the order the member made them ([`PerClient`]), which the web did not
//! keep: the instance has no order of its own, so an older reaction sent last would give a dropped role back.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, LazyLock, Mutex, PoisonError, Weak};
use std::time::Duration;

use dilla_core::client::ClientCore;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::client::{Client, Inner, now_s};
use crate::features::bot_admin::{BotArg, BotRequest, OpError};
use crate::features::members::reload_members;
use crate::features::roles::{call_once, refusal};
use crate::gateway::frames::Value;
use crate::http::routes as r;
use crate::state::messages::decode_timeline;
use crate::state::roles::RoleId;
use crate::state::{ChannelId, CommunityId, hex};
use crate::sync::GroupRow;
use crate::sync::api::{ApiError, try_core};
use crate::sync::requests::FIRST_UNAVAILABLE;

/// controller.ts / settings.ts `PENDING_ROLE_PANEL_ACTION_PREFIX`.
pub const PENDING_PREFIX: &str = "rolePanel.pending.";
/// controller.ts `ROLE_PANEL_ACTION_RETRY_BASE_MS`, `_MAX_MS`, `_LIMIT`.
pub const RETRY_BASE: Duration = Duration::from_millis(500);
pub const RETRY_MAX: Duration = Duration::from_secs(8);
pub const RETRY_LIMIT: u32 = 5;
/// The wait between two sends of an action whose back-offs are spent, or that was refused for the connection or the
/// account, while the socket stays up: a stable connection may bring no ready before [`MAX_AGE_S`] ends the action.
pub const SLOW_RETRY: Duration = Duration::from_secs(15 * 60);
/// How many `E_FORBIDDEN` answers, each at its own ready, end an action ([`Fate::Ask`]).
pub const ASK_LIMIT: u8 = 3;
/// How long an action is kept: 24 hours from its confirmation. A longer kept one could undo what happened since: a
/// newer choice made on the member's other device, or a moderator taking the role away. Both times are this device's
/// clock, so one that jumps by more than a day in between drops a fresh action. The instance's clock would not help: a
/// `Date` header more than a day off this device's clock is not taken as a reading.
pub const MAX_AGE_S: u64 = 24 * 60 * 60;
/// The outbox kinds of a reaction added (3) and removed (4).
const REACT_ON: u8 = 3;
const REACT_OFF: u8 = 4;
/// SelfRolesSection.tsx: an emoji is 1..=32 bytes, a role name at most 100, the whole mapping at most 2200.
const EMOJI_MAX: usize = 32;
const NAME_MAX: usize = 100;
const MAPPINGS_MAX: usize = 2200;
const SEQ_MAX: u64 = i64::MAX as u64;

/// One confirmed reaction waiting for the instance (controller.ts `PendingRolePanelAction`), stored as the web stores it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingAction {
    pub community_id: String,
    pub channel_id: String,
    pub message_seq: String,
    pub group_id: String,
    pub event_seq: String,
    pub emoji: String,
    pub enabled: bool,
    pub user_id: String,
    pub device_id: String,
    /// How many times the instance answered `E_FORBIDDEN` ([`Fate::Ask`]). Absent from a row of the released app.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub refusals: u8,
    /// When the reaction was confirmed, Unix seconds by this device's clock ([`MAX_AGE_S`]). Absent from a row of the
    /// released app until this one reads it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirmed: Option<u64>,
}

fn is_zero(n: &u8) -> bool {
    *n == 0
}

fn is_id(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn unhex(s: &str) -> Option<[u8; 16]> {
    if !is_id(s) {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(s.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(out)
}

fn seq_of(s: &str) -> Option<u64> {
    (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse().ok())
        .flatten()
        .filter(|n| (1..=SEQ_MAX).contains(n))
}

fn emoji_ok(e: &str) -> bool {
    (1..=EMOJI_MAX).contains(&e.len()) && !e.chars().any(|c| c.is_control())
}

impl PendingAction {
    /// controller.ts `retryPendingRolePanelActions`' check: well formed, and this account's and device's own.
    pub fn valid_for(&self, user: [u8; 16], device: [u8; 16]) -> bool {
        [
            &self.community_id,
            &self.channel_id,
            &self.group_id,
            &self.user_id,
            &self.device_id,
        ]
        .iter()
        .all(|s| is_id(s))
            && seq_of(&self.message_seq).is_some()
            && seq_of(&self.event_seq).is_some()
            && emoji_ok(&self.emoji)
            && self.user_id == hex(&user)
            && self.device_id == hex(&device)
    }
}

/// The message a reaction aims at, as this device stores it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Target {
    seq: u64,
    /// It was decrypted and is neither deleted nor removed.
    readable: bool,
    sender: Option<[u8; 16]>,
    /// The sender's credential is a Bot's.
    bot: bool,
}

impl Target {
    /// The held root of a `ClientCore::thread_timeline` answer, `[root|null, [row, …]]`: the core's one lookup of a
    /// message by its id. A panel is always a root; `None` for a message that is not held, or is a thread reply.
    fn of_thread(raw: &[u8]) -> Option<Self> {
        let root = Value::decode(raw).ok()?.as_array()?.first()?.clone();
        if root == Value::Null {
            return None;
        }
        let row = decode_timeline(&Value::Array(vec![root]).encode())
            .ok()?
            .pop()?;
        Some(Self {
            seq: row.seq,
            readable: row.status == 0,
            sender: row.sender_user,
            bot: row.sender_kind == Some(1),
        })
    }

    /// Whether the community's Bot wrote it, by its credential and as the Bot user this device pinned: only the Bot
    /// posts role panels.
    fn is_panel(&self, bot_user: Option<[u8; 16]>) -> bool {
        self.readable && self.bot && bot_user.is_some() && self.sender == bot_user
    }
}

/// controller.ts `onPosted`: the action a confirmed own fold makes, or `None` for anything but a reaction (kind 3 or 4)
/// in a community channel's text group (`row`). `event_seq` is the seq the instance gave the reaction. Whether it may
/// be sent is [`Target::is_panel`]'s to say.
fn action_of(
    row: &GroupRow,
    (user, device): ([u8; 16], [u8; 16]),
    kind: u8,
    target: &Target,
    emoji: &str,
    event_seq: u64,
) -> Option<PendingAction> {
    if row.kind != 0 || (kind != REACT_ON && kind != REACT_OFF) {
        return None;
    }
    let action = PendingAction {
        community_id: hex(&row.community_id?),
        channel_id: hex(&row.target_id),
        message_seq: target.seq.to_string(),
        group_id: hex(&row.group_id),
        event_seq: event_seq.to_string(),
        emoji: emoji.to_owned(),
        enabled: kind == REACT_ON,
        user_id: hex(&user),
        device_id: hex(&device),
        refusals: 0,
        confirmed: None,
    };
    action.valid_for(user, device).then_some(action)
}

/// The store's settings `[[k, v], …]` whose key is a pending action: `(key, action)`, the malformed ones as `None` (they
/// are deleted).
pub fn pending_of(settings: &[u8]) -> Vec<(String, Option<PendingAction>)> {
    let Ok(Value::Array(rows)) = Value::decode(settings) else {
        return Vec::new();
    };
    rows.iter()
        .filter_map(|row| match row.as_array()? {
            [k, v] => {
                let k = k.as_text()?;
                k.starts_with(PENDING_PREFIX).then(|| {
                    (
                        k.to_owned(),
                        v.as_text().and_then(|v| serde_json::from_str(v).ok()),
                    )
                })
            }
            _ => None,
        })
        .collect()
}

/// The wait before retry `attempt` (from 1): doubling from [`RETRY_BASE`], at most [`RETRY_MAX`]; `None` past
/// [`RETRY_LIMIT`].
pub fn retry_delay(attempt: u32) -> Option<Duration> {
    if attempt == 0 || attempt > RETRY_LIMIT {
        return None;
    }
    Some((RETRY_BASE * 2u32.pow(attempt - 1)).min(RETRY_MAX))
}

/// An outcome that may change within seconds.
pub fn retryable(e: &ApiError) -> bool {
    e.status == 0 || e.status == 408 || e.status == 425 || e.status == 429 || e.status >= 500
}

/// This device refused to build the request (`apply`'s `E_ROUTE_INPUT`): no answer from the instance
/// (w2-bot-review M-B4: controller.ts deletes only on a `DillaHttpError`).
const LOCAL_REFUSAL: &str = "E_ROUTE_INPUT";

/// What an answer does to the stored action it is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fate {
    /// Sent again after a back-off, after the last one every [`SLOW_RETRY`], and at the next ready.
    Retry,
    /// Sent again every [`SLOW_RETRY`] and at the next ready: the answer is about the session, the account or this
    /// app's version, not about the action, and every other action would get it too ([`drain`] stops). Nothing counts
    /// these; [`MAX_AGE_S`] ends it.
    Keep,
    /// Sent again at the next ready, [`ASK_LIMIT`] times in all, then deleted.
    ///
    /// `E_FORBIDDEN` is final from today's instance. An older one also gives it for what passes (the Bot is not ready,
    /// this device is being taken back into the group), and only the detail tells them apart, which a client must not
    /// parse (protocol/02 § Errors). Asking again cannot give more than the member
    /// could take now: the instance checks everything again, and it is still the newest thing the member did there.
    Ask,
    /// Final.
    Delete,
}

pub fn on_refusal(e: &ApiError) -> Fate {
    match (e.status, e.code.as_str()) {
        (_, LOCAL_REFUSAL) => Fate::Keep,
        _ if retryable(e) => Fate::Retry,
        // The instance also answers 401 when it cannot read the session. The request layer gives a 401 or a 426 of its
        // own to all that is unsent once the gateway stopped for good, and otherwise only the status 0 (Retry).
        (401 | 426, _) | (403, "E_FACTOR_REQUIRED" | "E_PROVISIONAL_OUTSIDE_PAIRING") => Fate::Keep,
        (403, "E_FORBIDDEN") => Fate::Ask,
        _ => Fate::Delete,
    }
}

// ---- the running client ----

/// The stored settings, as one call on the core sees them: what a call reads and writes, no other call comes between.
trait Rows {
    /// `ClientCore::settings`, or `None` when they cannot be read.
    fn read(&self) -> Option<Vec<u8>>;
    fn put(&mut self, key: &str, value: &str) -> bool;
    fn remove(&mut self, key: &str) -> bool;
}

impl Rows for ClientCore {
    fn read(&self) -> Option<Vec<u8>> {
        self.settings().ok()
    }
    fn put(&mut self, key: &str, value: &str) -> bool {
        self.setting_put(key, value).is_ok()
    }
    fn remove(&mut self, key: &str) -> bool {
        self.setting_delete(key).is_ok()
    }
}

/// What the queue needs of the client: [`Inner`], or a fake in the tests.
trait Host: Send + Sync + 'static {
    /// This account and this device.
    fn own(&self) -> Option<([u8; 16], [u8; 16])>;
    /// Whether the socket takes requests now.
    fn online(&self) -> bool;
    /// Unix seconds.
    fn now(&self) -> u64;
    /// Runs `f` on the stored settings; `None` when the core did not run it.
    fn rows<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut dyn Rows) -> T + Send + 'static,
    ) -> impl Future<Output = Option<T>> + Send;
    fn send(&self, action: &PendingAction) -> impl Future<Output = Result<(), ApiError>> + Send;
    /// The instance applied actions in `community`: its members' roles are read back.
    fn applied(self: &Arc<Self>, community: CommunityId) -> impl Future<Output = ()> + Send;
}

impl Host for Inner {
    fn own(&self) -> Option<([u8; 16], [u8; 16])> {
        let s = self.snapshot();
        Some((s.account.user_id?.0, s.account.device_id?.0))
    }
    /// The word of the socket the actions go over: the snapshot can still say offline when the first answers after a ready are in.
    fn online(&self) -> bool {
        self.api().socket().up()
    }
    fn now(&self) -> u64 {
        now_s()
    }
    async fn rows<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut dyn Rows) -> T + Send + 'static,
    ) -> Option<T> {
        let core = self.engine().core().clone();
        try_core(&core, move |c| f(c)).await.ok()
    }
    async fn send(&self, action: &PendingAction) -> Result<(), ApiError> {
        apply(self, action).await
    }
    /// The grant is an authenticated state change: the member roles are read back now, so this device shows it even
    /// when its community_changed frame is late or lost.
    async fn applied(self: &Arc<Self>, community: CommunityId) {
        let _ = reload_members(self, community).await;
    }
}

/// What a pending action is about: one emoji of one panel message. The newest action of an entry says what the member
/// wants, so a newer one takes the place of an older one.
///
/// The group is part of it because an `event_seq` is the instance's count in one group: two actions of one entry are
/// always comparable, two actions of different groups never are.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Entry {
    group: String,
    message_seq: u64,
    emoji: String,
}

impl PendingAction {
    fn community(&self) -> Option<CommunityId> {
        unhex(&self.community_id).map(CommunityId)
    }

    /// Whether it is too old to be sent. A clock set back makes an action's time lie ahead: up to [`MAX_AGE_S`] that
    /// is fresh, and further it is as old as one that far behind, so no clock keeps an action for ever.
    fn expired(&self, now: u64) -> bool {
        self.confirmed.is_some_and(|t| t.abs_diff(now) > MAX_AGE_S)
    }

    /// The entry and the `event_seq`; `None` for a seq that is not one ([`PendingAction::valid_for`] refuses it too).
    fn place(&self) -> Option<(Entry, u64)> {
        let entry = Entry {
            group: self.group_id.clone(),
            message_seq: seq_of(&self.message_seq)?,
            emoji: self.emoji.clone(),
        };
        Some((entry, seq_of(&self.event_seq)?))
    }
}

impl Entry {
    /// The setting an entry's action is stored under: one per entry, at most 103 bytes (the core takes 128). The
    /// released app keyed by the reaction's own message id, one per event. Those rows are read like any other: the
    /// entry comes from the action in the value, never from the key.
    fn key(&self) -> String {
        format!(
            "{PENDING_PREFIX}{}.{}.{}",
            self.group, self.message_seq, self.emoji
        )
    }
}

/// What an action that was sent and is still stored waits for. A ready ends every wait.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum When {
    /// Nothing but the next ready.
    Ready,
    /// The end of its back-off ([`retry_after`]).
    Backoff,
    /// The next slow retry ([`slow_retries`]).
    Slow,
    /// Its time has come.
    Now,
}

/// An action that was sent and is still stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Turn {
    event_seq: u64,
    /// How many times it was sent.
    attempt: u32,
    when: When,
}

#[derive(Default)]
struct Turns {
    /// The newest `event_seq` this run has seen of each entry. It outlives the stored row, so an older action that
    /// comes late is dropped also when the newer one was already answered and deleted.
    newest: HashMap<Entry, u64>,
    waiting: HashMap<Entry, Turn>,
    /// How many readies there were: an answer or a retry from before the last one arms nothing.
    readies: u64,
    /// Whether [`slow_retries`] runs since the last ready.
    slow: bool,
    /// The communities whose members are being read back ([`read_back`]), and whether an action was applied since.
    reading: HashMap<CommunityId, bool>,
}

/// The queue of one client's actions. The instance keeps no order, so the last action it applies wins, and these two
/// rules make that the member's last one:
///
/// 1. One stored action per [`Entry`]: a newer one replaces it, an older one that comes late is dropped.
/// 2. One send at a time, in each group by ascending `event_seq`. An action that waits for its retry (or for
///    the next ready) holds back nothing but its own entry, and there a newer action replaces it. So an
///    action the instance keeps refusing for now never stops the others.
///
/// A send holds the queue until it is answered or given up; the request layer bounds that, and hands the first
/// `503 E_UNAVAILABLE` back at once ([`FIRST_UNAVAILABLE`]), so waiting for a Bot holds up nobody else's action.
#[derive(Default)]
struct PerClient {
    /// Held by the one task that sends.
    sending: tokio::sync::Mutex<()>,
    /// Locked inside a core call or on its own, and never held while the core is taken.
    turns: Mutex<Turns>,
}

type Clients = Vec<(Weak<Inner>, Arc<PerClient>)>;
static CLIENTS: LazyLock<Mutex<Clients>> = LazyLock::new(Mutex::default);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn per_client(inner: &Arc<Inner>) -> Arc<PerClient> {
    let mut clients = lock(&CLIENTS);
    clients.retain(|(w, _)| w.strong_count() > 0);
    let mine = Arc::downgrade(inner);
    if let Some((_, s)) = clients.iter().find(|(w, _)| Weak::ptr_eq(w, &mine)) {
        return s.clone();
    }
    let s = Arc::new(PerClient::default());
    clients.push((mine, s.clone()));
    s
}

/// The sync engine stored an own outbox row of `group` (kind, the message it folds onto, its body) at `event_seq`.
///
/// The message is read from the store and not from the published timeline: that one is a page of the channel, and
/// after a reconnect it waits for the removal feeds, so a reaction can be confirmed when no timeline holds its message.
/// Nothing of the message is shown here, so the removal feed's gate ([`Inner::stored_access`]) is not asked: it waits
/// after every ready, when this runs.
///
/// w2-bot-review I-B2 (Jonas: "Bot messages only"): only a reaction on a panel is sent in plaintext (emoji and panel
/// seq). Every other one stays inside the MLS group.
pub(crate) fn on_posted(
    inner: &Arc<Inner>,
    group: [u8; 16],
    kind: u8,
    target: Option<[u8; 16]>,
    body: String,
    event_seq: u64,
) {
    let Some(target) = target.filter(|_| kind == REACT_ON || kind == REACT_OFF) else {
        return;
    };
    let weak = Arc::downgrade(inner);
    drop(inner.spawn(async move {
        let Some(inner) = weak.upgrade() else {
            return Ok(());
        };
        let rows = inner.engine().groups().await;
        let Some(row) = rows.iter().find(|r| r.group_id == group) else {
            return Ok(());
        };
        let (Some(own), Some(community)) = (inner.own(), row.community_id) else {
            return Ok(());
        };
        let core = inner.engine().core().clone();
        let read = try_core(&core, move |c| {
            let raw = Zeroizing::new(c.thread_timeline(&group, &target, 0, 1).ok()?);
            // The Bot user this device pinned for the community (the web's `core.botUserPinned`).
            Some((
                Target::of_thread(&raw)?,
                c.bot_user_pinned(&community).ok().flatten(),
            ))
        })
        .await;
        let Ok(Some((target, bot_user))) = read else {
            return Ok(());
        };
        if let Some(action) = action_of(row, own, kind, &target, &body, event_seq) {
            let panel = target.is_panel(bot_user);
            arrived(&inner, &per_client(&inner), action, panel).await;
        }
        Ok(())
    }));
}

/// A confirmed action: stored in the place of its entry's older one, or dropped when a newer one was seen; then the
/// queue runs. Checked and written in one core call, so two that arrive together cannot pass each other.
///
/// `panel` says that the message is known to be a panel ([`Target::is_panel`]). When it is not (this device has no Bot
/// pinned, say), an action stored for the entry says so just as well: it is replaced, and otherwise nothing is stored.
async fn arrived<H: Host>(
    host: &Arc<H>,
    pc: &Arc<PerClient>,
    mut action: PendingAction,
    panel: bool,
) {
    action.confirmed = Some(host.now());
    let (Some((entry, seq)), Some((user, device))) = (action.place(), host.own()) else {
        return;
    };
    let json = serde_json::to_string(&action).unwrap_or_default();
    let queue = pc.clone();
    host.rows(move |rows| {
        let mut turns = lock(&queue.turns);
        if turns.newest.get(&entry).is_some_and(|n| *n >= seq) {
            return;
        }
        let stored: Vec<(String, u64)> = pending_of(&rows.read().unwrap_or_default())
            .into_iter()
            .filter_map(|(key, a)| {
                let (e, s) = a.filter(|a| a.valid_for(user, device))?.place()?;
                (e == entry).then_some((key, s))
            })
            .collect();
        if stored.iter().any(|(_, s)| *s > seq) || (stored.is_empty() && !panel) {
            return;
        }
        let key = entry.key();
        turns.waiting.remove(&entry);
        // Also when the write fails: the older action must not be sent after this one was made.
        turns.newest.insert(entry, seq);
        if rows.put(&key, &json) {
            for (old, _) in stored.iter().filter(|(k, _)| *k != key) {
                rows.remove(old);
            }
        }
    })
    .await;
    drain(host, pc).await;
}

/// Every gateway ready: no action waits any more, and every stored one of this device is sent again, in order; one of
/// another account or device, or a malformed one, is deleted.
pub(crate) fn on_ready(inner: &Arc<Inner>) {
    let pc = per_client(inner);
    ready(&pc);
    let weak = Arc::downgrade(inner);
    drop(inner.spawn(async move {
        if let Some(inner) = weak.upgrade() {
            drain(&inner, &pc).await;
        }
        Ok(())
    }));
}

fn ready(pc: &PerClient) {
    let mut turns = lock(&pc.turns);
    turns.readies += 1;
    turns.slow = false;
    turns.waiting.clear();
}

/// Sends the stored actions until none is left that may be sent now, or until an answer says that none can be. The
/// members of a community are read back once none of its actions is left to send, and no send waits for that.
async fn drain<H: Host>(host: &Arc<H>, pc: &Arc<PerClient>) {
    let mut applied: HashSet<CommunityId> = HashSet::new();
    {
        let _one_at_a_time = pc.sending.lock().await;
        loop {
            let step = next(host, pc).await.unwrap_or_default();
            applied.retain(|c| {
                let more = step.open.contains(c);
                if !more {
                    read_back(host, pc, *c);
                }
                more
            });
            let Some(sending) = step.sending else {
                break;
            };
            let answer = host.send(&sending.action).await;
            let none_can = answer
                .as_ref()
                .is_err_and(|e| e.code != LOCAL_REFUSAL && on_refusal(e) == Fate::Keep);
            if answer.is_ok() {
                applied.extend(sending.action.community());
            }
            settle(host, pc, sending, answer).await;
            if none_can {
                break;
            }
        }
    }
    for community in applied {
        read_back(host, pc, community);
    }
}

/// Reads the members of `community` back in a task of its own. One read at a time: what is applied during one is read
/// by one more after it, however many there were.
fn read_back<H: Host>(host: &Arc<H>, pc: &Arc<PerClient>, community: CommunityId) {
    {
        let mut turns = lock(&pc.turns);
        if let Some(again) = turns.reading.get_mut(&community) {
            *again = true;
            return;
        }
        turns.reading.insert(community, false);
    }
    let (host, pc) = (host.clone(), pc.clone());
    tokio::spawn(async move {
        loop {
            host.applied(community).await;
            let mut turns = lock(&pc.turns);
            if turns.reading.insert(community, false) != Some(true) {
                turns.reading.remove(&community);
                return;
            }
        }
    });
}

/// What [`next`] found.
#[derive(Default)]
struct Step {
    sending: Option<Sending>,
    /// The communities with an action that may be sent now, `sending`'s included.
    open: HashSet<CommunityId>,
}

/// An action on its way to the instance.
struct Sending {
    action: PendingAction,
    entry: Entry,
    event_seq: u64,
    /// How many times it was sent before.
    attempt: u32,
    /// [`Turns::readies`] when it was sent.
    readies: u64,
}

/// The next action to send, read from the store each time. The rows that are never sent (malformed, another device's,
/// superseded by a newer action of their entry, or too old) are deleted here, and nothing is said about them.
async fn next<H: Host>(host: &Arc<H>, pc: &Arc<PerClient>) -> Option<Step> {
    let (user, device) = host.own()?;
    let now = host.now();
    let queue = pc.clone();
    host.rows(move |rows| {
        let stored = pending_of(&rows.read()?);
        let mut turns = lock(&queue.turns);
        let mut newest: HashMap<Entry, (u64, String, PendingAction)> = HashMap::new();
        let mut never = Vec::new();
        for (key, action) in stored {
            let placed = action
                .filter(|a| a.valid_for(user, device))
                .and_then(|a| a.place().map(|(entry, seq)| (entry, seq, a)));
            let Some((entry, seq, action)) = placed else {
                never.push(key);
                continue;
            };
            let superseded = turns.newest.get(&entry).is_some_and(|n| *n > seq)
                || newest.get(&entry).is_some_and(|(s, ..)| *s >= seq);
            if superseded {
                never.push(key);
            } else if let Some((_, older, _)) = newest.insert(entry, (seq, key, action)) {
                never.push(older);
            }
        }
        // After the newest were found: one that is too old still supersedes the older ones of its entry.
        newest.retain(|entry, (seq, key, action)| {
            if action.confirmed.is_none() {
                action.confirmed = Some(now);
                rows.put(key, &serde_json::to_string(action).unwrap_or_default());
            }
            let expired = action.expired(now);
            if expired {
                never.push(key.clone());
                turns.newest.insert(entry.clone(), *seq);
                turns.waiting.remove(entry);
            }
            !expired
        });
        for key in never {
            rows.remove(&key);
        }
        newest.retain(|entry, (seq, ..)| {
            let waiting = turns.waiting.get(entry);
            waiting.is_none_or(|t| t.when == When::Now || t.event_seq != *seq)
        });
        let open = newest
            .values()
            .filter_map(|(.., action)| action.community())
            .collect();
        // By group, then by the group's own count. The order of the groups themselves means nothing.
        let first = newest
            .into_iter()
            .min_by(|(a, (s, ..)), (b, (t, ..))| (&a.group, s).cmp(&(&b.group, t)));
        let Some((entry, (event_seq, _, action))) = first else {
            return Some(Step::default());
        };
        turns.newest.insert(entry.clone(), event_seq);
        let attempt = turns
            .waiting
            .get(&entry)
            .filter(|t| t.event_seq == event_seq)
            .map_or(0, |t| t.attempt);
        let sending = Some(Sending {
            action,
            entry,
            event_seq,
            attempt,
            readies: turns.readies,
        });
        Some(Step { sending, open })
    })
    .await
    .flatten()
}

/// What an answer does to the action it is for ([`on_refusal`]). A newer action of the entry, stored while this one was
/// in flight, is left alone; this one is then neither kept nor retried.
async fn settle<H: Host>(
    host: &Arc<H>,
    pc: &Arc<PerClient>,
    sent: Sending,
    answer: Result<(), ApiError>,
) {
    // Sent before the last ready: that one sends it again at once, and the answer to that send is the one that counts.
    let before_ready = lock(&pc.turns).readies != sent.readies;
    let fate = match &answer {
        Ok(()) => Fate::Delete,
        Err(e) => match on_refusal(e) {
            Fate::Ask if before_ready => Fate::Keep,
            Fate::Ask if sent.action.refusals + 1 >= ASK_LIMIT => Fate::Delete,
            fate => fate,
        },
    };
    let attempt = sent.attempt + 1;
    // The instance's own delay when it is longer than the back-off.
    let hint = answer.as_ref().err().and_then(|e| e.retry_after_ms);
    let hint = Duration::from_millis(hint.unwrap_or(0)).min(SLOW_RETRY);
    let delay = retry_delay(attempt).map(|d| d.max(hint));
    let turn = Turn {
        event_seq: sent.event_seq,
        attempt,
        when: match fate {
            Fate::Retry if delay.is_some() => When::Backoff,
            Fate::Retry | Fate::Keep => When::Slow,
            Fate::Ask | Fate::Delete => When::Ready,
        },
    };
    if fate == Fate::Delete {
        let (queue, entry) = (pc.clone(), sent.entry);
        host.rows(move |rows| {
            let mut turns = lock(&queue.turns);
            let mut deleted = true;
            for (key, action) in pending_of(&rows.read().unwrap_or_default()) {
                let answered = action
                    .and_then(|a| a.place())
                    .is_some_and(|(e, s)| e == entry && s <= turn.event_seq);
                deleted &= !answered || rows.remove(&key);
            }
            if deleted {
                turns.waiting.remove(&entry);
            } else {
                // Still stored: it waits for the next ready, or it would be sent again at once and for ever.
                turns.waiting.insert(entry, turn);
            }
        })
        .await;
        return;
    }
    if fate == Fate::Ask {
        // Counted in the row itself, so the count outlives the app.
        let (entry, mut asked) = (sent.entry.clone(), sent.action.clone());
        asked.refusals += 1;
        let json = serde_json::to_string(&asked).unwrap_or_default();
        host.rows(move |rows| {
            for (key, action) in pending_of(&rows.read().unwrap_or_default()) {
                if action.and_then(|a| a.place()) == Some((entry.clone(), turn.event_seq)) {
                    rows.put(&key, &json);
                }
            }
        })
        .await;
    }
    // With the socket down nothing is armed: the ready that ends that sends every stored action.
    let online = host.online();
    let start_slow = {
        let mut turns = lock(&pc.turns);
        // A newer action is stored, or a ready came meanwhile and sends every stored action again.
        if turns.readies != sent.readies
            || turns
                .newest
                .get(&sent.entry)
                .is_some_and(|n| *n > sent.event_seq)
        {
            return;
        }
        turns.waiting.insert(sent.entry.clone(), turn);
        online && turn.when == When::Slow && !std::mem::replace(&mut turns.slow, true)
    };
    if start_slow {
        slow_retries(host, pc, sent.readies);
    }
    if online
        && turn.when == When::Backoff
        && let Some(delay) = delay
    {
        retry_after(host, pc, sent.entry, turn, sent.readies, delay);
    }
}

/// Every [`SLOW_RETRY`], lets the actions that wait for it be sent again, until none does, the socket is down or a ready
/// came. One task per client: [`Turns::slow`]. An answer about the connection ends that round with one request
/// ([`drain`]), and the action it was for waits for the next.
fn slow_retries<H: Host>(host: &Arc<H>, pc: &Arc<PerClient>, readies: u64) {
    let (weak, pc) = (Arc::downgrade(host), pc.clone());
    let task: Pin<Box<dyn Future<Output = ()> + Send>> = Box::pin(async move {
        loop {
            tokio::time::sleep(SLOW_RETRY).await;
            let Some(host) = weak.upgrade() else {
                return;
            };
            let online = host.online();
            {
                let mut turns = lock(&pc.turns);
                if turns.readies != readies {
                    return;
                }
                let mut any = false;
                for turn in turns.waiting.values_mut().filter(|_| online) {
                    if turn.when == When::Slow {
                        turn.when = When::Now;
                    }
                    any |= turn.when == When::Now;
                }
                if !any {
                    turns.slow = false;
                    return;
                }
            }
            drain(&host, &pc).await;
        }
    });
    tokio::spawn(task);
}

/// Lets `turn` be sent again after `delay`, unless it was replaced or a ready came by then.
fn retry_after<H: Host>(
    host: &Arc<H>,
    pc: &Arc<PerClient>,
    entry: Entry,
    turn: Turn,
    readies: u64,
    delay: Duration,
) {
    let (weak, pc) = (Arc::downgrade(host), pc.clone());
    let task: Pin<Box<dyn Future<Output = ()> + Send>> = Box::pin(async move {
        tokio::time::sleep(delay).await;
        let Some(host) = weak.upgrade().filter(|h| h.online()) else {
            return;
        };
        {
            let mut turns = lock(&pc.turns);
            if turns.readies != readies {
                return;
            }
            match turns.waiting.get_mut(&entry) {
                Some(t) if *t == turn => t.when = When::Now,
                _ => return,
            }
        }
        drain(&host, &pc).await;
    });
    tokio::spawn(task);
}

/// routes.ts `applyRolePanelReaction`: `POST …/role-panels/{channel}/{message_seq}/reaction [group, event_seq, emoji,
/// enabled]`, no 429 wait, and no 503 wait either: this queue has its own.
async fn apply(inner: &Inner, a: &PendingAction) -> Result<(), ApiError> {
    let (Some(group), Some(event_seq)) = (unhex(&a.group_id), seq_of(&a.event_seq)) else {
        return Err(refusal("E_ROUTE_INPUT", "invalid role panel reaction"));
    };
    if seq_of(&a.message_seq).is_none() || !emoji_ok(&a.emoji) {
        return Err(refusal("E_ROUTE_INPUT", "invalid role panel reaction"));
    }
    let body = Value::Array(vec![
        Value::Bytes(group.to_vec()),
        Value::Uint(event_seq),
        Value::Text(a.emoji.clone()),
        Value::Uint(a.enabled.into()),
    ])
    .encode();
    let args = [&*a.community_id, &a.channel_id, &a.message_seq];
    let call = call_once::<r::ApplyRolePanelReaction>(inner, &args, Some(body), None);
    FIRST_UNAVAILABLE.scope((), call).await.map(|_| ())
}

// ---- publishing a panel ----

/// One role of a panel: the reaction that picks it, the role, and its name as the panel shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanelOption {
    pub emoji: String,
    pub role: RoleId,
    pub name: String,
}

/// Why a panel was not published and registered.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PanelError {
    /// No channel, no role, an empty, long, repeated or control-character emoji, or too large a panel
    /// (`admin.bot.rolePanel.invalid`).
    #[error("invalid role panel")]
    Invalid,
    /// No answer in time: the Bot may have posted. Publishing again with the same request id settles it
    /// (`admin.bot.rolePanel.uncertain`, Retry).
    #[error("the role panel's publication is not confirmed")]
    Uncertain { request_id: [u8; 16] },
    /// The Bot answered the publication with a status other than accepted or forbidden (busy, stale, unavailable, …).
    /// Nothing was posted. The web's command handler keeps its attempt (bot-handlers.ts:496), which the Bot would only
    /// answer again; the desktop's command takes it as a refusal with a fresh request instead (Jonas's decision, Task 29
    /// fix round 2), and the Role panels page shows its code like a refusal.
    #[error("the Bot's answer to the role panel was {0}")]
    Status(String),
    /// Refused, by code (`admin.bot.rolePanel.error`).
    #[error("the role panel was refused ({0})")]
    Refused(String),
}

/// The accepted panel message's seq, or the failure of a receipt that cannot be read once the Bot has posted: the panel
/// exists, so the answer is uncertain and a retry under the same request id finishes without posting again
/// (bot-handlers.ts:500-501, R30).
fn receipt_seq(data: &[u8], channel: ChannelId, request_id: [u8; 16]) -> Result<u64, PanelError> {
    accepted_seq(data, channel).ok_or(PanelError::Uncertain { request_id })
}

/// A failure after the Bot posted the panel (the registration's refusal, a timeout or a lost answer): the panel exists, so
/// it is uncertain whatever the code, and a retry under the same request id registers it without posting a second one
/// (bot-handlers.ts:533-535).
fn after_post(request_id: [u8; 16]) -> PanelError {
    PanelError::Uncertain { request_id }
}

/// The CBOR the Bot posts from: `[[emoji, role, name], …]`.
pub fn mappings(options: &[PanelOption]) -> Vec<u8> {
    Value::Array(
        options
            .iter()
            .map(|o| {
                Value::Array(vec![
                    Value::Text(o.emoji.trim().to_owned()),
                    Value::Bytes(o.role.to_vec()),
                    Value::Text(o.name.clone()),
                ])
            })
            .collect(),
    )
    .encode()
}

/// SelfRolesSection.tsx `publishPanel`'s check.
pub fn panel_valid(options: &[PanelOption]) -> bool {
    let mut seen = HashSet::new();
    !options.is_empty()
        && options.len() <= 100
        && options.iter().all(|o| {
            let e = o.emoji.trim();
            emoji_ok(e) && o.name.len() <= NAME_MAX && seen.insert(e.to_owned())
        })
        && mappings(options).len() <= MAPPINGS_MAX
}

/// The accepted panel message `[channel, seq]`: its seq, when it names `channel`.
pub fn accepted_seq(data: &[u8], channel: ChannelId) -> Option<u64> {
    let v = Value::decode(data).ok()?;
    match v.as_array()? {
        [c, s] if c.as_bytes() == Some(&channel.0[..]) => {
            s.as_uint().filter(|n| (1..=SEQ_MAX).contains(n))
        }
        _ => None,
    }
}

/// The role panels area's handle.
#[derive(Clone)]
pub struct RolePanels {
    inner: Arc<Inner>,
    admin: crate::features::bot_admin::BotAdmin,
}

impl Client {
    /// The [`RolePanels`] handle. Hold one per page: a Retry of an unconfirmed publication resends its request.
    pub fn role_panels(&self) -> RolePanels {
        RolePanels {
            inner: self.inner().clone(),
            admin: self.bot_admin(),
        }
    }
}

impl RolePanels {
    /// [`RolePanels::publish`] on the client's runtime, for a view on another executor.
    pub fn publish_job(
        &self,
        community: CommunityId,
        channel: ChannelId,
        options: Vec<PanelOption>,
        request_id: [u8; 16],
    ) -> impl std::future::Future<Output = Result<(), PanelError>> + use<> {
        let this = self.clone();
        let rx = self
            .inner
            .spawn(async move { Ok(this.publish(community, channel, &options, request_id).await) });
        async move {
            match rx.await {
                Ok(Ok(answer)) => answer,
                // The runtime stopped: the Bot may or may not have posted, and the request id settles it.
                _ => Err(PanelError::Uncertain { request_id }),
            }
        }
    }

    /// SelfRolesSection.tsx `publishPanel`: the Bot posts the panel into `channel` (a Bot channel; sealed operation 31 at
    /// revision 0, answered with the accepted message), then the mappings are registered against that message. A Retry
    /// passes the same `request_id`: the Bot answers what it did and never posts a second panel.
    pub async fn publish(
        &self,
        community: CommunityId,
        channel: ChannelId,
        options: &[PanelOption],
        request_id: [u8; 16],
    ) -> Result<(), PanelError> {
        if !panel_valid(options) {
            return Err(PanelError::Invalid);
        }
        let ops = self.admin.operations(community);
        let answer = ops
            .request(BotRequest {
                operation: 31,
                channel: None,
                args: vec![
                    BotArg::Text(channel.hex()),
                    BotArg::Bytes(mappings(options)),
                ],
                revision: Some(0),
                request_id: Some(request_id),
            })
            .await;
        let result = match answer {
            Ok(r) => r,
            Err(OpError::Uncertain { request_id } | OpError::Unreadable { request_id }) => {
                return Err(PanelError::Uncertain { request_id });
            }
            Err(OpError::Refused { code, .. }) => return Err(PanelError::Refused(code)),
            Err(OpError::Invalid) => return Err(PanelError::Invalid),
        };
        if result.status != 0 {
            let code = status_code(result.status).to_owned();
            return Err(if result.status == 2 {
                PanelError::Refused(code)
            } else {
                PanelError::Status(code)
            });
        }
        let seq = receipt_seq(&result.data, channel, request_id)?;
        self.register(community, request_id, channel, seq, options)
            .await
            .map_err(|_| after_post(request_id))
    }

    /// routes.ts `registerRolePanel`: `PUT …/role-panels [request, channel, seq, [[emoji, role], …]]`, acknowledged
    /// with `[request, count]`.
    async fn register(
        &self,
        community: CommunityId,
        request_id: [u8; 16],
        channel: ChannelId,
        seq: u64,
        options: &[PanelOption],
    ) -> Result<(), ApiError> {
        let rows = options
            .iter()
            .map(|o| {
                Value::Array(vec![
                    Value::Text(o.emoji.trim().to_owned()),
                    Value::Bytes(o.role.to_vec()),
                ])
            })
            .collect();
        let body = Value::Array(vec![
            Value::Bytes(request_id.to_vec()),
            Value::Bytes(channel.0.to_vec()),
            Value::Uint(seq),
            Value::Array(rows),
        ])
        .encode();
        let c = community.hex();
        let raw = call_once::<r::RegisterRolePanel>(
            &self.inner,
            &[&c],
            Some(body),
            Some(request_id.to_vec()),
        )
        .await?;
        let ok = Value::decode(&raw).ok().is_some_and(|v| {
            v.as_array().is_some_and(|a| {
                a.len() == 2
                    && a[0].as_bytes() == Some(&request_id[..])
                    && a[1].as_uint() == Some(options.len() as u64)
            })
        });
        if ok {
            Ok(())
        } else {
            Err(refusal(
                "E_CBOR_SHAPE",
                "invalid role panel acknowledgement",
            ))
        }
    }
}

/// SelfRolesSection.tsx `STATUS_CODE`: a sealed answer's v1 status as the code it stands for.
pub fn status_code(status: u8) -> &'static str {
    match status {
        1 => "E_INVALID",
        2 => "E_FORBIDDEN",
        3 => "E_BOT_STALE",
        4 => "E_CONFLICT",
        5 => "E_UNAVAILABLE",
        6 => "E_BUSY",
        7 => "E_NOT_FOUND",
        8 => "E_UPGRADE_REQUIRED",
        9 => "E_INTERNAL",
        _ => "E_UNKNOWN",
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

    use tokio::sync::Semaphore;

    use super::*;
    use crate::state::{DeviceId, UserId};

    const COMMUNITY: CommunityId = CommunityId([0xa1; 16]);
    const GENERAL: ChannelId = ChannelId([0xc3; 16]);
    const GROUP: [u8; 16] = [0x61; 16];
    const ME: UserId = UserId([0x11; 16]);
    const DEVICE: DeviceId = DeviceId([0x12; 16]);
    /// The community's Bot user, the panel's author.
    const BOT: [u8; 16] = [0xb0; 16];

    const OWN: ([u8; 16], [u8; 16]) = (ME.0, DEVICE.0);

    /// #general's text group.
    fn general() -> GroupRow {
        GroupRow {
            group_id: GROUP,
            kind: 0,
            community_id: Some(COMMUNITY.0),
            target_id: GENERAL.0,
            state: 2,
            epoch: 1,
            next_seq: 10,
            proposals_pending: 0,
            pending_commit: false,
        }
    }

    /// The Bot's panel at seq 7.
    fn panel() -> Target {
        Target {
            seq: 7,
            readable: true,
            sender: Some(BOT),
            bot: true,
        }
    }

    /// bot-handlers.ts:498-536: once the Bot has posted the panel, a receipt that cannot be read and any failure of the
    /// registration (a refusal, a timeout, a lost answer) are uncertain under the same request id, never a refusal: a refusal
    /// would let the next publish post a second panel.
    #[test]
    fn a_failure_after_the_post_is_uncertain_under_the_same_request() {
        let request = [0x42; 16];
        let ok = Value::Array(vec![Value::Bytes(GENERAL.0.to_vec()), Value::Uint(7)]).encode();
        assert_eq!(receipt_seq(&ok, GENERAL, request), Ok(7));
        let other = Value::Array(vec![Value::Bytes(vec![9; 16]), Value::Uint(7)]).encode();
        for bad in [&b"\xff\x00"[..], &[][..], &other[..]] {
            assert_eq!(
                receipt_seq(bad, GENERAL, request),
                Err(PanelError::Uncertain {
                    request_id: request
                }),
                "an undecodable or mismatched receipt"
            );
        }
        assert_eq!(
            after_post(request),
            PanelError::Uncertain {
                request_id: request
            },
            "the registration failed after the post"
        );
    }

    #[test]
    fn a_confirmed_reaction_in_a_community_channel_is_an_action_and_nothing_else_is() {
        let of = |kind, emoji: &str| action_of(&general(), OWN, kind, &panel(), emoji, 9);
        assert_eq!(
            of(3, "👍").expect("a reaction"),
            PendingAction {
                community_id: COMMUNITY.hex(),
                channel_id: GENERAL.hex(),
                message_seq: "7".into(),
                group_id: hex(&GROUP),
                event_seq: "9".into(),
                emoji: "👍".into(),
                enabled: true,
                user_id: ME.hex(),
                device_id: DEVICE.hex(),
                refusals: 0,
                confirmed: None,
            }
        );
        assert!(!of(4, "👍").unwrap().enabled);
        // A post, a pin, an edit: not reactions.
        for kind in [0, 1, 2, 5, 6] {
            assert_eq!(of(kind, "👍"), None);
        }
        assert_eq!(of(3, ""), None);
        let dm = GroupRow {
            community_id: None,
            ..general()
        };
        assert_eq!(action_of(&dm, OWN, 3, &panel(), "👍", 9), None, "a DM");
        let call = GroupRow {
            kind: 1,
            ..general()
        };
        assert_eq!(action_of(&call, OWN, 3, &panel(), "👍", 9), None);
    }

    /// w2-bot-review I-B2 (Jonas: "Bot messages only"): only a message the community's Bot authored is a role panel; a
    /// reaction on anybody else's stays E2EE-only.
    #[test]
    fn only_the_communitys_bot_message_is_a_panel() {
        assert!(panel().is_panel(Some(BOT)));
        assert!(!panel().is_panel(None), "no Bot pinned for the community");
        assert!(!panel().is_panel(Some([0x55; 16])), "another Bot user");
        let but = |change: fn(&mut Target)| {
            let mut t = panel();
            change(&mut t);
            t.is_panel(Some(BOT))
        };
        assert!(!but(|t| t.readable = false), "unreadable or deleted");
        assert!(!but(|t| t.bot = false), "without a Bot credential");
        assert!(!but(|t| t.sender = Some([0x22; 16])), "another user's");
        assert!(!but(|t| t.sender = None), "no sender");
    }

    /// The message a reaction aims at, out of the core's answer for one id.
    #[test]
    fn the_target_is_the_root_the_core_answers() {
        let row = |status: u64, kind: Value| {
            let none = || Value::Array(Vec::new());
            Value::Array(vec![
                Value::Uint(7),
                Value::Uint(1),
                Value::Uint(1),
                Value::Uint(status),
                Value::Text(String::new()),
                Value::Bytes(BOT.to_vec()),
                Value::Bytes(vec![0xb1; 16]),
                kind,
                Value::Null,
                Value::Bytes(vec![0x70; 16]),
                Value::Uint(0),
                Value::Text("a panel".into()),
                Value::Uint(0),
                Value::Null,
                none(),
                Value::Uint(0),
                none(),
                Value::Uint(0),
            ])
        };
        let read = |root: Value| {
            Target::of_thread(&Value::Array(vec![root, Value::Array(Vec::new())]).encode())
        };
        assert_eq!(read(row(0, Value::Uint(1))), Some(panel()));
        assert!(!read(row(2, Value::Uint(1))).unwrap().readable, "deleted");
        assert!(!read(row(0, Value::Uint(0))).unwrap().bot, "a person's");
        assert_eq!(read(Value::Null), None, "not held");
        assert_eq!(Target::of_thread(b"\xff"), None);
    }

    #[test]
    fn stored_actions_read_back_and_only_this_devices_own_are_valid() {
        let a = action_of(&general(), OWN, 3, &panel(), "👍", 9).unwrap();
        let json = serde_json::to_string(&a).unwrap();
        assert!(
            json.contains("\"communityId\"")
                && json.contains("\"eventSeq\":\"9\"")
                && !json.contains("refusals")
                && !json.contains("confirmed"),
            "{json}"
        );
        let settings = Value::Array(vec![
            Value::Array(vec![Value::Text("other".into()), Value::Text("x".into())]),
            Value::Array(vec![
                Value::Text(format!("{PENDING_PREFIX}a")),
                Value::Text(json),
            ]),
            Value::Array(vec![
                Value::Text(format!("{PENDING_PREFIX}b")),
                Value::Text("{not json".into()),
            ]),
        ])
        .encode();
        let read = pending_of(&settings);
        assert_eq!(read.len(), 2);
        assert_eq!(read[0].1.as_ref(), Some(&a));
        assert_eq!(read[1].1, None, "malformed: deleted");
        assert!(a.valid_for(ME.0, DEVICE.0));
        assert!(!a.valid_for([0x99; 16], DEVICE.0), "another account's");
        assert!(!a.valid_for(ME.0, [0x99; 16]), "another device's");
        let mut bad = a.clone();
        bad.message_seq = "0".into();
        assert!(!bad.valid_for(ME.0, DEVICE.0));
        bad.message_seq = "9223372036854775808".into();
        assert!(!bad.valid_for(ME.0, DEVICE.0));
    }

    #[test]
    fn retries_back_off_to_a_bound_and_only_an_outcome_that_may_change_is_retried() {
        assert_eq!(retry_delay(0), None);
        assert_eq!(retry_delay(1), Some(Duration::from_millis(500)));
        assert_eq!(retry_delay(2), Some(Duration::from_secs(1)));
        assert_eq!(retry_delay(5), Some(Duration::from_secs(8)));
        assert_eq!(retry_delay(6), None);
        let e = |status| ApiError::local(status, "E", "");
        for s in [0, 408, 425, 429, 500, 503] {
            assert!(retryable(&e(s)), "{s}");
        }
        for s in [400, 403, 404, 409] {
            assert!(!retryable(&e(s)), "{s}");
        }
    }

    /// Every answer the instance can give a panel action today (internal/api/bot_self_roles.go `rolePanelReaction`, the
    /// session middleware and the socket's request layer before it), and what it does to the stored action.
    #[test]
    fn each_answer_retries_keeps_asks_again_or_deletes() {
        for (status, code, fate) in [
            (0, "E_NETWORK", Fate::Retry),
            (0, "E_OUTCOME_UNKNOWN", Fate::Retry),
            (429, "E_RATE_LIMITED", Fate::Retry),
            (429, "E_BUSY", Fate::Retry),
            (500, "E_INTERNAL", Fate::Retry),
            (503, "E_UNAVAILABLE", Fate::Retry),
            (507, "E_STORAGE_FULL", Fate::Retry),
            (401, "E_UNAUTHENTICATED", Fate::Keep),
            // The request layer's own, once the gateway stopped for good: the session's end is the 401 above, and
            // every other failure of its own has the status 0.
            (426, "E_UPGRADE_REQUIRED", Fate::Keep),
            (0, "E_CORE_STATE", Fate::Retry),
            (0, "E_FRAME_LIMIT", Fate::Retry),
            // A 204 with a body over the route's bound: it was applied.
            (204, "E_BODY_TOO_LARGE", Fate::Delete),
            (403, "E_FACTOR_REQUIRED", Fate::Keep),
            (403, "E_PROVISIONAL_OUTSIDE_PAIRING", Fate::Keep),
            // The device, the event, the mapping, the Bot, the approval, the permission: one code.
            (403, "E_FORBIDDEN", Fate::Ask),
            (400, "E_INVALID_REQUEST", Fate::Delete),
            (404, "E_NOT_FOUND", Fate::Delete),
            (413, "E_TOO_LARGE", Fate::Delete),
            // No answer from the instance: this device could not build the request.
            (refusal(LOCAL_REFUSAL, "").status, LOCAL_REFUSAL, Fate::Keep),
        ] {
            assert_eq!(
                on_refusal(&ApiError::local(status, code, "")),
                fate,
                "{status} {code}"
            );
        }
    }

    #[test]
    fn a_panel_needs_unique_short_emojis_and_its_accepted_message_names_its_channel() {
        let o = |emoji: &str, role: u8| PanelOption {
            emoji: emoji.into(),
            role: [role; 16],
            name: "Readers".into(),
        };
        assert!(panel_valid(&[o("👍", 1), o(" 🎉 ", 2)]));
        assert!(!panel_valid(&[]));
        assert!(!panel_valid(&[o("", 1)]));
        assert!(!panel_valid(&[o("👍", 1), o("👍", 2)]), "repeated");
        assert!(!panel_valid(&[o("a\u{7}", 1)]), "control");
        assert!(!panel_valid(&[o(&"x".repeat(33), 1)]));
        let accepted =
            Value::Array(vec![Value::Bytes(GENERAL.0.to_vec()), Value::Uint(12)]).encode();
        assert_eq!(accepted_seq(&accepted, GENERAL), Some(12));
        assert_eq!(accepted_seq(&accepted, ChannelId([1; 16])), None);
        let zero = Value::Array(vec![Value::Bytes(GENERAL.0.to_vec()), Value::Uint(0)]).encode();
        assert_eq!(accepted_seq(&zero, GENERAL), None);
    }

    // ---- the order of a member's actions ----

    /// The stored settings, in an order a test chooses, with writes that can fail.
    #[derive(Default)]
    struct Store {
        rows: Vec<(String, String)>,
        put_fails: bool,
        remove_fails: bool,
    }

    impl Rows for Store {
        fn read(&self) -> Option<Vec<u8>> {
            let row = |(k, v): &(String, String)| {
                Value::Array(vec![Value::Text(k.clone()), Value::Text(v.clone())])
            };
            Some(Value::Array(self.rows.iter().map(row).collect()).encode())
        }
        fn put(&mut self, key: &str, value: &str) -> bool {
            if self.put_fails {
                return false;
            }
            self.rows.retain(|(k, _)| k != key);
            self.rows.push((key.to_owned(), value.to_owned()));
            true
        }
        fn remove(&mut self, key: &str) -> bool {
            if !self.remove_fails {
                self.rows.retain(|(k, _)| k != key);
            }
            !self.remove_fails
        }
    }

    /// The client, its store and the instance: every action that reaches the instance is written down.
    #[derive(Default)]
    struct Fake {
        store: Mutex<Store>,
        offline: AtomicBool,
        /// The socket takes no requests, though the one in flight is still to be answered.
        down_again: AtomicBool,
        /// Unix seconds.
        clock: AtomicU64,
        /// `(first byte of the group, event_seq)` of each action sent, in order.
        sent: Mutex<Vec<(u8, u64)>>,
        /// The answers to the action of an `event_seq`: the next one each time, and 204 when there is none left.
        answers: Mutex<HashMap<u64, Vec<(u16, &'static str)>>>,
        /// The `retry_after_ms` of every refusal; 0 for none.
        hint: AtomicU64,
        /// The instance answers the action of this `event_seq` only once the gate opens.
        gates: Mutex<HashMap<u64, Arc<Semaphore>>>,
        /// The read-backs begun, and the gate each waits at when there is one.
        applied: AtomicUsize,
        read_gate: Mutex<Option<Arc<Semaphore>>>,
    }

    impl Host for Fake {
        fn own(&self) -> Option<([u8; 16], [u8; 16])> {
            Some((ME.0, DEVICE.0))
        }
        fn online(&self) -> bool {
            !self.offline.load(Ordering::SeqCst) && !self.down_again.load(Ordering::SeqCst)
        }
        fn now(&self) -> u64 {
            self.clock.load(Ordering::SeqCst)
        }
        async fn rows<T: Send + 'static>(
            &self,
            f: impl FnOnce(&mut dyn Rows) -> T + Send + 'static,
        ) -> Option<T> {
            tokio::task::yield_now().await;
            Some(f(&mut *lock(&self.store)))
        }
        async fn send(&self, action: &PendingAction) -> Result<(), ApiError> {
            if self.offline.load(Ordering::SeqCst) {
                return Err(ApiError::local(0, "E_NETWORK", ""));
            }
            let seq = seq_of(&action.event_seq).unwrap();
            lock(&self.sent).push((unhex(&action.group_id).unwrap()[0], seq));
            let gate = lock(&self.gates).get(&seq).cloned();
            if let Some(gate) = gate {
                gate.acquire().await.unwrap().forget();
            }
            let answer = lock(&self.answers)
                .get_mut(&seq)
                .and_then(|a| (!a.is_empty()).then(|| a.remove(0)));
            answer.map_or(Ok(()), |(status, code)| {
                let hint = Some(self.hint.load(Ordering::SeqCst)).filter(|ms| *ms > 0);
                Err(ApiError {
                    retry_after_ms: hint,
                    ..ApiError::local(status, code, "")
                })
            })
        }
        async fn applied(self: &Arc<Self>, _: CommunityId) {
            self.applied.fetch_add(1, Ordering::SeqCst);
            let gate = lock(&self.read_gate).clone();
            if let Some(gate) = gate {
                gate.acquire().await.unwrap().forget();
            }
        }
    }

    impl Fake {
        fn answers(&self, seq: u64, statuses: &[u16]) {
            let answers = statuses.iter().map(|status| (*status, "E")).collect();
            lock(&self.answers).insert(seq, answers);
        }
        fn refuses(&self, seq: u64, status: u16, code: &'static str, times: usize) {
            lock(&self.answers).insert(seq, vec![(status, code); times]);
        }
        fn gate(&self, seq: u64) -> Arc<Semaphore> {
            let gate = Arc::new(Semaphore::new(0));
            lock(&self.gates).insert(seq, gate.clone());
            gate
        }
        fn set_online(&self, online: bool) {
            self.offline.store(!online, Ordering::SeqCst);
        }
        /// The event seqs sent so far.
        fn sent(&self) -> Vec<u64> {
            lock(&self.sent).iter().map(|(_, seq)| *seq).collect()
        }
        /// The event seqs stored now, in order.
        fn stored(&self) -> Vec<u64> {
            let mut seqs: Vec<u64> = pending_of(&lock(&self.store).read().unwrap())
                .iter()
                .map(|(_, a)| seq_of(&a.as_ref().unwrap().event_seq).unwrap())
                .collect();
            seqs.sort_unstable();
            seqs
        }
        /// A row as the released app wrote it: keyed by the reaction's own message id.
        fn old_row(&self, msg: u8, action: &PendingAction) {
            let json = serde_json::to_string(action).unwrap();
            let key = format!("{PENDING_PREFIX}{}", hex(&[msg; 16]));
            lock(&self.store).rows.push((key, json));
        }
    }

    /// A reaction (`on`) or its removal with `emoji` on the panel, at `seq` of `group`.
    fn at(group: u8, emoji: &str, seq: u64, on: bool) -> PendingAction {
        PendingAction {
            community_id: COMMUNITY.hex(),
            channel_id: hex(&[group; 16]),
            message_seq: "7".into(),
            group_id: hex(&[group; 16]),
            event_seq: seq.to_string(),
            emoji: emoji.into(),
            enabled: on,
            user_id: ME.hex(),
            device_id: DEVICE.hex(),
            refusals: 0,
            confirmed: None,
        }
    }

    fn world_of() -> (Arc<Fake>, Arc<PerClient>) {
        (Arc::default(), Arc::default())
    }

    /// Lets every task that can run do so, without the clock moving.
    async fn settle() {
        for _ in 0..200 {
            tokio::task::yield_now().await;
        }
    }

    /// The engine confirmed the reaction behind `action`.
    async fn post(host: &Arc<Fake>, pc: &Arc<PerClient>, action: PendingAction) {
        post_on(host, pc, action, true).await;
    }

    /// [`post`], where the message is known to be a panel or not.
    async fn post_on(host: &Arc<Fake>, pc: &Arc<PerClient>, action: PendingAction, panel: bool) {
        let (host, pc) = (host.clone(), pc.clone());
        tokio::spawn(async move { arrived(&host, &pc, action, panel).await });
        settle().await;
    }

    /// The gateway is ready again.
    async fn reconnect(host: &Arc<Fake>, pc: &Arc<PerClient>) {
        host.set_online(true);
        let (host, pc) = (host.clone(), pc.clone());
        ready(&pc);
        tokio::spawn(async move { drain(&host, &pc).await });
        settle().await;
    }

    /// Longer than every retry of one action takes.
    async fn all_retries() {
        for _ in 0..40 {
            tokio::time::sleep(Duration::from_secs(1)).await;
            settle().await;
        }
    }

    /// A member who took the reaction back while offline ends without the role: the older reaction is never sent.
    #[tokio::test(start_paused = true)]
    async fn a_react_taken_back_offline_sends_only_the_removal() {
        let (host, pc) = world_of();
        host.set_online(false);
        post(&host, &pc, at(1, "👍", 5, true)).await;
        post(&host, &pc, at(1, "👍", 6, false)).await;
        assert_eq!(host.stored(), [6], "one action per entry is stored");
        reconnect(&host, &pc).await;
        all_retries().await;
        assert_eq!(host.sent(), [6]);
        assert_eq!(host.stored(), [0u64; 0]);
    }

    #[tokio::test(start_paused = true)]
    async fn of_react_unreact_react_only_the_last_is_sent() {
        let (host, pc) = world_of();
        host.set_online(false);
        for (seq, on) in [(5, true), (6, false), (7, true)] {
            post(&host, &pc, at(1, "👍", seq, on)).await;
        }
        reconnect(&host, &pc).await;
        all_retries().await;
        assert_eq!(host.sent(), [7]);
    }

    #[tokio::test(start_paused = true)]
    async fn actions_on_two_emoji_are_both_sent_in_the_order_they_were_made() {
        let (host, pc) = world_of();
        host.set_online(false);
        post(&host, &pc, at(1, "🎉", 5, true)).await;
        post(&host, &pc, at(1, "👍", 6, true)).await;
        // Ten is after nine: the seqs are compared as numbers.
        post(&host, &pc, at(1, "🐟", 9, true)).await;
        post(&host, &pc, at(1, "🐙", 10, true)).await;
        // As the core lists them: by key.
        lock(&host.store).rows.sort();
        reconnect(&host, &pc).await;
        assert_eq!(host.sent(), [5, 6, 9, 10]);
        assert_eq!(host.applied.load(Ordering::SeqCst), 1, "read back once");
    }

    /// The newer action waits for the answer to the older one, and that answer arms no retry.
    #[tokio::test(start_paused = true)]
    async fn a_newer_action_waits_for_the_one_in_flight_and_ends_its_retries() {
        let (host, pc) = world_of();
        host.answers(5, &[503]);
        let gate = host.gate(5);
        post(&host, &pc, at(1, "👍", 5, true)).await;
        post(&host, &pc, at(1, "👍", 6, false)).await;
        tokio::time::sleep(Duration::from_secs(30)).await;
        settle().await;
        assert_eq!(host.sent(), [5], "the older one has no answer yet");
        gate.add_permits(1);
        settle().await;
        assert_eq!(host.sent(), [5, 6]);
        all_retries().await;
        assert_eq!(host.sent(), [5, 6], "the older one is not sent again");
        assert_eq!(host.stored(), [0u64; 0]);
    }

    /// The older action was refused for now and waits for its retry when the newer one comes.
    #[tokio::test(start_paused = true)]
    async fn a_newer_action_replaces_one_that_waits_for_its_retry() {
        let (host, pc) = world_of();
        host.answers(5, &[429]);
        post(&host, &pc, at(1, "👍", 5, true)).await;
        post(&host, &pc, at(1, "👍", 6, false)).await;
        assert_eq!(host.sent(), [5, 6]);
        all_retries().await;
        assert_eq!(host.sent(), [5, 6]);
    }

    /// The order the store lists the rows in has no part in the order they are sent in. The rows are the released app's,
    /// keyed by the event, with several for one entry: they are read, put in order and sent after an upgrade.
    #[tokio::test(start_paused = true)]
    async fn rows_of_the_released_app_are_sent_in_order_whatever_order_they_are_listed_in() {
        let rows = [
            at(1, "👍", 5, true),
            at(1, "🎉", 6, true),
            at(1, "👍", 8, false),
            at(1, "🐟", 10, true),
        ];
        for order in [[0, 1, 2, 3], [3, 2, 1, 0], [2, 0, 3, 1], [1, 3, 0, 2]] {
            let (host, pc) = world_of();
            for i in order {
                host.old_row(i as u8, &rows[i]);
            }
            reconnect(&host, &pc).await;
            assert_eq!(host.sent(), [6, 8, 10], "listed {order:?}");
            assert_eq!(host.stored(), [0u64; 0], "listed {order:?}");
        }
    }

    /// A newer action takes the place of the released app's rows for its entry, and of no other entry's.
    #[tokio::test(start_paused = true)]
    async fn a_newer_action_replaces_the_rows_of_the_released_app_for_its_entry() {
        let (host, pc) = world_of();
        host.set_online(false);
        host.old_row(1, &at(1, "👍", 3, true));
        host.old_row(2, &at(1, "👍", 4, false));
        host.old_row(3, &at(1, "🎉", 5, true));
        post(&host, &pc, at(1, "👍", 6, true)).await;
        assert_eq!(host.stored(), [5, 6]);
        reconnect(&host, &pc).await;
        assert_eq!(host.sent(), [5, 6]);
    }

    /// Two confirmations race through their own tasks: the older one coming last is dropped, while the newer one is
    /// stored and also once it was sent and deleted.
    #[tokio::test(start_paused = true)]
    async fn an_older_action_that_comes_late_is_dropped() {
        let (host, pc) = world_of();
        host.set_online(false);
        post(&host, &pc, at(1, "👍", 6, false)).await;
        post(&host, &pc, at(1, "👍", 5, true)).await;
        assert_eq!(host.stored(), [6]);
        reconnect(&host, &pc).await;
        assert_eq!(host.sent(), [6]);
        assert_eq!(host.stored(), [0u64; 0]);
        post(&host, &pc, at(1, "👍", 4, true)).await;
        all_retries().await;
        reconnect(&host, &pc).await;
        assert_eq!(host.sent(), [6], "the newer one was already applied");
    }

    /// An answer that ends an action, applied or refused, deletes that action and not the newer one stored meanwhile.
    #[tokio::test(start_paused = true)]
    async fn an_answer_deletes_only_the_action_it_is_for() {
        for refused in [&[404][..], &[]] {
            let (host, pc) = world_of();
            host.answers(5, refused);
            let (older, newer) = (host.gate(5), host.gate(6));
            post(&host, &pc, at(1, "👍", 5, true)).await;
            post(&host, &pc, at(1, "👍", 6, false)).await;
            older.add_permits(1);
            settle().await;
            assert_eq!(host.sent(), [5, 6]);
            assert_eq!(host.stored(), [6], "stored until its own answer");
            newer.add_permits(1);
            settle().await;
            assert_eq!(host.stored(), [0u64; 0]);
        }
    }

    /// The seqs of two groups are two counts: each group's actions keep their own order, and the same emoji on the same
    /// message seq of another group is another entry, which a higher seq elsewhere does not replace.
    #[tokio::test(start_paused = true)]
    async fn each_groups_actions_keep_that_groups_order() {
        let (host, pc) = world_of();
        host.set_online(false);
        post(&host, &pc, at(2, "👍", 20, true)).await;
        post(&host, &pc, at(1, "👍", 30, true)).await;
        post(&host, &pc, at(2, "🎉", 40, true)).await;
        post(&host, &pc, at(1, "🎉", 10, true)).await;
        reconnect(&host, &pc).await;
        let sent = lock(&host.sent).clone();
        assert_eq!(sent.len(), 4, "{sent:?}");
        for (group, order) in [(1, [10, 30]), (2, [20, 40])] {
            let of: Vec<u64> = sent.iter().filter(|s| s.0 == group).map(|s| s.1).collect();
            assert_eq!(of, order, "group {group}");
        }
    }

    /// An action the instance keeps refusing for now holds back its own entry only, ends after its retries, stays
    /// stored, and is sent again at the next ready.
    #[tokio::test(start_paused = true)]
    async fn a_stuck_action_holds_back_no_other_entry() {
        for status in [429, 503] {
            let (host, pc) = world_of();
            host.answers(5, &[status; 6]);
            post(&host, &pc, at(1, "👍", 5, true)).await;
            post(&host, &pc, at(1, "🎉", 6, true)).await;
            assert_eq!(host.sent(), [5, 6], "{status}");
            all_retries().await;
            assert_eq!(host.sent(), [5, 6, 5, 5, 5, 5, 5], "{status}");
            assert_eq!(host.stored(), [5], "{status}");
            post(&host, &pc, at(1, "🐟", 7, true)).await;
            assert_eq!(host.sent()[7..], [7], "{status}: only the new one");
            reconnect(&host, &pc).await;
            assert_eq!(host.sent()[8..], [5], "{status}");
            assert_eq!(host.stored(), [0u64; 0], "{status}");
        }
    }

    /// The core itself takes the longest key there can be, and lists what was stored.
    #[test]
    fn the_core_stores_an_action_under_its_entry() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        let mut core = ClientCore::open(Arc::new(Mutex::new(conn))).unwrap();
        let mut action = at(1, &"x".repeat(EMOJI_MAX), SEQ_MAX, true);
        action.message_seq = SEQ_MAX.to_string();
        let key = action.place().unwrap().0.key();
        assert_eq!(key.len(), 103);
        let rows: &mut dyn Rows = &mut core;
        assert!(rows.put(&key, &serde_json::to_string(&action).unwrap()));
        assert_eq!(
            pending_of(&rows.read().unwrap()),
            [(key.clone(), Some(action))]
        );
        assert!(rows.remove(&key));
        assert_eq!(pending_of(&rows.read().unwrap()), []);
    }

    /// A ready while an action is in flight, and its answer lost when the socket is down again: the
    /// ready has passed, so the action is sent again at once instead of waiting for another one.
    #[tokio::test(start_paused = true)]
    async fn an_action_lost_around_a_ready_does_not_wait_for_the_next_one() {
        let (host, pc) = world_of();
        host.answers(5, &[0]);
        let gate = host.gate(5);
        post(&host, &pc, at(1, "👍", 5, true)).await;
        reconnect(&host, &pc).await;
        assert_eq!(host.sent(), [5], "never twice at once");
        host.down_again.store(true, Ordering::SeqCst);
        gate.add_permits(2);
        settle().await;
        assert_eq!(host.sent(), [5, 5]);
        assert_eq!(host.stored(), [0u64; 0]);
    }

    /// An answer about the session or the account says nothing about the action: it is not sent again before the next
    /// ready, however many there are, and ends with an answer of its own or a newer action.
    #[tokio::test(start_paused = true)]
    async fn an_action_refused_for_the_session_waits_for_the_ready_that_takes_it() {
        for (status, code) in [(401, "E_UNAUTHENTICATED"), (403, "E_FACTOR_REQUIRED")] {
            let (host, pc) = world_of();
            host.refuses(5, status, code, 6);
            post(&host, &pc, at(1, "👍", 5, false)).await;
            all_retries().await;
            assert_eq!(host.sent(), [5], "{code}: no retry before a ready");
            for _ in 0..5 {
                reconnect(&host, &pc).await;
            }
            assert_eq!(host.sent(), [5; 6], "{code}");
            assert_eq!(host.stored(), [5], "{code}");
            reconnect(&host, &pc).await;
            assert_eq!(host.sent(), [5; 7], "{code}");
            assert_eq!(host.stored(), [0u64; 0], "{code}: taken");

            host.refuses(6, status, code, 1);
            post(&host, &pc, at(1, "👍", 6, true)).await;
            post(&host, &pc, at(1, "👍", 7, false)).await;
            reconnect(&host, &pc).await;
            assert_eq!(host.sent()[7..], [6, 7], "{code}: the newer one ends it");
            assert_eq!(host.stored(), [0u64; 0], "{code}");
        }
    }

    /// `E_FORBIDDEN` may pass (the Bot was not ready) or not (the role left the panel): asked once at each ready, three
    /// times in all, across a restart of the app too.
    #[tokio::test(start_paused = true)]
    async fn a_forbidden_action_is_asked_again_at_two_readies_and_then_deleted() {
        let (host, pc) = world_of();
        host.refuses(5, 403, "E_FORBIDDEN", 1);
        post(&host, &pc, at(1, "👍", 5, false)).await;
        all_retries().await;
        assert_eq!((host.sent(), host.stored()), (vec![5], vec![5]));
        reconnect(&host, &pc).await;
        assert_eq!((host.sent(), host.stored()), (vec![5, 5], vec![]), "passed");

        let (host, pc) = world_of();
        host.refuses(5, 403, "E_FORBIDDEN", 9);
        post(&host, &pc, at(1, "👍", 5, true)).await;
        reconnect(&host, &pc).await;
        assert_eq!((host.sent(), host.stored()), (vec![5, 5], vec![5]));
        let restarted = Arc::default();
        reconnect(&host, &restarted).await;
        assert_eq!((host.sent(), host.stored()), (vec![5; 3], vec![]), "final");
        reconnect(&host, &restarted).await;
        assert_eq!(host.sent(), [5; 3]);
    }

    /// A confirmed change on a message not known to be a panel replaces the action stored for its entry, which proves
    /// that it is one. With none stored it is no action: the reaction stays inside its group.
    #[tokio::test(start_paused = true)]
    async fn a_stored_action_proves_the_panel_for_a_newer_one() {
        let (host, pc) = world_of();
        host.set_online(false);
        post(&host, &pc, at(1, "👍", 5, true)).await;
        post_on(&host, &pc, at(1, "👍", 6, false), false).await;
        post_on(&host, &pc, at(1, "🎉", 7, true), false).await;
        assert_eq!(host.stored(), [6]);
        reconnect(&host, &pc).await;
        assert_eq!(host.sent(), [6]);
    }

    /// The gateway stopped for good (this app is too old, or the session ended): the first answer says it for every
    /// action, so the others are not tried, and all of them are there for the next ready.
    #[tokio::test(start_paused = true)]
    async fn an_answer_about_the_connection_stops_the_queue_and_deletes_nothing() {
        for (status, code) in [(426, "E_UPGRADE_REQUIRED"), (401, "E_UNAUTHENTICATED")] {
            let (host, pc) = world_of();
            host.set_online(false);
            for (seq, emoji) in [(5, "👍"), (6, "🎉"), (7, "🐟")] {
                host.refuses(seq, status, code, 1);
                post(&host, &pc, at(1, emoji, seq, false)).await;
            }
            reconnect(&host, &pc).await;
            all_retries().await;
            assert_eq!(host.sent(), [5], "{code}");
            assert_eq!(host.stored(), [5, 6, 7], "{code}");
            for seq in [6, 7] {
                host.answers(seq, &[]);
            }
            reconnect(&host, &pc).await;
            assert_eq!(host.sent(), [5, 5, 6, 7], "{code}");
            assert_eq!(host.stored(), [0u64; 0], "{code}");
        }
    }

    /// An action is kept 24 hours from its confirmation, by a clock that may be set back. One that the released app
    /// stored has no time, and counts from when it is first read.
    #[tokio::test(start_paused = true)]
    async fn an_action_older_than_a_day_is_deleted_unsent() {
        const NOW: u64 = 1_800_000_000;
        const HOUR: u64 = 60 * 60;
        for (then, sent) in [
            (NOW, true),
            (NOW + 23 * HOUR, true),
            (NOW + 25 * HOUR, false),
            (NOW - 23 * HOUR, true),
            (NOW - 25 * HOUR, false),
        ] {
            for released in [false, true] {
                let (host, pc) = world_of();
                host.clock.store(NOW, Ordering::SeqCst);
                host.refuses(5, 401, "E_UNAUTHENTICATED", 1);
                if released {
                    host.old_row(1, &at(1, "👍", 5, false));
                    reconnect(&host, &pc).await;
                } else {
                    post(&host, &pc, at(1, "👍", 5, false)).await;
                }
                assert_eq!((host.sent(), host.stored()), (vec![5], vec![5]));
                let rows = pending_of(&lock(&host.store).read().unwrap());
                assert_eq!(rows[0].1.as_ref().unwrap().confirmed, Some(NOW));

                host.clock.store(then, Ordering::SeqCst);
                reconnect(&host, &pc).await;
                let all = if sent { vec![5, 5] } else { vec![5] };
                assert_eq!(host.sent(), all, "at {then}, released {released}");
                assert_eq!(host.stored(), [0u64; 0], "at {then}");
            }
        }
    }

    /// The members are read back outside the queue: the next action does not wait for it, and what was applied during
    /// one read is read by one more.
    #[tokio::test(start_paused = true)]
    async fn a_read_of_the_members_holds_no_action_back_and_is_not_repeated_for_each() {
        let (host, pc) = world_of();
        let gate = Arc::new(Semaphore::new(0));
        *lock(&host.read_gate) = Some(gate.clone());
        let reads = || host.applied.load(Ordering::SeqCst);
        post(&host, &pc, at(1, "👍", 5, true)).await;
        assert_eq!(reads(), 1);
        for (seq, on) in [(6, false), (7, true), (8, false)] {
            post(&host, &pc, at(1, "👍", seq, on)).await;
        }
        assert_eq!(host.sent(), [5, 6, 7, 8], "sent while the read runs");
        assert_eq!(reads(), 1);
        gate.add_permits(9);
        settle().await;
        assert_eq!(reads(), 2, "one more for the three");

        host.set_online(false);
        post(&host, &pc, at(1, "👍", 9, true)).await;
        post(&host, &pc, at(1, "🎉", 10, true)).await;
        reconnect(&host, &pc).await;
        assert_eq!(host.sent()[4..], [9, 10]);
        assert_eq!(reads(), 3, "one for the two that were stored");
    }

    /// An `E_FORBIDDEN` for a send from before a ready is not one of the three: the ready sends the action again at
    /// once.
    #[tokio::test(start_paused = true)]
    async fn a_refusal_from_before_a_ready_is_not_counted() {
        let (host, pc) = world_of();
        host.refuses(5, 403, "E_FORBIDDEN", 9);
        let gate = host.gate(5);
        post(&host, &pc, at(1, "👍", 5, false)).await;
        reconnect(&host, &pc).await;
        gate.add_permits(9);
        settle().await;
        assert_eq!((host.sent(), host.stored()), (vec![5; 2], vec![5]));
        reconnect(&host, &pc).await;
        assert_eq!((host.sent(), host.stored()), (vec![5; 3], vec![5]), "two");
        reconnect(&host, &pc).await;
        assert_eq!((host.sent(), host.stored()), (vec![5; 4], vec![]), "three");
    }

    /// A store that takes no writes: an answered action is not sent in a loop, and an action the newer one could not
    /// replace is not sent.
    #[tokio::test(start_paused = true)]
    async fn a_store_that_refuses_writes_neither_loops_nor_sends_a_superseded_action() {
        let (host, pc) = world_of();
        lock(&host.store).remove_fails = true;
        post(&host, &pc, at(1, "👍", 5, true)).await;
        all_retries().await;
        assert_eq!(host.sent(), [5]);

        let (host, pc) = world_of();
        host.set_online(false);
        post(&host, &pc, at(1, "👍", 5, true)).await;
        lock(&host.store).put_fails = true;
        post(&host, &pc, at(1, "👍", 6, false)).await;
        reconnect(&host, &pc).await;
        assert_eq!(host.sent(), [0u64; 0]);
    }

    /// Just past the next slow retry.
    async fn a_slow_retry() {
        tokio::time::sleep(SLOW_RETRY + Duration::from_secs(1)).await;
        settle().await;
    }

    /// A connection that stays up brings no ready. An action whose back-offs are spent is still sent again, until it is
    /// answered.
    #[tokio::test(start_paused = true)]
    async fn an_action_whose_retries_are_spent_is_sent_again_slowly_without_a_ready() {
        let (host, pc) = world_of();
        host.answers(5, &[503; 8]);
        post(&host, &pc, at(1, "👍", 5, true)).await;
        all_retries().await;
        assert_eq!(host.sent(), [5; 6], "the back-offs");
        for (sent, stored) in [(7, vec![5]), (8, vec![5]), (9, vec![])] {
            a_slow_retry().await;
            assert_eq!(host.sent().len(), sent);
            assert_eq!(host.stored(), stored);
        }
        a_slow_retry().await;
        a_slow_retry().await;
        assert_eq!(host.sent(), [5; 9], "answered");
        assert!(!lock(&pc.turns).slow, "the timer ended");
    }

    /// Refused for the connection, the actions cost one request at each slow retry, however many are stored. The first
    /// one accepted lets the others follow.
    #[tokio::test(start_paused = true)]
    async fn a_slow_retry_after_an_answer_about_the_connection_is_one_request() {
        for (status, code) in [
            (401, "E_UNAUTHENTICATED"),
            (426, "E_UPGRADE_REQUIRED"),
            (403, "E_FACTOR_REQUIRED"),
            (403, "E_PROVISIONAL_OUTSIDE_PAIRING"),
        ] {
            let (host, pc) = world_of();
            for (seq, emoji) in [(5, "👍"), (6, "🎉"), (7, "🐟")] {
                host.refuses(seq, status, code, if seq == 5 { 5 } else { 1 });
                post(&host, &pc, at(1, emoji, seq, false)).await;
            }
            // Each was sent as it was made: three wait for one timer.
            assert_eq!(host.sent(), [5, 6, 7], "{code}");
            for round in 1..=4 {
                a_slow_retry().await;
                assert_eq!(host.sent().len(), 3 + round, "{code}: one a round");
                assert_eq!(host.sent().last(), Some(&5), "{code}");
            }
            assert_eq!(host.stored(), [5, 6, 7], "{code}");
            a_slow_retry().await;
            assert_eq!(host.sent()[7..], [5, 6, 7], "{code}");
            assert_eq!(host.stored(), [0u64; 0], "{code}");
        }
    }

    /// While the socket is down there is no slow retry. The ready sends the action, and the timer from before it sends
    /// nothing.
    #[tokio::test(start_paused = true)]
    async fn no_slow_retry_runs_while_the_socket_is_down_or_after_a_ready() {
        let (host, pc) = world_of();
        host.refuses(5, 401, "E_UNAUTHENTICATED", 3);
        post(&host, &pc, at(1, "👍", 5, true)).await;
        host.down_again.store(true, Ordering::SeqCst);
        a_slow_retry().await;
        a_slow_retry().await;
        assert_eq!(host.sent(), [5]);
        assert!(!lock(&pc.turns).slow);

        host.down_again.store(false, Ordering::SeqCst);
        reconnect(&host, &pc).await;
        assert_eq!(host.sent(), [5; 2]);
        tokio::time::sleep(SLOW_RETRY / 2).await;
        reconnect(&host, &pc).await;
        assert_eq!(host.sent(), [5; 3]);
        tokio::time::sleep(SLOW_RETRY * 3 / 4).await;
        settle().await;
        assert_eq!(host.sent(), [5; 3], "the first ready's timer is over");
        a_slow_retry().await;
        assert_eq!(host.sent(), [5; 4]);
    }

    /// The slow retries end with the action's day, and no ready is needed to delete it.
    #[tokio::test(start_paused = true)]
    async fn a_slow_retry_deletes_an_action_whose_day_is_over() {
        let (host, pc) = world_of();
        host.refuses(5, 401, "E_UNAUTHENTICATED", 9);
        post(&host, &pc, at(1, "👍", 5, true)).await;
        host.clock.store(MAX_AGE_S + 1, Ordering::SeqCst);
        a_slow_retry().await;
        assert_eq!((host.sent(), host.stored()), (vec![5], vec![]));
    }

    /// The wait is the larger of the back-off and the instance's own delay.
    #[tokio::test(start_paused = true)]
    async fn a_retry_waits_as_long_as_the_instance_asks() {
        let (host, pc) = world_of();
        host.hint.store(5_000, Ordering::SeqCst);
        host.answers(5, &[503; 5]);
        post(&host, &pc, at(1, "👍", 5, true)).await;
        for (n, wait) in [5_000, 5_000, 5_000, 5_000, 8_000].into_iter().enumerate() {
            tokio::time::sleep(Duration::from_millis(wait - 100)).await;
            settle().await;
            assert_eq!(host.sent().len(), n + 1, "too early");
            tokio::time::sleep(Duration::from_millis(100)).await;
            settle().await;
            assert_eq!(host.sent().len(), n + 2);
        }
    }

    /// The count of `E_FORBIDDEN` answers is the action's own: a newer action of the entry starts at none.
    #[tokio::test(start_paused = true)]
    async fn a_newer_action_is_asked_three_times_of_its_own() {
        let (host, pc) = world_of();
        host.refuses(5, 403, "E_FORBIDDEN", 9);
        host.refuses(6, 403, "E_FORBIDDEN", 9);
        post(&host, &pc, at(1, "👍", 5, true)).await;
        reconnect(&host, &pc).await;
        assert_eq!(host.sent(), [5; 2]);
        post(&host, &pc, at(1, "👍", 6, false)).await;
        reconnect(&host, &pc).await;
        assert_eq!((host.sent().len(), host.stored()), (4, vec![6]), "two");
        reconnect(&host, &pc).await;
        assert_eq!((host.sent().len(), host.stored()), (5, vec![]), "three");
    }

    /// A row of the released app beside one of today's for the same entry, listed either way round: the newer is sent
    /// and the older deleted, whichever form each has.
    #[tokio::test(start_paused = true)]
    async fn of_an_old_and_a_new_row_of_one_entry_the_newer_is_sent() {
        for old_is_newer in [false, true] {
            for old_first in [false, true] {
                let (host, pc) = world_of();
                let (old, new) = if old_is_newer { (6, 5) } else { (5, 6) };
                let new = at(1, "👍", new, false);
                if old_first {
                    host.old_row(1, &at(1, "👍", old, true));
                }
                let key = new.place().unwrap().0.key();
                assert!(lock(&host.store).put(&key, &serde_json::to_string(&new).unwrap()));
                if !old_first {
                    host.old_row(1, &at(1, "👍", old, true));
                }
                reconnect(&host, &pc).await;
                all_retries().await;
                assert_eq!(host.sent(), [6], "{old_is_newer} {old_first}");
                assert_eq!(host.stored(), [0u64; 0], "{old_is_newer} {old_first}");
            }
        }
    }

    // ---- over the client itself ----

    use crate::client::tests::{
        Published, SEED_COMMUNITY, SEED_GROUP, offline_inner, seeded_community_store, seeded_state,
    };
    use crate::sync::requests::script::{Script, refusal as body, response};

    /// The row the core itself stored, read the way [`on_posted`] reads it: an own message, so no panel.
    #[test]
    fn a_target_is_read_from_a_row_of_the_core() {
        let (store, root) = seeded_community_store();
        let core = ClientCore::open(store).unwrap();
        let read = |id: [u8; 16]| {
            Target::of_thread(&core.thread_timeline(&SEED_GROUP, &id, 0, 1).unwrap())
        };
        let own = Target {
            seq: 1,
            readable: true,
            sender: Some([2; 16]),
            bot: false,
        };
        assert_eq!(read(root), Some(own));
        assert_eq!(read([0x99; 16]), None, "not held");
    }

    /// An offline client whose scripted socket is up while its snapshot still says offline, with `actions` stored.
    async fn scripted(
        actions: Vec<PendingAction>,
    ) -> (Arc<Script>, Arc<Inner>, (Published, tempfile::TempDir)) {
        let (inner, published, dir) = offline_inner(seeded_community_store().0, seeded_state());
        let script = Arc::new(Script::default());
        let socket = inner.api().socket();
        socket.attach_sink(Some(script.clone()));
        socket.on_ready("incarnation".into());
        let stored = inner
            .rows(move |rows| {
                actions.iter().all(|a| {
                    let json = serde_json::to_string(a).unwrap();
                    rows.put(&a.place().unwrap().0.key(), &json)
                })
            })
            .await;
        assert_eq!(stored, Some(true));
        (script, inner, (published, dir))
    }

    /// [`seeded_state`]'s member's action in `community`.
    fn seeded(community: [u8; 16], group: u8, seq: u64) -> PendingAction {
        PendingAction {
            community_id: hex(&community),
            user_id: hex(&[2; 16]),
            device_id: hex(&[1; 16]),
            ..at(group, "👍", seq, true)
        }
    }

    /// The first panel action of `community` written at or after request `from`, within a second: its place and its id.
    /// The second is on the paused clock, which stands still during a core call (`spawn_blocking`), so a slow machine
    /// changes nothing.
    async fn action_within_a_second(
        script: &Script,
        community: [u8; 16],
        mut from: usize,
    ) -> (usize, u64) {
        let find = async {
            loop {
                let (id, _) = script.request(from).await;
                let route = script.route(from);
                if route.ends_with("/reaction") && route.contains(&hex(&community)) {
                    return (from, id);
                }
                from += 1;
            }
        };
        tokio::time::timeout(Duration::from_secs(1), find)
            .await
            .expect("an action is sent")
    }

    /// The socket's own word decides whether a retry is armed: after a ready the snapshot can still say offline.
    #[tokio::test(start_paused = true)]
    async fn a_retry_is_armed_while_the_snapshot_still_says_offline() {
        let (script, inner, _keep) = scripted(vec![seeded(SEED_COMMUNITY, 1, 5)]).await;
        assert!(inner.snapshot().connection.status != crate::state::ConnectionStatus::Online);
        let (queue, host) = (per_client(&inner), inner.clone());
        tokio::spawn(async move { drain(&host, &queue).await });
        let (n, id) = action_within_a_second(&script, SEED_COMMUNITY, 0).await;
        let answer = response(id, 500, &body("E_INTERNAL", None));
        inner.api().socket().on_response(&answer);
        let (again, _) = action_within_a_second(&script, SEED_COMMUNITY, n + 1).await;
        assert_eq!(script.route(again), script.route(n));
    }

    /// The Bot of one community is not ready: its action waits as long as the instance said, and the other community's
    /// is applied meanwhile.
    #[tokio::test(start_paused = true)]
    async fn an_action_that_waits_for_its_bot_holds_back_no_other_community() {
        const OTHER: [u8; 16] = [9; 16];
        let actions = vec![seeded(SEED_COMMUNITY, 1, 5), seeded(OTHER, 2, 3)];
        let (script, inner, _keep) = scripted(actions).await;
        let socket = inner.api().socket().clone();
        let (queue, host) = (per_client(&inner), inner.clone());
        tokio::spawn(async move { drain(&host, &queue).await });
        let (n, id) = action_within_a_second(&script, SEED_COMMUNITY, 0).await;
        let refused = tokio::time::Instant::now();
        socket.on_response(&response(id, 503, &body("E_UNAVAILABLE", Some(1_500))));
        let (_, other) = action_within_a_second(&script, OTHER, n + 1).await;
        socket.on_response(&response(other, 204, b""));

        tokio::time::sleep_until(refused + Duration::from_millis(1_000)).await;
        let left = inner.rows(|rows| pending_of(&rows.read().unwrap())).await;
        let left: Vec<String> = left
            .unwrap()
            .into_iter()
            .map(|(_, a)| a.unwrap().community_id)
            .collect();
        assert_eq!(left, [hex(&SEED_COMMUNITY)], "the other is applied");
        let (again, _) = action_within_a_second(&script, SEED_COMMUNITY, n + 1).await;
        assert!(again > n);
        assert!(refused.elapsed() >= Duration::from_millis(1_500));
    }
}
