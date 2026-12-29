//! The engine's event loop against a scripted gateway server: a slow decrypt on a group's lane must never leave a
//! gateway event untaken (the gateway tears the connection down after `ack_timeout` of that, and reconnects).

use std::future::Future;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;

use super::api::{Api, ApiError, CoreHandle, InstanceInfo, with_core};
use super::requests::SocketRequests;
use super::{
    COMMIT_RETRY_MAX, ConnectionEvent, CoreError, Engine, ExpectedGroup, JoinPort, JoinRetry,
    JoinStep, MEMBERSHIP_WAIT, Membership, SyncError, SyncHooks, UNFROZEN_POLL, end_open,
    epoch_moved, feed_unreadable, group_info_epoch, join_named, join_one_again, join_retry,
    open_afresh, open_resync, open_row, wait_unfrozen,
};
use crate::auth::AuthToken;
use crate::gateway::frames::{self, Frame, Op, Value};
use crate::gateway::{GatewayOptions, WsGateway};
use crate::http::ReqwestHttp;
use crate::seams::Gateway;

/// How long each live frame's apply blocks a core thread in this test (0 elsewhere).
static APPLY_DELAY_MS: AtomicU64 = AtomicU64::new(0);

/// Called at the start of every frame job: blocking work on the core, as a slow MLS decrypt is.
pub(super) async fn slow_apply(core: &CoreHandle) {
    let ms = APPLY_DELAY_MS.load(Ordering::Acquire);
    if ms > 0 {
        with_core(core, move |_| std::thread::sleep(Duration::from_millis(ms))).await;
    }
}

struct NoHooks {
    ready: AtomicUsize,
    down: AtomicUsize,
}

impl SyncHooks for NoHooks {
    fn group_changed(&self, _: [u8; 16]) {}
    fn membership(&self, _: [u8; 16], _: Membership) {}
    fn trust_changed(&self) {}
    fn connection(&self, event: ConnectionEvent) {
        match event {
            ConnectionEvent::Ready(_) => self.ready.fetch_add(1, Ordering::AcqRel),
            _ => self.down.fetch_add(1, Ordering::AcqRel),
        };
    }
    fn community_changed(&self, _: [u8; 16]) {}
}

fn frame(op: u8, n: u64, group_id: Option<[u8; 16]>, payload: Vec<Value>) -> Message {
    Message::Binary(
        frames::encode(&Frame {
            op,
            n,
            group_id,
            payload,
        })
        .unwrap()
        .into(),
    )
}

fn hello() -> Message {
    frame(
        Op::HELLO,
        0,
        None,
        vec![
            Value::Array(vec![Value::Uint(10)]),
            Value::Array(vec![Value::Uint(1)]),
            Value::Array(vec![Value::Uint(1)]),
            Value::Uint(400),
            Value::Uint(131_584),
            Value::Bytes(vec![1; 16]),
            Value::Uint(1),
            Value::Uint(50),
            Value::Uint(50),
        ],
    )
}

fn ready() -> Message {
    frame(
        Op::READY,
        1,
        None,
        vec![
            Value::Bytes(vec![2; 16]),
            Value::Bytes(vec![3; 16]),
            Value::Uint(1),
            Value::Bytes(vec![4; 32]),
            Value::Uint(10),
            Value::Uint(1),
            Value::Uint(1),
            Value::Uint(10),
            Value::Array(Vec::new()),
            Value::Bytes(vec![5; 16]),
        ],
    )
}

fn message_ct(seq: u64) -> Message {
    frame(
        Op::MESSAGE_CT,
        seq + 1,
        Some([9; 16]),
        vec![
            Value::Uint(seq),
            Value::Uint(1),
            Value::Bytes(vec![7; 16]),
            Value::Bytes(vec![0; 64]),
            Value::Bytes(vec![8; 32]),
            Value::Uint(1_700_000_000),
        ],
    )
}

/// A gateway server that accepts any number of connections; each gets a hello, a ready after its identify, then
/// `frames` message frames at once; heartbeats are acknowledged. Answers how many connections it accepted.
async fn server(frames: u64) -> (std::net::SocketAddr, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let connections = Arc::new(AtomicUsize::new(0));
    let seen = connections.clone();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            seen.fetch_add(1, Ordering::AcqRel);
            tokio::spawn(async move {
                #[allow(clippy::result_large_err)] // the callback's type is tungstenite's
                fn callback(
                    _: &tokio_tungstenite::tungstenite::handshake::server::Request,
                    mut resp: tokio_tungstenite::tungstenite::handshake::server::Response,
                ) -> Result<
                    tokio_tungstenite::tungstenite::handshake::server::Response,
                    tokio_tungstenite::tungstenite::handshake::server::ErrorResponse,
                > {
                    resp.headers_mut()
                        .insert("sec-websocket-protocol", "dilla.v1".parse().unwrap());
                    Ok(resp)
                }
                let Ok(ws) = tokio_tungstenite::accept_hdr_async(tcp, callback).await else {
                    return;
                };
                let (mut tx, mut rx) = ws.split();
                if tx.send(hello()).await.is_err() {
                    return;
                }
                while let Some(Ok(msg)) = rx.next().await {
                    let Message::Binary(bytes) = msg else {
                        if matches!(msg, Message::Close(_)) {
                            return;
                        }
                        continue;
                    };
                    let Ok(f) = frames::decode(&bytes) else {
                        return;
                    };
                    let mut out = Vec::new();
                    if f.op == Op::IDENTIFY {
                        out.push(ready());
                        out.extend((1..=frames).map(message_ct));
                    } else if f.op == Op::HEARTBEAT {
                        out.push(frame(Op::HEARTBEAT_ACK, 0, None, vec![Value::Uint(1)]));
                    }
                    for m in out {
                        if tx.send(m).await.is_err() {
                            return;
                        }
                    }
                }
            });
        }
    });
    (addr, connections)
}

fn engine(hooks: Arc<NoHooks>) -> Arc<Engine> {
    engine_on(hooks, SocketRequests::new())
}

/// [`engine`] whose socket requests go through `socket` (a test attaches its own sink to it).
fn engine_on(hooks: Arc<NoHooks>, socket: Arc<SocketRequests>) -> Arc<Engine> {
    engine_hooked(hooks, socket)
}

/// [`engine_on`] with hooks of the test's own.
fn engine_hooked(hooks: Arc<dyn SyncHooks>, socket: Arc<SocketRequests>) -> Arc<Engine> {
    engine_and_store(hooks, socket).0
}

/// [`engine_hooked`] and its core's store connection (a test moves a row's state with it).
fn engine_and_store(
    hooks: Arc<dyn SyncHooks>,
    socket: Arc<SocketRequests>,
) -> (Arc<Engine>, Arc<Mutex<rusqlite::Connection>>) {
    let conn = Arc::new(Mutex::new(rusqlite::Connection::open_in_memory().unwrap()));
    let core: CoreHandle = Arc::new(Mutex::new(
        dilla_core::client::ClientCore::open(conn.clone()).unwrap(),
    ));
    let auth = AuthToken::new("token");
    let http = ReqwestHttp::new(
        url::Url::parse(crate::http::UNREACHABLE).unwrap(),
        auth.clone(),
    )
    .unwrap();
    let api = Arc::new(Api::new(
        http,
        socket,
        auth,
        core.clone(),
        Arc::new(|_: &str| {}),
    ));
    let instance = InstanceInfo {
        instance_id: [1; 16],
        generation: 1,
        policy_version: 1,
        external_sender_pub: [0; 32],
    };
    (Engine::new(core, api, hooks, instance), conn)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn slow_decrypt_does_not_reconnect() {
    // Each frame's apply blocks a core thread for 1.5 s, longer than the 1 s the gateway gives an untaken event (in a
    // channel of 4) before it tears the connection down: 12 frames are 18 s of work on the group's lane.
    APPLY_DELAY_MS.store(1500, Ordering::Release);
    let (addr, connections) = server(12).await;
    let hooks = Arc::new(NoHooks {
        ready: AtomicUsize::new(0),
        down: AtomicUsize::new(0),
    });
    let engine = engine(hooks.clone());
    let options = GatewayOptions {
        heartbeat_max: Duration::from_millis(200),
        ack_timeout: Duration::from_millis(1000),
        hello_timeout: Duration::from_secs(5),
        event_capacity: 4,
        extra_roots: Vec::new(),
    };
    let gateway = Arc::new(WsGateway::connect_with(
        url::Url::parse(&format!("http://{addr}")).unwrap(),
        AuthToken::new("token"),
        options,
    ));
    let events = gateway.events();
    engine.set_gateway(Some(gateway.clone()));
    tokio::spawn(engine.clone().run_events(gateway.clone(), events));
    tokio::time::sleep(Duration::from_secs(4)).await;
    APPLY_DELAY_MS.store(0, Ordering::Release);
    assert_eq!(hooks.ready.load(Ordering::Acquire), 1, "one ready");
    assert_eq!(
        hooks.down.load(Ordering::Acquire),
        0,
        "the connection was never torn down"
    );
    assert_eq!(connections.load(Ordering::Acquire), 1, "no reconnect");
    engine.stop();
    gateway.stop();
}

/// Wave 2 H (recovery re-review): a removal feed refused for an unjudged moderator reads the leaves again (controller.ts
/// `onReady`'s `fetchedLeaves.clear()`), and keeps what earlier passes found: a contact not on their list stays so (no
/// Compare, the warning shown) until a pass reads them again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_removal_retry_keeps_the_trust_annotations() {
    let hooks = Arc::new(NoHooks {
        ready: AtomicUsize::new(0),
        down: AtomicUsize::new(0),
    });
    let engine = engine(hooks);
    let user = [7u8; 16];
    engine.trust.lock().await.mark_unlisted_for_test(user);
    let before = super::trust::annotations_of(&engine).await;
    assert!(before.unlisted.contains(&user));
    engine.forget_before_removal_retry().await;
    assert_eq!(
        super::trust::annotations_of(&engine).await,
        before,
        "the annotations are kept"
    );
    engine.stop();
}

/// The trust retry timer (fix round 1, M2): a later due time never replaces an earlier armed one, an earlier one does,
/// and once the engine stopped nothing is armed (the timer registered before is aborted with the rest).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_trust_retry_keeps_the_earliest_due_time_and_none_after_stop() {
    let hooks = Arc::new(NoHooks {
        ready: AtomicUsize::new(0),
        down: AtomicUsize::new(0),
    });
    let engine = engine(hooks);
    let hour = Duration::from_secs(3600);
    let t = tokio::time::Instant::now() + hour;
    engine.arm_trust_retry_for_test(t + Duration::from_secs(60));
    assert_eq!(engine.trust_retry_due(), Some(t + Duration::from_secs(60)));
    engine.arm_trust_retry_for_test(t + Duration::from_secs(120));
    assert_eq!(
        engine.trust_retry_due(),
        Some(t + Duration::from_secs(60)),
        "a later due time never replaces an earlier one"
    );
    engine.arm_trust_retry_for_test(t);
    assert_eq!(engine.trust_retry_due(), Some(t), "an earlier one does");
    engine.stop();
    assert_eq!(engine.trust_retry_due(), None, "stop cancels the timer");
    engine.arm_trust_retry_for_test(t);
    assert_eq!(
        engine.trust_retry_due(),
        None,
        "nothing is armed after stop"
    );
}

// ---- an opened channel's external join refused 425 E_COMMIT_REQUIRED or 422 E_COMMIT_INVALID ----

fn refused(status: u16, code: &str, retry_after_ms: Option<u64>) -> SyncError {
    let mut e = ApiError::local(status, code, "");
    e.retry_after_ms = retry_after_ms;
    SyncError::Api(e)
}

