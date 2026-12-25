//! Self-service role panels (Task 28 wave 2, lane B): a member with Manage Roles has the community's Bot post a panel
//! (sealed app operation 31, SelfRolesSection.tsx `publishPanel`), registers its mappings (`register_role_panel`), and
//! every member's confirmed reaction on a message the community's Bot authored is offered to the instance as a panel
//! action (controller.ts `onPosted` → `applyRolePanelReaction`); the instance grants or revokes only for a registered
//! panel. A reaction on any other message is never sent outside its MLS group (w2-bot-review I-B2, "Bot messages only").
//!
//! The action is durable: written to the store's settings (`rolePanel.pending.<group>.<panel seq>.<emoji>`) before it is
//! sent, deleted once the instance answers it definitively, retried with a backoff while the answer may still change,
//! and sent again at every gateway ready (controller.ts `retryPendingRolePanelActions`). Only this account's and this
//! device's own actions are ever sent, and in the order the member made them ([`PerClient`]), which the web did not
//! keep: the instance has no order of its own, so an older reaction sent last would give a dropped role back.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, LazyLock, Mutex, PoisonError, Weak};
use std::time::Duration;

use dilla_core::client::ClientCore;
use serde::{Deserialize, Serialize};

use crate::client::{Client, Inner};
use crate::features::bot_admin::{BotArg, BotRequest, OpError};
use crate::features::members::reload_members;
use crate::features::roles::{call_once, refusal};
use crate::gateway::frames::Value;
use crate::http::routes as r;
use crate::state::roles::RoleId;
use crate::state::{AppState, ChannelId, CommunityId, ConnectionStatus, TimelineItemState, hex};
use crate::sync::api::{ApiError, try_core};

/// controller.ts / settings.ts `PENDING_ROLE_PANEL_ACTION_PREFIX`.
pub const PENDING_PREFIX: &str = "rolePanel.pending.";
/// controller.ts `ROLE_PANEL_ACTION_RETRY_BASE_MS`, `_MAX_MS`, `_LIMIT`.
pub const RETRY_BASE: Duration = Duration::from_millis(500);
pub const RETRY_MAX: Duration = Duration::from_secs(8);
pub const RETRY_LIMIT: u32 = 5;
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

/// controller.ts `onPosted`: the action a confirmed own fold makes, or `None` for anything but a reaction (kind 3 or 4)
/// on a stored message (`target`, its seq known) of a community channel that the community's Bot authored. `group` is
/// the channel's text group, `event_seq` the seq the instance gave the reaction, `bot_user` the Bot user this device
/// pinned for the community.
///
/// w2-bot-review I-B2 (Jonas: "Bot messages only"): only the Bot posts role panels, so only a reaction on a message
/// whose sender credential is a Bot's and whose sender is the pinned Bot user is sent in plaintext (emoji and target
/// seq). Every other reaction stays inside the MLS group.
#[allow(clippy::too_many_arguments)]
pub fn action_of(
    state: &AppState,
    channel: ChannelId,
    group: [u8; 16],
    kind: u8,
    target: Option<[u8; 16]>,
    emoji: &str,
    event_seq: u64,
    bot_user: Option<[u8; 16]>,
) -> Option<PendingAction> {
    if kind != REACT_ON && kind != REACT_OFF {
        return None;
    }
    let target = target?;
    let community = state.channel(channel)?.community_id;
    let item = state
        .timelines
        .get(&channel)?
        .items
        .iter()
        .find(|i| i.msg_id.is_some_and(|m| m.0 == target))?;
    if item.state != TimelineItemState::Ok
        || !item.bot
        || bot_user.is_none()
        || item.sender_user.map(|u| u.0) != bot_user
    {
        return None;
    }
    let message_seq = item.seq?;
    let (user, device) = (state.account.user_id?, state.account.device_id?);
    let action = PendingAction {
        community_id: community.hex(),
        channel_id: channel.hex(),
        message_seq: message_seq.to_string(),
        group_id: hex(&group),
        event_seq: event_seq.to_string(),
        emoji: emoji.to_owned(),
        enabled: kind == REACT_ON,
        user_id: user.hex(),
        device_id: device.hex(),
    };
    action.valid_for(user.0, device.0).then_some(action)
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

/// Only an outcome that may still change is retried; a definitive refusal is final, so it can never become a later
/// grant after the policy or the permissions changed.
pub fn retryable(e: &ApiError) -> bool {
    e.status == 0 || e.status == 408 || e.status == 425 || e.status == 429 || e.status >= 500
}

/// This device refused to build the request (`apply`'s `E_ROUTE_INPUT`): no answer from the instance, so the stored
/// action is neither retried nor deleted (w2-bot-review M-B4: controller.ts deletes only on a `DillaHttpError`).
const LOCAL_REFUSAL: &str = "E_ROUTE_INPUT";

/// What an answer does to a stored action: `Some(true)` retry, `Some(false)` delete, `None` keep as it is.
pub fn on_refusal(e: &ApiError) -> Option<bool> {
    if e.code == LOCAL_REFUSAL {
        None
    } else {
        Some(retryable(e))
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
    fn online(&self) -> bool;
    /// Runs `f` on the stored settings; `None` when the core did not run it.
    fn rows<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut dyn Rows) -> T + Send + 'static,
    ) -> impl Future<Output = Option<T>> + Send;
    fn send(&self, action: &PendingAction) -> impl Future<Output = Result<(), ApiError>> + Send;
    /// The instance applied an action in `community`.
    fn applied(self: &Arc<Self>, community: CommunityId) -> impl Future<Output = ()> + Send;
}

