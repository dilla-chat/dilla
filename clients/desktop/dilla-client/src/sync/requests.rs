//! App requests over the gateway socket (Bot v2): a port of `packages/client-core/src/gateway/requests.ts`. One request
//! frame (op 59) per request, answered by a response frame (op 60) with its id, in any order.
//!
//! Requests are written in submission order; while the socket is reconnecting they wait and are written in that order
//! once it is ready again. A request whose answer was lost with a socket, or did not come within the attempt deadline,
//! is written again with the same idempotency key, so the instance's replay record answers it instead of applying it
//! twice. A written mutation is not written again once its first write is [`RESEND_WINDOW`] old, or once the socket
//! reached another instance incarnation: it fails `E_OUTCOME_UNKNOWN` and the caller's lost-answer handling decides.
//!
//! A dialog's request (made inside [`DIALOG_WAIT`]'s scope, which `crate::client::waited` sets around a dialog's
//! submit) may wait unwritten for [`UNSENT_DEADLINE`] only: the socket reconnecting, the in-flight cap or a full
//! writer queue held it back that long, so it leaves the queue for good and fails `E_NETWORK`, and the dialog says the
//! server could not be reached. Once written it is in flight and only the rules above apply. Every other request (the
//! outbox, resyncs, cursors, Bot traffic, startup reads) waits for the socket however long it takes.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::sync::oneshot;
use tokio::task::AbortHandle;
use tokio::time::Instant;
use zeroize::Zeroizing;

use crate::gateway::WsGateway;
use crate::gateway::frames::{self, MAX_REQUEST_BODY, RequestFrame, Value};
use crate::http::routes::{self, Transport};
use crate::http::{BODY_CEILING, answer_of, body_of, fill_path};
use crate::seams::{GatewayError, Http, HttpError, Route};

use super::api::ApiError;
use super::value;

/// requests.ts `SOCKET_ATTEMPT_TIMEOUT_MS`: just above the instance's 60 s dispatch deadline.
pub const ATTEMPT_TIMEOUT: Duration = Duration::from_millis(65_000);
/// requests.ts `RESEND_WINDOW_MS`: the instance keeps a replay answer for 5 minutes.
pub const RESEND_WINDOW: Duration = Duration::from_secs(4 * 60);
/// requests.ts `SOCKET_REQUESTS`.
pub const MAX_IN_FLIGHT: usize = 64;
const BUSY_PAUSE_MS: u64 = 100;
const BUSY_JITTER_MS: u64 = 100;
pub(crate) const UNAVAILABLE_ATTEMPTS: u32 = 5;
const UNAVAILABLE_BASE_MS: u64 = 500;
const UNAVAILABLE_CAP_MS: u64 = 8_000;
const UNAVAILABLE_JITTER_MS: u64 = 250;
const UNAVAILABLE_MAX_WAIT_MS: u64 = 60_000;
pub(crate) const TIMEOUT_ATTEMPTS: u32 = 5;
/// How soon a request the writer queue refused (`GatewayError::Full`) is tried again.
const FULL_RETRY: Duration = Duration::from_millis(50);
/// How long a request made inside [`DIALOG_WAIT`]'s scope may wait in the queue unwritten before it fails `E_NETWORK`.
pub const UNSENT_DEADLINE: Duration = Duration::from_secs(15);

tokio::task_local! {
    /// Set around a dialog's submit (`crate::client::waited`): its requests fail after [`UNSENT_DEADLINE`] if the socket
    /// never took them.
    pub(crate) static DIALOG_WAIT: ();
    /// Set around a request whose caller waits out a `503 E_UNAVAILABLE` itself: the first one is its answer. Not for a
    /// request that was written again after a lost answer: there the 503 can mean that the first write still runs
    /// (`internal/api/socket_dispatch.go`), and the caller would take it for one that ended.
    pub(crate) static FIRST_UNAVAILABLE: ();
    /// Set around a request that must not outlive its caller: once the caller stopped waiting it is not written, nor
    /// written again. Without it a request goes on after its caller, and may be sent when the connection is back.
    pub(crate) static ENDS_WITH_CALLER: ();
}

/// Whether the running task is inside [`DIALOG_WAIT`]'s scope.
pub(crate) fn waited_now() -> bool {
    DIALOG_WAIT.try_with(|()| ()).is_ok()
}

/// An answer: the status and the body, as an HTTP answer would carry them.
#[derive(Clone, Debug)]
pub struct Answer {
    pub status: u16,
    pub body: Vec<u8>,
}

