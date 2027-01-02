//! The engine's event loop against a scripted gateway server: a slow decrypt on a group's lane must never leave a
//! gateway event untaken (the gateway tears the connection down after `ack_timeout` of that, and reconnects).

use std::collections::VecDeque;
use std::future::Future;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;

use super::api::{Api, ApiError, CoreHandle, InstanceInfo, with_core};
use super::file_removals::FileAccess;
use super::requests::SocketRequests;
use super::{
    COMMIT_RETRY_MAX, ConnectionEvent, CoreError, Engine, ExpectedGroup, Gid, HashMap, JoinPort,
    JoinRetry, JoinStep, MEMBERSHIP_WAIT, Membership, SyncError, SyncHooks, UNFROZEN_POLL,
    end_open, epoch_moved, feed_unreadable, group_info_epoch, join_named, join_one_again,
    join_retry, open_afresh, open_resync, open_row, wait_unfrozen,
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
        features: Default::default(),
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

    async fn may_join(&self, _: &ExpectedGroup) -> bool {
        true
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
        engine
            .resync_refused(G, &refused(status, code, None), None)
            .await;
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
        engine.resync_refused(G, &e, None).await;
        assert_eq!(engine.state_of(G).await, Some(2), "{e:?}");
    }
}

/// Hooks that keep what was said of the membership.
#[derive(Default)]
struct Memberships(Mutex<Vec<Membership>>);

impl SyncHooks for Memberships {
    fn group_changed(&self, _: [u8; 16]) {}
    fn membership(&self, _: [u8; 16], status: Membership) {
        self.0.lock().unwrap().push(status);
    }
    fn trust_changed(&self) {}
    fn connection(&self, _: ConnectionEvent) {}
    fn community_changed(&self, _: [u8; 16]) {}
}

/// A refused rejoin says that it waits for a member only where a member's commit lets the device back in. It stays said
/// through refusals that can pass, and ends with one that is final and with the membership.
#[tokio::test]
async fn a_refused_rejoin_says_when_it_waits_for_a_member() {
    let core = |code: &'static str| {
        SyncError::Core(dilla_core::client::ClientError {
            code,
            detail: String::new(),
        })
    };
    let frozen = || refused(425, "E_COMMIT_REQUIRED", Some(2_000));
    let (waits, lost) = (Membership::Waiting, Membership::NotMember);
    for (refusals, says) in [
        (vec![frozen()], waits),
        (vec![refused(409, "E_REMOVE_PENDING", None)], waits),
        (vec![invalid("outstanding_proposals")], waits),
        (vec![core("E_CORE_MLS")], waits),
        (vec![refused(0, "E_NETWORK", None)], lost),
        (vec![refused(503, "E_UNAVAILABLE", None)], lost),
        (vec![refused(404, "E_NOT_FOUND", None)], lost),
        (vec![frozen(), refused(0, "E_NETWORK", None)], waits),
        (vec![frozen(), refused(404, "E_NOT_FOUND", None)], lost),
    ] {
        let told = Arc::new(Memberships::default());
        let engine = engine_with_active_group_hooked(told.clone(), SocketRequests::new());
        for e in &refusals {
            engine.resync_refused(G, e, None).await;
        }
        let last = |told: &Memberships| told.0.lock().unwrap().last().copied();
        assert_eq!(last(&told), Some(says), "{refusals:?}");
        engine.report_membership(G, Membership::Member);
        engine.report_membership(G, lost);
        assert_eq!(last(&told), Some(lost), "after {refusals:?}");
        engine.stop();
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

/// A status and a body.
type Answer = (u64, Vec<u8>);

/// An instance for the backlog tests: it answers a group's heal-state (the first `heal_fails` with 503) and its message
/// and handshake pages (the first `message_fails` message pages with `message_refusal`, the rest empty), counting each
/// read; every other request is answered 204.
pub(super) struct Backlog {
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
    /// How often a rejoin read the GroupInfo.
    rejoins: AtomicUsize,
    /// The epoch of the GroupInfo and the tree it answers, which the core refuses (they hold no group), or the refusal
    /// answered in their place.
    epoch: AtomicU64,
    rejoin_refusal: Mutex<Option<(u64, Vec<u8>)>>,
    feeds: Feeds,
    /// The answers to the next message pages of one group (its hex id), before those above.
    pages: Mutex<(String, VecDeque<Answer>)>,
    files: FileFeed,
}

/// What [`Backlog`] does with a read of the feed of removed files: empty pages, unless a test says otherwise.
#[derive(Default)]
struct FileFeed {
    reads: AtomicUsize,
    /// How many reads still fail with 503.
    fails: AtomicUsize,
    /// No read is answered.
    silent: std::sync::atomic::AtomicBool,
}

/// The removal feed reads a [`Backlog`] answered.
#[derive(Default)]
struct Feeds {
    /// The groups asked for, in order, as the route names them.
    asked: Mutex<Vec<String>>,
    /// How long each group's answer takes.
    takes: Mutex<HashMap<String, Duration>>,
    now: Arc<AtomicUsize>,
    at_once: AtomicUsize,
    /// The groups whose heal-state was asked for, in order, and how long each answer takes.
    heals: Mutex<Vec<String>>,
    heal_takes: Mutex<Duration>,
}

impl Feeds {
    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }

    fn takes(&self, group: [u8; 16], takes: Duration) {
        self.takes.lock().unwrap().insert(hex(&group), takes);
    }
}