impl Host for Inner {
    fn own(&self) -> Option<([u8; 16], [u8; 16])> {
        let s = self.snapshot();
        Some((s.account.user_id?.0, s.account.device_id?.0))
    }
    fn online(&self) -> bool {
        self.snapshot().connection.status == ConnectionStatus::Online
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

/// An action that was sent and is still stored: it waits, for its retry or for the next ready.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Turn {
    event_seq: u64,
    /// How many times it was sent.
    attempt: u32,
    /// Its retry's time has come.
    due: bool,
}

#[derive(Default)]
struct Turns {
    /// The newest `event_seq` this run has seen of each entry. It outlives the stored row, so an older action that
    /// comes late is dropped also when the newer one was already answered and deleted.
    newest: HashMap<Entry, u64>,
    waiting: HashMap<Entry, Turn>,
    /// How many readies there were: an answer or a retry from before the last one arms nothing.
    readies: u64,
}

/// The queue of one client's actions. The instance keeps no order, so the last action it applies wins, and these two
/// rules make that the member's last one:
///
/// 1. One stored action per [`Entry`]: a newer one replaces it, an older one that comes late is dropped.
/// 2. One send at a time, in each group by ascending `event_seq`. An action that waits for its retry (or, after the
///    last one, for the next ready) holds back nothing but its own entry, and there a newer action replaces it. So an
///    action the instance keeps refusing for now never stops the others.
///
/// A send holds the queue until it is answered or given up; the request layer bounds that.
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
pub(crate) fn on_posted(
    inner: &Arc<Inner>,
    group: [u8; 16],
    _msg: [u8; 16],
    kind: u8,
    target: Option<[u8; 16]>,
    body: String,
    event_seq: u64,
) {
    if (kind != REACT_ON && kind != REACT_OFF) || target.is_none() {
        return;
    }
    let weak = Arc::downgrade(inner);
    drop(inner.spawn(async move {
        let Some(inner) = weak.upgrade() else {
            return Ok(());
        };
        let rows = inner.engine().groups().await;
        let Some(row) = rows.iter().find(|r| r.group_id == group && r.kind == 0) else {
            return Ok(());
        };
        let channel = ChannelId(row.target_id);
        let state = inner.snapshot();
        let Some(community) = state.channel(channel).map(|c| c.community_id) else {
            return Ok(());
        };
        // The Bot user this device pinned for the community (the web's `core.botUserPinned`): only its messages are
        // role panels (w2-bot-review I-B2).
        let core = inner.engine().core().clone();
        let bot_user = try_core(&core, move |c| c.bot_user_pinned(&community.0))
            .await
            .ok()
            .and_then(Result::ok)
            .flatten();
        let Some(action) = action_of(
            &state, channel, group, kind, target, &body, event_seq, bot_user,
        ) else {
            return Ok(());
        };
        arrived(&inner, &per_client(&inner), action).await;
        Ok(())
    }));
}

/// A confirmed action: stored in the place of its entry's older one, or dropped when a newer one was seen; then the
/// queue runs. Checked and written in one core call, so two that arrive together cannot pass each other.
async fn arrived<H: Host>(host: &Arc<H>, pc: &Arc<PerClient>, action: PendingAction) {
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
        if stored.iter().any(|(_, s)| *s > seq) {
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
    turns.waiting.clear();
}

/// Sends the stored actions until none is left that may be sent now.
async fn drain<H: Host>(host: &Arc<H>, pc: &Arc<PerClient>) {
    let _one_at_a_time = pc.sending.lock().await;
    while let Some(sending) = next(host, pc).await {
        let answer = host.send(&sending.action).await;
        settle(host, pc, sending, answer).await;
    }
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
/// or superseded by a newer action of their entry) are deleted here, and nothing is said about them.
async fn next<H: Host>(host: &Arc<H>, pc: &Arc<PerClient>) -> Option<Sending> {
    let (user, device) = host.own()?;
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
        for key in never {
            rows.remove(&key);
        }
        // By group, then by the group's own count. The order of the groups themselves means nothing.
        let (entry, (event_seq, _, action)) = newest
            .into_iter()
            .filter(|(entry, (seq, ..))| {
                turns
                    .waiting
                    .get(entry)
                    .is_none_or(|t| t.due || t.event_seq != *seq)
            })
            .min_by(|(a, (s, ..)), (b, (t, ..))| (&a.group, s).cmp(&(&b.group, t)))?;
        turns.newest.insert(entry.clone(), event_seq);
        let attempt = turns
            .waiting
            .get(&entry)
            .filter(|t| t.event_seq == event_seq)
            .map_or(0, |t| t.attempt);
        Some(Sending {
            action,
            entry,
            event_seq,
            attempt,
            readies: turns.readies,
        })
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
    let retry = match &answer {
        Ok(()) => Some(false),
        Err(e) => on_refusal(e),
    };
    let turn = Turn {
        event_seq: sent.event_seq,
        attempt: sent.attempt + 1,
        due: false,
    };
    if retry == Some(false) {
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
        if answer.is_ok()
            && let Some(c) = unhex(&sent.action.community_id)
        {
            host.applied(CommunityId(c)).await;
        }
        return;
    }
    let online = host.online();
    {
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
    }
    if retry == Some(true)
        && online
        && let Some(delay) = retry_delay(turn.attempt)
    {
        retry_after(host, pc, sent.entry, turn, sent.readies, delay);
    }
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
                Some(t) if *t == turn => t.due = true,
                _ => return,
            }
        }
        drain(&host, &pc).await;
    });
    tokio::spawn(task);
}

