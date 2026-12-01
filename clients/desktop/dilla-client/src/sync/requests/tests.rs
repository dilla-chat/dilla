//! [`SocketHttp`] over a scripted socket ([`RequestSink`]): what it writes, when, and what it answers.

use std::sync::Mutex as StdMutex;

use super::script::{Script, refusal, response};
use super::*;
use crate::http::routes::{GetChannelCall, NoBody, PostGroup, Raw};

/// An HTTP side that counts what it is handed and refuses it.
#[derive(Clone, Default)]
struct Counting(Arc<StdMutex<Vec<String>>>);

#[async_trait::async_trait]
impl Http for Counting {
    async fn call<R: Route>(&self, _a: &[&str], _r: R::Request) -> Result<R::Response, HttpError> {
        self.0
            .lock()
            .unwrap()
            .push(format!("{} {}", R::METHOD, R::PATH));
        Err(HttpError::Transport("counted".into()))
    }
}

use super::script::up;

const GROUP: &str = "0123456789abcdef0123456789abcdef";

/// A 429 is waited out and the request written again with the same idempotency key, so the instance's replay record
/// answers the second write instead of applying it twice.
#[tokio::test]
async fn a_429_retry_writes_the_same_idempotency_key() {
    let script = Arc::new(Script::default());
    let socket = up(&script);
    let http = SocketHttp::new(socket.clone(), Counting::default());
    let call = tokio::spawn(async move { http.call::<PostGroup>(&[], Raw(vec![0x80])).await });
    let (id1, idem1) = script.request(0).await;
    socket.on_response(&response(id1, 429, &refusal("E_RATE_LIMITED", Some(50))));
    let (id2, idem2) = script.request(1).await;
    assert_ne!(id1, id2, "a new frame");
    let idem1 = idem1.expect("a POST carries an idempotency key");
    assert_eq!(idem1.len(), 16);
    assert_eq!(Some(idem1), idem2, "the same key on both attempts");
    socket.on_response(&response(id2, 201, b"\x81\x01"));
    let Raw(body) = call.await.unwrap().expect("answered");
    assert_eq!(body, b"\x81\x01");
}

/// A socket route while the socket is down waits for it: nothing goes to HTTP, nothing is written until ready.
#[tokio::test]
async fn a_socket_route_while_down_waits_for_ready_and_never_uses_http() {
    let script = Arc::new(Script::default());
    let socket = SocketRequests::new();
    socket.attach_sink(Some(script.clone() as Arc<dyn RequestSink>));
    let counting = Counting::default();
    let http = SocketHttp::new(socket.clone(), counting.clone());
    let call = tokio::spawn(async move { http.call::<GetChannelCall>(&[GROUP], NoBody).await });
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(script.written(), 0, "nothing written while down");
    assert!(counting.0.lock().unwrap().is_empty(), "no HTTP fallback");
    socket.on_ready("incarnation".into());
    let (id, idem) = script.request(0).await;
    assert_eq!(idem, None, "a GET carries no key");
    socket.on_response(&response(id, 200, b"\x80"));
    assert_eq!(call.await.unwrap().expect("answered").0, b"\x80");
    assert!(counting.0.lock().unwrap().is_empty());
}

/// A refusal carries the instance's code; a written mutation whose answer is lost keeps its E_OUTCOME_UNKNOWN.
#[tokio::test]
async fn refusals_and_lost_answers_keep_their_codes() {
    let script = Arc::new(Script::default());
    let socket = up(&script);
    let http = Arc::new(SocketHttp::new(socket.clone(), Counting::default()));
    let h = http.clone();
    let call = tokio::spawn(async move { h.call::<GetChannelCall>(&[GROUP], NoBody).await });
    let (id, _) = script.request(0).await;
    socket.on_response(&response(id, 403, &refusal("E_PERM", None)));
    match call.await.unwrap() {
        Err(HttpError::Status {
            status: 403, code, ..
        }) => {
            assert_eq!(code.as_deref(), Some("E_PERM"));
        }
        other => panic!("{other:?}"),
    }

    let h = http.clone();
    let call = tokio::spawn(async move { h.call::<PostGroup>(&[], Raw(vec![0x80])).await });
    script.request(1).await;
    socket.on_stopped(ApiError::local(401, "E_UNAUTHENTICATED", "revoked"));
    match call.await.unwrap() {
        Err(HttpError::Unanswered { code, .. }) => assert_eq!(code, "E_OUTCOME_UNKNOWN"),
        other => panic!("{other:?}"),
    }
}