/// Told the route pattern (`GET /v1/x/{id}`) and the round trip in ms of each request the instance answered (Task 24's
/// diagnostics: `Diagnostics::record_route`).
pub type RouteObserver = Arc<dyn Fn(&str, f64) + Send + Sync>;

struct Pending {
    seq: u64,
    method: &'static str,
    /// The route table's pattern (`GET /v1/x/{id}`), for the round-trip record; `None` for a request made by path only.
    pattern: Option<String>,
    route: String,
    /// Zeroized when the request settles (a step-up token travels in one).
    body: Zeroizing<Vec<u8>>,
    idem: Option<Vec<u8>>,
    tx: Option<oneshot::Sender<Result<Answer, ApiError>>>,
    unavailable: u32,
    timed_out: u32,
    /// [`FIRST_UNAVAILABLE`].
    first_unavailable: bool,
    /// [`ENDS_WITH_CALLER`].
    ends_with_caller: bool,
    /// It was written and that write's answer was lost.
    answer_lost: bool,
    written: bool,
    first_written_at: Instant,
    written_under: Option<String>,
    deadline: Option<AbortHandle>,
    timer: Option<AbortHandle>,
    /// A dialog's request ([`DIALOG_WAIT`]): fails it at [`UNSENT_DEADLINE`] unless it was written by then. Aborted at
    /// its first write.
    unsent: Option<AbortHandle>,
}

impl Pending {
    fn settle(&mut self, result: Result<Answer, ApiError>) {
        if let Some(t) = self.unsent.take() {
            t.abort();
        }
        if let Some(t) = self.deadline.take() {
            t.abort();
        }
        if let Some(t) = self.timer.take() {
            t.abort();
        }
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(result);
        }
    }

    /// requests.ts `lostError`: a written mutation's outcome is unknown, anything else never reached the instance.
    fn lost(&self, detail: &str) -> ApiError {
        if self.written && self.method != "GET" {
            ApiError::local(0, "E_OUTCOME_UNKNOWN", detail)
        } else {
            ApiError::local(0, "E_NETWORK", detail)
        }
    }
}

#[derive(Default)]
struct Inner {
    gateway: Option<Arc<dyn RequestSink>>,
    up: bool,
    queue: Vec<Pending>,
    in_flight: HashMap<u64, Pending>,
    waiting: HashMap<u64, Pending>,
    next_seq: u64,
    next_id: u64,
    paused: bool,
    pause_timer: Option<AbortHandle>,
    full_timer: Option<AbortHandle>,
    incarnation: Option<String>,
    stopped_with: Option<ApiError>,
    closed: bool,
    observer: Option<RouteObserver>,
}

/// Where request frames are written: the gateway's socket ([`WsGateway::send_now`]), or a test's script.
pub trait RequestSink: Send + Sync {
    /// Queues one frame for the socket now, or says why not (as `WsGateway::send_now` does).
    fn send_now(&self, frame: Vec<u8>) -> Result<(), GatewayError>;
}

impl RequestSink for WsGateway {
    fn send_now(&self, frame: Vec<u8>) -> Result<(), GatewayError> {
        WsGateway::send_now(self, frame)
    }
}

/// The socket request transport of one client. The gateway it writes to is swapped by the sync engine
/// ([`SocketRequests::attach`]), which also feeds it the gateway's lifecycle and every response frame.
#[derive(Default)]
pub struct SocketRequests {
    inner: Mutex<Inner>,
    /// Whether the lists of servers and channels are those of an earlier start ([`SocketRequests::keep_to_names`]).
    kept: tokio::sync::watch::Sender<bool>,
    /// The groups and channels, in hex, of this account's direct messages: no server's list names them
    /// ([`SocketRequests::let_direct`]).
    direct: Mutex<std::collections::HashSet<String>>,
    /// How often each work was asked for that waits for this start's lists ([`SocketRequests::turn`]).
    turns: Mutex<HashMap<std::any::TypeId, u64>>,
}

/// Whether a request changes something that a person found in the lists of servers and channels: everything does but a
/// read, what this device does for its account, keeping the groups it is in readable, and joining or making a server. A
/// call has an id only once this device was let into it, or was rung.
fn acts_on_the_lists(method: &str, parts: &[&str]) -> bool {
    let free = matches!(
        parts,
        ["accounts" | "communities" | "keypackages"]
            | ["accounts", "me", ..]
            | ["auth" | "backups" | "calls" | "devices", _, ..]
            | ["gateway", "ticket"]
            | ["sessions", "negotiate"]
            | ["users", _, "device-list"]
            | ["welcomes", _]
            | ["communities", _, "join"]
            | [
                "groups",
                _,
                "commit" | "cursor" | "heal" | "proposal" | "resync"
            ]
    );
    method != "GET" && !free
}

