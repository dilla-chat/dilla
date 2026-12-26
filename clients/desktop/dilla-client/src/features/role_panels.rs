//! Self-service role panels (Task 28 wave 2, lane B): a member with Manage Roles has the community's Bot post a panel
//! (sealed app operation 31, SelfRolesSection.tsx `publishPanel`), registers its mappings (`register_role_panel`), and
//! every member's confirmed reaction on a message the community's Bot authored is offered to the instance as a panel
//! action (controller.ts `onPosted` → `applyRolePanelReaction`); the instance grants or revokes only for a registered
//! panel. A reaction on any other message is never sent outside its MLS group (w2-bot-review I-B2, "Bot messages
//! only").
//!
//! The action is durable: written to the store's settings (`rolePanel.pending.<group>.<panel seq>.<emoji>`) before it
//! is sent, deleted once the instance answers it definitively, retried with a backoff while the answer may still change
//! ([`Fate`]), then slowly ([`SLOW_RETRY`]), and sent again at every gateway ready (controller.ts
//! `retryPendingRolePanelActions`). Only this account's and this device's own actions are ever sent, and in the order
//! the member made them ([`PerClient`]), which the web did not keep: the instance has no order of its own, so an older
//! reaction sent last would give a dropped role back.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, LazyLock, Mutex, PoisonError, Weak};
use std::time::Duration;

use dilla_core::client::ClientCore;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::client::{Inner, now_s};
use crate::features::members::reload_members;
use crate::features::roles::{call_once, refusal};
use crate::gateway::frames::Value;
use crate::http::routes as r;
use crate::state::messages::decode_timeline;
use crate::state::{CommunityId, hex};
use crate::sync::GroupRow;
use crate::sync::api::{ApiError, try_core};
use crate::sync::requests::FIRST_UNAVAILABLE;

mod publish;

pub use publish::*;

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
/// SelfRolesSection.tsx: an emoji is 1..=32 bytes.
const EMOJI_MAX: usize = 32;
const SEQ_MAX: u64 = i64::MAX as u64;

/// One confirmed reaction waiting for the instance (controller.ts `PendingRolePanelAction`), stored as the web stores
/// it.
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

/// The store's settings `[[k, v], …]` whose key is a pending action: `(key, action)`, the malformed ones as `None`
/// (they are deleted).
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
    /// The word of the socket the actions go over: the snapshot can still say offline when the first answers after a
    /// ready are in.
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

/// Every [`SLOW_RETRY`], lets the actions that wait for it be sent again, until none does, the socket is down or a
/// ready came. One task per client: [`Turns::slow`]. An answer about the connection ends that round with one request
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

#[cfg(test)]
mod tests;
