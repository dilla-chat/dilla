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

/// A herd's 429s are waited out for a time budget, not five attempts: eight refusals of "wait 100 ms" and then an
/// answer still succeed (the startup burst of an account with many groups).
#[tokio::test(start_paused = true)]
async fn eight_429s_then_an_answer_succeed_within_the_budget() {
    let script = Arc::new(Script::default());
    let socket = up(&script);
    let http = SocketHttp::new(socket.clone(), Counting::default());
    let call = tokio::spawn(async move { http.call::<GetChannelCall>(&[GROUP], NoBody).await });
    for n in 0..8 {
        let (id, _) = script.request(n).await;
        socket.on_response(&response(id, 429, &refusal("E_RATE_LIMITED", Some(100))));
    }
    let (id, _) = script.request(8).await;
    socket.on_response(&response(id, 200, b"\x80"));
    assert_eq!(call.await.unwrap().expect("answered").0, b"\x80");
}

/// A 429 that stays is given up on once the budget is spent, with the instance's refusal.
#[tokio::test(start_paused = true)]
async fn a_429_that_stays_is_given_up_on_after_the_budget() {
    let script = Arc::new(Script::default());
    let socket = up(&script);
    let http = SocketHttp::new(socket.clone(), Counting::default());
    let started = tokio::time::Instant::now();
    let call = tokio::spawn(async move { http.call::<GetChannelCall>(&[GROUP], NoBody).await });
    let mut n = 0;
    while !call.is_finished() {
        let (id, _) = script.request(n).await;
        socket.on_response(&response(id, 429, &refusal("E_RATE_LIMITED", Some(100))));
        n += 1;
        run_ready().await;
    }
    match call.await.unwrap() {
        Err(HttpError::Status {
            status: 429, code, ..
        }) => assert_eq!(code.as_deref(), Some("E_RATE_LIMITED")),
        other => panic!("{other:?}"),
    }
    let spent = started.elapsed();
    assert!(
        spent >= Duration::from_secs(5) && spent <= Duration::from_secs(11),
        "gave up after {spent:?}"
    );
}

/// Callers refused together do not write again together: each waits the instance's time plus a jitter of its own.
#[tokio::test(start_paused = true)]
async fn callers_refused_together_write_again_at_different_times() {
    let script = Arc::new(Script::default());
    let socket = up(&script);
    let http = Arc::new(SocketHttp::new(socket.clone(), Counting::default()));
    let calls: Vec<_> = (0..8)
        .map(|_| {
            let http = http.clone();
            tokio::spawn(async move { http.call::<GetChannelCall>(&[GROUP], NoBody).await })
        })
        .collect();
    let mut ids = Vec::new();
    for n in 0..8 {
        ids.push(script.request(n).await.0);
    }
    for id in ids {
        socket.on_response(&response(id, 429, &refusal("E_RATE_LIMITED", Some(100))));
    }
    run_ready().await;
    let mut steps = std::collections::BTreeSet::new();
    let mut seen = script.written();
    for ms in 1..=400u64 {
        tokio::time::advance(Duration::from_millis(1)).await;
        run_ready().await;
        let now = script.written();
        assert!(
            ms >= 100 || now == seen,
            "written again before the instance's wait"
        );
        if now != seen {
            steps.insert(ms);
            seen = now;
        }
    }
    assert_eq!(seen, 16, "every caller wrote again");
    assert!(steps.len() > 1, "all wrote again at {steps:?}");
    drop(calls);
}

/// The wait before a 429's retry (what `Api::socket_call` and `SocketHttp` both use): the instance's time is the floor, a
/// jitter rides on it, and nothing is waited once the budget would be spent.
#[test]
fn the_429_wait_is_the_floor_plus_jitter_inside_the_budget() {
    let waits: Vec<_> = (0..64)
        .map(|_| rate_limit_wait(Some(100), Duration::ZERO, true).expect("inside the budget"))
        .collect();
    assert!(waits.iter().all(|w| *w >= Duration::from_millis(100)));
    assert!(waits.iter().all(|w| *w <= Duration::from_millis(100 + 250)));
    assert!(waits.iter().any(|w| *w != waits[0]), "jittered: {waits:?}");
    // No Retry-After: 1 s and up to 1 s more.
    let w = rate_limit_wait(None, Duration::ZERO, true).unwrap();
    assert!(w >= Duration::from_secs(1) && w <= Duration::from_secs(2));
    // The budget: a wait that would end past it is not taken.
    assert!(rate_limit_wait(Some(100), Duration::from_secs(10), false).is_none());
    assert!(rate_limit_wait(Some(5_000), Duration::from_secs(6), false).is_none());
    // The first wait is always taken, a long one included (capped at 60 s, plus at most 5 s of jitter).
    let w =
        rate_limit_wait(Some(15_000), Duration::ZERO, true).expect("a long first wait is taken");
    assert!(w >= Duration::from_secs(15) && w <= Duration::from_secs(20));
    let w = rate_limit_wait(Some(600_000), Duration::ZERO, true).unwrap();
    assert!(w >= Duration::from_secs(60) && w <= Duration::from_secs(65));
}