/// Whether `body`, of a `POST /v1/groups` (`[id, binding, ..]`), registers a group of no server: its own binding says so.
fn of_no_server(body: &[u8]) -> bool {
    let binding = value::decode(body).ok().and_then(|v| {
        let binding = v.as_array()?.get(1)?.as_bytes()?;
        value::decode(binding).ok()
    });
    let community = binding.as_ref().and_then(|b| b.as_array()?.get(2));
    community == Some(&Value::Null)
}

fn lock(m: &Mutex<Inner>) -> std::sync::MutexGuard<'_, Inner> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// `wait` and up to a quarter of it more, at random: devices an instance turned away together do not come back together.
pub(crate) fn spread(wait: std::time::Duration) -> std::time::Duration {
    let quarter = u64::try_from(wait.as_millis() / 4).unwrap_or(0);
    wait + std::time::Duration::from_millis(jitter(quarter + 1))
}

/// A random wait of `0..max` ms for another module's backoff.
pub(crate) fn jitter_ms(max: u64) -> u64 {
    jitter(max)
}

fn jitter(max: u64) -> u64 {
    if max == 0 {
        return 0;
    }
    let mut b = [0u8; 8];
    let _ = getrandom::fill(&mut b);
    u64::from_le_bytes(b) % max
}

impl SocketRequests {
    pub fn new() -> Arc<Self> {
        let this = Self::default();
        lock(&this.inner).next_id = 1;
        Arc::new(this)
    }

    /// The lists shown are those of an earlier start. **A kept list may name things; it never permits anything**, and this
    /// is the one place that says so: until [`Self::lists_confirmed`], a request that acts on what the lists name
    /// ([`acts_on_the_lists`]) is refused as if the instance could not be reached, over the socket and over HTTP.
    pub(crate) fn keep_to_names(&self) {
        self.kept.send_replace(true);
    }

    /// This start's own lists are shown.
    pub(crate) fn lists_confirmed(&self) {
        self.kept.send_replace(false);
    }

    /// Whether the lists shown only name things ([`Self::keep_to_names`]).
    pub(crate) fn only_names(&self) -> bool {
        *self.kept.borrow()
    }

    /// Waits until this start's own lists are shown, for one request's time at most.
    pub(crate) async fn when_confirmed(&self) {
        let _ = tokio::time::timeout(ATTEMPT_TIMEOUT, self.confirmed()).await;
    }

    /// Waits until this start's own lists are shown, however long that takes.
    pub(crate) async fn confirmed(&self) {
        let _ = self.kept.subscribe().wait_for(|kept| !kept).await;
    }

    /// Counts one more asking for `work`: its number. Of those that wait for the lists, only the last one runs
    /// ([`Self::last_turn`]).
    pub(crate) fn turn(&self, work: std::any::TypeId) -> u64 {
        let mut turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
        let turn = turns.entry(work).or_default();
        *turn += 1;
        *turn
    }

    pub(crate) fn last_turn(&self, work: std::any::TypeId, turn: u64) -> bool {
        let turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
        turns.get(&work) == Some(&turn)
    }

    /// `group` of `channel` is of a direct message, as the core's own row says: what is done in it rests on no list.
    pub(crate) fn let_direct(&self, group: &[u8; 16], channel: &[u8; 16]) {
        let mut direct = self.direct.lock().unwrap_or_else(PoisonError::into_inner);
        direct.extend([crate::state::hex(group), crate::state::hex(channel)]);
    }

    /// Refuses `route` while the lists shown only name things.
    pub(crate) fn permits(&self, method: &str, route: &str) -> Result<(), ApiError> {
        if !self.only_names() {
            return Ok(());
        }
        let path = route.split('?').next().unwrap_or_default();
        let path = path.strip_prefix("/v1/").unwrap_or_default();
        let parts: Vec<&str> = path.split('/').collect();
        let direct = matches!(parts.as_slice(), ["groups" | "channels", id, _, ..] if {
            let direct = self.direct.lock().unwrap_or_else(PoisonError::into_inner);
            direct.contains(*id)
        });
        if !direct && acts_on_the_lists(method, &parts) {
            let why = "the lists were not read since the start";
            return Err(ApiError::local(0, "E_NETWORK", why));
        }
        Ok(())
    }