/// 422 `E_COMMIT_INVALID` naming the clause that refused the commit (its fourth field).
fn invalid(rule: &str) -> SyncError {
    let mut e = dilla_core::cbor::Encoder::new();
    e.array(4)
        .text("E_COMMIT_INVALID")
        .text("refused")
        .null()
        .text(rule);
    SyncError::Api(ApiError::from_body(422, &e.into_vec()))
}

/// A freeze waits for a member's commit, at most the instance's hint (its 2 s commit deadline), never longer and never
/// less than one poll; a stale epoch (422) is retried only once the group is known to have moved; a conflict (409) is
/// retried at once; everything else, and every refusal once the tries are spent, is the open's answer.
#[test]
fn an_open_retries_a_freeze_a_conflict_and_a_moved_epoch_within_its_budget() {
    let two = Duration::from_millis(2_000);
    assert_eq!(MEMBERSHIP_WAIT, two);
    assert_eq!(
        join_retry(&refused(425, "E_COMMIT_REQUIRED", Some(2_000)), 1),
        JoinRetry::Unfrozen(two)
    );
    assert_eq!(
        join_retry(&refused(425, "E_COMMIT_REQUIRED", Some(800)), 1),
        JoinRetry::Unfrozen(Duration::from_millis(800))
    );
    assert_eq!(
        join_retry(&refused(425, "E_COMMIT_REQUIRED", Some(60_000)), 1),
        JoinRetry::Unfrozen(two),
        "capped at the commit deadline"
    );
    assert_eq!(
        join_retry(&refused(425, "E_COMMIT_REQUIRED", None), 1),
        JoinRetry::Unfrozen(two)
    );
    assert_eq!(
        join_retry(&refused(425, "E_COMMIT_REQUIRED", Some(0)), 1),
        JoinRetry::Unfrozen(UNFROZEN_POLL)
    );
    // A 422 is retried by its clause, an allowlist: only `epoch` is timing; every other clause judges the commit.
    assert_eq!(join_retry(&invalid("epoch"), 1), JoinRetry::IfMoved);
    assert_eq!(
        join_retry(&invalid("epoch"), COMMIT_RETRY_MAX),
        JoinRetry::Fail
    );
    assert_eq!(
        join_retry(&refused(422, "E_COMMIT_INVALID", None), 1),
        JoinRetry::Fail,
        "no clause named"
    );
    for rule in [
        "external_joiner",
        "structural",
        "external_commit_remove_scope",
        "group_info",
        "group_info_epoch",
        "group_info_signature",
        "add_acl",
        "",
    ] {
        assert_eq!(join_retry(&invalid(rule), 1), JoinRetry::Fail, "{rule:?}");
    }
    // The freeze met inside the commit (a proposal made, or a member online, after the instance's freeze check).
    assert_eq!(
        join_retry(&invalid("outstanding_proposals"), 1),
        JoinRetry::Unfrozen(two)
    );
    assert_eq!(
        join_retry(&invalid("outstanding_proposals"), COMMIT_RETRY_MAX),
        JoinRetry::Fail
    );
    assert_eq!(
        join_retry(&refused(409, "E_COMMIT_CONFLICT", None), 1),
        JoinRetry::Now
    );
    for other in [
        refused(422, "E_INVALID_REQUEST", None),
        refused(425, "E_TOO_EARLY", None),
        refused(403, "E_FORBIDDEN", None),
        refused(409, "E_REMOVE_PENDING", None),
        refused(409, "E_GROUP_CLOSED", None),
        SyncError::Stopped,
        SyncError::ChannelGone,
    ] {
        assert_eq!(join_retry(&other, 1), JoinRetry::Fail, "{other}");
    }
    for spent in [
        refused(425, "E_COMMIT_REQUIRED", Some(2_000)),
        invalid("epoch"),
        invalid("outstanding_proposals"),
        refused(409, "E_COMMIT_CONFLICT", None),
    ] {
        assert_eq!(
            join_retry(&spent, COMMIT_RETRY_MAX),
            JoinRetry::Fail,
            "{spent}: the tries are spent, the refusal is surfaced"
        );
        assert_ne!(join_retry(&spent, COMMIT_RETRY_MAX - 1), JoinRetry::Fail);
    }
}

/// A 422 is retried only when the group is known to be past the epoch the refused commit was staged on: an unreadable
/// epoch, or one that did not move, leaves the refusal as the answer.
#[test]
fn a_stale_epoch_is_retried_only_when_the_group_moved() {
    assert!(epoch_moved(Some(3), Some(4)));
    assert!(!epoch_moved(Some(3), Some(3)));
    assert!(!epoch_moved(Some(3), None));
    assert!(!epoch_moved(None, Some(4)));
    assert!(!epoch_moved(None, None));
}

/// `GET /v1/groups/{id}/info` answers `[epoch, group_info, tree_hash, next_seq]`.
#[test]
fn the_group_info_epoch_is_its_first_field() {
    let mut e = dilla_core::cbor::Encoder::new();
    e.array(4).uint(7).bytes(b"info").bytes(&[0; 32]).uint(12);
    assert_eq!(group_info_epoch(&e.into_vec()), Some(7));
    assert_eq!(group_info_epoch(b"\xff"), None);
    let mut e = dilla_core::cbor::Encoder::new();
    e.array(0);
    assert_eq!(group_info_epoch(&e.into_vec()), None);
}

/// The epoch reads of a frozen-group wait: `answers` in turn (then the last one again), counted.
fn epochs(
    answers: Vec<Option<u64>>,
) -> (
    Arc<AtomicUsize>,
    impl FnMut() -> std::future::Ready<Option<u64>>,
) {
    let reads = Arc::new(AtomicUsize::new(0));
    let counted = reads.clone();
    let read = move || {
        let n = counted.fetch_add(1, Ordering::AcqRel);
        std::future::ready(answers[n.min(answers.len() - 1)])
    };
    (reads, read)
}

/// The freeze ends with a member's commit, usually well before the instance's deadline: the wait reads the epoch every
/// 100 ms and ends at the first read past the staged one (a failed read does not end it), not after the whole hint.
#[tokio::test(start_paused = true)]
async fn a_frozen_wait_ends_when_the_epoch_moves() {
    let (reads, read) = epochs(vec![Some(5), None, Some(5), Some(6)]);
    let start = tokio::time::Instant::now();
    wait_unfrozen(read, Some(5), MEMBERSHIP_WAIT, || false).await;
    assert_eq!(start.elapsed(), UNFROZEN_POLL * 4);
    assert_eq!(reads.load(Ordering::Acquire), 4);
}

/// A freeze nobody lifts is bounded by the hint, one read per poll; then the open stages again (and the next refusal,
/// or the spent budget, answers).
#[tokio::test(start_paused = true)]
async fn a_frozen_wait_is_bounded_by_the_hint() {
    let (reads, read) = epochs(vec![Some(5)]);
    let start = tokio::time::Instant::now();
    wait_unfrozen(read, Some(5), MEMBERSHIP_WAIT, || false).await;
    assert_eq!(start.elapsed(), MEMBERSHIP_WAIT);
    assert_eq!(reads.load(Ordering::Acquire), 20);
    // A hint that is not a whole number of polls ends exactly at the hint.
    let (reads, read) = epochs(vec![Some(5)]);
    let start = tokio::time::Instant::now();
    wait_unfrozen(read, Some(5), Duration::from_millis(250), || false).await;
    assert_eq!(start.elapsed(), Duration::from_millis(250));
    assert_eq!(reads.load(Ordering::Acquire), 3);
}

/// Without a staged epoch there is nothing to compare: the wait is the hint, with no reads. A stopped engine does not
/// wait.
#[tokio::test(start_paused = true)]
async fn a_frozen_wait_without_a_staged_epoch_sleeps_the_hint_and_a_stop_ends_it() {
    let (reads, read) = epochs(vec![Some(6)]);
    let start = tokio::time::Instant::now();
    wait_unfrozen(read, None, MEMBERSHIP_WAIT, || false).await;
    assert_eq!(start.elapsed(), MEMBERSHIP_WAIT);
    assert_eq!(reads.load(Ordering::Acquire), 0);
    let (reads, read) = epochs(vec![Some(5)]);
    let start = tokio::time::Instant::now();
    wait_unfrozen(read, Some(5), MEMBERSHIP_WAIT, || true).await;
    assert_eq!(start.elapsed(), Duration::ZERO);
    assert_eq!(reads.load(Ordering::Acquire), 0);
    // A stop during a wait without a staged epoch ends it at the next poll, not at the hint.
    let (_, read) = epochs(vec![Some(5)]);
    let start = tokio::time::Instant::now();
    wait_unfrozen(read, None, MEMBERSHIP_WAIT, || {
        start.elapsed() >= Duration::from_millis(250)
    })
    .await;
    assert_eq!(start.elapsed(), Duration::from_millis(300));
}

// ---- the open's join loop (`join_named`, `external_join_via`) against a scripted port ----

/// A scripted instance, core and lane for one group: what each step answers, and the steps taken, in order.
struct Script {
    /// The epoch the n-th GroupInfo read answers.
    epoch_at: Box<dyn Fn(usize) -> u64 + Send + Sync>,
    info_reads: AtomicUsize,
    /// What each `POST resync` answers in turn; past the end, `then`.
    posts: Mutex<std::collections::VecDeque<Result<(u64, u64), ApiError>>>,
    then: Box<dyn Fn() -> Result<(u64, u64), ApiError> + Send + Sync>,
    /// A Welcome for this device waits once a GroupInfo read has shown this epoch (the commit that added it).
    welcome_at: Option<u64>,
    welcome_ready: std::sync::atomic::AtomicBool,
    /// That Welcome is applied in the background (a gateway frame) as soon as it waits, not by `read_welcomes`.
    welcome_in_background: bool,
    active: std::sync::atomic::AtomicBool,
    staged: std::sync::atomic::AtomicBool,
    /// The engine stops right after the first `POST resync` ([`JoinPort::join_stopped`] answers true from then on).
    stop_at_post: bool,
    stopped: std::sync::atomic::AtomicBool,
    steps: Mutex<Vec<String>>,
}

impl Script {
    fn new(epoch_at: impl Fn(usize) -> u64 + Send + Sync + 'static) -> Self {
        Self {
            epoch_at: Box::new(epoch_at),
            info_reads: AtomicUsize::new(0),
            posts: Mutex::new(std::collections::VecDeque::new()),
            then: Box::new(|| Ok((1, 1))),
            welcome_at: None,
            welcome_ready: std::sync::atomic::AtomicBool::new(false),
            welcome_in_background: false,
            active: std::sync::atomic::AtomicBool::new(false),
            staged: std::sync::atomic::AtomicBool::new(false),
            stop_at_post: false,
            stopped: std::sync::atomic::AtomicBool::new(false),
            steps: Mutex::new(Vec::new()),
        }
    }

    fn step(&self, s: String) {
        self.steps.lock().unwrap().push(s);
    }

    fn steps(&self) -> Vec<String> {
        self.steps.lock().unwrap().clone()
    }

    fn posts(&self) -> usize {
        self.steps().iter().filter(|s| *s == "post").count()
    }
}