/// An instance that names a wait past the budget is waited for once (the old code waited up to 60 s, five times), and the
/// budget ends the tries after it.
#[tokio::test(start_paused = true)]
async fn a_long_retry_after_is_waited_for_once() {
    let script = Arc::new(Script::default());
    let socket = up(&script);
    let http = SocketHttp::new(socket.clone(), Counting::default());
    let started = tokio::time::Instant::now();
    let call = tokio::spawn(async move { http.call::<GetChannelCall>(&[GROUP], NoBody).await });
    let (id, _) = script.request(0).await;
    socket.on_response(&response(id, 429, &refusal("E_RATE_LIMITED", Some(15_000))));
    run_ready().await;
    tokio::time::advance(Duration::from_millis(14_900)).await;
    run_ready().await;
    assert_eq!(script.written(), 1, "still waiting for the instance's 15 s");
    tokio::time::advance(Duration::from_secs(6)).await;
    let (id, _) = script.request(1).await;
    assert!(started.elapsed() >= Duration::from_secs(15));
    socket.on_response(&response(id, 429, &refusal("E_RATE_LIMITED", Some(15_000))));
    match call.await.unwrap() {
        Err(HttpError::Status { status: 429, .. }) => {}
        other => panic!("{other:?}"),
    }
    assert_eq!(script.written(), 2, "no third try past the budget");
}

/// Inside [`FIRST_UNAVAILABLE`] the first 503 is the answer, and outside it is waited out. A request written again after
/// a lost answer (the socket went, or the attempt ran out) is waited out in both: its first write may still run.
#[tokio::test(start_paused = true)]
async fn the_first_503_is_returned_once_asked_for_and_never_after_a_rewrite() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Lost {
        No,
        SocketDown,
        TimedOut,
    }
    for (asked, lost) in [
        (true, Lost::No),
        (false, Lost::No),
        (true, Lost::SocketDown),
        (true, Lost::TimedOut),
    ] {
        let script = Arc::new(Script::default());
        let socket = up(&script);
        let s = socket.clone();
        let request = async move {
            let body = Zeroizing::new(vec![0x80]);
            s.request("POST", "/v1/groups".into(), body, Some(vec![7; 16]))
                .await
        };
        let call = if asked {
            tokio::spawn(FIRST_UNAVAILABLE.scope((), request))
        } else {
            tokio::spawn(request)
        };
        let (mut id, _) = script.request(0).await;
        match lost {
            Lost::No => {}
            Lost::SocketDown => {
                socket.on_down();
                socket.on_ready("incarnation".into());
            }
            Lost::TimedOut => tokio::time::sleep(ATTEMPT_TIMEOUT).await,
        }
        if lost != Lost::No {
            (id, _) = script.request(1).await;
        }
        let written = script.written();
        socket.on_response(&response(id, 503, &refusal("E_UNAVAILABLE", Some(1_000))));
        run_ready().await;
        if asked && lost == Lost::No {
            assert!(call.is_finished(), "answered at once");
            assert_eq!(call.await.unwrap().expect("an answer").status, 503);
            tokio::time::sleep(Duration::from_secs(120)).await;
            assert_eq!(script.written(), written, "not written again");
        } else {
            assert!(!call.is_finished(), "{asked} {lost:?}: waited out");
            let (id, _) = script.request(written).await;
            socket.on_response(&response(id, 201, b"\x80"));
            assert_eq!(call.await.unwrap().expect("an answer").status, 201);
        }
    }
}