    /// The gateway requests are written to from now on (`None` while there is none).
    pub fn attach(&self, gateway: Option<Arc<WsGateway>>) {
        self.attach_sink(gateway.map(|g| g as Arc<dyn RequestSink>));
    }

    /// [`SocketRequests::attach`] for any [`RequestSink`] (a test's scripted socket).
    pub(crate) fn attach_sink(&self, sink: Option<Arc<dyn RequestSink>>) {
        let mut inner = lock(&self.inner);
        inner.gateway = sink;
        inner.up = false;
    }

    /// Who is told each answered request's pattern and round trip ([`RouteObserver`]).
    pub fn set_observer(&self, observer: Option<RouteObserver>) {
        lock(&self.inner).observer = observer;
    }

    /// Whether a request can be written now.
    pub fn up(&self) -> bool {
        let inner = lock(&self.inner);
        !inner.closed && inner.up
    }

    /// One request; `idem` is required for every method but GET. The body is a zeroizing buffer, and every copy the queue
    /// makes of it is one too. The encoded frame is a plain buffer: it is written into a buffer sized for it (no growth), then
    /// moved into the gateway's writer channel, where it lives in this crate until `write_loop` hands it to the websocket
    /// library, which takes ownership of its bytes; it cannot be wiped there.
    pub async fn request(
        self: &Arc<Self>,
        method: &'static str,
        route: String,
        body: Zeroizing<Vec<u8>>,
        idem: Option<Vec<u8>>,
    ) -> Result<Answer, ApiError> {
        self.request_route(method, None, route, body, idem).await
    }

    /// [`SocketRequests::request`] for a route of the route table: `pattern` (`GET /v1/x/{id}`) is what the round trip is
    /// recorded under.
    pub async fn request_route(
        self: &Arc<Self>,
        method: &'static str,
        pattern: Option<String>,
        route: String,
        body: Zeroizing<Vec<u8>>,
        idem: Option<Vec<u8>>,
    ) -> Result<Answer, ApiError> {
        if !(method == "POST" && route == "/v1/groups" && of_no_server(&body)) {
            self.permits(method, &route)?;
        }
        if method != "GET" && idem.as_ref().is_none_or(Vec::is_empty) {
            return Err(ApiError::local(
                0,
                "E_IDEMPOTENCY_REQUIRED",
                "a socket mutation needs an idempotency key",
            ));
        }
        if body.len() > MAX_REQUEST_BODY {
            return Err(ApiError::local(
                0,
                "E_FRAME_LIMIT",
                "the request body is over the frame limit",
            ));
        }
        let (tx, rx) = oneshot::channel();
        {
            let mut inner = lock(&self.inner);
            if inner.closed {
                return Err(ApiError::local(
                    0,
                    "E_NETWORK",
                    "the gateway socket was closed",
                ));
            }
            if let Some(stopped) = &inner.stopped_with {
                return Err(stopped.clone());
            }
            let seq = inner.next_seq;
            inner.next_seq += 1;
            let unsent = waited_now().then(|| {
                let this = Arc::clone(self);
                tokio::spawn(async move {
                    tokio::time::sleep(UNSENT_DEADLINE).await;
                    this.on_unsent_deadline(seq);
                })
                .abort_handle()
            });
            inner.queue.push(Pending {
                seq,
                method,
                pattern,
                route,
                body,
                idem,
                tx: Some(tx),
                unavailable: 0,
                timed_out: 0,
                first_unavailable: FIRST_UNAVAILABLE.try_with(|()| ()).is_ok(),
                ends_with_caller: ENDS_WITH_CALLER.try_with(|()| ()).is_ok(),
                answer_lost: false,
                written: false,
                first_written_at: Instant::now(),
                written_under: None,
                deadline: None,
                timer: None,
                unsent,
            });
        }
        self.pump();
        rx.await
            .unwrap_or_else(|_| Err(ApiError::local(0, "E_NETWORK", "the request was dropped")))
    }

    /// The gateway reached `ready` under `incarnation` (instance id, generation and boot id).
    pub fn on_ready(self: &Arc<Self>, incarnation: String) {
        {
            let mut inner = lock(&self.inner);
            inner.stopped_with = None;
            inner.up = true;
            inner.incarnation = Some(incarnation);
            drop_stale_writes(&mut inner);
        }
        self.pump();
    }