fn hex(id: &[u8; 16]) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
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
            let group = route.trim_end_matches("/heal-state");
            let group = group.rsplit('/').next().unwrap().to_owned();
            self.feeds.heals.lock().unwrap().push(group);
            takes = *self.feeds.heal_takes.lock().unwrap();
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
        } else if let Some(scripted) = self.scripted_page(&route) {
            self.message_reads.fetch_add(1, Ordering::AcqRel);
            scripted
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
        } else if let Some(query) = route.split("/moderation/file-removals?after=").nth(1) {
            self.files.reads.fetch_add(1, Ordering::AcqRel);
            if self.files.silent.load(Ordering::Acquire) {
                return Ok(());
            }
            if take(&self.files.fails) {
                (503, Vec::new())
            } else {
                (200, empty_page(query))
            }
        } else if let Some((group, query)) = route.split_once("/moderation/removals?after=") {
            let group = group.rsplit('/').next().unwrap().to_owned();
            takes = *self
                .feeds
                .takes
                .lock()
                .unwrap()
                .get(&group)
                .unwrap_or(&takes);
            self.feeds.asked.lock().unwrap().push(group);
            let now = self.feeds.now.fetch_add(1, Ordering::AcqRel) + 1;
            self.feeds.at_once.fetch_max(now, Ordering::AcqRel);
            reading = Some(self.feeds.now.clone());
            if take(&self.feed_gone) {
                (404, refusal_body("E_NOT_FOUND", None))
            } else if take(&self.feed_fails) {
                (503, Vec::new())
            } else {
                (200, empty_page(query))
            }
        } else if route.ends_with("/info") {
            self.rejoins.fetch_add(1, Ordering::AcqRel);
            let refusal = self.rejoin_refusal.lock().unwrap().clone();
            refusal.unwrap_or_else(|| {
                let info = Value::Array(vec![
                    Value::Uint(self.epoch.load(Ordering::Acquire)),
                    Value::Bytes(vec![0; 4]),
                    Value::Bytes(vec![0; 32]),
                    Value::Uint(9),
                ]);
                (200, info.encode())
            })
        } else if route.ends_with("/tree") {
            let tree = Value::Array(vec![
                Value::Uint(self.epoch.load(Ordering::Acquire)),
                Value::Bytes(vec![0; 4]),
                Value::Bytes(vec![0; 32]),
            ]);
            (200, tree.encode())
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

impl Backlog {
    fn scripted_page(&self, route: &str) -> Option<Answer> {
        let mut pages = self.pages.lock().unwrap();
        let its = !pages.0.is_empty() && route.contains(&format!("/{}/messages?", pages.0));
        its.then(|| pages.1.pop_front()).flatten()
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

/// The empty page of a removal feed read with `query`, which starts with the cursor.
fn empty_page(query: &str) -> Vec<u8> {
    let after: u64 = query.split('&').next().unwrap().parse().unwrap();
    Value::Array(vec![Value::Array(Vec::new()), Value::Uint(after)]).encode()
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
        files: FileFeed::default(),
        messages_at_once: AtomicUsize::new(0),
        feed_fails: AtomicUsize::new(0),
        feed_gone: AtomicUsize::new(0),
        next_seq: AtomicU64::new(0),
        rejoins: AtomicUsize::new(0),
        epoch: AtomicU64::new(1),
        rejoin_refusal: Mutex::new(None),
        feeds: Feeds::default(),
        pages: Mutex::default(),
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
pub(super) async fn eventually(within: Duration, done: impl Fn() -> bool) -> bool {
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
        .resync_refused(G, &refused(404, "E_NOT_FOUND", None), None)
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
    *sink.rejoin_refusal.lock().unwrap() = Some((404, refusal_body("E_NOT_FOUND", None)));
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
        .resync_refused(G, &refused(404, "E_NOT_FOUND", None), None)
        .await;
    tokio::time::sleep(Duration::from_secs(1800)).await;
    assert_eq!(message_reads(&sink), 1);
    assert!(engine.st().backlog_owed.is_empty(), "nothing is kept of it");
    engine.stop();
}

/// An engine whose group was pruned past what it read, and whose rejoin is refused: with `refusal`, or by its core.
async fn pruned_engine(refusal: Option<(u64, &str)>) -> (Arc<Engine>, Arc<Backlog>) {
    let (engine, sink) = caught_up_engine().await;
    *sink.message_refusal.lock().unwrap() = (410, refusal_body("E_PRUNED", None));
    sink.message_fails.store(usize::MAX, Ordering::Release);
    *sink.rejoin_refusal.lock().unwrap() =
        refusal.map(|(status, code)| (status, refusal_body(code, None)));
    (engine, sink)
}

fn rejoins(sink: &Backlog) -> usize {
    sink.rejoins.load(Ordering::Acquire)
}

/// A commit made in `epoch` reaches the engine past a gap, and is worked off.
async fn commit_past_a_gap(engine: &Arc<Engine>, epoch: u64) {
    let seq = engine.row(G).await.expect("G").next_seq + 1;
    let f = Frame {
        op: Op::HANDSHAKE,
        n: 0,
        group_id: Some(G),
        payload: vec![
            Value::Uint(seq),
            Value::Uint(epoch),
            Value::Uint(1),
            Value::Null,
            Value::Bytes(vec![0; 64]),
        ],
    };
    engine
        .lanes
        .run(&super::key(&G), engine.clone().frame_job(f))
        .await;
}

/// The time within which a reason to try a refused rejoin again takes effect.
const SOON: Duration = Duration::from_millis(super::RESYNC_SPREAD_MS + 100);

/// A device whose unread messages were pruned rejoins; a refusal that can pass is not the end of it. Each new epoch of
/// the group brings the next try forward, not to that moment but to one soon after it, and no epoch brings two.
#[tokio::test(start_paused = true)]
async fn a_refused_rejoin_is_tried_once_more_for_each_new_epoch() {
    let (engine, sink) = pruned_engine(None).await;
    // The GroupInfo is of epoch 1; the core refuses it.
    frame_past_a_gap(&engine, G).await;
    assert!(eventually(Duration::from_secs(1), || rejoins(&sink) > 0).await);
    let a_try = rejoins(&sink);
    commit_past_a_gap(&engine, 0).await;
    tokio::time::sleep(SOON).await;
    assert_eq!(rejoins(&sink), a_try, "epoch 1 was tried");
    sink.epoch.store(2, Ordering::Release);
    commit_past_a_gap(&engine, 1).await;
    assert_eq!(rejoins(&sink), a_try, "not at once");
    tokio::time::sleep(SOON).await;
    assert_eq!(rejoins(&sink), 2 * a_try, "epoch 2 is new");
    commit_past_a_gap(&engine, 1).await;
    tokio::time::sleep(SOON).await;
    assert_eq!(rejoins(&sink), 2 * a_try, "and was tried");
    // An instance whose frames name epochs its GroupInfo never reaches gets one try out of many.
    for epoch in 6..40 {
        commit_past_a_gap(&engine, epoch).await;
    }
    tokio::time::sleep(SOON).await;
    assert_eq!(rejoins(&sink), 3 * a_try);
    engine.stop();
}

/// Many devices that wait for the same group do not all come at the moment its epoch moves.
#[tokio::test(start_paused = true)]
async fn rejoins_that_wait_for_an_epoch_come_spread() {
    let start = tokio::time::Instant::now();
    let mut waits = Vec::new();
    for _ in 0..12 {
        let (engine, sink) = pruned_engine(Some((425, "E_COMMIT_REQUIRED"))).await;
        frame_past_a_gap(&engine, G).await;
        assert!(eventually(Duration::from_secs(1), || rejoins(&sink) == 1).await);
        let moved = start.elapsed();
        commit_past_a_gap(&engine, 4).await;
        assert!(eventually(SOON, || rejoins(&sink) == 2).await);
        waits.push(start.elapsed() - moved);
        engine.stop();
    }
    let (min, max) = (waits.iter().min().unwrap(), waits.iter().max().unwrap());
    assert!(*max - *min > Duration::from_millis(300), "{waits:?}");
}

/// The Remove of a device's ended leaf is outstanding when the device comes back: the instance refuses its rejoin until a
/// member has committed that, and asks the device once more then (server 0.6.3). It is in again on the same connection,
/// long before its backoff's turn.
#[tokio::test(start_paused = true)]
async fn a_rejoin_that_waited_for_its_remove_is_tried_when_the_instance_says_so() {
    let (engine, sink) = pruned_engine(Some((409, "E_REMOVE_PENDING"))).await;
    let gateway = Arc::new(WsGateway::connect_with(
        url::Url::parse("http://127.0.0.1:1").unwrap(),
        AuthToken::new("token"),
        GatewayOptions::default(),
    ));
    let asked = || {
        let f = Frame {
            op: Op::COMMIT_NEEDED,
            n: 0,
            group_id: Some(G),
            payload: vec![
                Value::Uint(1),
                Value::Array(Vec::new()),
                Value::Uint(30_000),
                Value::Uint(0),
            ],
        };
        engine.on_frame(&gateway, f);
    };
    frame_past_a_gap(&engine, G).await;
    assert!(eventually(Duration::from_secs(1), || rejoins(&sink) == 1).await);
    assert_eq!(engine.state_of(G).await, Some(3));
    // Its backoff has grown to five minutes meanwhile, and its turn has just been.
    tokio::time::sleep(Duration::from_secs(1800)).await;
    let tries = rejoins(&sink) + 1;
    assert!(eventually(Duration::from_secs(400), || rejoins(&sink) == tries).await);
    asked();
    assert!(eventually(SOON, || rejoins(&sink) == tries + 1).await);
    // Who was kicked is told so then, and that is the end of it.
    *sink.rejoin_refusal.lock().unwrap() = Some((404, refusal_body("E_NOT_FOUND", None)));
    asked();
    assert!(eventually(SOON, || rejoins(&sink) == tries + 2).await);
    asked();
    tokio::time::sleep(Duration::from_secs(1800)).await;
    assert_eq!(rejoins(&sink), tries + 2);
    engine.stop();
}

/// In a quiet group the rejoin is tried again on the catch-up's backoff: soon at first, then every five minutes.
#[tokio::test(start_paused = true)]
async fn a_refused_rejoin_is_tried_again_on_the_backoff() {
    let (engine, sink) = pruned_engine(Some((425, "E_COMMIT_REQUIRED"))).await;
    frame_past_a_gap(&engine, G).await;
    assert!(eventually(Duration::from_secs(1), || rejoins(&sink) == 1).await);
    assert!(
        eventually(Duration::from_secs(7), || rejoins(&sink) == 2).await,
        "tried again within the first backoff"
    );
    tokio::time::sleep(Duration::from_secs(3600)).await;
    let tries = rejoins(&sink);
    assert!((10..=20).contains(&tries), "{tries} tries in an hour");
    engine.stop();
}

/// A device rejoins a group that it holds also while the lists are the last start's, and is tried again when it is
/// refused. What was written meanwhile waits for both: for the lists, and to be let in.
#[tokio::test(start_paused = true)]
async fn a_refused_rejoin_is_tried_again_while_the_lists_are_kept() {
    let (engine, sink) = pruned_engine(Some((425, "E_COMMIT_REQUIRED"))).await;
    engine.api.socket().keep_to_names();
    frame_past_a_gap(&engine, G).await;
    assert!(eventually(Duration::from_secs(1), || rejoins(&sink) == 1).await);
    assert!(eventually(Duration::from_secs(7), || rejoins(&sink) == 2).await);
    let text = Value::Array(vec![
        Value::Uint(0),
        Value::Null,
        Value::Text("still to be sent".into()),
        Value::Array(Vec::new()),
    ]);
    let queued = engine
        .core
        .lock()
        .unwrap()
        .send_prepare(&G, &text.encode(), 1_800_000_000);
    queued.unwrap();
    let target = engine.row(G).await.unwrap().target_id;
    engine.lists_read(&[target].into()).await;
    commit_past_a_gap(&engine, 4).await;
    assert!(eventually(SOON, || rejoins(&sink) == 3).await);
    let states: Vec<_> = engine.outbox(G).await.iter().map(|r| r.state).collect();
    assert!(matches!(states[..], [0 | 1]), "not failed: {states:?}");
    engine.stop();
}

/// What is written while a refused rejoin waits is not failed by the tries that follow, only by a refusal that is final.
#[tokio::test(start_paused = true)]
async fn a_rejoin_tried_again_keeps_what_was_written_meanwhile() {
    for lost in [false, true] {
        let (engine, sink) = pruned_engine(None).await;
        let states = || async {
            engine
                .outbox(G)
                .await
                .iter()
                .map(|r| r.state)
                .collect::<Vec<_>>()
        };
        frame_past_a_gap(&engine, G).await;
        assert!(eventually(Duration::from_secs(1), || rejoins(&sink) > 0).await);
        // Held in the outbox, as a message whose turn has not come.
        engine.st().heal_blocked.insert(G);
        let text = Value::Array(vec![
            Value::Uint(0),
            Value::Null,
            Value::Text("still to be sent".into()),
            Value::Array(Vec::new()),
        ]);
        engine
            .core
            .lock()
            .unwrap()
            .send_prepare(&G, &text.encode(), 1_800_000_000)
            .unwrap();
        let tries = rejoins(&sink);
        commit_past_a_gap(&engine, 1).await;
        assert!(eventually(SOON, || rejoins(&sink) > tries).await);
        assert!(matches!(states().await[..], [0 | 1]), "not failed");
        // Refused at its commit now, as an instance does: the group needs a rejoin before anything else.
        if lost {
            engine
                .core
                .lock()
                .unwrap()
                .group_membership_lost(&G)
                .unwrap();
            assert!(matches!(states().await[..], [0 | 1]), "not failed");
        }
        *sink.rejoin_refusal.lock().unwrap() = Some((404, refusal_body("E_NOT_FOUND", None)));
        commit_past_a_gap(&engine, 2).await;
        assert!(eventually(SOON, || engine.st().backlog_owed.is_empty()).await);
        assert_eq!(states().await, [2], "failed");
        engine.stop();
    }
}

/// A refusal that is final stays one: no access, no such group, a closed group.
#[tokio::test(start_paused = true)]
async fn a_rejoin_refused_for_good_is_not_tried_again() {
    for refusal in [
        (403, "E_FORBIDDEN"),
        (404, "E_NOT_FOUND"),
        (409, "E_GROUP_CLOSED"),
    ] {
        let (engine, sink) = pruned_engine(Some(refusal)).await;
        frame_past_a_gap(&engine, G).await;
        assert!(eventually(Duration::from_secs(1), || rejoins(&sink) == 1).await);
        commit_past_a_gap(&engine, 4).await;
        tokio::time::sleep(Duration::from_secs(3600)).await;
        assert_eq!(rejoins(&sink), 1, "{refusal:?}");
        assert!(engine.st().backlog_owed.is_empty(), "{refusal:?}");
        engine.stop();
    }
}

/// A group that needs a rejoin already when the app starts is no worse off: its refused rejoin is tried again on the
/// backoff, for a new epoch, and at the next ready.
#[tokio::test(start_paused = true)]
async fn a_refused_rejoin_of_a_lost_group_is_tried_again() {
    let (engine, sink) = backlog_engine(0, 0).await;
    *sink.rejoin_refusal.lock().unwrap() = Some((425, refusal_body("E_COMMIT_REQUIRED", None)));
    engine
        .core
        .lock()
        .unwrap()
        .group_membership_lost(&G)
        .unwrap();
    engine.on_ready(ready_info());
    assert!(eventually(Duration::from_secs(1), || rejoins(&sink) == 1).await);
    assert_eq!(engine.state_of(G).await, Some(3));
    assert!(
        eventually(Duration::from_secs(7), || rejoins(&sink) == 2).await,
        "the backoff"
    );
    commit_past_a_gap(&engine, 4).await;
    assert!(
        eventually(SOON, || rejoins(&sink) == 3).await,
        "a new epoch"
    );
    commit_past_a_gap(&engine, 4).await;
    tokio::time::sleep(SOON).await;
    assert_eq!(rejoins(&sink), 3, "the same one");
    engine.on_ready(ready_info());
    assert!(
        eventually(Duration::from_secs(1), || rejoins(&sink) == 4).await,
        "a new ready"
    );
    assert!(
        eventually(Duration::from_secs(7), || rejoins(&sink) == 5).await,
        "and its backoff"
    );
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

/// An instance deletes the lines, plays and states of a call that has ended, and says nothing of it: a device that was
/// behind reads nothing, and its number stays below the instance's. That is the end of it, not a read to be repeated.
#[tokio::test(start_paused = true)]
async fn an_ended_call_whose_messages_are_deleted_is_read_once() {
    let (engine, sink) = backlog_engine(0, 0).await;
    let call = [0xCA; 16];
    hold_group(&engine, call, true);
    // Only the call is behind.
    let empty = Value::Array(Vec::new()).encode();
    {
        let mut core = engine.core.lock().unwrap();
        core.group_apply(&G, &empty, &empty, 9).unwrap();
    }
    sink.next_seq.store(10, Ordering::Release);
    engine.on_ready(ready_info());
    assert!(eventually(Duration::from_secs(1), || message_reads(&sink) == 2).await);
    assert!(engine.row(call).await.expect("the call").next_seq < 10);
    tokio::time::sleep(Duration::from_secs(1200)).await;
    assert_eq!(message_reads(&sink), 2, "nothing is read again");
    assert!(!engine.st().backlog_owed.contains_key(&call), "nor owed");
    engine.stop();
}

/// A running call is not settled by half a read: when the page after a full one fails, the rest stays owed and is read.
#[tokio::test(start_paused = true)]
async fn a_call_whose_read_fails_after_a_page_is_read_again() {
    let (engine, sink) = backlog_engine(0, 0).await;
    let call = [0xCA; 16];
    hold_group(&engine, call, true);
    // Deleted rows: they bring nothing but their numbers.
    let row = |seq: u64| {
        Value::Array(vec![
            Value::Uint(seq),
            Value::Uint(0),
            Value::Bytes(vec![7; 16]),
            Value::Null,
            Value::Null,
            Value::Bytes(vec![0; 32]),
            Value::Uint(0),
            Value::Uint(1),
        ])
    };
    let first = engine.row(call).await.expect("the call").next_seq;
    let full = first + super::timeline::MESSAGE_PAGE as u64;
    let page = |from: u64, to: u64| (200, Value::Array((from..to).map(row).collect()).encode());
    let end = full + 5;
    let answers = [page(first, full), (503, Vec::new()), page(full, end)];
    *sink.pages.lock().unwrap() = (crate::state::hex(&call), answers.into());
    sink.next_seq.store(end, Ordering::Release);
    engine.on_ready(ready_info());
    let left = || sink.pages.lock().unwrap().1.len();
    assert!(eventually(Duration::from_secs(1), || left() == 1).await);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(engine.row(call).await.expect("the call").next_seq, full);
    assert!(engine.st().backlog_owed.contains_key(&call), "still owed");
    assert!(
        eventually(Duration::from_secs(7), || left() == 0).await,
        "read again within the first backoff"
    );
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(engine.row(call).await.expect("the call").next_seq, end);
    assert!(!engine.st().backlog_owed.contains_key(&call), "settled");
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
pub(super) struct GateEvents {
    seen: Mutex<Vec<&'static str>>,
    why: Mutex<Vec<super::removals::FeedFailure>>,
    owed: std::sync::OnceLock<super::RemovalsOwed>,
    owed_seen: Mutex<Vec<bool>>,
}

impl GateEvents {
    pub(super) fn seen(&self) -> Vec<&'static str> {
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
pub(super) async fn gated_engine_and_store(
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
        files: FileFeed::default(),
        messages_at_once: AtomicUsize::new(0),
        feed_fails: AtomicUsize::new(feed_fails),
        feed_gone: AtomicUsize::new(0),
        next_seq: AtomicU64::new(0),
        rejoins: AtomicUsize::new(0),
        epoch: AtomicU64::new(1),
        rejoin_refusal: Mutex::new(None),
        feeds: Feeds::default(),
        pages: Mutex::default(),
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
    engine.removals_owed.mark(&[G]);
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
    engine.removals_owed.mark(&[G]);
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

/// A feed read between the core call that turned the group active and its activation has released it: the activation does
/// not hold it again, which took the open messages off the screen until the next read. A mark set after that read (the
/// group moved again) still holds it.
#[tokio::test(start_paused = true)]
async fn an_activation_after_the_feed_read_holds_only_a_group_marked_again() {
    for moved_again in [false, true] {
        let (engine, events, _sink) = gated_engine(0).await;
        engine.removals_owed.mark(&[G]);
        engine.recover_removals(G).await.expect("the feed is read");
        assert_eq!(events.seen(), ["read"]);
        assert!(!engine.removals_owed.contains(&G));
        if moved_again {
            engine.removals_owed.mark(&[G]);
        }
        engine.clone().activate(G).await;
        let reads = || events.seen().iter().filter(|e| **e == "read").count();
        assert!(eventually(Duration::from_secs(5), || reads() >= 2).await);
        let seen = events.seen();
        let next = if moved_again { "unread" } else { "changed" };
        assert_eq!(seen[1], next, "{seen:?}");
        let held = seen.iter().filter(|e| **e == "unread").count();
        assert_eq!(held, usize::from(moved_again), "{seen:?}");
        assert!(!engine.removals_owed.contains(&G));
        engine.stop();
    }
}

/// A read of the file feed that fails is tried again after 5 s, and after 10 s when that fails, too. A frame meanwhile
/// causes a read of its own, which neither shortens the pause nor adds a second timer.
#[tokio::test(start_paused = true)]
async fn the_file_feed_pauses_longer_after_each_failure() {
    let (engine, _events, sink) = gated_engine(0).await;
    sink.files.fails.store(3, Ordering::Release);
    engine.files().host(true);
    let start = tokio::time::Instant::now();
    let reads_at = async |ms| {
        tokio::time::sleep_until(start + Duration::from_millis(ms)).await;
        sink.files.reads.load(Ordering::Acquire)
    };
    engine.request_file_read(G);
    assert_eq!(reads_at(2_000).await, 1);
    engine.files_removed(G);
    assert_eq!(reads_at(4_500).await, 2, "the frame's own");
    assert_eq!(reads_at(5_500).await, 3, "the first pause");
    assert_eq!(reads_at(14_500).await, 3, "one timer, and a longer pause");
    assert_eq!(reads_at(15_500).await, 4);
    let row = engine.row(G).await.unwrap();
    assert_eq!(engine.files().access(&row), FileAccess::Open);
    assert_eq!(reads_at(600_000).await, 4, "a good read ends it");
    engine.stop();
}

/// What moderators removed while the account was out came with no frame: after a rejoin the files wait for a new read.
#[tokio::test(start_paused = true)]
async fn the_files_wait_for_a_new_read_after_a_rejoin() {
    let (engine, _events, sink) = gated_engine(0).await;
    engine.files().host(true);
    engine.request_file_read(G);
    let row = engine.row(G).await.unwrap();
    let access = || engine.files().access(&row);
    let reads = || sink.files.reads.load(Ordering::Acquire);
    assert!(eventually(Duration::from_secs(1), || access() == FileAccess::Open).await);
    sink.files.silent.store(true, Ordering::Release);
    engine.rejoined([8; 16]);
    assert!(eventually(Duration::from_secs(1), || reads() == 2).await);
    assert_eq!(access(), FileAccess::Waiting);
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
        st.feed_waits
            .insert((crate::sync::removals::Feed::Messages, G));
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

/// A catch-up that another task asks for (the history share's, while a join is handled) waits for its turn on the
/// group's lane: it does not take a commit that is still on its way for one that did not land.
#[tokio::test(start_paused = true)]
async fn a_catch_up_of_another_task_waits_for_a_commit_on_its_way() {
    let (engine, sink) = backlog_engine(0, 0).await;
    let staged = |engine: &Arc<Engine>| {
        let engine = engine.clone();
        async move { engine.row(G).await.expect("G").pending_commit }
    };
    let none = Value::Array(Vec::new()).encode();
    engine.core.lock().unwrap().commit_build(&G, &none).unwrap();
    let (answer, answered) = tokio::sync::oneshot::channel::<()>();
    engine.lane_spawn(&super::key(&G), async move {
        let _ = answered.await;
    });
    let this = engine.clone();
    let asked = tokio::spawn(async move { this.catch_up(G).await });
    assert!(
        eventually(Duration::from_secs(1), || asked.is_finished()
            || engine.lanes.queued(&super::key(&G)) == 2)
        .await
    );
    assert!(staged(&engine).await, "the commit is not dropped");
    assert_eq!(message_reads(&sink), 0);
    answer.send(()).unwrap();
    assert!(asked.await.unwrap());
    assert!(!staged(&engine).await, "the log has no such commit");
}

/// The start (plan 2026-12-29, step 3a): the pass nobody waits for stays back until the page is shown. One group's own
/// pass, for somebody who waits, and the pass a removal feed asks for run at once meanwhile.
#[tokio::test(start_paused = true)]
async fn only_a_pass_nobody_waits_for_waits_for_the_page() {
    let engine = engine(Arc::new(NoHooks {
        ready: AtomicUsize::new(0),
        down: AtomicUsize::new(0),
    }));
    let page = super::trust::PAGE_WAIT;
    let at = tokio::time::Instant::now();
    engine.expect_page();
    engine.refresh_trust().await;
    assert_eq!(at.elapsed(), Duration::ZERO, "no ready yet");
    engine.page.ready(1);
    engine.refresh_group_trust([1; 16]).await;
    engine.refresh_joining_trust([1; 16]).await;
    engine
        .refresh_trust_for(
            super::trust::Scope::All,
            Some((super::removals::Feed::Messages, [1; 16])),
        )
        .await;
    assert_eq!(at.elapsed(), Duration::ZERO, "somebody waits for these");
    tokio::join!(engine.refresh_trust(), async {
        tokio::time::sleep(page / 5).await;
        engine.page_shown(1);
    });
    assert_eq!(at.elapsed(), page / 5, "until the page is shown");
    engine.page.ready(2);
    engine.refresh_trust().await;
    assert_eq!(at.elapsed(), page / 5 + page, "no longer than that");
    engine.page.ready(3);
    tokio::join!(engine.refresh_trust(), async { engine.stop() });
    assert_eq!(at.elapsed(), page / 5 + page, "a stop lets it go");
}

/// Somebody who asks for a group's leaves anew gets them read after they asked, also when the pass that ran meanwhile had
/// read one of them before: it settles that leaf after it was forgotten.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_group_asked_for_anew_is_not_settled_by_the_pass_before() {
    let engine = engine(Arc::new(NoHooks {
        ready: AtomicUsize::new(0),
        down: AtomicUsize::new(0),
    }));
    let g = [1; 16];
    let (begun, is_begun) = tokio::sync::oneshot::channel();
    let (end, ends) = tokio::sync::oneshot::channel::<()>();
    let running = engine.clone();
    let before = tokio::spawn(async move {
        let pass = async move {
            begun.send(()).unwrap();
            ends.await.unwrap();
        };
        running.trust_pass.run_first(pass).await;
    });
    is_begun.await.unwrap();
    let asks = engine.clone();
    let asked = tokio::spawn(async move { asks.refresh_group_trust(g).await });
    while !engine.trust_pass.first_waits() {
        tokio::task::yield_now().await;
    }
    engine.trust.lock().await.settle_for_test(&g, 0);
    end.send(()).unwrap();
    before.await.unwrap();
    asked.await.unwrap();
    assert!(!engine.trust.lock().await.settled_for_test(&g));
    engine.stop();
}

/// The refusal of [`refused_lists`], one at a time: every engine here is the same device to it.
struct RefusedLists {
    fault: super::trust::faults::DeviceListFault,
    _alone: tokio::sync::MutexGuard<'static, ()>,
}

impl std::ops::Deref for RefusedLists {
    type Target = super::trust::faults::DeviceListFault;
    fn deref(&self) -> &Self::Target {
        &self.fault
    }
}

/// Refuses `engine`'s reads of the own user's list, whose leaf is in `G`, at once, and counts them. The refusal asks for
/// no wait, so that only the client's own backoff is between two tries.
async fn refused_lists(engine: &Arc<Engine>) -> RefusedLists {
    static ALONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let alone = ALONE.lock().await;
    let raw = super::api::with_core(&engine.core, |c| c.identity()).await;
    let own = super::api::Identity::decode(&raw.unwrap()).unwrap();
    let (device, user) = (own.device_id.unwrap(), own.user_id.unwrap());
    RefusedLists {
        fault: super::trust::faults::fail_device_list_reads_with(
            device,
            user,
            503,
            "E_UNAVAILABLE",
        ),
        _alone: alone,
    }
}

/// A ready of the test's own, without groups to catch up.
fn a_ready(generation: u64) -> crate::gateway::ReadyInfo {
    crate::gateway::ReadyInfo {
        n: generation,
        device_id: [3; 16],
        user_id: [2; 16],
        generation,
        resume_token: [0; 32],
        wire: 0,
        e2ee: 0,
        media: 0,
        keypackages_remaining: 0,
        groups: Vec::new(),
        boot_id: [4; 16],
    }
}

/// An engine that expects a page, right after a ready whose page is not shown.
async fn waits_for_its_page() -> (Arc<Engine>, RefusedLists) {
    let (engine, _events, _sink) = gated_engine(0).await;
    let lists = refused_lists(&engine).await;
    engine.expect_page();
    engine.st().ready_gen = 1;
    engine.page.ready(1);
    (engine, lists)
}

/// Well under the wait for the page, and well over what the store needs.
const AT_ONCE: Duration = Duration::from_millis(2_500);

/// Review of step 3a, I1: the wait for the page keeps nothing else: a join, whose first step is the read of the Welcomes,
/// and the job of the next ready run meanwhile.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_join_and_the_next_ready_do_not_wait_for_the_page() {
    let (engine, lists) = waits_for_its_page().await;
    engine.on_ready(a_ready(1));
    let welcomes = tokio::time::timeout(AT_ONCE, engine.poll_welcomes());
    welcomes.await.expect("the Welcomes are read at once");
    assert_eq!(lists.refused(), 0, "the pass waits");
    engine.st().ready_gen = 2;
    engine.page.ready(2);
    engine.on_ready(a_ready(2));
    let job = async {
        while engine.st().swept_gen != 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let job = tokio::time::timeout(AT_ONCE, job).await;
    job.expect("the next ready's job runs at once");
    engine.page_shown(2);
    assert!(eventually(AT_ONCE, || engine.ready_job_done_for_test() == 2).await);
    assert!(lists.refused() > 0, "and with the page the pass");
    engine.stop();
}

/// Review of step 3a, I1: a list read before a ready does not count as read after it, though the pass that read it ends
/// later.
#[test]
fn a_leaf_read_before_a_ready_is_not_settled_after_it() {
    let mut memory = super::trust::TrustMemory::default();
    let read = memory.reading();
    memory.forget_read_leaves();
    memory.settle_for_test(&G, read);
    assert!(!memory.settled_for_test(&G));
    let read = memory.reading();
    memory.settle_for_test(&G, read);
    assert!(memory.settled_for_test(&G));
}

/// Review of step 3a, I2: an import of history needs the lists of the people who wrote it, and one of them may have left
/// the group: every group's lists are read, at once, and a list that could not be read before is asked for again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_import_reads_the_lists_of_senders_outside_its_group() {
    let (engine, lists) = waits_for_its_page().await;
    let left = [0x4e; 16];
    assert_ne!(left, G, "the senders' leaf is in another group");
    let senders = std::collections::BTreeSet::from([[2; 16]]);
    let read = engine.refresh_senders_trust(left, &senders);
    tokio::time::timeout(AT_ONCE, read).await.expect("at once");
    assert_eq!(lists.refused(), 1);
    let read = engine.refresh_senders_trust(left, &senders);
    tokio::time::timeout(AT_ONCE, read).await.expect("at once");
    assert_eq!(lists.refused(), 2, "again, before its backoff ended");
    engine.stop();
}

/// PR #341 review: a shared read of a group's leaves whose list read failed is answered as failed, to the caller that
/// started it and to one that comes while it is fresh (which reads nothing again): the voice loop leaves a call on a
/// leaf verdict only after a read that succeeded, not on a cached list that may predate the device.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_shared_leaf_read_that_failed_is_answered_as_failed() {
    let (engine, _events, _sink) = gated_engine(0).await;
    let lists = refused_lists(&engine).await;
    let within = Duration::from_secs(10);
    let once = engine.refresh_group_trust_once(G, within);
    let read = tokio::time::timeout(AT_ONCE, once).await.expect("at once");
    assert_eq!(lists.refused(), 1, "the list was asked for");
    assert!(!read, "a read that failed is no read");
    let once = engine.refresh_group_trust_once(G, within);
    let again = tokio::time::timeout(AT_ONCE, once).await.expect("at once");
    assert_eq!(lists.refused(), 1, "held back");
    assert!(!again, "and still no read");
    engine.stop();
}

/// Review of step 3a, I3 and N1: a member without a known list who joins a running call is read at once: the call is
/// silent until then. A new member comes with an epoch: the messages of a call ask for no pass of its group, or a busy
/// call would keep the pass of everything from its end.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_a_new_epoch_of_a_running_call_is_read_at_once() {
    let (engine, _events, _sink, store) = gated_engine_and_store(0).await;
    let lists = refused_lists(&engine).await;
    engine.expect_page();
    engine.st().ready_gen = 1;
    engine.page.ready(1);
    let to_call = "UPDATE app_groups SET kind=1 WHERE group_id=?1";
    let changed = store.lock().unwrap().execute(to_call, [G.as_slice()]);
    assert_eq!(changed.unwrap(), 1);
    let apply = async |seq: u64, epoch_changed: bool| {
        let applied = super::timeline::ApplyResult {
            state: 2,
            epoch: 1,
            next_seq: seq + 1,
            new_seqs: vec![seq],
            epoch_changed,
            ..Default::default()
        };
        let applied = engine.clone().apply_hook(G, applied, super::Source::Frame);
        applied.await.expect("applied");
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    for seq in 1..=5 {
        apply(seq, false).await;
    }
    assert_eq!(lists.refused(), 0, "passes for five messages");
    apply(6, true).await;
    assert!(eventually(AT_ONCE, || lists.refused() > 0).await, "at once");
    engine.stop();
}

/// Plan held-message-wait: stores the rows `seqs` of `G` as received and held with `reason` (a sender's list to read).
fn store_held(
    store: &Mutex<rusqlite::Connection>,
    seqs: std::ops::RangeInclusive<u64>,
    reason: &str,
) {
    let held = "INSERT INTO app_messages(group_id,seq,epoch,recv_ts,status,reason,sender_user,sender_device,franking_tag) \
                VALUES(?1,?2,1,1,?3,?4,?5,?6,x'')";
    let status = if reason.is_empty() { 0 } else { 1 };
    let c = store.lock().unwrap();
    for seq in seqs {
        let row = rusqlite::params![
            G.as_slice(),
            seq as i64,
            status,
            reason,
            [7u8; 16].as_slice(),
            [8u8; 16].as_slice()
        ];
        assert_eq!(c.execute(held, row).unwrap(), 1);
    }
}

/// An apply of the messages `seqs` of `G`, as a live frame brings them.
async fn apply_messages(engine: &Arc<Engine>, seqs: Vec<u64>) {
    let applied = super::timeline::ApplyResult {
        state: 2,
        epoch: 1,
        next_seq: seqs.iter().max().map_or(1, |s| s + 1),
        new_seqs: seqs,
        ..Default::default()
    };
    let applied = engine.clone().apply_hook(G, applied, super::Source::Frame);
    applied.await.expect("applied");
}

/// Plan held-message-wait: a new message held for its sender's list (none read yet, or one that does not name the
/// device) is what the look finds, a readable one is not, and with no page to wait for nothing is looked at.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_message_is_found_only_while_the_passes_wait_for_the_page() {
    let (engine, _events, _sink, store) = gated_engine_and_store(0).await;
    store_held(&store, 1..=1, "E_DEVICE_LIST_STALE");
    store_held(&store, 2..=2, "E_DEVICE_UNLISTED");
    store_held(&store, 3..=3, "");
    store_held(&store, 4..=4, "E_DEVICE_REVOKED");
    // No page expected: nothing is looked at, though a held row is there.
    assert!(!engine.held_for_list(G, &[1]).await, "no page, no look");
    engine.expect_page();
    engine.st().ready_gen = 1;
    engine.page.ready(1);
    assert!(engine.held_for_list(G, &[1]).await, "no list yet");
    assert!(
        engine.held_for_list(G, &[2]).await,
        "a list without the device"
    );
    assert!(!engine.held_for_list(G, &[3]).await, "readable");
    assert!(!engine.held_for_list(G, &[4]).await, "final");
    assert!(!engine.held_for_list(G, &[3, 4]).await);
    assert!(!engine.held_for_list(G, &[]).await);
    engine.page_shown(1);
    assert!(!engine.held_for_list(G, &[1]).await, "the page is shown");
    engine.stop();
}

/// Plan held-message-wait: after a ready whose page is not shown, a new message held for its sender's list has the list
/// read at once; a readable one waits for the page, as before.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_message_is_read_at_once_a_readable_one_waits_for_the_page() {
    let (engine, _events, _sink, store) = gated_engine_and_store(0).await;
    let lists = refused_lists(&engine).await;
    engine.expect_page();
    engine.st().ready_gen = 1;
    engine.page.ready(1);
    store_held(&store, 1..=1, "");
    apply_messages(&engine, vec![1]).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(lists.refused(), 0, "a readable message waits for the page");
    store_held(&store, 2..=2, "E_DEVICE_LIST_STALE");
    apply_messages(&engine, vec![2]).await;
    assert!(eventually(AT_ONCE, || lists.refused() > 0).await, "at once");
    assert!(engine.page.holds(), "before the page");
    engine.stop();
}

/// Review of 8c6dd6ffc, I1: after a reconnect a sender whose list cannot be read sends many messages: one pass of the
/// group (and one more for those that came while it ran) reads the list, and its backoff stands, so the list is not
/// asked for with every message.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn many_held_messages_read_the_list_once() {
    let (engine, _events, _sink, store) = gated_engine_and_store(0).await;
    let lists = refused_lists(&engine).await;
    engine.expect_page();
    engine.st().ready_gen = 1;
    engine.page.ready(1);
    store_held(&store, 1..=20, "E_DEVICE_LIST_STALE");
    // The first message's pass reads the list at once, and the read takes long: the other 19 come while it runs.
    lists.hold_trust_reads();
    apply_messages(&engine, vec![1]).await;
    assert!(lists.trust_read_waiting(AT_ONCE).await, "at once");
    for seq in 2..=20 {
        apply_messages(&engine, vec![seq]).await;
    }
    lists.fail_held_then_lift();
    assert!(eventually(AT_ONCE, || lists.refused() > 0).await, "read");
    assert!(
        eventually(AT_ONCE, || engine.st().held_passes.is_empty()).await,
        "the passes end"
    );
    let reads = lists.refused();
    assert!(reads <= 2, "{reads} reads for 20 messages");
    // The guard itself, not only the backoff: one pass, and one more for the messages that came while it ran.
    let passes = engine.st().held_passes_run;
    assert!((1..=2).contains(&passes), "{passes} passes for 20 messages");
    assert!(engine.page.holds(), "before the page");
    engine.stop();
}

/// Review of step 3a, M2: a pass that has to step aside reads somebody first, or groups that ask again and again would
/// keep it from its end.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pass_that_steps_aside_has_read_somebody_first() {
    let (engine, lists) = waits_for_its_page().await;
    let pass = super::trust::TrustPass::default();
    let mut runs = Box::pin(pass.run_first(std::future::pending()));
    let mut waits = Box::pin(pass.run_first(std::future::pending()));
    assert!(futures_util::poll!(&mut runs).is_pending());
    assert!(futures_util::poll!(&mut waits).is_pending());
    assert!(pass.first_waits());
    let scope = super::trust::Scope::All;
    super::trust::refresh_once(&engine.api, &engine.core, &engine.trust, &pass, scope, 1).await;
    assert_eq!(lists.refused(), 1);
    engine.stop();
}

/// Review of step 3a, M3: a call waits ten seconds for its group's pass and goes on; the pass still comes to its end, so
/// that what it did is reported and what failed is tried again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_groups_pass_ends_though_its_caller_stopped_waiting() {
    let (engine, lists) = waits_for_its_page().await;
    lists.hold_trust_reads();
    let mut asks = Box::pin(engine.refresh_group_trust(G));
    tokio::select! {
        _ = &mut asks => panic!("the read is held"),
        waits = lists.trust_read_waiting(AT_ONCE) => assert!(waits),
    }
    drop(asks);
    lists.fail_held_then_lift();
    assert!(eventually(AT_ONCE, || engine.trust_retry_due().is_some()).await);
    engine.stop();
}

/// Review of 11f72b57d, N2: a read that began before the leaves were forgotten (a ready, an import) and fails after it
/// sets no wait of the client's own: who asked for the forgetting wants the list read now.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_read_that_fails_after_the_forgetting_does_not_put_the_next_off() {
    let (engine, lists) = waits_for_its_page().await;
    lists.hold_trust_reads();
    let pass = super::trust::TrustPass::default();
    let read = async || {
        let scope = super::trust::Scope::All;
        super::trust::refresh_once(&engine.api, &engine.core, &engine.trust, &pass, scope, 1).await
    };
    let forget = async {
        assert!(lists.trust_read_waiting(AT_ONCE).await);
        engine.trust.lock().await.forget_read_leaves();
        lists.fail_held_then_lift();
    };
    tokio::join!(read(), forget);
    assert_eq!(lists.trust_failures(), 1);
    drop(lists);
    let lists = refused_lists(&engine).await;
    read().await;
    assert_eq!(lists.refused(), 1, "read again at once");
    read().await;
    assert_eq!(lists.refused(), 1, "and that failure waits");
    engine.stop();
}