/// A request handed to `socket` as a task of its own, inside [`DIALOG_WAIT`]'s scope when `waited`.
fn submit(
    socket: &Arc<SocketRequests>,
    method: &'static str,
    waited: bool,
) -> tokio::task::JoinHandle<Result<Answer, ApiError>> {
    let socket = socket.clone();
    let idem = (method != "GET").then(|| vec![7u8; 16]);
    let call = async move {
        socket
            .request(
                method,
                "/v1/groups".into(),
                Zeroizing::new(vec![0x80]),
                idem,
            )
            .await
    };
    if waited {
        tokio::spawn(DIALOG_WAIT.scope((), call))
    } else {
        tokio::spawn(call)
    }
}

/// Lets every task that is ready run, without moving the paused clock.
async fn run_ready() {
    for _ in 0..16 {
        tokio::task::yield_now().await;
    }
}

/// A transport over `script` whose socket is attached but not ready.
fn attached(script: &Arc<Script>) -> Arc<SocketRequests> {
    let socket = SocketRequests::new();
    socket.attach_sink(Some(script.clone() as Arc<dyn RequestSink>));
    socket
}

/// The call, queued at `queued`, failed as a request that was never sent, exactly [`UNSENT_DEADLINE`] later. Waited for
/// on the paused clock only until just past the deadline, so a missing deadline fails the test instead of hanging it.
async fn failed_unsent(call: tokio::task::JoinHandle<Result<Answer, ApiError>>, queued: Instant) {
    let bound = queued + UNSENT_DEADLINE + Duration::from_millis(1);
    let r = tokio::time::timeout_at(bound, call)
        .await
        .expect("failed by the unsent deadline");
    assert_eq!(queued.elapsed(), UNSENT_DEADLINE);
    match r.expect("the call task ends") {
        Err(e) => {
            assert_eq!(e.code, "E_NETWORK");
            assert_eq!(e.detail, "the request was not sent within 15 s");
        }
        Ok(a) => panic!("answered {}", a.status),
    }
}

/// A dialog's request the socket never took fails `E_NETWORK` once [`UNSENT_DEADLINE`] passed since it was queued.
#[tokio::test(start_paused = true)]
async fn a_waited_request_never_written_fails_at_15_s() {
    let script = Arc::new(Script::default());
    let socket = attached(&script);
    let start = Instant::now();
    let call = submit(&socket, "POST", true);
    tokio::time::sleep(Duration::from_millis(14_900)).await;
    run_ready().await;
    assert!(!call.is_finished(), "still waiting at 14.9 s");
    failed_unsent(call, start).await;
    assert_eq!(script.written(), 0);
}

/// Once the dialog said the request was not sent, the socket coming back never writes it.
#[tokio::test(start_paused = true)]
async fn a_failed_unsent_request_is_never_written_later() {
    let script = Arc::new(Script::default());
    let socket = attached(&script);
    let start = Instant::now();
    let call = submit(&socket, "POST", true);
    failed_unsent(call, start).await;
    socket.on_ready("incarnation".into());
    run_ready().await;
    assert_eq!(script.written(), 0);
}

/// Outside the scope a request waits for the socket as before, however long.
#[tokio::test(start_paused = true)]
async fn an_unwaited_request_keeps_waiting() {
    let script = Arc::new(Script::default());
    let socket = attached(&script);
    let call = submit(&socket, "POST", false);
    tokio::time::sleep(Duration::from_secs(300)).await;
    run_ready().await;
    assert!(!call.is_finished(), "still waiting at 300 s");
    socket.on_ready("incarnation".into());
    let (id, _) = script.request(0).await;
    socket.on_response(&response(id, 201, b"\x80"));
    assert_eq!(call.await.unwrap().expect("answered").status, 201);
}