    /// The socket went away and the gateway is reconnecting: what was in flight waits for the next socket.
    pub fn on_down(&self) {
        let mut inner = lock(&self.inner);
        inner.up = false;
        requeue_in_flight(&mut inner);
    }

    /// The gateway stopped for good (revoked, a refused version, stop): every waiting request fails, and new ones fail at
    /// once until the gateway starts again. A written mutation fails `E_OUTCOME_UNKNOWN`: it may have been applied.
    pub fn on_stopped(&self, why: ApiError) {
        let mut inner = lock(&self.inner);
        inner.up = false;
        inner.stopped_with = Some(why.clone());
        fail_all(&mut inner, Some(&why));
    }

    /// A new gateway is starting (after a stop): requests are taken again.
    pub fn on_starting(&self) {
        let mut inner = lock(&self.inner);
        inner.stopped_with = None;
    }

    /// Ends this transport for good.
    pub fn close(&self) {
        let mut inner = lock(&self.inner);
        if inner.closed {
            return;
        }
        inner.closed = true;
        inner.up = false;
        fail_all(&mut inner, None);
    }

    /// A response frame (op 60).
    pub fn on_response(self: &Arc<Self>, bytes: &[u8]) {
        let Ok(r) = frames::decode_response(bytes) else {
            return;
        };
        let mut timing = None;
        {
            let mut inner = lock(&self.inner);
            // An answer for a socket since replaced, a timed-out attempt, or a duplicate.
            let Some(mut p) = inner.in_flight.remove(&r.id) else {
                return;
            };
            if let Some(t) = p.deadline.take() {
                t.abort();
            }
            // Any answer frees room at the instance.
            resume(&mut inner);
            let code = (r.status == 429 || r.status == 503)
                .then(|| ApiError::from_body(r.status, &r.body));
            match code {
                Some(e) if r.status == 429 && e.code == "E_BUSY" => {
                    insert(&mut inner, p);
                    self.pause(&mut inner);
                }
                Some(e)
                    if r.status == 503
                        && e.code == "E_UNAVAILABLE"
                        && (p.answer_lost || !p.first_unavailable)
                        && p.unavailable + 1 < UNAVAILABLE_ATTEMPTS =>
                {
                    p.unavailable += 1;
                    let backoff = e.retry_after_ms.unwrap_or_else(|| {
                        UNAVAILABLE_CAP_MS.min(UNAVAILABLE_BASE_MS << (p.unavailable - 1).min(16))
                    });
                    let wait = backoff.min(UNAVAILABLE_MAX_WAIT_MS) + jitter(UNAVAILABLE_JITTER_MS);
                    let seq = p.seq;
                    let this = Arc::clone(self);
                    p.timer = Some(
                        tokio::spawn(async move {
                            tokio::time::sleep(Duration::from_millis(wait)).await;
                            this.retry_waiting(seq);
                        })
                        .abort_handle(),
                    );
                    inner.waiting.insert(seq, p);
                }
                _ => {
                    if let (Some(observer), Some(pattern)) = (&inner.observer, p.pattern.take()) {
                        let ms = p.first_written_at.elapsed().as_secs_f64() * 1000.0;
                        timing = Some((observer.clone(), pattern, ms));
                    }
                    p.settle(Ok(Answer {
                        status: r.status,
                        body: r.body,
                    }));
                }
            }
        }
        // Outside the lock: the observer publishes.
        if let Some((observer, pattern, ms)) = timing {
            observer(&pattern, ms);
        }
        self.pump();
    }

    fn retry_waiting(self: &Arc<Self>, seq: u64) {
        {
            let mut inner = lock(&self.inner);
            let Some(mut p) = inner.waiting.remove(&seq) else {
                return;
            };
            p.timer = None;
            if inner.closed {
                p.settle(Err(ApiError::local(
                    0,
                    "E_NETWORK",
                    "the gateway socket was closed",
                )));
                return;
            }
            insert(&mut inner, p);
        }
        self.pump();
    }