/// Above 4,096 leaves the pass read nobody's list. Now it takes them page by page (two at a time here), and all of them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_pass_takes_every_page_of_the_leaves() {
    let (engine, _events, _sink, store) = gated_engine_and_store(0).await;
    super::api::with_core(&engine.core, |c| {
        for n in 0x71..=0x74 {
            c.group_create(&[n; 16], Some(&[7; 16]), &[n; 16], 1, &[9; 32])
                .expect("a group");
        }
    })
    .await;
    let active = "UPDATE app_groups SET state=2";
    store.lock().unwrap().execute(active, []).unwrap();
    let (leaves, _) = super::trust::every_leaf(&engine.core).await.unwrap();
    let mut groups: Vec<u8> = leaves.iter().map(|l| l.group_id[0]).collect();
    groups.retain(|n| (0x71..=0x74).contains(n));
    assert_eq!(groups, [0x71, 0x72, 0x73, 0x74]);
    engine.stop();
}

/// `user`'s list is stored and trusted, and shared history of theirs waits all the same: its release was lost. The entry
/// holds nothing, so its release drops it.
fn owe_a_release(store: &Mutex<rusqlite::Connection>, user: [u8; 16], seq: i64) {
    use dilla_core::identity::{DeviceList, DeviceListUnsigned, SskSigner};
    let ssk = SskSigner::from_bytes(&[8; 32]);
    let unsigned = DeviceListUnsigned {
        v: 1,
        user_id: dilla_core::ids::UserId::from_bytes(user),
        version: 1,
        prev_hash: [0; 32],
        entries: Vec::new(),
    };
    let list = DeviceList {
        sig_ssk: ssk.sign_device_list(&unsigned),
        unsigned,
    };
    let sql = |sql: &str, values: &[&dyn rusqlite::ToSql]| {
        store.lock().unwrap().execute(sql, values).unwrap();
    };
    let (umk, key) = ([9_u8; 32], ssk.public());
    sql(
        "INSERT INTO app_awaiting_kind(origin,group_id,seq,user_id,entry) VALUES(2,?1,?2,?3,x'00')",
        &[&G.as_slice(), &seq, &user.as_slice()],
    );
    sql(
        "INSERT OR REPLACE INTO app_trust_pins(user_id,umk_pub,first_seen,verified) VALUES(?1,?2,1,0)",
        &[&user.as_slice(), &umk.as_slice()],
    );
    sql(
        "INSERT OR REPLACE INTO app_device_lists(user_id,version,list,umk_pub,ssk_pub) VALUES(?1,1,?2,?3,?4)",
        &[
            &user.as_slice(),
            &list.encode(),
            &umk.as_slice(),
            &key.as_slice(),
        ],
    );
}