#[async_trait::async_trait]
impl JoinPort for Script {
    fn join_stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }

    async fn read_group_info(&self, _: [u8; 16]) -> Result<Vec<u8>, ApiError> {
        let n = self.info_reads.fetch_add(1, Ordering::AcqRel);
        let epoch = (self.epoch_at)(n);
        if self.welcome_at.is_some_and(|at| epoch >= at) {
            if self.welcome_in_background {
                if !self.active.swap(true, Ordering::AcqRel) {
                    self.step("welcome (background)".into());
                }
            } else {
                self.welcome_ready.store(true, Ordering::Release);
            }
        }
        let mut e = dilla_core::cbor::Encoder::new();
        e.array(4)
            .uint(epoch)
            .bytes(b"info")
            .bytes(&[0; 32])
            .uint(1);
        Ok(e.into_vec())
    }

    async fn read_group_tree(&self, _: [u8; 16]) -> Result<Vec<u8>, ApiError> {
        Ok(b"tree".to_vec())
    }

    async fn stage_external(
        &self,
        _: ExpectedGroup,
        info: Vec<u8>,
        _: Vec<u8>,
    ) -> Result<Vec<u8>, CoreError> {
        assert!(
            !self.staged.swap(true, Ordering::AcqRel),
            "a staged commit is discarded before the next is staged"
        );
        self.step(format!("stage@{}", group_info_epoch(&info).unwrap()));
        Ok(info)
    }

    async fn post_external(&self, _: [u8; 16], body: Vec<u8>) -> Result<(u64, u64), ApiError> {
        assert!(
            self.staged.load(Ordering::Acquire),
            "only a staged commit is posted"
        );
        self.step("post".into());
        if self.stop_at_post {
            self.stopped.store(true, Ordering::Release);
        }
        let _ = body;
        let next = self.posts.lock().unwrap().pop_front();
        next.unwrap_or_else(|| (self.then)())
    }

    async fn discard_staged(&self, _: [u8; 16]) {
        if self.staged.swap(false, Ordering::AcqRel) {
            self.step("discard".into());
        }
    }

    async fn joined(&self, _: [u8; 16], seq: u64) -> Result<(), SyncError> {
        assert!(self.staged.swap(false, Ordering::AcqRel));
        self.step(format!("joined@{seq}"));
        self.active.store(true, Ordering::Release);
        Ok(())
    }

    async fn is_active(&self, _: [u8; 16]) -> bool {
        self.active.load(Ordering::Acquire)
    }

    async fn read_welcomes(&self) {
        if self.welcome_ready.swap(false, Ordering::AcqRel) {
            self.step("welcome".into());
            self.active.store(true, Ordering::Release);
        }
    }

    async fn on_lane<T, F>(&self, _: [u8; 16], job: F) -> T
    where
        T: Send,
        F: std::future::Future<Output = T> + Send,
    {
        job.await
    }

    fn resync_started(&self, _: [u8; 16]) {
        self.step("resyncing".into());
    }

    async fn resync_ended(&self, _: [u8; 16], refusal: Option<&SyncError>) {
        self.step(
            if refusal.is_some() {
                "not-member"
            } else {
                "member"
            }
            .into(),
        );
    }

    async fn resync_withdrawn(&self, _: [u8; 16]) {
        self.step("withdrawn".into());
    }
}

/// The open's loop around `join_named` (open_channel_flow's own, without the local-row and registration arms).
async fn open_named(port: &Script) -> Result<(), SyncError> {
    let eg = ExpectedGroup {
        group_id: [9; 16],
        community_id: Some([8; 16]),
        channel_id: [7; 16],
        policy_version: 1,
    };
    let mut joins = 0;
    for _ in 0..32 {
        match join_named(port, eg, &mut joins).await? {
            JoinStep::Joined => return Ok(()),
            JoinStep::Again => continue,
        }
    }
    panic!("the open's join never ended");
}

fn invalid_api(rule: &str) -> ApiError {
    let SyncError::Api(e) = invalid(rule) else {
        unreachable!()
    };
    e
}

/// (a) A join refused 425 while a member's commit adds this device: the open waits for the epoch to move, reads the
/// Welcome that commit sent, and is in by it. Its refused commit was discarded and never posted again.
#[tokio::test(start_paused = true)]
async fn a_frozen_open_joins_by_the_welcome_of_the_commit_that_ends_the_freeze() {
    // Read 0 stages at epoch 5; the wait's reads see 5, 5, then 6 (the member committed the Add).
    let mut port = Script::new(|n| if n < 3 { 5 } else { 6 });
    port.welcome_at = Some(6);
    port.posts.lock().unwrap().push_back(Err(
        match refused(425, "E_COMMIT_REQUIRED", Some(2_000)) {
            SyncError::Api(e) => e,
            _ => unreachable!(),
        },
    ));
    let start = tokio::time::Instant::now();
    open_named(&port).await.expect("joined");
    assert_eq!(port.steps(), ["stage@5", "post", "discard", "welcome"]);
    assert_eq!(port.posts(), 1, "no second resync");
    assert_eq!(
        start.elapsed(),
        UNFROZEN_POLL * 3,
        "the wait ends with the epoch, not the hint"
    );
}

/// (b) A join refused 422 `epoch` while the group moved stages afresh on the moved group: the refused commit is
/// discarded before the next is staged, and once the tries are spent the last refusal is the open's answer.
#[tokio::test(start_paused = true)]
async fn a_stale_epoch_open_restages_and_surfaces_the_refusal_once_the_budget_is_spent() {
    // Every read shows a newer epoch: each refusal finds the group moved.
    let mut port = Script::new(|n| 10 + n as u64);
    port.then = Box::new(|| Err(invalid_api("epoch")));
    let e = open_named(&port).await.expect_err("refused");
    assert_eq!(e.code(), "E_COMMIT_INVALID");
    let steps = port.steps();
    assert_eq!(port.posts(), COMMIT_RETRY_MAX as usize);
    for (n, chunk) in steps.chunks(3).enumerate() {
        assert!(chunk[0].starts_with("stage@"), "{steps:?}");
        assert_eq!(&chunk[1..], ["post", "discard"], "try {n}: {steps:?}");
    }
    // Each try staged on a newer GroupInfo than the one before it.
    let staged: Vec<u64> = steps
        .iter()
        .filter_map(|s| s.strip_prefix("stage@"))
        .map(|e| e.parse().unwrap())
        .collect();
    assert!(staged.windows(2).all(|w| w[1] > w[0]), "{staged:?}");

    // A re-staged join the instance takes joins.
    let mut port = Script::new(|n| 10 + n as u64);
    port.posts
        .lock()
        .unwrap()
        .push_back(Err(invalid_api("epoch")));
    port.then = Box::new(|| Ok((42, 12)));
    open_named(&port).await.expect("joined");
    assert_eq!(
        port.steps(),
        [
            "stage@10",
            "post",
            "discard",
            "stage@12",
            "post",
            "joined@42"
        ]
    );
}

/// (c) A join the instance refuses for what it is (422 `external_joiner`: a revoked or unlisted device) posts once and
/// is the open's answer, however busy the group; so is a 422 `epoch` from a group that did not move.
#[tokio::test(start_paused = true)]
async fn a_refused_joiner_posts_once_and_surfaces() {
    let mut port = Script::new(|n| 10 + n as u64);
    port.then = Box::new(|| Err(invalid_api("external_joiner")));
    let e = open_named(&port).await.expect_err("refused");
    assert_eq!(e.code(), "E_COMMIT_INVALID");
    assert_eq!(port.steps(), ["stage@10", "post", "discard"]);
    assert_eq!(
        port.info_reads.load(Ordering::Acquire),
        1,
        "nothing read after"
    );

    let mut port = Script::new(|_| 10);
    port.then = Box::new(|| Err(invalid_api("epoch")));
    let e = open_named(&port).await.expect_err("refused");
    assert_eq!(e.code(), "E_COMMIT_INVALID");
    assert_eq!(port.steps(), ["stage@10", "post", "discard"]);
}

/// open_channel_flow's loop over a row that starts in state 3 (needs resync): each step reads the row again (active:
/// state 2, else still 3) and takes `open_row`'s step, until the open is in or refused.
async fn open_needs_resync(port: &Script) -> Result<(), SyncError> {
    let eg = ExpectedGroup {
        group_id: [9; 16],
        community_id: None,
        channel_id: [7; 16],
        policy_version: 1,
    };
    let (mut joins, mut resyncing) = (0, false);
    for _ in 0..32 {
        let state = if port.active.load(Ordering::Acquire) {
            2
        } else {
            3
        };
        match open_row(port, state, eg, &mut joins, &mut resyncing).await? {
            JoinStep::Joined => return Ok(()),
            JoinStep::Again => continue,
        }
    }
    panic!("the open's resync never ended");
}

/// Fix round 1 (review I2): the re-add's Welcome lands as a gateway frame while the open waits out the freeze, so the
/// next step finds the row active (state 2) instead of calling `join_named` again. The open closes the resyncing
/// report it made: the group is not left shown as resyncing after it rejoined.
#[tokio::test(start_paused = true)]
async fn a_needs_resync_open_rejoined_by_a_background_welcome_reports_member() {
    let mut port = Script::new(|n| if n < 2 { 5 } else { 6 });
    port.welcome_at = Some(6);
    port.welcome_in_background = true;
    port.posts.lock().unwrap().push_back(Err(
        match refused(425, "E_COMMIT_REQUIRED", Some(2_000)) {
            SyncError::Api(e) => e,
            _ => unreachable!(),
        },
    ));
    open_needs_resync(&port).await.expect("in by the Welcome");
    assert_eq!(
        port.steps(),
        [
            "resyncing",
            "stage@5",
            "post",
            "discard",
            "welcome (background)",
            "member"
        ]
    );
}

/// Fix round 2 (M1): an open that reported the group resyncing, whose row then went before the next step, joins afresh
/// and is refused 404 (the device was removed during the wait). The report closes as not-member, and the refusal is
/// still the open's answer.
#[tokio::test(start_paused = true)]
async fn a_fresh_join_refused_after_a_resyncing_report_closes_the_report() {
    let mut port = Script::new(|n| 10 + n as u64);
    port.then = Box::new(|| {
        Err(match refused(404, "E_NOT_FOUND", None) {
            SyncError::Api(e) => e,
            _ => unreachable!(),
        })
    });
    let eg = ExpectedGroup {
        group_id: [9; 16],
        community_id: None,
        channel_id: [7; 16],
        policy_version: 1,
    };
    // The open's first step reported resyncing and waited (Again) ...
    let (mut joins, mut resyncing) = (0, true);
    port.resync_started(eg.group_id);
    // ... then the row is gone: the next step joins afresh.
    let e = open_afresh(&port, eg, &mut joins, &mut resyncing)
        .await
        .expect_err("refused");
    assert_eq!(e.api().map(|a| a.status), Some(404));
    assert!(!resyncing, "the report is closed");
    assert_eq!(
        port.steps(),
        ["resyncing", "stage@10", "post", "discard", "not-member"]
    );

    // An open that reported nothing closes nothing.
    let mut port = Script::new(|n| 10 + n as u64);
    port.then = Box::new(|| {
        Err(match refused(404, "E_NOT_FOUND", None) {
            SyncError::Api(e) => e,
            _ => unreachable!(),
        })
    });
    let (mut joins, mut resyncing) = (0, false);
    open_afresh(&port, eg, &mut joins, &mut resyncing)
        .await
        .expect_err("refused");
    assert_eq!(port.steps(), ["stage@10", "post", "discard"]);
}

/// Review minor 2: the refusals a removed member actually gets from the instance (internal/ds resync.go): 404
/// `E_NOT_FOUND` from the ACL, and 409 `E_REMOVE_PENDING` for a pending Remove's target. Each posts once and ends the
/// open not-member, `E_NOT_MEMBER`.
#[tokio::test(start_paused = true)]
async fn a_needs_resync_open_of_a_removed_member_ends_at_once() {
    for (status, code) in [(404, "E_NOT_FOUND"), (409, "E_REMOVE_PENDING")] {
        let mut port = Script::new(|n| 10 + n as u64);
        port.then = Box::new(move || {
            Err(match refused(status, code, None) {
                SyncError::Api(e) => e,
                _ => unreachable!(),
            })
        });
        let e = open_needs_resync(&port).await.expect_err("refused");
        assert_eq!(e.code(), "E_NOT_MEMBER", "{status} {code}");
        assert_eq!(
            port.steps(),
            ["resyncing", "stage@10", "post", "discard", "not-member"],
            "{status} {code}"
        );
    }
}