    fn pause(self: &Arc<Self>, inner: &mut Inner) {
        inner.paused = true;
        if let Some(t) = inner.pause_timer.take() {
            t.abort();
        }
        let ms = BUSY_PAUSE_MS + jitter(BUSY_JITTER_MS);
        let this = Arc::clone(self);
        inner.pause_timer = Some(
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(ms)).await;
                {
                    let mut inner = lock(&this.inner);
                    inner.pause_timer = None;
                    inner.paused = false;
                }
                this.pump();
            })
            .abort_handle(),
        );
    }

    /// Writes what the queue holds while there is room: the one choke point every (re)write passes.
    fn pump(self: &Arc<Self>) {
        let mut inner = lock(&self.inner);
        if inner.closed || !inner.up || inner.paused {
            return;
        }
        let Some(gateway) = inner.gateway.clone() else {
            return;
        };
        while !inner.queue.is_empty() && inner.in_flight.len() < MAX_IN_FLIGHT {
            let first = &inner.queue[0];
            if first.ends_with_caller && first.tx.as_ref().is_none_or(|tx| tx.is_closed()) {
                let mut p = inner.queue.remove(0);
                p.settle(Err(ApiError::local(0, "E_NETWORK", "nobody waits for it")));
                continue;
            }
            if let Some(why) = stale_reason(&inner, &inner.queue[0]) {
                let mut p = inner.queue.remove(0);
                p.settle(Err(ApiError::local(0, "E_OUTCOME_UNKNOWN", why)));
                continue;
            }
            let id = inner.next_id;
            let p = &inner.queue[0];
            let frame = frames::encode_request(&RequestFrame {
                id,
                method: p.method.to_owned(),
                route: p.route.clone(),
                body: p.body.clone(),
                idem: p.idem.clone(),
            });
            let frame = match frame {
                Ok(f) => f,
                Err(e) => {
                    let mut p = inner.queue.remove(0);
                    p.settle(Err(ApiError::local(
                        0,
                        e.code(),
                        "the request frame was refused",
                    )));
                    continue;
                }
            };
            match gateway.send_now(frame) {
                Ok(()) => {}
                Err(GatewayError::Full { .. }) => {
                    // The writer is behind: try again shortly, in the same order.
                    if inner.full_timer.is_none() {
                        let this = Arc::clone(self);
                        inner.full_timer = Some(
                            tokio::spawn(async move {
                                tokio::time::sleep(FULL_RETRY).await;
                                lock(&this.inner).full_timer = None;
                                this.pump();
                            })
                            .abort_handle(),
                        );
                    }
                    return;
                }
                Err(GatewayError::TooLarge { .. }) => {
                    let mut p = inner.queue.remove(0);
                    p.settle(Err(ApiError::local(
                        0,
                        "E_FRAME_LIMIT",
                        "the request frame is over the bound",
                    )));
                    continue;
                }
                // Closed (or anything newer): it stays queued for the next ready.
                Err(_) => return,
            }
            inner.next_id += 1;
            let mut p = inner.queue.remove(0);
            if !p.written {
                p.first_written_at = Instant::now();
                p.written_under = inner.incarnation.clone();
                // Sent: from now on only the in-flight rules apply.
                if let Some(t) = p.unsent.take() {
                    t.abort();
                }
            }
            p.written = true;
            let this = Arc::clone(self);
            p.deadline = Some(
                tokio::spawn(async move {
                    tokio::time::sleep(ATTEMPT_TIMEOUT).await;
                    this.on_deadline(id);
                })
                .abort_handle(),
            );
            inner.in_flight.insert(id, p);
        }
    }

    /// The attempt ran out its deadline: its late answer is dropped and the request is written again with the same idem,
    /// or fails once the attempts are spent.
    fn on_deadline(self: &Arc<Self>, id: u64) {
        {
            let mut inner = lock(&self.inner);
            let Some(mut p) = inner.in_flight.remove(&id) else {
                return;
            };
            p.deadline = None;
            p.timed_out += 1;
            p.answer_lost = true;
            if p.timed_out < TIMEOUT_ATTEMPTS {
                insert(&mut inner, p);
            } else {
                let e = p.lost("the request timed out");
                p.settle(Err(e));
            }
        }
        self.pump();
    }

    /// A dialog's request reached [`UNSENT_DEADLINE`]: if it is still unwritten it leaves the queue for good and fails
    /// `E_NETWORK`. One written by then keeps the in-flight rules.
    fn on_unsent_deadline(self: &Arc<Self>, seq: u64) {
        {
            let mut inner = lock(&self.inner);
            let Some(at) = inner.queue.iter().position(|p| p.seq == seq && !p.written) else {
                return;
            };
            let mut p = inner.queue.remove(at);
            p.unsent = None;
            p.settle(Err(ApiError::local(
                0,
                "E_NETWORK",
                "the request was not sent within 15 s",
            )));
        }
        self.pump();
    }
}