/// `user`'s list at `version` in the trust cache, as a trust pass stores it after an ingest (pinned, SSK-signed).
fn cache_list(store: &Mutex<rusqlite::Connection>, user: [u8; 16], version: u64) {
    use dilla_core::identity::{DeviceList, DeviceListUnsigned, SskSigner};
    let ssk = SskSigner::from_bytes(&[8; 32]);
    let unsigned = DeviceListUnsigned {
        v: 1,
        user_id: dilla_core::ids::UserId::from_bytes(user),
        version,
        prev_hash: [0; 32],
        entries: Vec::new(),
    };
    let list = DeviceList {
        sig_ssk: ssk.sign_device_list(&unsigned),
        unsigned,
    };
    let (umk, key) = ([9_u8; 32], ssk.public());
    let store = store.lock().unwrap();
    store
        .execute(
            "INSERT OR REPLACE INTO app_trust_pins(user_id,umk_pub,first_seen,verified) VALUES(?1,?2,1,0)",
            rusqlite::params![user.as_slice(), umk.as_slice()],
        )
        .unwrap();
    store
        .execute(
            "INSERT OR REPLACE INTO app_device_lists(user_id,version,list,umk_pub,ssk_pub) VALUES(?1,?2,?3,?4,?5)",
            rusqlite::params![
                user.as_slice(),
                version as i64,
                list.encode(),
                umk.as_slice(),
                key.as_slice()
            ],
        )
        .unwrap();
}