/// Run 48794135767 (the alpha.31 release gate, `a_re_added_member_named_as_joiner_gets_nothing`): a member re-added to
/// a group DM opens it while his row still needs a resync and the instance's Add of him is not yet committed. His
/// external join is refused 425 (the group is frozen on that Add) and was the open's terminal `E_NOT_MEMBER`. It now
/// waits for the member's commit as a first-time joiner does, then rejoins, reported resyncing once and member at the
/// end.
#[tokio::test(start_paused = true)]
async fn a_needs_resync_open_waits_out_a_freeze_and_rejoins() {
    // Read 0 stages at epoch 5; the wait's reads see 5, then 6 (Ada committed the Add); the next try stages at 6.
    let port = Script::new(|n| if n < 2 { 5 } else { 6 });
    port.posts.lock().unwrap().push_back(Err(
        match refused(425, "E_COMMIT_REQUIRED", Some(2_000)) {
            SyncError::Api(e) => e,
            _ => unreachable!(),
        },
    ));
    open_needs_resync(&port)
        .await
        .expect("the re-added member is in the group again");
    assert_eq!(
        port.steps(),
        [
            "resyncing",
            "stage@5",
            "post",
            "discard",
            "stage@6",
            "post",
            "joined@1",
            "member"
        ]
    );
}

/// The Welcome of the commit that re-added the member is read first: the row is active by it, with no external join.
#[tokio::test(start_paused = true)]
async fn a_needs_resync_open_reads_the_welcome_of_the_re_add_first() {
    let port = Script::new(|_| 6);
    port.welcome_ready.store(true, Ordering::Release);
    open_needs_resync(&port).await.expect("in by the Welcome");
    assert_eq!(port.steps(), ["resyncing", "welcome", "member"]);
    assert_eq!(port.posts(), 0, "no external join");
}

/// A real refusal still ends the open: a device the instance refuses for what it is (422 `external_joiner`) posts once
/// and is not-member, and a group that stays contended is not-member once the tries are spent. Either way the open's
/// answer is `E_NOT_MEMBER` and the staged commit was discarded.
#[tokio::test(start_paused = true)]
async fn a_needs_resync_open_refused_for_good_is_not_member() {
    let mut port = Script::new(|n| 10 + n as u64);
    port.then = Box::new(|| Err(invalid_api("external_joiner")));
    let e = open_needs_resync(&port).await.expect_err("refused");
    assert_eq!(e.code(), "E_NOT_MEMBER");
    assert_eq!(
        port.steps(),
        ["resyncing", "stage@10", "post", "discard", "not-member"]
    );

    let mut port = Script::new(|_| 10);
    port.then = Box::new(|| {
        Err(match refused(409, "E_COMMIT_CONFLICT", None) {
            SyncError::Api(e) => e,
            _ => unreachable!(),
        })
    });
    let e = open_needs_resync(&port).await.expect_err("refused");
    assert_eq!(e.code(), "E_NOT_MEMBER");
    assert_eq!(port.posts(), COMMIT_RETRY_MAX as usize);
    let steps = port.steps();
    assert_eq!(steps.first().map(String::as_str), Some("resyncing"));
    assert_eq!(steps.last().map(String::as_str), Some("not-member"));
    assert_eq!(
        steps.iter().filter(|s| *s == "resyncing").count(),
        1,
        "reported resyncing once per open: {steps:?}"
    );
}

/// The group of the stop tests.
const G: [u8; 16] = [9; 16];

/// Review minor (alpha.32, R6): an open that reported the group resyncing and was then stopped withdraws that report as
/// it ends, so the channel reads its row again instead of showing resyncing until the next ready. The stop is still the
/// open's answer.
#[tokio::test]
async fn a_stopped_open_withdraws_its_resyncing_report() {
    let port = Script::new(|_| 10);
    let answer = end_open(&port, Err(SyncError::Stopped), true, Some(G)).await;
    assert!(matches!(answer, Err(SyncError::Stopped)), "{answer:?}");
    assert_eq!(port.steps(), ["withdrawn"]);
}

/// A stopped open that reported nothing withdraws nothing.
#[tokio::test]
async fn a_stopped_open_without_a_report_withdraws_nothing() {
    let port = Script::new(|_| 10);
    let answer = end_open(&port, Err(SyncError::Stopped), false, Some(G)).await;
    assert!(matches!(answer, Err(SyncError::Stopped)), "{answer:?}");
    assert!(port.steps().is_empty(), "{:?}", port.steps());
}

/// Review M2 (part 1, ruled to widen R6): any ending that left the report open withdraws it, not only a stop: the open's
/// endings outside its join steps (a group it registered itself, `ChannelGone`, `RegisterRace`, a failed read). The
/// answer is unchanged. An ending whose step closed the report (`resyncing` cleared) adds nothing.
#[tokio::test]
async fn an_open_ending_any_way_with_its_report_open_withdraws_it() {
    let endings = || {
        vec![
            Ok(G),
            Err(SyncError::ChannelGone),
            Err(SyncError::RegisterRace),
            Err(SyncError::Api(ApiError::local(0, "E_NETWORK", ""))),
        ]
    };
    for result in endings() {
        let port = Script::new(|_| 10);
        let shown = format!("{result:?}");
        let answer = end_open(&port, result, true, Some(G)).await;
        assert_eq!(format!("{answer:?}"), shown, "the answer is unchanged");
        assert_eq!(port.steps(), ["withdrawn"], "{shown}");
    }
    for result in endings() {
        let port = Script::new(|_| 10);
        let shown = format!("{result:?}");
        let answer = end_open(&port, result, false, Some(G)).await;
        assert_eq!(format!("{answer:?}"), shown);
        assert!(port.steps().is_empty(), "{shown}: {:?}", port.steps());
    }
}

/// A needs-resync open stopped while it waits out a freeze answers `Stopped` and keeps its report open
/// (`resyncing` set): closing it is [`end_open`]'s, which the open's flow runs on that answer.
#[tokio::test(start_paused = true)]
async fn a_stop_inside_a_needs_resync_open_keeps_the_report_for_end_open() {
    let mut port = Script::new(|_| 5);
    port.stop_at_post = true;
    port.posts.lock().unwrap().push_back(Err(
        match refused(425, "E_COMMIT_REQUIRED", Some(2_000)) {
            SyncError::Api(e) => e,
            _ => unreachable!(),
        },
    ));
    let eg = ExpectedGroup {
        group_id: G,
        community_id: None,
        channel_id: [7; 16],
        policy_version: 1,
    };
    let (mut joins, mut resyncing) = (0, false);
    let mut answer = None;
    for _ in 0..32 {
        match open_resync(&port, eg, &mut joins, &mut resyncing).await {
            Ok(JoinStep::Again) => continue,
            other => {
                answer = Some(other);
                break;
            }
        }
    }
    let answer = answer.expect("the open ended");
    assert!(matches!(answer, Err(SyncError::Stopped)), "{answer:?}");
    assert!(resyncing, "the report is left for end_open");
    assert_eq!(port.steps(), ["resyncing", "stage@5", "post", "discard"]);
}

/// An engine whose core holds `G` active (state 2), registered by this device for a channel of a community.
fn engine_with_active_group() -> Arc<Engine> {
    engine_with_active_group_on(SocketRequests::new())
}

/// [`engine_with_active_group`] whose socket requests go through `socket`.
fn engine_with_active_group_on(socket: Arc<SocketRequests>) -> Arc<Engine> {
    engine_with_active_group_hooked(
        Arc::new(NoHooks {
            ready: AtomicUsize::new(0),
            down: AtomicUsize::new(0),
        }),
        socket,
    )
}

/// [`engine_with_active_group_on`] with hooks of the test's own.
fn engine_with_active_group_hooked(
    hooks: Arc<dyn SyncHooks>,
    socket: Arc<SocketRequests>,
) -> Arc<Engine> {
    active_group_and_store(hooks, socket).0
}

/// [`engine_with_active_group_hooked`] and its core's store connection.
fn active_group_and_store(
    hooks: Arc<dyn SyncHooks>,
    socket: Arc<SocketRequests>,
) -> (Arc<Engine>, Arc<Mutex<rusqlite::Connection>>) {
    let (engine, store) = engine_and_store(hooks, socket);
    // The Ed25519 base point: a valid public key for the instance signer.
    let mut signer = [0x66; 32];
    signer[0] = 0x58;
    {
        let mut core = engine.core.lock().unwrap();
        core.signup_begin(&[1; 16]).unwrap();
        core.signup_complete(&[2; 16], "dag", 1_800_000_000, &signer)
            .unwrap();
        core.group_create(&G, Some(&[8; 16]), &[7; 16], 1, &signer)
            .unwrap();
        core.group_registered(&G, 1).unwrap();
    }
    (engine, store)
}

/// Task 5, part 2 (the rejoin race's root cause): a member removed while offline restarts with his row still active
/// (state 2). The ready's catch-up is refused 404 and so is his resync, at its GroupInfo read, before any commit is
/// staged. That refusal left the row active, where one refused at its post leaves it needing a resync (the staged join's
/// discard): so the re-add's Welcome was judged one he already held and deleted, and his open answered joined on the
/// stale row. A refusal that says the device is no longer a member now leaves the row needing a resync. The 409
/// `E_REMOVE_PENDING` case is defensive: the instance answers it to the `POST resync`, whose refusal already left the row
/// in state 3, so an active row does not meet it in practice.
#[tokio::test]
async fn a_resync_refused_as_not_a_member_leaves_the_row_needing_a_resync() {
    for (status, code) in [(404, "E_NOT_FOUND"), (409, "E_REMOVE_PENDING")] {
        let engine = engine_with_active_group();
        assert_eq!(engine.state_of(G).await, Some(2));
        engine.resync_refused(G, &refused(status, code, None)).await;
        assert_eq!(engine.state_of(G).await, Some(3), "{status} {code}");
    }
}

/// A refusal that says nothing about membership (the instance unreachable, a frozen group) keeps a healthy active row.
#[tokio::test]
async fn a_resync_refused_for_another_reason_keeps_the_row_active() {
    for e in [
        refused(0, "E_NETWORK", None),
        refused(425, "E_COMMIT_REQUIRED", Some(2_000)),
        refused(503, "E_UNAVAILABLE", None),
        SyncError::Stopped,
    ] {
        let engine = engine_with_active_group();
        engine.resync_refused(G, &e).await;
        assert_eq!(engine.state_of(G).await, Some(2), "{e:?}");
    }
}

/// An instance that answers every socket request 204 and records its method and route.
struct Deletes {
    socket: Arc<SocketRequests>,
    seen: Mutex<Vec<(String, String)>>,
}

impl super::requests::RequestSink for Deletes {
    fn send_now(&self, frame: Vec<u8>) -> Result<(), crate::seams::GatewayError> {
        let f = frames::decode(&frame).expect("a request frame");
        let id = f.payload[0].as_uint().expect("an id");
        let method = f.payload[1].as_text().expect("a method").to_owned();
        let route = f.payload[2].as_text().expect("a route").to_owned();
        self.seen.lock().unwrap().push((method, route));
        let reply = frames::encode(&Frame {
            op: Op::RESPONSE,
            n: 0,
            group_id: None,
            payload: vec![Value::Uint(id), Value::Uint(204), Value::Bytes(Vec::new())],
        })
        .expect("a response frame");
        let socket = self.socket.clone();
        tokio::spawn(async move { socket.on_response(&reply) });
        Ok(())
    }
}