/// While the lists shown are an earlier start's, a request that acts on what they name never reaches the socket. Which
/// ones may go all the same is a list of its own: a new route is held until somebody decides otherwise.
#[tokio::test]
async fn kept_lists_permit_only_what_does_not_act_on_them() {
    use crate::http::routes::TABLE;
    let socket = SocketRequests::new();
    socket.keep_to_names();
    let free = |m: &str, path: &str| socket.permits(m, path).is_ok();
    let changes = TABLE.iter().filter(|e| e.method != http::Method::GET);
    let mut allowed: Vec<&str> = changes
        .filter(|e| free(e.method.as_str(), e.path))
        .map(|e| e.name)
        .collect();
    allowed.sort_unstable();
    assert_eq!(
        allowed,
        [
            "change_password",
            "confirm_avatar",
            "create_community",
            "decline_call",
            "delete_archive_chunk",
            "delete_avatar",
            "delete_device",
            "delete_sessions",
            "delete_welcome",
            "end_call_if_alone",
            "join_community",
            "negotiate_session",
            "passkey_login_begin",
            "passkey_login_finish",
            "passkey_register_begin",
            "passkey_register_finish",
            "password_login",
            "password_new",
            "patch_device",
            "patch_me",
            "post_account",
            "post_call_rtt",
            "post_call_stats",
            "post_challenge",
            "post_commit",
            "post_cursor",
            "post_group_heal",
            "post_key_packages",
            "post_proposal",
            "post_resync",
            "post_session",
            "post_ticket",
            "put_archive_chunk",
            "put_archive_manifest",
            "put_avatar",
            "put_backup",
            "put_device_list",
            "put_section",
            "recovery_verify",
            "regenerate_backup_codes",
            "remove_factor",
            "send_presence_activity",
            "set_presence_choice",
            "share_call",
            "step_up",
            "step_up_first",
            "step_up_passkey_begin",
            "step_up_passkey_finish",
            "totp_confirm",
            "totp_enroll",
            "totp_verify",
            "unshare_call",
        ]
    );
    let id = GROUP;
    for (method, path) in [
        ("POST", format!("/v1/channels/{id}/calls")),
        ("POST", format!("/v1/communities/{id}/invites")),
        ("PATCH", format!("/v1/communities/{id}")),
        ("DELETE", format!("/v1/communities/{id}?x=join")),
        ("DELETE", format!("/v1/communities/{id}/members/{id}")),
        ("PUT", format!("/v1/communities/{id}/bans/{id}")),
        ("POST", format!("/v1/groups/{id}/moderation/removals")),
        ("POST", "/v1/dms".to_owned()),
        ("POST", "/v2/accounts".to_owned()),
        ("POST", format!("/v1/groups/{id}/message")),
        ("POST", "/v1/groups".to_owned()),
        ("POST", format!("/v1/users/{id}/new")),
    ] {
        assert!(!free(method, &path), "{method} {path}");
        let idem = Some(vec![1; 16]);
        let held = socket.request(method, path, Vec::new().into(), idem).await;
        assert!(held.unwrap_err().is(0, "E_NETWORK"));
    }
    assert!(free("GET", &format!("/v1/communities/{id}/channels")));
    let registers = |community: Value| {
        let binding = vec![Value::Uint(1), Value::Bytes(vec![1; 16]), community];
        let binding = Value::Array(binding).encode();
        Value::Array(vec![Value::Bytes(vec![2; 16]), Value::Bytes(binding)]).encode()
    };
    assert!(!of_no_server(&registers(Value::Bytes(vec![3; 16]))));
    assert!(of_no_server(&registers(Value::Null)), "a direct message");
    assert!(!of_no_server(b"\x80") && !of_no_server(b""));
    socket.lists_confirmed();
    assert!(free("POST", &format!("/v1/channels/{id}/calls")));
}

/// Inside [`ENDS_WITH_CALLER`] a request whose caller stopped waiting is not written when the socket is back, neither
/// for the first time nor again. Outside it goes on, as it always did.
#[tokio::test(start_paused = true)]
async fn a_request_that_ends_with_its_caller_is_not_written_later() {
    for (scoped, was_written) in [(true, false), (true, true), (false, false), (false, true)] {
        let script = Arc::new(Script::default());
        let socket = up(&script);
        if !was_written {
            socket.on_down();
        }
        let s = socket.clone();
        let request = async move {
            let body = Zeroizing::new(vec![0x80]);
            s.request("POST", "/v1/groups".into(), body, Some(vec![7; 16]))
                .await
        };
        let call = if scoped {
            tokio::spawn(ENDS_WITH_CALLER.scope((), request))
        } else {
            tokio::spawn(request)
        };
        run_ready().await;
        assert_eq!(script.written(), usize::from(was_written));
        socket.on_down();
        call.abort();
        run_ready().await;
        socket.on_ready("incarnation".into());
        run_ready().await;
        let again = usize::from(was_written) + usize::from(!scoped);
        assert_eq!(script.written(), again, "{scoped} {was_written}");
    }
}