/// protocol/06 § Archive, "A new own device", on an instance that sends no op 13 kind 1: a trust pass that cached the
/// own user's list newer than the one the core accepted names its version (the client then adopts it); at the accepted
/// version or below, it names none.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cached_own_list_newer_than_the_accepted_one_is_named() {
    let (engine, _events, _sink, store) = gated_engine_and_store(0).await;
    let (_, user) = own_ids(&engine).await;
    let raw = super::api::with_core(&engine.core, |c| c.own_device_list()).await;
    let accepted = crate::account::backups::decode_own_list(&raw.unwrap(), &[0; 16])
        .unwrap()
        .version;
    cache_list(&store, user, accepted);
    assert_eq!(super::trust::own_list_ahead(&engine.core, user).await, None);
    cache_list(&store, user, accepted + 1);
    assert_eq!(
        super::trust::own_list_ahead(&engine.core, user).await,
        Some(accepted + 1)
    );
    engine.stop();
}

/// This device's own device and user: the only leaf of the group.
async fn own_ids(engine: &Engine) -> ([u8; 16], [u8; 16]) {
    let raw = super::api::with_core(&engine.core, |c| c.identity()).await;
    let own = super::api::Identity::decode(&raw.unwrap()).unwrap();
    (own.device_id.unwrap(), own.user_id.unwrap())
}