fn resume(inner: &mut Inner) {
    inner.paused = false;
    if let Some(t) = inner.pause_timer.take() {
        t.abort();
    }
}

/// Puts a request back by its submission order.
fn insert(inner: &mut Inner, p: Pending) {
    let at = inner
        .queue
        .iter()
        .position(|q| q.seq > p.seq)
        .unwrap_or(inner.queue.len());
    inner.queue.insert(at, p);
}

fn requeue_in_flight(inner: &mut Inner) {
    let lost: Vec<Pending> = inner.in_flight.drain().map(|(_, p)| p).collect();
    for mut p in lost {
        p.answer_lost = true;
        if let Some(t) = p.deadline.take() {
            t.abort();
        }
        insert(inner, p);
    }
    drop_stale_writes(inner);
    resume(inner);
}

/// requests.ts `staleReason`.
fn stale_reason(inner: &Inner, p: &Pending) -> Option<&'static str> {
    if !p.written || p.method == "GET" {
        return None;
    }
    if p.first_written_at.elapsed() >= RESEND_WINDOW {
        return Some("the request was written more than 4 minutes ago and its answer was lost");
    }
    match (&p.written_under, &inner.incarnation) {
        (Some(then), Some(now)) if then != now => {
            Some("the instance restarted after the request was written and its answer was lost")
        }
        _ => None,
    }
}

fn drop_stale_writes(inner: &mut Inner) {
    let mut i = 0;
    while i < inner.queue.len() {
        if let Some(why) = stale_reason(inner, &inner.queue[i]) {
            let mut p = inner.queue.remove(i);
            p.settle(Err(ApiError::local(0, "E_OUTCOME_UNKNOWN", why)));
        } else {
            i += 1;
        }
    }
}

/// requests.ts `failAll`.
fn fail_all(inner: &mut Inner, error: Option<&ApiError>) {
    resume(inner);
    let mut all: Vec<Pending> = std::mem::take(&mut inner.queue);
    all.extend(inner.waiting.drain().map(|(_, p)| p));
    all.extend(inner.in_flight.drain().map(|(_, p)| p));
    for mut p in all {
        let e = match error {
            None => p.lost("the gateway socket was stopped"),
            Some(e) if p.written && p.method != "GET" => ApiError::local(
                0,
                "E_OUTCOME_UNKNOWN",
                &format!("no answer before {}", e.code),
            ),
            Some(e) => e.clone(),
        };
        p.settle(Err(e));
    }
}

/// The [`Http`] seam over this gateway socket for the routes the instance serves only there (the route table's
/// `Socket` rows, every call route among them), and over `H` for the rest: protocol/socket-routes.json's split, exactly. A socket
/// route never falls back to HTTP (the instance has no REST form of it): while the socket is down it waits in
/// [`SocketRequests`]'s queue and is written once the gateway is ready again.
///
/// A socket route's answer is read as [`crate::http::ReqwestHttp`] reads an HTTP one (the row's accepted statuses, its
/// body bound and its answer shape), and a refusal is [`HttpError::Status`] with the instance's `E_*` code. A route
/// meter's 429 is waited out as `Api`'s socket routes wait it out (the body's delay, else 1 s; at most five attempts).
/// A request the socket lost is [`HttpError::Transport`] naming `E_NETWORK` or, for a written mutation whose answer
/// was lost, `E_OUTCOME_UNKNOWN`.
pub struct SocketHttp<H> {
    socket: Arc<SocketRequests>,
    http: H,
}

impl<H> SocketHttp<H> {
    pub fn new(socket: Arc<SocketRequests>, http: H) -> Self {
        Self { socket, http }
    }

    /// The HTTP transport the non-socket routes take.
    pub fn http(&self) -> &H {
        &self.http
    }
}

fn method_name(m: &http::Method) -> Option<&'static str> {
    Some(match *m {
        http::Method::GET => "GET",
        http::Method::POST => "POST",
        http::Method::PUT => "PUT",
        http::Method::PATCH => "PATCH",
        http::Method::DELETE => "DELETE",
        _ => return None,
    })
}

#[cfg(test)]
pub(crate) mod script;
#[cfg(test)]
mod tests;

/// How long a request refused by a route meter (429) is tried again before the refusal reaches its caller: a herd of
/// requests (an account's startup reads) drains a meter in seconds, so patience is a time, not a count.
pub(crate) const RATE_LIMIT_BUDGET: Duration = Duration::from_secs(10);