/// Final review m1 (the residual window): a transient refusal of the resync leaves the row active (state 2) but
/// reported not-member. The core judges a re-add's Welcome over it as one already held (outcome 1); the engine keeps
/// it on the instance instead of deleting it, so it survives until the row is marked needing a resync (the next poll
/// applies it) or the rejoin succeeds. Once the group is reported member again, the same Welcome is deleted as held:
/// a state-2 row that is not lost still deletes it.
#[tokio::test]
async fn an_outcome_1_welcome_is_kept_while_the_active_row_is_reported_lost() {
    let socket = SocketRequests::new();
    let sink = Arc::new(Deletes {
        socket: socket.clone(),
        seen: Mutex::new(Vec::new()),
    });
    socket.attach_sink(Some(sink.clone() as Arc<dyn super::requests::RequestSink>));
    socket.on_ready("one".into());
    let engine = engine_with_active_group_on(socket);
    engine.set_expected(vec![ExpectedGroup {
        group_id: G,
        community_id: Some([8; 16]),
        channel_id: [7; 16],
        policy_version: 1,
    }]);
    // One Welcome row for G: `[welcome_id, group_id, epoch, commit_seq, blob, ratchet_tree, tree_hash]`. An outcome-1
    // judgment never reads the blob.
    let page = Value::Array(vec![Value::Array(vec![
        Value::Uint(41),
        Value::Bytes(G.to_vec()),
        Value::Uint(5),
        Value::Uint(9),
        Value::Bytes(b"welcome".to_vec()),
        Value::Bytes(b"tree".to_vec()),
        Value::Bytes(vec![0; 32]),
    ])])
    .encode();
    let deletes = || {
        sink.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|(m, r)| m == "DELETE" && r.contains("/welcomes/41"))
            .count()
    };

    engine.report_membership(G, Membership::NotMember);
    engine.apply_welcome_rows(page.clone()).await;
    assert_eq!(engine.state_of(G).await, Some(2));
    assert_eq!(deletes(), 0, "kept while the active row is reported lost");

    engine.report_membership(G, Membership::Member);
    engine.apply_welcome_rows(page).await;
    assert_eq!(
        deletes(),
        1,
        "deleted as held once the group is a member again"
    );
}

/// The background join (`join_all`'s `join_one`) takes the open's policy for a refusal it tries again at once: a 422
/// `epoch` only when the group moved past the epoch its commit was staged on (two devices joining at once: the
/// instance answers the loser `epoch`, never `structural`), a 409 conflict, both within the same budget. A frozen group
/// and every clause that judges the commit are left to the next `join_all`.
#[tokio::test]
async fn a_background_join_retries_a_stale_epoch_only_once_the_group_moved() {
    let g = [9; 16];
    let moved = Script::new(|_| 11);
    let still = Script::new(|_| 10);
    assert!(join_one_again(&moved, g, &invalid("epoch"), 1, Some(10)).await);
    assert!(!join_one_again(&still, g, &invalid("epoch"), 1, Some(10)).await);
    assert!(
        !join_one_again(&moved, g, &invalid("epoch"), 1, None).await,
        "an unknown staged epoch is not moved"
    );
    assert!(
        !join_one_again(&moved, g, &invalid("epoch"), COMMIT_RETRY_MAX, Some(10)).await,
        "the tries are spent"
    );
    assert!(
        join_one_again(
            &still,
            g,
            &refused(409, "E_COMMIT_CONFLICT", None),
            1,
            Some(10)
        )
        .await
    );
    assert!(
        !join_one_again(
            &still,
            g,
            &refused(409, "E_COMMIT_CONFLICT", None),
            COMMIT_RETRY_MAX,
            Some(10)
        )
        .await
    );
    for final_or_frozen in [
        invalid("structural"),
        invalid("external_joiner"),
        invalid("outstanding_proposals"),
        refused(425, "E_COMMIT_REQUIRED", Some(2_000)),
        refused(409, "E_GROUP_CLOSED", None),
    ] {
        assert!(
            !join_one_again(&moved, g, &final_or_frozen, 1, Some(10)).await,
            "{final_or_frozen}"
        );
    }
    assert_eq!(
        still.info_reads.load(Ordering::Acquire),
        1,
        "only the epoch refusal reads the group, never a 409"
    );
}

/// A queued outbox row with the id `[n; 16]` (no body: the order is what is under test).
fn outbox_row(n: u8) -> crate::state::messages::OutboxRow {
    crate::state::messages::OutboxRow {
        msg_id: [n; 16],
        state: 0,
        error: String::new(),
        created: 1_700_000_000,
        body: String::new(),
        kind: 0,
        reply_to: None,
        attachments: Vec::new(),
        blobs: Vec::new(),
    }
}

type FakeOutbox = Arc<Mutex<Vec<crate::state::messages::OutboxRow>>>;

/// The fake core's outbox read (the core's `outbox`).
fn read_outbox(
    outbox: &FakeOutbox,
) -> impl Future<Output = Vec<crate::state::messages::OutboxRow>> {
    let outbox = outbox.clone();
    async move { outbox.lock().unwrap().clone() }
}

/// send.ts `sendRequest` / `drainOne`: a drain that reads the outbox while a send's `send_prepare` has written its row
/// but its id is not queued yet must not post that row ahead of the older queued ones. Each send after the first starts
/// a drain inside that gap (the core's answer is held back while the drain runs); the rows are then posted one at a
/// time, each the first queued row of a fresh read, as `drain_one` picks them. A row left from before this engine
/// started (never queued here) keeps its place ahead of them.
#[tokio::test(start_paused = true)]
async fn a_drain_between_prepare_and_queue_never_posts_the_new_row_first() {
    let engine = engine(Arc::new(NoHooks {
        ready: AtomicUsize::new(0),
        down: AtomicUsize::new(0),
    }));
    // The core's outbox: row 0 is a leftover from an earlier session.
    let outbox: FakeOutbox = Arc::new(Mutex::new(vec![outbox_row(0)]));
    let posted: Arc<Mutex<Vec<u8>>> = Arc::default();
    // One drain: reads the outbox in queue order and posts its first queued row (the instance stores it next).
    let post_one = |engine: Arc<Engine>, outbox: FakeOutbox, posted: Arc<Mutex<Vec<u8>>>| async move {
        let rows = engine.outbox_in_queue_order(read_outbox(&outbox)).await;
        let next = rows.iter().find(|r| r.state == 0).map(|r| r.msg_id)?;
        posted.lock().unwrap().push(next[0]);
        outbox.lock().unwrap().retain(|r| r.msg_id != next);
        engine.st().queued.retain(|q| *q != next);
        Some(next[0])
    };
    for n in 1..=5u8 {
        let in_gap = Arc::new(Mutex::new(None));
        let prepare = {
            let (engine, outbox, posted, in_gap) = (
                engine.clone(),
                outbox.clone(),
                posted.clone(),
                in_gap.clone(),
            );
            async move {
                // send_prepare has written the row ...
                outbox.lock().unwrap().push(outbox_row(n));
                if n > 1 {
                    // ... a drain starts (the previous send's) ...
                    let drain = tokio::spawn(post_one(engine, outbox, posted));
                    // ... and the core's answer arrives late: the drain has all the time it needs.
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    *in_gap.lock().unwrap() = Some(drain);
                }
                Ok(Value::Array(vec![Value::Bytes(vec![n; 16])]).encode())
            }
        };
        let msg = engine.queue_prepared(prepare).await.expect("queued");
        assert_eq!(msg, [n; 16]);
        let drain = in_gap.lock().unwrap().take();
        if let Some(drain) = drain {
            let pick = drain.await.unwrap().expect("a queued row");
            assert_ne!(pick, n, "the drain in send {n}'s gap posted its row first");
        }
    }
    // The rest is posted one row at a time, as `drain_one` does, until the outbox is empty.
    while post_one(engine.clone(), outbox.clone(), posted.clone())
        .await
        .is_some()
    {}
    assert_eq!(
        *posted.lock().unwrap(),
        [0, 1, 2, 3, 4, 5],
        "the post order is the send order"
    );
}

// ---- the ready's backlog, retried until it is read (history.md § 3, fixes 1 and 2) ----

/// An instance for the backlog tests: it answers a group's heal-state (the first `heal_fails` with 503) and its message
/// and handshake pages (the first `message_fails` message pages with `message_refusal`, the rest empty), counting each
/// read; every other request is answered 204.
struct Backlog {
    socket: Arc<SocketRequests>,
    heal_fails: AtomicUsize,
    message_fails: AtomicUsize,
    heal_reads: AtomicUsize,
    message_reads: AtomicUsize,
    /// The status and body of a refused message page.
    message_refusal: Mutex<(u64, Vec<u8>)>,
    /// How long a message page takes, and how many were asked for at once at most.
    message_takes: Mutex<Duration>,
    messages_now: Arc<AtomicUsize>,
    messages_at_once: AtomicUsize,
    /// How many removal feed reads still fail with 503 (the rest answer an empty page at the asked cursor).
    feed_fails: AtomicUsize,
    /// How many are refused before that with the 404 of a lost leaf.
    feed_gone: AtomicUsize,
    /// The `next_seq` the heal-state answers.
    next_seq: AtomicU64,
}

impl super::requests::RequestSink for Backlog {
    fn send_now(&self, frame: Vec<u8>) -> Result<(), crate::seams::GatewayError> {
        let f = frames::decode(&frame).expect("a request frame");
        let id = f.payload[0].as_uint().expect("an id");
        let route = f.payload[2].as_text().expect("a route").to_owned();
        let take = |n: &AtomicUsize| {
            n.try_update(Ordering::AcqRel, Ordering::Acquire, |v| v.checked_sub(1))
                .is_ok()
        };
        let mut takes = Duration::ZERO;
        let mut reading = None;
        let (status, body) = if route.ends_with("/heal-state") {
            self.heal_reads.fetch_add(1, Ordering::AcqRel);
            if take(&self.heal_fails) {
                (503, Vec::new())
            } else {
                let state = Value::Array(vec![
                    Value::Uint(1),
                    Value::Uint(self.next_seq.load(Ordering::Acquire)),
                    Value::Uint(1),
                    Value::Uint(0),
                    Value::Uint(0),
                ]);
                (200, state.encode())
            }
        } else if route.contains("/messages?") {
            self.message_reads.fetch_add(1, Ordering::AcqRel);
            takes = *self.message_takes.lock().unwrap();
            let now = self.messages_now.fetch_add(1, Ordering::AcqRel) + 1;
            self.messages_at_once.fetch_max(now, Ordering::AcqRel);
            reading = Some(self.messages_now.clone());
            if take(&self.message_fails) {
                self.message_refusal.lock().unwrap().clone()
            } else {
                (200, Value::Array(Vec::new()).encode())
            }
        } else if route.contains("/handshakes?") {
            (200, Value::Array(Vec::new()).encode())
        } else if let Some(query) = route.split("/moderation/removals?after=").nth(1) {
            if take(&self.feed_gone) {
                (404, refusal_body("E_NOT_FOUND", None))
            } else if take(&self.feed_fails) {
                (503, Vec::new())
            } else {
                let after: u64 = query.split('&').next().unwrap().parse().unwrap();
                let page = Value::Array(vec![Value::Array(Vec::new()), Value::Uint(after)]);
                (200, page.encode())
            }
        } else {
            (204, Vec::new())
        };
        let reply = frames::encode(&Frame {
            op: Op::RESPONSE,
            n: 0,
            group_id: None,
            payload: vec![Value::Uint(id), Value::Uint(status), Value::Bytes(body)],
        })
        .expect("a response frame");
        let socket = self.socket.clone();
        tokio::spawn(async move {
            tokio::time::sleep(takes).await;
            if let Some(reading) = reading {
                reading.fetch_sub(1, Ordering::AcqRel);
            }
            socket.on_response(&reply);
        });
        Ok(())
    }
}

/// An error body as the instance writes it.
fn refusal_body(code: &str, retry_after_ms: Option<u64>) -> Vec<u8> {
    Value::Array(vec![
        Value::Text(code.into()),
        Value::Text(String::new()),
        retry_after_ms.map_or(Value::Null, Value::Uint),
    ])
    .encode()
}