/// Whose release is owed.
async fn owed(engine: &Engine) -> Vec<[u8; 16]> {
    let owed = super::api::with_core(&engine.core, |c| c.shared_history_owed()).await;
    owed.unwrap()
}

/// One pass over everything.
async fn one_pass(engine: &Engine) -> super::trust::Refreshed {
    let (pass, all) = (super::trust::TrustPass::default(), super::trust::Scope::All);
    super::trust::refresh_once(&engine.api, &engine.core, &engine.trust, &pass, all, 1).await
}

/// Review of 3a3fd18fd, I1: a list was stored and what waited for it was not released. The end of a pass releases it, but
/// not for somebody whose list could not be read in it: one of their places may bring a doubt yet. Who has no place any
/// more is not waited for.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_end_of_a_pass_releases_what_an_earlier_one_owes() {
    let (engine, _events, _sink, store) = gated_engine_and_store(0).await;
    let lists = refused_lists(&engine).await;
    let (_, user) = own_ids(&engine).await;
    owe_a_release(&store, user, 1);
    assert_eq!(owed(&engine).await, [user]);
    one_pass(&engine).await;
    assert_eq!(lists.refused(), 1);
    assert_eq!(owed(&engine).await, [user], "their list was not read");
    let gone = "UPDATE app_groups SET state=4";
    store.lock().unwrap().execute(gone, []).unwrap();
    one_pass(&engine).await;
    assert!(owed(&engine).await.is_empty(), "nobody is left to judge");
    engine.stop();
}

/// Review of 219a63245, M1: the pass read a newer list, and it was refused at every place of the person: it may have
/// revoked the device that the stored one still names. What waited is not released by the stored one, neither in this
/// pass nor in the next, in which the refused place waits for its backoff.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_list_refused_at_every_place_releases_nothing_by_the_one_before() {
    let head = Value::Array(vec![
        Value::Uint(2),
        Value::Bytes(vec![0x80]),
        Value::Bytes(vec![0; 64]),
        Value::Bytes(vec![0; 32]),
    ]);
    // A head that does not decode, and one that the core refuses.
    for head in [vec![0x80], head.encode()] {
        let (engine, _events, _sink, store) = gated_engine_and_store(0).await;
        let _refused = refused_lists(&engine).await;
        let (device, user) = own_ids(&engine).await;
        owe_a_release(&store, user, 1);
        super::trust::faults::answer_trust_reads(device, user, (head, vec![0x80]));
        for pass in 1..=2 {
            one_pass(&engine).await;
            assert!(engine.trust.lock().await.next_retry().is_some());
            assert_eq!(owed(&engine).await, [user], "pass {pass}");
        }
        engine.stop();
    }
}

/// Review of 219a63245, M2: who has no place any more is paid before the first person's turn, as a pass that is cut off
/// again and again never comes to its end.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn who_has_no_place_is_paid_before_the_first_turn() {
    let (engine, _events, _sink, store) = gated_engine_and_store(0).await;
    let lists = refused_lists(&engine).await;
    let (_, user) = own_ids(&engine).await;
    let gone = [0xee; 16];
    owe_a_release(&store, user, 1);
    owe_a_release(&store, gone, 2);
    lists.hold_trust_reads();
    let running = {
        let engine = Arc::clone(&engine);
        tokio::spawn(async move { one_pass(&engine).await })
    };
    assert!(lists.trust_read_waiting(Duration::from_secs(10)).await);
    assert_eq!(owed(&engine).await, [user]);
    running.abort();
    engine.stop();
}

/// Review of 219a63245, M3: a group that does not load does not end the pass for the people in the others, and the pass
/// comes again for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_group_that_does_not_load_does_not_end_the_pass() {
    let (engine, _events, _sink, store) = gated_engine_and_store(0).await;
    let lists = refused_lists(&engine).await;
    let row = "INSERT INTO app_groups(group_id,kind,target_id,state) VALUES(?1,0,?1,2)";
    for id in [[0x00_u8; 16], [0xff; 16]] {
        let id = id.as_slice();
        store.lock().unwrap().execute(row, [id]).unwrap();
    }
    assert!(one_pass(&engine).await.whole);
    assert_eq!(
        lists.refused(),
        1,
        "the list of the other group was asked for"
    );
    let (_, skipped) = super::trust::every_leaf(&engine.core).await.unwrap();
    assert_eq!(skipped, Some("E_CORE_NOT_FOUND"));
    let left = "UPDATE app_groups SET state=4 WHERE group_id=?1";
    store.lock().unwrap().execute(left, [G.as_slice()]).unwrap();
    one_pass(&engine).await;
    let retry = engine.trust.lock().await.next_retry();
    assert!(
        retry.is_some(),
        "only the groups that did not load are left"
    );
    engine.stop();
}

/// Who is in a group that does not load is not known. So nobody who is missing from the leaves counts as gone: what the
/// passes before learned of them stays, and nothing that waits for their list is released, until every group loads.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nobody_counts_as_gone_while_a_group_does_not_load() {
    let (engine, _events, _sink, store) = gated_engine_and_store(0).await;
    let _refused = refused_lists(&engine).await;
    let (_, user) = own_ids(&engine).await;
    let sql = |sql: &str| store.lock().unwrap().execute(sql, []).unwrap();
    one_pass(&engine).await;
    let unanswered = async || engine.trust.lock().await.unanswered().unwrap();
    assert!(unanswered().await.contains(&user));
    owe_a_release(&store, [0xee; 16], 1);
    sql("UPDATE app_groups SET state=4");
    sql(
        "INSERT INTO app_groups(group_id,kind,target_id,state) VALUES(zeroblob(16),0,zeroblob(16),2)",
    );
    one_pass(&engine).await;
    assert!(unanswered().await.contains(&user));
    assert_eq!(owed(&engine).await, [[0xee; 16]]);
    sql("DELETE FROM app_groups WHERE group_id=zeroblob(16)");
    one_pass(&engine).await;
    assert!(!unanswered().await.contains(&user));
    assert!(owed(&engine).await.is_empty());
    engine.stop();
}

/// The rule every reader of stored messages asks for ([`super::RemovalsOwed::read_since_ready`]): a feed counts as read
/// only by its own read, which started after the last ready and after the group was last marked.
#[test]
fn a_feed_counts_only_by_its_own_read_since_the_last_ready() {
    let owed = super::RemovalsOwed::default();
    let read = |g: Gid, at| owed.read(&g, at);
    let (other, start) = ([0x99; 16], || owed.read_started());
    assert!(!read(G, start()), "before the first ready");
    assert!(!owed.read_since_ready(&G));

    let before = start();
    owed.ready();
    assert!(!read(G, before), "begun before the ready");
    assert!(!owed.read_since_ready(&G));
    assert!(read(G, start()), "let go");
    assert!(owed.read_since_ready(&G) && !owed.read_since_ready(&other));
    assert!(!read(G, start()), "nothing held it any more");

    let during = start();
    owed.ready();
    assert!(!owed.read_since_ready(&G), "the next ready asks anew");
    assert!(!read(G, during), "answered after the second ready");
    assert!(!owed.read_since_ready(&G));

    let before = start();
    owed.mark(&[G]);
    assert!(!read(G, before), "marked since");
    assert!(!owed.read_since_ready(&G) && owed.contains(&G));
    assert!(read(G, start()));
    assert!(owed.read_since_ready(&G) && !owed.contains(&G));
    owed.mark(&[G]);
    assert!(!owed.read_since_ready(&G), "a mark takes it back");
}

/// A group turned active, and a ready comes while its feed is read: that read takes the mark off, but lets nothing be
/// shown. The next one does.
#[tokio::test(start_paused = true)]
async fn a_feed_read_that_a_ready_overtakes_shows_nothing() {
    let (engine, _events, sink) = gated_engine(0).await;
    let owed = engine.removals_owed();
    owed.ready();
    owed.mark(&[G]);
    sink.feeds.takes(G, Duration::from_secs(5));
    let read = |engine: &Arc<Engine>| {
        let engine = engine.clone();
        tokio::spawn(async move { engine.recover_removals_of(vec![G]).await })
    };
    let overtaken = read(&engine);
    tokio::time::sleep(Duration::from_secs(1)).await;
    owed.ready();
    assert!(overtaken.await.unwrap().is_empty(), "it was read");
    assert!(!owed.contains(&G));
    assert!(!owed.read_since_ready(&G), "but not since the ready");
    assert!(read(&engine).await.unwrap().is_empty());
    assert!(owed.read_since_ready(&G));
    engine.stop();
}