/// The wait before a request refused by a route meter is written again, or `None` when the budget is spent: the
/// instance's `Retry-After` (1 s when it names none, at most 60 s) is the floor, and a jitter of up to as much again (at
/// least 250 ms, at most 5 s) is added, so callers refused together do not come back together. `elapsed` is the time
/// since the first try. The first wait of a request (`first`) is always taken, even past the budget: an instance that
/// names a long wait is waited for once, and the budget only ends the tries after it.
pub(crate) fn rate_limit_wait(
    retry_after_ms: Option<u64>,
    elapsed: Duration,
    first: bool,
) -> Option<Duration> {
    let floor = retry_after_ms.unwrap_or(1000).min(60_000);
    let wait = Duration::from_millis(floor + jitter(floor.clamp(250, 5_000) + 1));
    (first || elapsed + wait <= RATE_LIMIT_BUDGET).then_some(wait)
}

/// A fresh idempotency key (16 bytes from the OS CSPRNG), or `None` when the OS gives no randomness: a key is never
/// a predictable one (all zeros would make the instance's replay record answer another request's write).
pub(crate) fn random_idem() -> Option<Vec<u8>> {
    let mut b = vec![0u8; 16];
    getrandom::fill(&mut b).ok()?;
    Some(b)
}

#[async_trait::async_trait]
impl<H: Http> Http for SocketHttp<H> {
    async fn call<R: Route>(
        &self,
        path_args: &[&str],
        req: R::Request,
    ) -> Result<R::Response, HttpError> {
        self.call_with_idem::<R>(path_args, req, None).await
    }
}

impl<H: Http> SocketHttp<H> {
    /// [`Http::call`] with the caller's idempotency key for a socket mutation (`None`: a fresh random one). A caller
    /// that writes the same request again after a lost answer (`E_OUTCOME_UNKNOWN`) passes the same key, so the
    /// instance's replay record answers with the first write's outcome instead of applying it twice.
    pub async fn call_with_idem<R: Route>(
        &self,
        path_args: &[&str],
        req: R::Request,
        idem: Option<[u8; 16]>,
    ) -> Result<R::Response, HttpError> {
        let entry = routes::lookup(&R::METHOD, R::PATH).ok_or_else(|| {
            HttpError::Transport(format!(
                "{} {} is not in the route table",
                R::METHOD,
                R::PATH
            ))
        })?;
        if entry.transport == Transport::Http {
            return self.http.call::<R>(path_args, req).await;
        }
        let route = fill_path(entry.path, path_args)?;
        // Zeroized here; the copy each attempt hands the queue (and its frame) is the transport's, as over HTTP.
        let body = zeroize::Zeroizing::new(body_of::<R>(&req, entry)?.unwrap_or_default());
        drop(req);
        let method = method_name(&entry.method).ok_or_else(|| {
            HttpError::Transport(format!("{} is not a socket method", entry.method))
        })?;
        // One key for every attempt of this request, so a retry is answered from the instance's replay record.
        let idem = if method == "GET" {
            None
        } else if let Some(idem) = idem {
            Some(idem.to_vec())
        } else {
            Some(random_idem().ok_or_else(|| HttpError::Unanswered {
                code: "E_RANDOM".into(),
                detail: "no OS randomness for an idempotency key".into(),
            })?)
        };
        let started = Instant::now();
        let mut waited = false;
        loop {
            let answer = self
                .socket
                .request(
                    method,
                    route.clone(),
                    Zeroizing::new(body.to_vec()),
                    idem.clone(),
                )
                .await
                .map_err(|e| HttpError::Unanswered {
                    code: e.code,
                    detail: e.detail,
                })?;
            if entry.accepts(answer.status) {
                let cap = entry.max_body.unwrap_or(BODY_CEILING);
                if answer.body.len() as u64 > cap {
                    return Err(HttpError::Decode(format!(
                        "the response body is larger than {cap} bytes"
                    )));
                }
                return answer_of::<R>(entry, answer.status, answer.body);
            }
            if answer.status == 429
                && let Some(wait) = rate_limit_wait(
                    ApiError::from_body(answer.status, &answer.body).retry_after_ms,
                    started.elapsed(),
                    !waited,
                )
            {
                waited = true;
                tokio::time::sleep(wait).await;
                continue;
            }
            return Err(crate::http::refused(answer.status, Some(&answer.body)));
        }
    }
}