/// An engine holding `G` active, and its scripted instance (generation 1, `G` read to its local end).
async fn backlog_engine(heal_fails: usize, message_fails: usize) -> (Arc<Engine>, Arc<Backlog>) {
    let socket = SocketRequests::new();
    let sink = Arc::new(Backlog {
        socket: socket.clone(),
        heal_fails: AtomicUsize::new(heal_fails),
        message_fails: AtomicUsize::new(message_fails),
        heal_reads: AtomicUsize::new(0),
        message_reads: AtomicUsize::new(0),
        message_refusal: Mutex::new((503, Vec::new())),
        message_takes: Mutex::new(Duration::ZERO),
        messages_now: Arc::default(),
        messages_at_once: AtomicUsize::new(0),
        feed_fails: AtomicUsize::new(0),
        feed_gone: AtomicUsize::new(0),
        next_seq: AtomicU64::new(0),
    });
    socket.attach_sink(Some(sink.clone() as Arc<dyn super::requests::RequestSink>));
    socket.on_ready("one".into());
    let engine = engine_with_active_group_on(socket);
    let next_seq = engine.row(G).await.expect("G").next_seq;
    sink.next_seq.store(next_seq, Ordering::Release);
    (engine, sink)
}

/// The ready (generation 1) that lists `G`.
fn ready_info() -> crate::gateway::ReadyInfo {
    crate::gateway::ReadyInfo {
        n: 1,
        device_id: [2; 16],
        user_id: [3; 16],
        generation: 1,
        resume_token: [4; 32],
        wire: 10,
        e2ee: 1,
        media: 1,
        keypackages_remaining: 10,
        groups: Vec::new(),
        boot_id: [5; 16],
    }
}

/// Waits (in the paused clock) up to `within` for `done`.
async fn eventually(within: Duration, done: impl Fn() -> bool) -> bool {
    let end = tokio::time::Instant::now() + within;
    while tokio::time::Instant::now() < end {
        if done() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    done()
}

/// Jonas (2026-12-20): a member who had the app closed saw no history in a locked channel until a new message came. The
/// ready's heal check of the group failed (503) and nothing read the backlog again. Now the heal check and the
/// catch-up run again on the backoff (5 s first), with no frame of the group.
#[tokio::test(start_paused = true)]
async fn a_failed_heal_check_is_retried_without_a_new_frame() {
    let (engine, sink) = backlog_engine(1, 0).await;
    engine.on_ready(ready_info());
    assert!(
        eventually(Duration::from_secs(7), || sink
            .message_reads
            .load(Ordering::Acquire)
            > 0)
        .await,
        "the backlog was read within the first backoff"
    );
    assert_eq!(sink.heal_reads.load(Ordering::Acquire), 2, "healed again");
    // Read to its end: owed no longer, so nothing is read again.
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(sink.heal_reads.load(Ordering::Acquire), 2);
    assert_eq!(sink.message_reads.load(Ordering::Acquire), 1);
    engine.stop();
}

/// The ready's catch-up whose first page failed (503) is tried again on the backoff, heal check first.
#[tokio::test(start_paused = true)]
async fn a_failed_catch_up_page_is_retried() {
    let (engine, sink) = backlog_engine(0, 1).await;
    engine.on_ready(ready_info());
    assert!(
        eventually(Duration::from_secs(7), || sink
            .message_reads
            .load(Ordering::Acquire)
            > 1)
        .await,
        "the backlog was read again within the first backoff"
    );
    assert_eq!(sink.heal_reads.load(Ordering::Acquire), 2, "healed again");
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(
        sink.message_reads.load(Ordering::Acquire),
        2,
        "then settled"
    );
    engine.stop();
}

/// Review focus 1: a group that left state 2 (here: refused as no longer a member, so needing a resync) is owed nothing,
/// however often its heal check would fail: no further reads.
#[tokio::test(start_paused = true)]
async fn a_group_that_left_is_not_retried() {
    let (engine, sink) = backlog_engine(usize::MAX, 0).await;
    engine.on_ready(ready_info());
    assert!(
        eventually(Duration::from_secs(2), || sink
            .heal_reads
            .load(Ordering::Acquire)
            > 0)
        .await,
        "the ready's heal check ran"
    );
    engine
        .resync_refused(G, &refused(404, "E_NOT_FOUND", None))
        .await;
    assert_eq!(engine.state_of(G).await, Some(3));
    tokio::time::sleep(Duration::from_secs(1800)).await;
    assert_eq!(
        sink.heal_reads.load(Ordering::Acquire),
        1,
        "no further heal check"
    );
    assert_eq!(sink.message_reads.load(Ordering::Acquire), 0, "no catch-up");
    assert!(
        !engine.st().backlog_owed.contains_key(&G),
        "the backlog is settled"
    );
    engine.stop();
}

/// The retry of a backlog whose heal check keeps failing backs off to 5 min and never spins; a stop cancels it.
#[tokio::test(start_paused = true)]
async fn a_backlog_that_keeps_failing_backs_off_and_a_stop_ends_it() {
    let (engine, sink) = backlog_engine(usize::MAX, 0).await;
    engine.on_ready(ready_info());
    // 5 + 10 + 20 + 40 + 80 + 160 s, then every 300 s: by 20 min, 1 + 6 + 2 retries.
    tokio::time::sleep(Duration::from_secs(1200)).await;
    let reads = sink.heal_reads.load(Ordering::Acquire);
    assert!((8..=10).contains(&reads), "{reads} heal checks in 20 min");
    assert_eq!(engine.st().backlog_owed[&G].delay_ms, 300_000);
    engine.stop();
    tokio::time::sleep(Duration::from_secs(1800)).await;
    assert_eq!(sink.heal_reads.load(Ordering::Acquire), reads, "stopped");
}

// ---- a frame with a gap before it, whose catch-up fails ----

/// [`backlog_engine`] whose ready has read `G` to its end and owes nothing any more: what a failed catch-up does from
/// here on is not the ready's.
async fn caught_up_engine() -> (Arc<Engine>, Arc<Backlog>) {
    let (engine, sink) = backlog_engine(0, 0).await;
    engine.st().ready_gen = 1;
    engine.on_ready(ready_info());
    assert!(
        eventually(Duration::from_secs(60), || message_reads(&sink) == 1
            && !engine.st().backlog_owed.contains_key(&G)
            && engine.lanes.queued("w") == 0)
        .await,
        "the ready's job ran and read the backlog"
    );
    sink.message_reads.store(0, Ordering::Release);
    (engine, sink)
}

/// The device holds one more active group, a call's or a channel's.
fn hold_group(engine: &Engine, g: [u8; 16], call: bool) {
    let mut signer = [0x66; 32];
    signer[0] = 0x58;
    let mut core = engine.core.lock().unwrap();
    if call {
        core.call_group_create(&g, Some(&[8; 16]), &g, 1, &signer)
    } else {
        core.group_create(&g, Some(&[8; 16]), &g, 1, &signer)
    }
    .unwrap();
    core.group_registered(&g, 1).unwrap();
}

/// Four channels that failed together and hold every turn of the retries: two of them ask and are never answered, two
/// wait for their lane.
async fn four_stuck_groups(engine: &Arc<Engine>, sink: &Backlog) {
    let stuck = [[100; 16], [101; 16], [102; 16], [103; 16]];
    sink.message_fails.store(stuck.len(), Ordering::Release);
    for g in stuck {
        hold_group(engine, g, false);
        frame_past_a_gap(engine, g).await;
    }
    assert!(
        eventually(Duration::from_secs(1), || message_reads(sink)
            == stuck.len())
        .await
    );
    for g in &stuck[2..] {
        engine.lane_spawn(&super::key(g), std::future::pending());
    }
    *sink.message_takes.lock().unwrap() = Duration::from_secs(3600);
    assert!(
        eventually(Duration::from_secs(7), || {
            engine.backlog_turns.available_permits() == 0 && message_reads(sink) == stuck.len() + 2
        })
        .await,
        "every turn is held"
    );
    *sink.message_takes.lock().unwrap() = Duration::ZERO;
    sink.message_reads.store(0, Ordering::Release);
}

/// A live frame of `group` with a gap before it reaches its lane.
async fn frame_past_a_gap(engine: &Arc<Engine>, group: [u8; 16]) {
    let seq = engine.row(group).await.expect("the group").next_seq + 1;
    let Message::Binary(bytes) = message_ct(seq) else {
        unreachable!("a frame is binary")
    };
    let mut f = frames::decode(&bytes).expect("a frame");
    f.group_id = Some(group);
    let this = engine.clone();
    engine.lane_spawn(&super::key(&group), async move { this.frame_job(f).await });
}

fn message_reads(sink: &Backlog) -> usize {
    sink.message_reads.load(Ordering::Acquire)
}

/// A device that missed a frame reads the group again. When that read fails and the group stays quiet, it is tried
/// again by itself: left at that, a call's device stays at an old epoch and does not hear who joined.
#[tokio::test(start_paused = true)]
async fn a_failed_catch_up_after_a_gap_is_tried_again_without_a_new_frame() {
    let (engine, sink) = caught_up_engine().await;
    sink.message_fails.store(1, Ordering::Release);
    frame_past_a_gap(&engine, G).await;
    assert!(
        eventually(Duration::from_secs(1), || message_reads(&sink) == 1).await,
        "the gap is read"
    );
    assert!(
        !engine.behind(G),
        "a feed waits only for what a ready owes: the channel is not closed meanwhile"
    );
    assert!(
        eventually(Duration::from_secs(7), || message_reads(&sink) == 2).await,
        "read again within the first backoff"
    );
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(message_reads(&sink), 2, "read to the end, so no more");
    engine.stop();
}

/// It never spins: 5 s doubling to 5 min, and nothing after a stop.
#[tokio::test(start_paused = true)]
async fn a_catch_up_after_a_gap_that_keeps_failing_backs_off_and_a_stop_ends_it() {
    let (engine, sink) = caught_up_engine().await;
    sink.message_fails.store(usize::MAX, Ordering::Release);
    frame_past_a_gap(&engine, G).await;
    tokio::time::sleep(Duration::from_secs(1200)).await;
    let reads = message_reads(&sink);
    assert!((7..=10).contains(&reads), "{reads} reads in 20 min");
    engine.stop();
    tokio::time::sleep(Duration::from_secs(1800)).await;
    assert_eq!(message_reads(&sink), reads, "stopped");
}

/// The wait the instance asks for is kept, also when it is longer than the backoff's own step.
#[tokio::test(start_paused = true)]
async fn a_catch_up_refused_for_its_rate_waits_as_long_as_asked() {
    let (engine, sink) = caught_up_engine().await;
    *sink.message_refusal.lock().unwrap() = (429, refusal_body("E_RATE_LIMITED", Some(50_000)));
    // The request itself waits once and asks a second time before the refusal ends the catch-up.
    sink.message_fails.store(2, Ordering::Release);
    frame_past_a_gap(&engine, G).await;
    assert!(
        eventually(Duration::from_secs(60), || message_reads(&sink) == 2).await,
        "refused twice"
    );
    tokio::time::sleep(Duration::from_secs(49)).await;
    assert_eq!(message_reads(&sink), 2, "not before the asked wait is over");
    assert!(
        eventually(Duration::from_secs(15), || message_reads(&sink) == 3).await,
        "read once it is"
    );
    engine.stop();
}

/// A longer wait asked for while a retry is armed moves that retry; there is still one.
#[tokio::test(start_paused = true)]
async fn a_longer_wait_asked_for_moves_the_armed_retry() {
    let (engine, sink) = caught_up_engine().await;
    engine
        .st()
        .backlog_owed
        .insert(G, super::BacklogOwed::default());
    for asked_ms in [0, 60_000, 0] {
        engine.retry_backlog(G, asked_ms).await;
    }
    tokio::time::sleep(Duration::from_secs(59)).await;
    assert_eq!(message_reads(&sink), 0, "the asked wait is kept");
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(message_reads(&sink), 1, "one retry, which read the group");
    engine.stop();
}

/// The group's next frame does not wait for the retry, and what it reads ends the need for it.
#[tokio::test(start_paused = true)]
async fn the_next_frame_reads_the_group_at_once_and_ends_the_retry() {
    let (engine, sink) = caught_up_engine().await;
    sink.message_fails.store(1, Ordering::Release);
    frame_past_a_gap(&engine, G).await;
    assert!(eventually(Duration::from_secs(1), || message_reads(&sink) == 1).await);
    frame_past_a_gap(&engine, G).await;
    assert!(
        eventually(Duration::from_secs(1), || message_reads(&sink) == 2).await,
        "the frame is not held back"
    );
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(message_reads(&sink), 2, "nothing left to retry");
    engine.stop();
}

/// So does a ready, which reads every group itself.
#[tokio::test(start_paused = true)]
async fn a_ready_takes_the_retry_over() {
    let (engine, sink) = caught_up_engine().await;
    sink.message_fails.store(1, Ordering::Release);
    frame_past_a_gap(&engine, G).await;
    assert!(eventually(Duration::from_secs(1), || message_reads(&sink) == 1).await);
    engine.on_ready(ready_info());
    assert!(
        eventually(Duration::from_secs(1), || message_reads(&sink) == 2).await,
        "the ready is not held back"
    );
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(message_reads(&sink), 2, "nothing left to retry");
    engine.stop();
}

/// A device the instance says holds no leaf of the group (it was removed) is out: nothing asks again.
#[tokio::test(start_paused = true)]
async fn a_catch_up_refused_as_not_a_member_is_not_tried_again() {
    let (engine, sink) = caught_up_engine().await;
    *sink.message_refusal.lock().unwrap() = (404, refusal_body("E_NOT_FOUND", None));
    sink.message_fails.store(usize::MAX, Ordering::Release);
    frame_past_a_gap(&engine, G).await;
    tokio::time::sleep(Duration::from_secs(1800)).await;
    assert_eq!(message_reads(&sink), 1);
    engine.stop();
}

/// Nor is a group this device has left since.
#[tokio::test(start_paused = true)]
async fn a_group_left_after_a_failed_catch_up_is_not_read_again() {
    let (engine, sink) = caught_up_engine().await;
    sink.message_fails.store(1, Ordering::Release);
    frame_past_a_gap(&engine, G).await;
    assert!(eventually(Duration::from_secs(1), || message_reads(&sink) == 1).await);
    engine
        .resync_refused(G, &refused(404, "E_NOT_FOUND", None))
        .await;
    tokio::time::sleep(Duration::from_secs(1800)).await;
    assert_eq!(message_reads(&sink), 1);
    assert!(engine.st().backlog_owed.is_empty(), "nothing is kept of it");
    engine.stop();
}

/// Many groups whose catch-ups failed together are not all read again at once.
#[tokio::test(start_paused = true)]
async fn many_failed_catch_ups_are_tried_again_a_few_at_a_time() {
    let (engine, sink) = caught_up_engine().await;
    let groups: Vec<[u8; 16]> = (0..40).map(|i| [100 + i; 16]).collect();
    for g in &groups {
        hold_group(&engine, *g, false);
    }
    sink.message_fails.store(groups.len(), Ordering::Release);
    for g in &groups {
        frame_past_a_gap(&engine, *g).await;
    }
    assert!(
        eventually(Duration::from_secs(1), || message_reads(&sink)
            == groups.len())
        .await,
        "every gap is read"
    );
    *sink.message_takes.lock().unwrap() = Duration::from_secs(1);
    sink.messages_at_once.store(0, Ordering::Release);
    assert!(
        eventually(Duration::from_secs(60), || message_reads(&sink)
            == 2 * groups.len())
        .await,
        "every group is read again"
    );
    // A number of its own, not the constant: that is what this holds.
    let at_once = sink.messages_at_once.load(Ordering::Acquire);
    assert!(at_once <= 4, "{at_once} groups read at once");
    engine.stop();
}

/// A call takes no turn: the people in it do not hear each other while its device is behind.
#[tokio::test(start_paused = true)]
async fn a_call_s_failed_catch_up_waits_for_no_other_group() {
    let (engine, sink) = caught_up_engine().await;
    let call = [0xCA; 16];
    hold_group(&engine, call, true);
    four_stuck_groups(&engine, &sink).await;
    sink.message_fails.store(1, Ordering::Release);
    frame_past_a_gap(&engine, call).await;
    assert!(eventually(Duration::from_secs(1), || message_reads(&sink) == 1).await);
    assert!(
        eventually(Duration::from_secs(7), || message_reads(&sink) == 2).await,
        "read again within the first backoff"
    );
    engine.stop();
}

/// Nor does its pause grow to minutes: after an outage of any length the people in it hear each other again soon.
#[tokio::test(start_paused = true)]
async fn a_call_s_failed_catch_up_is_tried_again_at_least_every_half_minute() {
    let (engine, sink) = caught_up_engine().await;
    let call = [0xCA; 16];
    hold_group(&engine, call, true);
    sink.message_fails.store(usize::MAX, Ordering::Release);
    frame_past_a_gap(&engine, call).await;
    tokio::time::sleep(Duration::from_secs(1200)).await;
    let reads = message_reads(&sink);
    assert!((32..=45).contains(&reads), "{reads} reads in 20 min");
    sink.message_fails.store(0, Ordering::Release);
    assert!(
        eventually(Duration::from_secs(38), || message_reads(&sink) > reads).await,
        "read soon after the outage"
    );
    engine.stop();
}

/// A group whose retry hangs gives its turn on, long before its request is given up.
#[tokio::test(start_paused = true)]
async fn stuck_groups_do_not_keep_the_turns_of_the_retries() {
    let (engine, sink) = caught_up_engine().await;
    four_stuck_groups(&engine, &sink).await;
    sink.message_fails.store(1, Ordering::Release);
    frame_past_a_gap(&engine, G).await;
    assert!(eventually(Duration::from_secs(1), || message_reads(&sink) == 1).await);
    assert!(
        eventually(Duration::from_secs(15), || message_reads(&sink) == 2).await,
        "read again once a turn is given on"
    );
    engine.stop();
}

/// Task 1 review, rounds 3 and 4: a community group's feed is read only while it is active and settled; a registering,
/// joining or resyncing one is held. A gone row (state 4) shows no timeline and is marked owed by the core call that
/// turns it active again ([`super::RemovalsOwed`]), so it is not held: held, it kept the publisher's backoff at 5 min.
#[test]
fn a_community_group_is_read_only_while_active() {
    use super::removals::FeedFailure;
    let row = |kind, community: Option<[u8; 16]>, state, pending_commit| super::GroupRow {
        group_id: G,
        kind,
        community_id: community,
        target_id: [7; 16],
        state,
        epoch: 1,
        next_seq: 1,
        proposals_pending: 0,
        pending_commit,
    };
    for state in [0, 1, 3] {
        assert_eq!(
            feed_unreadable(&row(0, Some([8; 16]), state, false)),
            Some(Err(FeedFailure::Transient("E_GROUP_NOT_ACTIVE".into()))),
            "state {state} is held"
        );
    }
    assert_eq!(
        feed_unreadable(&row(0, Some([8; 16]), 4, false)),
        Some(Ok(())),
        "a gone row is not held"
    );
    assert_eq!(
        feed_unreadable(&row(0, Some([8; 16]), 2, true)),
        Some(Err(FeedFailure::Transient("E_COMMIT_PENDING".into())))
    );
    assert_eq!(
        feed_unreadable(&row(0, Some([8; 16]), 2, false)),
        None,
        "read"
    );
    assert_eq!(
        feed_unreadable(&row(0, None, 4, false)),
        Some(Ok(())),
        "no feed"
    );
    assert_eq!(
        feed_unreadable(&row(1, Some([8; 16]), 4, false)),
        Some(Ok(())),
        "no feed"
    );
}

/// Hooks that record the removal gate's events and the group reports, in order, and, once `owed` is set, whether `G`
/// was marked owed at each of them.
#[derive(Default)]
struct GateEvents {
    seen: Mutex<Vec<&'static str>>,
    why: Mutex<Vec<super::removals::FeedFailure>>,
    owed: std::sync::OnceLock<super::RemovalsOwed>,
    owed_seen: Mutex<Vec<bool>>,
}

impl GateEvents {
    fn seen(&self) -> Vec<&'static str> {
        self.seen.lock().unwrap().clone()
    }

    fn owed_seen(&self) -> Vec<bool> {
        self.owed_seen.lock().unwrap().clone()
    }

    fn push(&self, event: &'static str) {
        if let Some(owed) = self.owed.get() {
            self.owed_seen.lock().unwrap().push(owed.contains(&G));
        }
        self.seen.lock().unwrap().push(event);
    }
}

