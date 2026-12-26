//! The queue of panel actions over a fake client.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use tokio::sync::Semaphore;

use super::*;
use crate::state::{ChannelId, DeviceId, UserId};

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
    let read =
        |id: [u8; 16]| Target::of_thread(&core.thread_timeline(&SEED_GROUP, &id, 0, 1).unwrap());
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