/// routes.ts `applyRolePanelReaction`: `POST …/role-panels/{channel}/{message_seq}/reaction [group, event_seq, emoji,
/// enabled]`, no 429 wait.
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
    call_once::<r::ApplyRolePanelReaction>(
        inner,
        &[&a.community_id, &a.channel_id, &a.message_seq],
        Some(body),
        None,
    )
    .await
    .map(|_| ())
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
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use tokio::sync::Semaphore;

    use super::*;
    use crate::state::{
        Channel, ChannelGroupState, DeviceId, MessageId, Timeline, TimelineItem, UserId,
    };

    const COMMUNITY: CommunityId = CommunityId([0xa1; 16]);
    const GENERAL: ChannelId = ChannelId([0xc3; 16]);
    const GROUP: [u8; 16] = [0x61; 16];
    const PANEL: [u8; 16] = [0x70; 16];
    const ME: UserId = UserId([0x11; 16]);
    const DEVICE: DeviceId = DeviceId([0x12; 16]);
    /// The community's Bot user, the panel's author.
    const BOT: [u8; 16] = [0xb0; 16];

    fn world(panel_state: TimelineItemState, seq: Option<u64>) -> AppState {
        let mut s = AppState::default();
        s.account.user_id = Some(ME);
        s.account.device_id = Some(DEVICE);
        s.channels.push(Channel {
            id: GENERAL,
            community_id: COMMUNITY,
            kind: 0,
            mode: 0,
            name: "general".into(),
            topic: String::new(),
            parent_id: None,
            position: 0,
            slowmode: 0,
            text_group_id: None,
            group: ChannelGroupState::default(),
            private: false,
        });
        let mut t = Timeline {
            channel_id: GENERAL,
            group: ChannelGroupState::default(),
            items: Vec::new(),
            has_earlier: false,
        };
        t.items.push(TimelineItem {
            provenance: Default::default(),
            previews: Vec::new(),
            key: "s7".into(),
            state: panel_state,
            reason: String::new(),
            sender_user: Some(UserId([0xb0; 16])),
            sender_device: None,
            own: false,
            bot: true,
            ts: 1,
            body: "React with the matching emoji to choose a role:\n👍 Readers".into(),
            msg_id: Some(MessageId(PANEL)),
            seq,
            edited: false,
            reply: None,
            reactions: Vec::new(),
            pinned: false,
            attachments: Vec::new(),
            mention: false,
            actions: Vec::new(),
        });
        s.timelines.insert(GENERAL, t);
        s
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
    fn a_confirmed_reaction_on_a_stored_message_is_an_action_and_nothing_else_is() {
        let s = world(TimelineItemState::Ok, Some(7));
        let on =
            action_of(&s, GENERAL, GROUP, 3, Some(PANEL), "👍", 9, Some(BOT)).expect("a reaction");
        assert_eq!(
            on,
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
            }
        );
        assert!(
            !action_of(&s, GENERAL, GROUP, 4, Some(PANEL), "👍", 10, Some(BOT))
                .unwrap()
                .enabled
        );
        // A post, a pin, an edit: not reactions.
        for kind in [0, 1, 2, 5, 6] {
            assert_eq!(
                action_of(&s, GENERAL, GROUP, kind, Some(PANEL), "👍", 9, Some(BOT)),
                None
            );
        }
        assert_eq!(
            action_of(&s, GENERAL, GROUP, 3, None, "👍", 9, Some(BOT)),
            None
        );
        assert_eq!(
            action_of(&s, GENERAL, GROUP, 3, Some([1; 16]), "👍", 9, Some(BOT)),
            None,
            "not loaded"
        );
        assert_eq!(
            action_of(
                &s,
                ChannelId([9; 16]),
                GROUP,
                3,
                Some(PANEL),
                "👍",
                9,
                Some(BOT)
            ),
            None,
            "a DM"
        );
        assert_eq!(
            action_of(&s, GENERAL, GROUP, 3, Some(PANEL), "", 9, Some(BOT)),
            None
        );
        let unread = world(TimelineItemState::CannotRead, Some(7));
        assert_eq!(
            action_of(&unread, GENERAL, GROUP, 3, Some(PANEL), "👍", 9, Some(BOT)),
            None
        );
        let pending = world(TimelineItemState::Ok, None);
        assert_eq!(
            action_of(&pending, GENERAL, GROUP, 3, Some(PANEL), "👍", 9, Some(BOT)),
            None
        );
    }

    /// w2-bot-review I-B2 (Jonas: "Bot messages only"): only a reaction on a message the community's Bot authored (a
    /// role panel) is offered to the instance in plaintext; one on anybody else's message stays E2EE-only.
    #[test]
    fn only_a_reaction_on_the_communitys_bot_message_is_an_action() {
        let s = world(TimelineItemState::Ok, Some(7));
        assert!(action_of(&s, GENERAL, GROUP, 3, Some(PANEL), "👍", 9, Some(BOT)).is_some());
        assert_eq!(
            action_of(&s, GENERAL, GROUP, 3, Some(PANEL), "👍", 9, None),
            None,
            "no Bot pinned for the community"
        );
        assert_eq!(
            action_of(
                &s,
                GENERAL,
                GROUP,
                3,
                Some(PANEL),
                "👍",
                9,
                Some([0x55; 16])
            ),
            None,
            "another Bot user than the community's"
        );
        let mut friend = s.clone();
        let item = &mut friend.timelines.get_mut(&GENERAL).unwrap().items[0];
        item.bot = false;
        item.sender_user = Some(UserId([0x22; 16]));
        assert_eq!(
            action_of(&friend, GENERAL, GROUP, 3, Some(PANEL), "🍆", 9, Some(BOT)),
            None,
            "a friend's message"
        );
        let mut claims = s.clone();
        claims.timelines.get_mut(&GENERAL).unwrap().items[0].bot = false;
        assert_eq!(
            action_of(&claims, GENERAL, GROUP, 3, Some(PANEL), "👍", 9, Some(BOT)),
            None,
            "the Bot user's message without a Bot credential"
        );
        let mut posing = s.clone();
        posing.timelines.get_mut(&GENERAL).unwrap().items[0].sender_user = Some(UserId([0x22; 16]));
        assert_eq!(
            action_of(&posing, GENERAL, GROUP, 3, Some(PANEL), "👍", 9, Some(BOT)),
            None,
            "a Bot credential of another user"
        );
    }

    #[test]
    fn stored_actions_read_back_and_only_this_devices_own_are_valid() {
        let s = world(TimelineItemState::Ok, Some(7));
        let a = action_of(&s, GENERAL, GROUP, 3, Some(PANEL), "👍", 9, Some(BOT)).unwrap();
        let json = serde_json::to_string(&a).unwrap();
        assert!(
            json.contains("\"communityId\"") && json.contains("\"eventSeq\":\"9\""),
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
        // w2-bot-review M-B4: a refusal of this device's own (no answer from the instance) is kept, never deleted or
        // retried; the instance's answers are retried or deleted.
        assert_eq!(on_refusal(&refusal(LOCAL_REFUSAL, "")), None);
        assert_eq!(on_refusal(&e(503)), Some(true));
        assert_eq!(on_refusal(&e(0)), Some(true));
        assert_eq!(on_refusal(&e(404)), Some(false));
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
        /// The published snapshot still says offline while the socket already works.
        snapshot_behind: AtomicBool,
        /// `(first byte of the group, event_seq)` of each action sent, in order.
        sent: Mutex<Vec<(u8, u64)>>,
        /// The answers to the action of an `event_seq`: the next one each time, and 204 when there is none left.
        answers: Mutex<HashMap<u64, Vec<u16>>>,
        /// The instance answers the action of this `event_seq` only once the gate opens.
        gates: Mutex<HashMap<u64, Arc<Semaphore>>>,
        applied: AtomicUsize,
    }

    impl Host for Fake {
        fn own(&self) -> Option<([u8; 16], [u8; 16])> {
            Some((ME.0, DEVICE.0))
        }
        fn online(&self) -> bool {
            !self.offline.load(Ordering::SeqCst) && !self.snapshot_behind.load(Ordering::SeqCst)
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
            answer.map_or(Ok(()), |status| Err(ApiError::local(status, "E", "")))
        }
        async fn applied(self: &Arc<Self>, _: CommunityId) {
            self.applied.fetch_add(1, Ordering::SeqCst);
        }
    }

    impl Fake {
        fn answers(&self, seq: u64, statuses: &[u16]) {
            lock(&self.answers).insert(seq, statuses.to_vec());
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
        let (host, pc) = (host.clone(), pc.clone());
        tokio::spawn(async move { arrived(&host, &pc, action).await });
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
        assert_eq!(
            host.applied.load(Ordering::SeqCst),
            4,
            "the roles read back"
        );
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
        for refused in [&[403][..], &[]] {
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

    /// A ready while an action is in flight, and its answer lost before the snapshot shows the new connection: the
    /// ready has passed, so the action is sent again at once instead of waiting for another one.
    #[tokio::test(start_paused = true)]
    async fn an_action_lost_around_a_ready_does_not_wait_for_the_next_one() {
        let (host, pc) = world_of();
        host.answers(5, &[0]);
        let gate = host.gate(5);
        post(&host, &pc, at(1, "👍", 5, true)).await;
        reconnect(&host, &pc).await;
        assert_eq!(host.sent(), [5], "never twice at once");
        host.snapshot_behind.store(true, Ordering::SeqCst);
        gate.add_permits(2);
        settle().await;
        assert_eq!(host.sent(), [5, 5]);
        assert_eq!(host.stored(), [0u64; 0]);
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
}