impl SyncHooks for GateEvents {
    fn group_changed(&self, _: [u8; 16]) {
        self.push("changed");
    }
    fn membership(&self, _: [u8; 16], _: Membership) {}
    fn trust_changed(&self) {}
    fn connection(&self, _: ConnectionEvent) {}
    fn community_changed(&self, _: [u8; 16]) {}
    fn removals_read(&self, _: [u8; 16], _: bool) {
        self.push("read");
    }
    fn removals_unread(&self, _: [u8; 16], why: super::removals::FeedFailure) {
        self.why.lock().unwrap().push(why);
        self.push("unread");
    }
}

/// An engine holding the community group `G` active, its hooks recording, and its scripted instance whose first
/// `feed_fails` removal feed reads fail.
async fn gated_engine(feed_fails: usize) -> (Arc<Engine>, Arc<GateEvents>, Arc<Backlog>) {
    let (engine, events, sink, _) = gated_engine_and_store(feed_fails).await;
    (engine, events, sink)
}

/// [`gated_engine`] and its core's store connection.
async fn gated_engine_and_store(
    feed_fails: usize,
) -> (
    Arc<Engine>,
    Arc<GateEvents>,
    Arc<Backlog>,
    Arc<Mutex<rusqlite::Connection>>,
) {
    let socket = SocketRequests::new();
    let sink = Arc::new(Backlog {
        socket: socket.clone(),
        heal_fails: AtomicUsize::new(0),
        message_fails: AtomicUsize::new(0),
        heal_reads: AtomicUsize::new(0),
        message_reads: AtomicUsize::new(0),
        message_refusal: Mutex::new((503, Vec::new())),
        message_takes: Mutex::new(Duration::ZERO),
        messages_now: Arc::default(),
        messages_at_once: AtomicUsize::new(0),
        feed_fails: AtomicUsize::new(feed_fails),
        feed_gone: AtomicUsize::new(0),
        next_seq: AtomicU64::new(0),
    });
    socket.attach_sink(Some(sink.clone() as Arc<dyn super::requests::RequestSink>));
    socket.on_ready("one".into());
    let events = Arc::new(GateEvents::default());
    let (engine, store) = active_group_and_store(events.clone(), socket);
    (engine, events, sink, store)
}

/// Task 1b: a community group turned active (a gone row with its history re-added by a role change, no rejoin hold) is
/// held before it is first reported changed, and released only by its feed read: the publisher's gate never finds its
/// stored history readable before the feed is in.
#[tokio::test(start_paused = true)]
async fn an_activated_community_group_is_held_until_its_feed_is_read() {
    let (engine, events, _sink) = gated_engine(0).await;
    engine.clone().activate(G).await;
    assert!(
        eventually(Duration::from_secs(5), || events.seen().contains(&"read")).await,
        "the feed was read: {:?}",
        events.seen()
    );
    let seen = events.seen();
    assert_eq!(
        seen.first(),
        Some(&"unread"),
        "held before any report: {seen:?}"
    );
    let read = seen.iter().position(|e| *e == "read").unwrap();
    assert!(
        seen[read..].contains(&"changed"),
        "reported changed once released: {seen:?}"
    );
    engine.stop();
}