/// [`gated_engine_and_store`] with ten more community groups, whose targets are their own ids, after a ready.
async fn many_feeds() -> (Arc<Engine>, Arc<GateEvents>, Arc<Backlog>, Vec<Gid>) {
    feeds_of(10).await
}

/// `n` groups beside [`G`], each with a feed of its own.
async fn feeds_of(n: u8) -> (Arc<Engine>, Arc<GateEvents>, Arc<Backlog>, Vec<Gid>) {
    let (engine, events, sink, store) = gated_engine_and_store(0).await;
    let groups: Vec<Gid> = (0x60..0x60 + n).map(|n| [n; 16]).collect();
    for g in &groups {
        let added = store.lock().unwrap().execute(
            "INSERT INTO app_groups(group_id,kind,target_id,community_id,state) VALUES(?1,0,?1,?2,2)",
            rusqlite::params![g.as_slice(), [8u8; 16].as_slice()],
        );
        assert_eq!(added.unwrap(), 1);
    }
    engine.removals_owed().ready();
    (engine, events, sink, groups)
}

/// After a ready, the feed of the channel a person looks at is read first and alone, then the others, four at once.
#[tokio::test(start_paused = true)]
async fn the_open_channels_feed_is_read_first_and_the_others_four_at_once() {
    let (engine, _events, sink, groups) = many_feeds().await;
    let open = groups[7];
    for g in groups.iter().chain([&G]) {
        sink.feeds.takes(*g, Duration::from_millis(200));
    }
    let owed = engine.removals_owed();
    let all = tokio::spawn({
        let engine = engine.clone();
        async move { engine.recover_removals_all(Some(open)).await }
    });
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(sink.feeds.asked(), [hex(&open)], "alone");
    let first = eventually(Duration::from_secs(5), || owed.read_since_ready(&open));
    assert!(first.await);
    assert!(!owed.read_since_ready(&groups[0]), "each for itself");
    assert_eq!(all.await.unwrap(), Some(HashMap::new()));
    assert!(groups.iter().chain([&G]).all(|g| owed.read_since_ready(g)));
    assert_eq!(sink.feeds.asked().len(), 11);
    assert_eq!(sink.feeds.at_once.load(Ordering::Acquire), 4);
    engine.stop();
}

/// A slow feed of the open channel holds the others back for a second, and none of them shows in its place.
#[tokio::test(start_paused = true)]
async fn a_slow_open_feed_does_not_hold_the_others_for_long() {
    let (engine, _events, sink, groups) = many_feeds().await;
    let open = groups[7];
    sink.feeds.takes(open, Duration::from_secs(20));
    let owed = engine.removals_owed();
    let all = tokio::spawn({
        let engine = engine.clone();
        async move { engine.recover_removals_all(Some(open)).await }
    });
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(
        groups
            .iter()
            .all(|g| owed.read_since_ready(g) == (*g != open))
    );
    assert_eq!(all.await.unwrap(), Some(HashMap::new()));
    assert!(owed.read_since_ready(&open));
    engine.stop();
}

/// An instance that answers no feed costs the time of one request, with its repeats, and a little, not one for every four groups.
#[tokio::test(start_paused = true)]
async fn silent_feeds_end_together() {
    let (engine, _events, sink, groups) = many_feeds().await;
    for g in groups.iter().chain([&G]) {
        sink.feeds.takes(*g, Duration::from_secs(3_600));
    }
    let limit = super::requests::ATTEMPT_TIMEOUT * super::requests::TIMEOUT_ATTEMPTS;
    let all = tokio::spawn({
        let engine = engine.clone();
        async move { engine.recover_removals_all(None).await }
    });
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(sink.feeds.asked().len(), 4, "four at once");
    tokio::time::sleep(Duration::from_secs(9)).await;
    assert_eq!(sink.feeds.asked().len(), 11, "none waits for a silent one");
    let ended = tokio::time::timeout(limit, all)
        .await
        .expect("in one limit");
    assert_eq!(ended.unwrap().unwrap().len(), 11, "all unread");
    assert!(
        !groups
            .iter()
            .any(|g| engine.removals_owed().read_since_ready(g))
    );
    engine.stop();
}

/// After a ready the groups' messages are fetched one group after another. The channel a person looks at comes first,
/// also one opened meanwhile: what its author deleted while this device was away goes with that answer.
#[tokio::test(start_paused = true)]
async fn a_ready_catches_up_the_open_channel_first() {
    let (engine, _events, sink, groups) = many_feeds().await;
    *sink.feeds.heal_takes.lock().unwrap() = Duration::from_secs(1);
    let (open, next) = (groups[9], groups[7]);
    engine.looks_at(Some(open));
    engine.on_ready(ready_info());
    let heals = || sink.feeds.heals.lock().unwrap().clone();
    assert!(eventually(Duration::from_secs(5), || heals().len() == 2).await);
    assert_eq!(heals()[0], hex(&open));
    assert_ne!(heals()[1], hex(&next));
    engine.looks_at(Some(next));
    assert!(eventually(Duration::from_secs(5), || heals().len() == 3).await);
    assert_eq!(heals()[2], hex(&next), "opened meanwhile");
    assert!(eventually(Duration::from_secs(60), || heals().len() >= 11).await);
    let all: std::collections::HashSet<_> = heals()[..11].iter().cloned().collect();
    assert_eq!(all.len(), 11, "each once");
    engine.stop();
}

/// The open channel's failure is told at once, not with the end of all the others.
#[tokio::test(start_paused = true)]
async fn a_failed_open_feed_is_told_at_once() {
    let (engine, events, sink, groups) = many_feeds().await;
    sink.feed_fails.store(1, Ordering::Release);
    for g in &groups[1..] {
        sink.feeds.takes(*g, Duration::from_secs(30));
    }
    let open = groups[0];
    let all = tokio::spawn({
        let engine = engine.clone();
        async move { engine.recover_removals_all(Some(open)).await }
    });
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(events.seen().contains(&"unread"), "{:?}", events.seen());
    assert!(!engine.removals_owed().read_since_ready(&open));
    assert!(!all.is_finished());
    assert_eq!(all.await.unwrap(), Some(HashMap::new()), "told already");
    engine.stop();
}

/// A feed that was read since the ready and cannot be read the next time: the group is held by the engine's mark before
/// anybody hears of it, wherever the read was asked for. The next read that succeeds lets it go.
#[tokio::test(start_paused = true)]
async fn a_failed_feed_read_holds_the_group_until_one_succeeds() {
    for asked_by in ["an open", "an apply", "a ready"] {
        let (engine, events, sink) = gated_engine(0).await;
        let owed = engine.removals_owed();
        owed.ready();
        assert!(engine.clone().feed_read(G).await.is_ok());
        assert!(owed.read_since_ready(&G) && !owed.contains(&G));
        events.owed.set(owed.clone()).unwrap();
        events.seen.lock().unwrap().clear();
        sink.feed_fails.store(1, Ordering::Release);
        match asked_by {
            "an open" => engine.request_removal_read(G),
            "an apply" => {
                let applied = super::timeline::ApplyResult {
                    state: 2,
                    epoch: 1,
                    next_seq: 2,
                    new_seqs: vec![1],
                    ..Default::default()
                };
                let applied = engine
                    .clone()
                    .apply_hook(G, applied, super::Source::CatchUp);
                let _ = applied.await;
            }
            _ => {
                let channel = engine.row(G).await.unwrap().target_id;
                let _ = engine.recover_removals_all(Some(channel)).await;
            }
        }
        let told = eventually(Duration::from_secs(5), || events.seen().contains(&"unread"));
        assert!(told.await, "{asked_by}");
        assert_eq!(events.seen(), ["unread"], "{asked_by}");
        assert_eq!(events.owed_seen(), [true], "{asked_by}");
        assert!(owed.contains(&G) && !owed.read_since_ready(&G));
        // What the publisher's retry asks.
        assert_eq!(engine.recover_removals_of(vec![G]).await, HashMap::new());
        assert!(
            owed.read_since_ready(&G) && !owed.contains(&G),
            "{asked_by}"
        );
        engine.stop();
    }
}

/// A feed read is out when the next ready comes. Its answer lacks what was removed since, so it lets nothing go.
#[tokio::test(start_paused = true)]
async fn an_answer_from_before_the_next_ready_lets_nothing_go() {
    let (engine, _events, sink, groups) = many_feeds().await;
    let open = groups[0];
    sink.feeds.takes(open, Duration::from_secs(3));
    let read = tokio::spawn(engine.clone().feed_read(open));
    tokio::time::sleep(Duration::from_secs(1)).await;
    let owed = engine.removals_owed();
    owed.ready();
    assert!(read.await.unwrap().is_ok(), "answered");
    assert!(!owed.read_since_ready(&open));
    assert!(engine.clone().feed_read(open).await.is_ok());
    assert!(owed.read_since_ready(&open));
    engine.stop();
}

/// What goes past the outbox (a sound, a picture's key, a call state) is not posted to a server on the word of a kept
/// list. A direct message rests on no list: what is written there goes out, by the outbox too.
#[tokio::test(start_paused = true)]
async fn kept_lists_let_nothing_past_the_outbox_but_direct_messages() {
    for direct in [false, true] {
        let (engine, _events, _sink, store) = gated_engine_and_store(0).await;
        if direct {
            let set = "UPDATE app_groups SET community_id=NULL WHERE group_id=?1";
            let done = store.lock().unwrap().execute(set, [G.as_slice()]);
            assert_eq!(done.unwrap(), 1);
        }
        engine.api.socket().keep_to_names();
        let posted = engine.post_uploads(vec![(G, vec![0x80])]).await.pop();
        let held = posted
            .unwrap()
            .is_err_and(|e| e.detail.contains("since the start"));
        assert_eq!(held, !direct);
        let route = format!("/v1/channels/{}/calls", hex(&[7; 16]));
        let call = engine.api.socket().permits("POST", &route);
        assert_eq!(call.is_ok(), direct);
        engine
            .send_text(G, "seeds are in".into(), Vec::new())
            .await
            .unwrap();
        engine.request_drain(G);
        tokio::time::sleep(Duration::from_secs(1)).await;
        let row = engine.outbox(G).await.into_iter().next();
        let waits = row.is_some_and(|r| r.state == 0);
        assert_eq!(waits, !direct, "the outbox");
        engine.stop();
    }
}