/// A sink whose writer queue is always full.
struct Full;

impl RequestSink for Full {
    fn send_now(&self, _frame: Vec<u8>) -> Result<(), GatewayError> {
        Err(GatewayError::Full { queued: 1, cap: 1 })
    }
}

/// Held back by the in-flight cap or by a full writer queue is not sent: the deadline applies.
#[tokio::test(start_paused = true)]
async fn the_in_flight_cap_and_a_full_writer_count_as_unsent() {
    let script = Arc::new(Script::default());
    let socket = up(&script);
    let held: Vec<_> = (0..MAX_IN_FLIGHT)
        .map(|_| submit(&socket, "GET", false))
        .collect();
    run_ready().await;
    assert_eq!(script.written(), MAX_IN_FLIGHT);
    let start = Instant::now();
    let call = submit(&socket, "GET", true);
    failed_unsent(call, start).await;
    run_ready().await;
    assert_eq!(script.written(), MAX_IN_FLIGHT, "the 65th is never written");
    assert!(
        held.iter().all(|h| !h.is_finished()),
        "the 64 are untouched"
    );

    let socket = SocketRequests::new();
    socket.attach_sink(Some(Arc::new(Full) as Arc<dyn RequestSink>));
    socket.on_ready("incarnation".into());
    let start = Instant::now();
    let call = submit(&socket, "POST", true);
    failed_unsent(call, start).await;
}

/// Written at 14.9 s, the request is in flight: the socket dropping at 15.1 s re-sends it with the same key on the next
/// ready, and the unsent deadline never fails it.
#[tokio::test(start_paused = true)]
async fn a_request_written_just_before_its_deadline_keeps_the_in_flight_rules() {
    let script = Arc::new(Script::default());
    let socket = attached(&script);
    let start = Instant::now();
    let call = submit(&socket, "POST", true);
    tokio::time::sleep_until(start + Duration::from_millis(14_900)).await;
    socket.on_ready("incarnation".into());
    let (_, idem1) = script.request(0).await;
    assert!(idem1.is_some(), "a POST carries a key");
    tokio::time::sleep_until(start + Duration::from_millis(15_100)).await;
    socket.on_down();
    tokio::time::sleep_until(start + Duration::from_secs(30)).await;
    run_ready().await;
    assert!(!call.is_finished(), "not failed by the deadline");
    socket.on_ready("incarnation".into());
    let (id2, idem2) = script.request(1).await;
    assert_eq!(idem1, idem2, "the same idempotency key");
    socket.on_response(&response(id2, 201, b"\x80"));
    assert_eq!(call.await.unwrap().expect("answered").status, 201);

    // Written at 14.9 s and back in the queue when the socket drops at 14.95 s: at 15 s it waits there as a written
    // request, which the unsent deadline never fails.
    let script = Arc::new(Script::default());
    let socket = attached(&script);
    let start = Instant::now();
    let call = submit(&socket, "POST", true);
    tokio::time::sleep_until(start + Duration::from_millis(14_900)).await;
    socket.on_ready("incarnation".into());
    let (_, idem1) = script.request(0).await;
    tokio::time::sleep_until(start + Duration::from_millis(14_950)).await;
    socket.on_down();
    tokio::time::sleep_until(start + Duration::from_secs(30)).await;
    run_ready().await;
    assert!(!call.is_finished(), "not failed by the deadline");
    socket.on_ready("incarnation".into());
    let (id2, idem2) = script.request(1).await;
    assert_eq!(idem1, idem2, "the same idempotency key");
    socket.on_response(&response(id2, 201, b"\x80"));
    assert_eq!(call.await.unwrap().expect("answered").status, 201);
}