/// Task 1b: the same activation whose feed read fails leaves the group held (never released, the failure reported
/// unread again for the publisher's retry).
#[tokio::test(start_paused = true)]
async fn an_activated_community_group_whose_feed_fails_stays_held() {
    let (engine, events, _sink) = gated_engine(usize::MAX).await;
    engine.clone().activate(G).await;
    assert!(
        eventually(Duration::from_secs(5), || events
            .seen()
            .iter()
            .filter(|e| **e == "unread")
            .count()
            >= 2)
        .await,
        "the failed read held it again: {:?}",
        events.seen()
    );
    let seen = events.seen();
    assert_eq!(seen.first(), Some(&"unread"), "{seen:?}");
    assert!(!seen.contains(&"read"), "never released: {seen:?}");
    engine.stop();
}

/// Moves `G`'s row to `state` in the store, as the core's own transitions do (a removal leaves it gone, an external
/// join stages it joining).
fn set_state(store: &Mutex<rusqlite::Connection>, state: u8) {
    store
        .lock()
        .unwrap()
        .execute(
            "UPDATE app_groups SET state=?2 WHERE group_id=?1",
            rusqlite::params![G.as_slice(), state],
        )
        .unwrap();
}

/// Fix round 4 (activation TOCTOU), the join path: `group_joined` marks the community group owed in the same core call
/// that turns it active. activate's hold is a message, so the publisher's refresh before it lands finds the group
/// unreadable only by the mark: it is set at the first report already. A failed feed read leaves the mark; a read that
/// succeeds takes it off.
#[tokio::test(start_paused = true)]
async fn a_joined_community_group_is_owed_from_its_join_until_its_feed_reads() {
    for feed_fails in [usize::MAX, 0] {
        let (engine, events, _sink, store) = gated_engine_and_store(feed_fails).await;
        let owed = engine.removals_owed();
        events.owed.set(owed.clone()).unwrap();
        // A gone row re-added over its stored history: its external join staged it (state 1).
        set_state(&store, 1);
        assert!(!owed.contains(&G));
        super::JoinPort::joined(&engine, G, 1)
            .await
            .expect("joined");
        assert_eq!(engine.state_of(G).await, Some(2));
        let first = events.owed_seen();
        assert_eq!(
            first.first(),
            Some(&true),
            "owed before the first report: {:?}",
            events.seen()
        );
        if feed_fails == 0 {
            assert!(
                eventually(Duration::from_secs(5), || events.seen().contains(&"read")).await,
                "{:?}",
                events.seen()
            );
            assert!(!owed.contains(&G), "a feed read takes the mark off");
        } else {
            assert!(
                eventually(Duration::from_secs(5), || events
                    .seen()
                    .iter()
                    .filter(|e| **e == "unread")
                    .count()
                    >= 2)
                .await,
                "{:?}",
                events.seen()
            );
            assert!(owed.contains(&G), "a failed feed read leaves the mark");
        }
        engine.stop();
    }
}

/// Fix round 4: [`super::RemovalsOwed::activating`] (the Welcome path wraps `welcomes_apply` in it) marks a gone
/// community row the call turns active, and only such rows: one that was active before, or a group with no community,
/// is not marked. A feed read that started before the mark does not take it off.
#[tokio::test]
async fn a_core_call_that_turns_a_gone_community_row_active_marks_it_owed() {
    let (engine, store) =
        active_group_and_store(Arc::new(GateEvents::default()), SocketRequests::new());
    let owed = engine.removals_owed();
    set_state(&store, 4);
    let reactivate = |store: Arc<Mutex<rusqlite::Connection>>| {
        move |_: &mut dilla_core::client::ClientCore| set_state(&store, 2)
    };
    let read_before = owed.read_started();
    let ((), turned) = owed.activating(
        &mut engine.core.lock().unwrap(),
        |_| Vec::new(),
        reactivate(store.clone()),
    );
    assert_eq!(turned, vec![G]);
    assert!(owed.contains(&G), "marked in the call");
    // Already active: a second call that changes nothing marks nothing new.
    let ((), again) = owed.activating(
        &mut engine.core.lock().unwrap(),
        |_| Vec::new(),
        reactivate(store.clone()),
    );
    assert!(again.is_empty());
    owed.read(&G, read_before);
    assert!(
        owed.contains(&G),
        "a read that started before the mark leaves it"
    );
    owed.read(&G, owed.read_started());
    assert!(!owed.contains(&G), "a read after it takes it off");
    // No community: no feed, no mark.
    set_state(&store, 4);
    store
        .lock()
        .unwrap()
        .execute(
            "UPDATE app_groups SET community_id=NULL WHERE group_id=?1",
            [G.as_slice()],
        )
        .unwrap();
    let ((), dm) = owed.activating(
        &mut engine.core.lock().unwrap(),
        |_| Vec::new(),
        reactivate(store.clone()),
    );
    assert!(dm.is_empty());
    assert!(!owed.contains(&G));
}

/// Fix round 5: an external join over a gone row stages it joining (state 1, `group_join_external`) with its stored
/// history; the stage marks it owed in the same core call, and it stays owed while joining (its feed cannot be read)
/// and through the join, until the feed read after the activation takes the mark off.
#[tokio::test(start_paused = true)]
async fn an_external_join_over_a_gone_row_is_owed_until_its_feed_reads() {
    let (engine, events, _sink, store) = gated_engine_and_store(0).await;
    let owed = engine.removals_owed();
    set_state(&store, 4);
    // `group_join_external`'s move of a gone row (UPDATE app_groups SET state=1, was_gone=1).
    let stage = {
        let store = store.clone();
        move |_: &mut dilla_core::client::ClientCore| set_state(&store, 1)
    };
    let ((), turned) = owed.activating(&mut engine.core.lock().unwrap(), |_| vec![G], stage);
    assert_eq!(turned, vec![G], "left gone: marked");
    assert!(owed.contains(&G));
    // Joining: its feed is not read, the mark stays.
    assert!(engine.clone().feed_read(G).await.is_err());
    assert!(owed.contains(&G), "owed while joining");
    super::JoinPort::joined(&engine, G, 1)
        .await
        .expect("joined");
    assert!(
        eventually(Duration::from_secs(5), || events.seen().contains(&"read")).await,
        "{:?}",
        events.seen()
    );
    assert!(
        !owed.contains(&G),
        "the feed read after the join takes it off"
    );
    engine.stop();
}

/// Fix round 5: when the rows cannot be read after the call, every group of the call's scope is marked (fail closed);
/// a mark on a group with no feed is taken off by its feed read, which finds none.
#[tokio::test]
async fn a_call_whose_rows_cannot_be_read_after_it_marks_its_scope() {
    let (engine, store) =
        active_group_and_store(Arc::new(GateEvents::default()), SocketRequests::new());
    let owed = engine.removals_owed();
    let other = [44u8; 16];
    // The call breaks the rows' read after it (the table is gone): its scope, [G, other], is marked.
    let drop_rows = {
        let store = store.clone();
        move |_: &mut dilla_core::client::ClientCore| {
            store
                .lock()
                .unwrap()
                .execute_batch("ALTER TABLE app_groups RENAME TO app_groups_gone")
                .unwrap();
        }
    };
    let ((), turned) = owed.activating(
        &mut engine.core.lock().unwrap(),
        |_| vec![G, other],
        drop_rows,
    );
    assert_eq!(turned, vec![G, other]);
    assert!(owed.contains(&G) && owed.contains(&other));
    store
        .lock()
        .unwrap()
        .execute_batch("ALTER TABLE app_groups_gone RENAME TO app_groups")
        .unwrap();
    // `other` has no row: its read takes the mark off. `G` is a community group: only a feed read does.
    assert!(engine.clone().feed_read(other).await.is_ok());
    assert!(!owed.contains(&other));
    assert!(owed.contains(&G));
}

/// A feed that waited for the group's backlog is read again as soon as that is in, not at the publisher's next retry.
#[tokio::test(start_paused = true)]
async fn a_feed_that_waited_for_the_backlog_is_read_when_it_is_in() {
    let (engine, events, _sink) = gated_engine(0).await;
    {
        let mut st = engine.st();
        (st.ready_gen, st.swept_gen) = (1, 1);
        st.backlog_owed.insert(G, Default::default());
        st.feed_waits.insert(G);
    }
    engine.backlog_read(G).await;
    let read = || events.seen().contains(&"read");
    assert!(eventually(Duration::from_secs(1), read).await);
    engine.stop();
}

/// A leaf lost as a message is applied leaves the feed to the retry, which resyncs the group: the refusal is not final.
#[tokio::test(start_paused = true)]
async fn a_lost_leaf_met_on_an_apply_is_left_to_the_retry() {
    let (engine, events, sink) = gated_engine(0).await;
    sink.feed_gone.store(1, Ordering::Release);
    let applied = super::timeline::ApplyResult {
        state: 2,
        epoch: 1,
        next_seq: 2,
        new_seqs: vec![1],
        ..Default::default()
    };
    let _ = engine
        .clone()
        .apply_hook(G, applied, super::Source::CatchUp)
        .await;
    use super::removals::FeedFailure::Transient;
    assert!(matches!(
        events.why.lock().unwrap().last(),
        Some(Transient(_))
    ));
    engine.stop();
}

/// Final review O1: a row that cannot be read is no missing row. Its feed read fails for now and leaves the mark, and an
/// apply reports the group unread instead of changed; a row that does not exist has nothing to show.
#[tokio::test]
async fn a_group_whose_row_cannot_be_read_is_not_released() {
    use super::removals::FeedFailure;
    let (engine, events, _sink, store) = gated_engine_and_store(0).await;
    let rename = |sql: &str| store.lock().unwrap().execute_batch(sql).unwrap();
    rename("ALTER TABLE app_groups RENAME TO app_groups_gone");
    assert_eq!(
        engine.clone().feed_read(G).await,
        Err(FeedFailure::Transient("E_CORE_STORAGE".into()))
    );
    assert!(events.seen().is_empty(), "{:?}", events.seen());
    let applied = super::timeline::ApplyResult {
        state: 2,
        epoch: 1,
        next_seq: 2,
        new_seqs: vec![1],
        ..Default::default()
    };
    let _ = engine
        .clone()
        .apply_hook(G, applied, super::Source::CatchUp)
        .await;
    assert_eq!(events.seen(), ["unread"]);
    rename("ALTER TABLE app_groups_gone RENAME TO app_groups");
    assert_eq!(engine.clone().feed_read([0x7e; 16]).await, Ok(()));
    engine.stop();
}

/// Fix round 5: [`super::owed_after`]: out of gone (to any state) or into active is owed; a group already active, or
/// moving between other states, is not; with no `before`, every group not gone is.
#[test]
fn what_a_call_leaves_owed() {
    let (a, b, c, d, e) = ([1u8; 16], [2u8; 16], [3u8; 16], [4u8; 16], [5u8; 16]);
    use std::collections::HashMap;
    let before = HashMap::from([(a, 4), (b, 2), (c, 0), (d, 3)]);
    let after = HashMap::from([(a, 1), (b, 2), (c, 1), (d, 2), (e, 2)]);
    let mut owed = super::owed_after(Some(&before), &after);
    owed.sort();
    assert_eq!(owed, vec![a, d, e]);
    let mut all = super::owed_after(None, &HashMap::from([(a, 4), (b, 1), (c, 2)]));
    all.sort();
    assert_eq!(all, vec![b, c]);
}