/// A group that a kept list names and this device does not hold is not joined, by an open or beside it, until this start
/// has read the lists; and then only what they name: nobody ever asks for the group of a channel that is gone, or for the
/// one a channel had before.
#[tokio::test(start_paused = true)]
async fn a_kept_list_lets_nobody_join_a_group() {
    let (named, other): (Gid, Gid) = ([0x55; 16], [0x66; 16]);
    for now in [Some(named), Some(other), None] {
        let socket = SocketRequests::new();
        let sink = Arc::new(Deletes {
            socket: socket.clone(),
            seen: Mutex::new(Vec::new()),
        });
        socket.attach_sink(Some(sink.clone() as Arc<dyn super::requests::RequestSink>));
        socket.on_ready("one".into());
        let engine = engine_with_active_group_on(socket.clone());
        socket.keep_to_names();
        let asked = |g: Gid| {
            let seen = sink.seen.lock().unwrap();
            seen.iter().any(|(_, r)| r.contains(&hex(&g)))
        };
        let eg = |group_id| ExpectedGroup {
            group_id,
            community_id: Some([8; 16]),
            channel_id: [0x44; 16],
            policy_version: 1,
        };
        assert!(!engine.clone().join_one(eg(named)).await);
        assert!(!asked(named), "beside an open");
        let opener = engine.clone();
        let open = async move {
            opener
                .open_channel(Some([8; 16]), [0x44; 16], Some(named), true)
                .await
        };
        let open = tokio::spawn(open);
        tokio::time::sleep(Duration::from_secs(10)).await;
        assert!(!asked(named), "an open waits");
        engine.set_expected(now.map(eg).into_iter().collect());
        engine
            .lists_read(&now.map(|_| [0x44; 16]).into_iter().collect())
            .await;
        if let Some(g) = now {
            assert!(eventually(Duration::from_secs(5), || asked(g)).await);
            open.abort();
        } else {
            assert!(matches!(open.await.unwrap(), Err(SyncError::ChannelGone)));
        }
        // Nor by a later pass.
        tokio::time::sleep(super::JOIN_ALL_RETRY * 2).await;
        assert_eq!(asked(named), now == Some(named), "{now:?}");
        engine.stop();
    }
}

/// An open that no lists ever come for ends as if the instance could not be reached; the next one of the channel does not
/// wait behind it. A group this device holds is joined again meanwhile: that is its own membership.
#[tokio::test(start_paused = true)]
async fn an_open_does_not_wait_for_the_lists_for_ever() {
    let (engine, _events, _sink, store) = gated_engine_and_store(0).await;
    engine.api.socket().keep_to_names();
    let began = tokio::time::Instant::now();
    let open = || {
        let opener = engine.clone();
        let (community, channel) = (Some([8; 16]), [0x44; 16]);
        async move {
            opener
                .open_channel(community, channel, Some([0x55; 16]), true)
                .await
        }
    };
    let (first, second) = tokio::join!(open(), open());
    for ended in [first, second] {
        assert_eq!(ended.unwrap_err().code(), "E_NETWORK");
    }
    assert!(began.elapsed() < super::requests::ATTEMPT_TIMEOUT * 3 / 2);
    let lost = "UPDATE app_groups SET state=3";
    assert_eq!(store.lock().unwrap().execute(lost, []).unwrap(), 1);
    let eg = |group_id| ExpectedGroup {
        group_id,
        community_id: Some([8; 16]),
        channel_id: [7; 16],
        policy_version: 1,
    };
    assert!(engine.may_join(&eg(G)).await && !engine.may_join(&eg([0x55; 16])).await);
    engine.stop();
}

/// The groups that this start's lists bring are joined with them: the pass that began a moment too early does not wait
/// out its minute.
#[tokio::test(start_paused = true)]
async fn what_the_lists_bring_is_joined_as_soon_as_they_are_read() {
    let socket = SocketRequests::new();
    let sink = Arc::new(Deletes {
        socket: socket.clone(),
        seen: Mutex::new(Vec::new()),
    });
    socket.attach_sink(Some(sink.clone() as Arc<dyn super::requests::RequestSink>));
    socket.on_ready("one".into());
    let engine = engine_with_active_group_on(socket.clone());
    socket.keep_to_names();
    let named: Gid = [0x55; 16];
    let asked = || {
        let seen = sink.seen.lock().unwrap();
        seen.iter().any(|(_, r)| r.contains(&hex(&named)))
    };
    engine.set_expected(vec![ExpectedGroup {
        group_id: named,
        community_id: Some([8; 16]),
        channel_id: [0x44; 16],
        policy_version: 1,
    }]);
    engine.request_join_all();
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(!asked());
    engine.lists_read(&Default::default()).await;
    assert!(eventually(Duration::from_secs(5), asked).await);
    engine.stop();
}

/// The snapshot owed after a commit into an assets group waits for this start's own lists too.
#[tokio::test(start_paused = true)]
async fn an_assets_snapshot_waits_for_the_lists() {
    let (engine, _events, _sink, store) = gated_engine_and_store(0).await;
    let run = |sql: &str| store.lock().unwrap().execute(sql, []).unwrap();
    assert_eq!(run("UPDATE app_groups SET kind=4 WHERE state=2"), 1);
    let owes = "INSERT INTO app_asset_state(community_id,owed_epoch) SELECT target_id,9 FROM app_groups WHERE kind=4";
    assert_eq!(run(owes), 1);
    let owed = || {
        let sql = "SELECT count(owed_epoch) FROM app_asset_state";
        let conn = store.lock().unwrap();
        conn.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap()
    };
    engine.api.socket().keep_to_names();
    engine.after_assets_commit(G).await;
    tokio::time::sleep(Duration::from_secs(100)).await;
    assert_eq!(owed(), 1, "not taken yet");
    engine.api.socket().lists_confirmed();
    assert!(eventually(Duration::from_secs(5), || owed() == 0).await);
    engine.stop();
}

/// What is written while the lists only name things waits in the outbox. It goes out once this start's own lists are read
/// and still have the channel; otherwise it stays unsent and says why.
#[tokio::test(start_paused = true)]
async fn a_post_written_by_kept_lists_waits_until_the_channel_is_listed_again() {
    for listed in [true, false] {
        let (engine, _events, _sink) = gated_engine(0).await;
        engine.api.socket().keep_to_names();
        engine
            .send_text(G, "seeds are in".into(), Vec::new())
            .await
            .unwrap();
        engine.request_drain(G);
        tokio::time::sleep(Duration::from_secs(30)).await;
        let row = async || engine.outbox(G).await.into_iter().next();
        assert_eq!(row().await.unwrap().state, 0, "it waits");
        let channels = if listed { vec![[7; 16]] } else { Vec::new() };
        // Over HTTP too, nothing that acts on a channel or a server leaves.
        let picture = engine.api.confirm_asset(&[8; 16], &[1; 32]).await;
        assert!(picture.unwrap_err().detail.contains("since the start"));
        engine.lists_read(&channels.into_iter().collect()).await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        let after = row().await;
        if listed {
            assert!(after.is_none_or(|r| r.state == 1), "it went out");
        } else {
            let after = after.unwrap();
            assert_eq!((after.state, after.error.as_str()), (2, "E_CHANNEL_GONE"));
        }
        assert!(!engine.api.socket().only_names());
        engine.stop();
    }
}

/// However many feeds hang, half of the connection's requests stay free for what the person does, also when a retry reads
/// feeds beside those of the ready.
#[tokio::test(start_paused = true)]
async fn feeds_that_hang_leave_room_for_the_person() {
    let (engine, _events, sink, groups) = feeds_of(90).await;
    for g in groups.iter().chain([&G]) {
        sink.feeds.takes(*g, Duration::from_secs(3_600));
    }
    let (ready, retry) = groups.split_at(45);
    for some in [ready, retry] {
        let (engine, some) = (engine.clone(), some.to_vec());
        tokio::spawn(async move { engine.recover_removals_of(some).await });
    }
    tokio::time::sleep(super::requests::ATTEMPT_TIMEOUT - Duration::from_secs(5)).await;
    assert_eq!(sink.feeds.asked().len(), super::requests::MAX_IN_FLIGHT / 2);
    engine.stop();
}

/// A refused commit is built again only for its timing, each cause within its own bound: another commit that won the
/// epoch (409, spread out, [`super::COMMIT_RETRY_MAX`] tries) and a 422 for the epoch or a later proposal (once). A 422
/// of any other rule judges the commit itself, and so does any other refusal. The bounds are counted apart: a
/// conflict's rebuilds leave a timing refusal its one.
#[test]
fn only_a_refusal_for_its_timing_builds_a_commit_again() {
    use super::{Attempts, COMMIT_RETRY_MAX, Cause, Rebuild, rebuild_after};
    let rule = |r: &str| ApiError {
        extra: vec![Value::Text(r.into())],
        ..ApiError::local(422, "E_COMMIT_INVALID", "")
    };
    let conflict = rebuild_after(&ApiError::local(409, "E_COMMIT_CONFLICT", ""));
    assert_eq!(
        conflict,
        Some(Rebuild {
            cause: Cause::Conflict,
            tries: COMMIT_RETRY_MAX,
            jitter: true
        })
    );
    let once = Some(Rebuild {
        cause: Cause::Timing,
        tries: 1,
        jitter: false,
    });
    assert_eq!(rebuild_after(&rule("epoch")), once);
    assert_eq!(rebuild_after(&rule("outstanding_proposals")), once);
    for other in [
        rule("structural"),
        ApiError::local(422, "E_COMMIT_INVALID", ""),
        ApiError::local(403, "E_LEAF_NOT_CURRENT", ""),
        ApiError::local(409, "E_REMOVE_PENDING", ""),
        ApiError::local(0, "E_NETWORK", ""),
    ] {
        assert_eq!(rebuild_after(&other), None, "{}", other.code);
    }
    let after_conflicts =
        (0..COMMIT_RETRY_MAX).fold(Attempts::default(), |a, _| a.after(Cause::Conflict));
    assert_eq!(after_conflicts.of(Cause::Conflict), COMMIT_RETRY_MAX);
    assert_eq!(
        after_conflicts.of(Cause::Timing),
        0,
        "a timing refusal keeps its one rebuild"
    );
    assert_eq!(after_conflicts.after(Cause::Timing).of(Cause::Timing), 1);
}
