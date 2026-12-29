//! The client's own decisions: how a refused session is renewed, where `start` may be called, and a poisoned core.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::*;
use crate::sync::api::ApiError;

/// The channel list's lock survives a structure read whose roles or overwrites were refused (a failed read is not "public").
#[test]
fn a_structure_read_that_could_not_read_privacy_keeps_the_lock() {
    use crate::state::channels::ChannelGroupState;
    let (a, b) = (CommunityId([1; 16]), CommunityId([2; 16]));
    let channel = |id: u8, community| Channel {
        id: ChannelId([id; 16]),
        community_id: community,
        kind: 0,
        mode: 0,
        name: String::new(),
        topic: String::new(),
        parent_id: None,
        position: 0,
        slowmode: 0,
        text_group_id: None,
        group: ChannelGroupState::None,
        private: false,
    };
    let mut was = channel(10, a);
    was.private = true;
    let mut also = channel(20, b);
    also.private = true;
    let before = vec![was, also];
    let mut loaded = Loaded {
        communities: Vec::new(),
        channels: vec![channel(10, a), channel(11, a), channel(20, b)],
        members: HashMap::new(),
        // Community `a` was read: only 11 is private now. Community `b`'s read failed.
        private: HashMap::from([(a, HashSet::from([ChannelId([11; 16])]))]),
        unread: HashSet::new(),
        due: None,
    };
    carry_private(&before, &mut loaded);
    let flags: Vec<bool> = loaded.channels.iter().map(|c| c.private).collect();
    assert_eq!(
        flags,
        vec![false, true, true],
        "a read replaces the flag; a failed read keeps it"
    );
}

#[test]
fn a_disconnect_during_a_renewal_keeps_the_connection_down() {
    // A refusal starts the one renewal; the app takes the connection down before it ends: the renewed session is kept
    // for the app's own reconnect, and no gateway is started against the disconnect.
    let mut gate = RenewGate::default();
    assert_eq!(gate.refused(), OnRefused::Renew(Duration::ZERO));
    assert_eq!(gate.done(Renewal::Renewed, true), AfterRenewal::Stay);
}

#[test]
fn a_reconnect_overtaking_a_renewal_waits_for_its_verdict() {
    // disconnect + reconnect while the renewal is out: the new gateway, on the old token, is refused too. That refusal
    // waits (no "sign in again"); the renewal then restarts the gateway on the new session.
    let mut gate = RenewGate::default();
    assert_eq!(gate.refused(), OnRefused::Renew(Duration::ZERO));
    assert_eq!(gate.refused(), OnRefused::Wait);
    assert_eq!(gate.done(Renewal::Renewed, false), AfterRenewal::Restart);
}

/// A host that refuses a session it has just issued contradicts itself: no verdict about this device. Each further
/// renewal waits longer. A ready starts the waits over, but only once [`RENEWAL_PACE`] passed since the last renewal, or
/// a host that ends each connection right after its ready would be asked again and again without a wait.
#[tokio::test(start_paused = true)]
async fn a_second_refusal_before_the_next_ready_renews_again() {
    let mut gate = RenewGate::default();
    let renewed_after = |gate: &mut RenewGate| {
        let OnRefused::Renew(wait) = gate.refused() else {
            panic!("a refusal renews");
        };
        assert_eq!(gate.done(Renewal::Renewed, false), AfterRenewal::Restart);
        wait
    };
    // A host that ends each connection at its ready. The renewal asks after its wait, and is answered at once.
    let mut waits = Vec::new();
    for _ in 0..12 {
        let wait = renewed_after(&mut gate);
        tokio::time::advance(wait).await;
        gate.ready();
        waits.push(nominal(wait));
    }
    assert_eq!(waits, [0, 1, 2, 4, 8, 16, 30, 30, 30, 30, 30, 30]);
    let renewed_after = |gate: &mut RenewGate| nominal(renewed_after(gate));
    // Time alone does not start them over.
    gate.ready = false;
    tokio::time::advance(RENEWAL_PACE * 2).await;
    assert_eq!(renewed_after(&mut gate), 30);
    tokio::time::advance(RENEWAL_PACE * 2).await;
    // A ready that lasts does, also when the connection came back once more just before the refusal.
    gate.ready();
    tokio::time::advance(RENEWAL_PACE).await;
    gate.ready();
    assert_eq!(renewed_after(&mut gate), 0);
    assert_eq!(renewed_after(&mut gate), 1);
    // The device's own refusal, confirmed, still signs out.
    gate.refused();
    assert_eq!(gate.done(Renewal::SignedOut, false), AfterRenewal::SignOut);
}

#[test]
fn a_ready_never_undoes_a_verdict() {
    assert_eq!(phase_on_ready(AccountPhase::Revoked), AccountPhase::Revoked);
    assert_eq!(phase_on_ready(AccountPhase::Failed), AccountPhase::Failed);
    assert_eq!(
        phase_on_ready(AccountPhase::FactorSetup),
        AccountPhase::FactorSetup
    );
    assert_eq!(phase_on_ready(AccountPhase::Loading), AccountPhase::Ready);
}

#[tokio::test]
async fn an_action_that_unwinds_answers_stopped() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let answer: Result<(), ClientError> = guarded(async { panic!("E_CORE_POISONED") }, &tx).await;
    assert!(matches!(answer, Err(ClientError::Stopped)), "{answer:?}");
    assert!(matches!(rx.try_recv(), Ok(Update::Panicked)));
    assert!(matches!(
        guarded(async { Ok::<_, ClientError>(7) }, &tx).await,
        Ok(7)
    ));
    assert!(rx.try_recv().is_err(), "an answer is not a failure");
}

/// Integration-1 follow-up 4: a command that fails with the code the Api refusal hook already recorded is recorded once,
/// not again by `guarded`; a failure the hook never saw (or with another code) is still recorded.
#[tokio::test]
async fn a_refused_command_is_recorded_once() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let applies = |rx: &mut mpsc::UnboundedReceiver<Update>| {
        let mut n = 0;
        while let Ok(u) = rx.try_recv() {
            if matches!(u, Update::Apply(_)) {
                n += 1;
            }
        }
        n
    };
    let refused: Result<(), ClientError> = guarded(
        async {
            // What the Api refusal hook does: it records the code (one Apply) and marks it recorded.
            let _ = tx.send(Update::Apply(Box::new(
                crate::features::diagnostics::error_update("E_FORBIDDEN"),
            )));
            refusal_recorded("E_FORBIDDEN");
            Err(ClientError::Sync("E_FORBIDDEN".into()))
        },
        &tx,
    )
    .await;
    assert!(refused.is_err());
    assert_eq!(applies(&mut rx), 1, "the refusal is recorded once");

    let local: Result<(), ClientError> =
        guarded(async { Err(ClientError::Sync("E_LOCAL".into())) }, &tx).await;
    assert!(local.is_err());
    assert_eq!(
        applies(&mut rx),
        1,
        "a failure the hook never saw is recorded"
    );

    let other: Result<(), ClientError> = guarded(
        async {
            refusal_recorded("E_FORBIDDEN");
            Err(ClientError::Sync("E_DECODE".into()))
        },
        &tx,
    )
    .await;
    assert!(other.is_err());
    assert_eq!(
        applies(&mut rx),
        1,
        "another code than the refused one is still recorded"
    );
}

/// An in-memory core, an API on an address nothing answers, and an engine whose hooks send to `tx`.
fn offline_parts(tx: mpsc::UnboundedSender<Update>) -> (CoreHandle, Arc<Api>, Arc<Engine>) {
    let conn = Arc::new(Mutex::new(rusqlite::Connection::open_in_memory().unwrap()));
    offline_parts_on(conn, tx)
}

/// [`offline_parts`] on the store `conn` (a test that writes the store under the core keeps it).
fn offline_parts_on(
    conn: Arc<Mutex<rusqlite::Connection>>,
    tx: mpsc::UnboundedSender<Update>,
) -> (CoreHandle, Arc<Api>, Arc<Engine>) {
    parts_at(crate::http::UNREACHABLE, conn, tx)
}

/// [`offline_parts_on`] whose HTTP requests go to `base` ([`http_host`]).
fn parts_at(
    base: &str,
    conn: Arc<Mutex<rusqlite::Connection>>,
    tx: mpsc::UnboundedSender<Update>,
) -> (CoreHandle, Arc<Api>, Arc<Engine>) {
    let core: CoreHandle = Arc::new(Mutex::new(
        dilla_core::client::ClientCore::open(conn).unwrap(),
    ));
    let auth = AuthToken::new("token");
    let http = ReqwestHttp::new(url::Url::parse(base).unwrap(), auth.clone()).unwrap();
    // The client's own Api, wired as `Client::start` wires it (re-review N3).
    let api = client_api(http, SocketRequests::new(), auth, core.clone(), &tx);
    let instance = crate::sync::api::InstanceInfo {
        instance_id: [1; 16],
        generation: 1,
        policy_version: 1,
        external_sender_pub: [0; 32],
    };
    let engine = Engine::new(
        core.clone(),
        api.clone(),
        Arc::new(Hooks {
            tx,
            inner: Arc::default(),
        }),
        instance,
    );
    (core, api, engine)
}

/// An instance answering the structure routes of one community (`COMMUNITY`, its channels vault and general, @everyone
/// `EVERYONE`), whose `vault` has an @everyone overwrite denying viewing; or of two ([`Canned::second`]): `OTHER` has
/// its channel other-vault, private the same way.
struct Canned {
    socket: Arc<SocketRequests>,
    /// The communities served, and what the roles and overwrites reads of each answer: 200 with the rows, else this
    /// status with its code.
    private_status: Mutex<BTreeMap<[u8; 16], u16>>,
    /// The communities whose roles were asked for, in order.
    private_reads: Mutex<Vec<[u8; 16]>>,
    /// When each structure read began (its read of the communities).
    structure_reads: Mutex<Vec<tokio::time::Instant>>,
}

const COMMUNITY: [u8; 16] = [1; 16];
const VAULT: [u8; 16] = [2; 16];
const GENERAL: [u8; 16] = [3; 16];
const EVERYONE: [u8; 16] = [4; 16];
const OTHER: [u8; 16] = [5; 16];
const OTHER_VAULT: [u8; 16] = [6; 16];

impl Canned {
    /// The private reads of `community` answer `status` from now on.
    fn answers(&self, community: [u8; 16], status: u16) {
        self.private_status
            .lock()
            .unwrap()
            .insert(community, status);
    }

    /// Serves `OTHER` too, whose private reads answer `status`.
    fn second(&self, status: u16) {
        self.answers(OTHER, status);
    }
}

impl crate::sync::requests::RequestSink for Canned {
    fn send_now(&self, frame: Vec<u8>) -> Result<(), crate::seams::GatewayError> {
        use crate::gateway::frames::{self, Op, Value};
        let f = frames::decode(&frame).expect("a request frame");
        let id = f.payload[0].as_uint().expect("an id");
        let route = f.payload[2].as_text().expect("a route").to_owned();
        let bytes = |b: [u8; 16]| Value::Bytes(b.to_vec());
        let uint = |n: u64| Value::Uint(n);
        let text = |t: &str| Value::Text(t.into());
        let channel = |id: [u8; 16], name: &str| {
            Value::Array(vec![
                bytes(id),
                uint(0),
                uint(0),
                uint(0),
                Value::Null,
                text(name),
                text(""),
                uint(0),
                uint(0),
                uint(0),
                Value::Null,
            ])
        };
        let private = route.ends_with("/roles") || route.ends_with("/overwrites");
        let served = self.private_status.lock().unwrap().clone();
        let other = route.contains(&CommunityId(OTHER).hex());
        let community = if other { OTHER } else { COMMUNITY };
        let private_status = served[&community];
        if route.ends_with("/roles") {
            self.private_reads.lock().unwrap().push(community);
        }
        let (status, body) = if private && private_status != 200 {
            let code = match private_status {
                403 => "E_FORBIDDEN",
                429 => "E_RATE_LIMITED",
                500 => "E_INTERNAL",
                _ => "E_UNAVAILABLE",
            };
            let e = Value::Array(vec![text(code), text(""), Value::Null]);
            (private_status.into(), e.encode())
        } else if route.ends_with("/overwrites") {
            let row = Value::Array(vec![
                bytes(if other { OTHER_VAULT } else { VAULT }),
                uint(0),
                bytes(EVERYONE),
                uint(0),
                uint(1),
            ]);
            (200, Value::Array(vec![row]).encode())
        } else if route.ends_with("/roles") {
            let row = Value::Array(vec![
                bytes(EVERYONE),
                text("@everyone"),
                uint(0),
                uint(0),
                uint(1),
                uint(0),
                uint(0),
                uint(0),
            ]);
            (200, Value::Array(vec![row]).encode())
        } else if route.ends_with("/channels") {
            let rows = if other {
                vec![channel(OTHER_VAULT, "other-vault")]
            } else {
                vec![channel(VAULT, "vault"), channel(GENERAL, "general")]
            };
            (200, Value::Array(rows).encode())
        } else if route.ends_with("/members") {
            (200, Value::Array(Vec::new()).encode())
        } else {
            self.structure_reads
                .lock()
                .unwrap()
                .push(tokio::time::Instant::now());
            let row = |id: &[u8; 16]| {
                Value::Array(vec![bytes(*id), text("Midgard"), bytes([9; 16]), uint(1)])
            };
            (200, Value::Array(served.keys().map(row).collect()).encode())
        };
        let reply = frames::encode(&frames::Frame {
            op: Op::RESPONSE,
            n: 0,
            group_id: None,
            payload: vec![Value::Uint(id), Value::Uint(status), Value::Bytes(body)],
        })
        .expect("a response frame");
        let socket = self.socket.clone();
        tokio::spawn(async move { socket.on_response(&reply) });
        Ok(())
    }
}

/// The publisher of [`offline_publisher`] with an Api that talks to a [`Canned`] instance, whose roles and overwrites
/// reads answer `private_status`; and the publisher's own updates (its retries).
fn canned_publisher(
    private_status: u16,
) -> (Publisher, mpsc::UnboundedReceiver<Update>, Arc<Canned>) {
    let (mut p, rx, _state_rx, core, _engine) = offline_publisher();
    let auth = AuthToken::new("token");
    let http = ReqwestHttp::new(
        url::Url::parse(crate::http::UNREACHABLE).unwrap(),
        auth.clone(),
    )
    .unwrap();
    let socket = SocketRequests::new();
    let canned = Arc::new(Canned {
        socket: socket.clone(),
        private_status: Mutex::new(BTreeMap::from([(COMMUNITY, private_status)])),
        private_reads: Mutex::default(),
        structure_reads: Mutex::default(),
    });
    socket.attach_sink(Some(canned.clone()));
    socket.on_ready("one".into());
    p.api = client_api(http, socket, auth, core, &p.updates);
    (p, rx, canned)
}

/// [`canned_publisher`] and its Api; with `refuse` the roles and overwrites reads are refused (403), as for a caller the
/// instance would not answer.
fn publisher_on_canned(refuse: bool) -> (Publisher, Arc<Api>) {
    let (p, _rx, _canned) = canned_publisher(if refuse { 403 } else { 200 });
    let api = p.api.clone();
    (p, api)
}

/// The fetch path end to end (`load_structure`, then `on_loaded`): a plain read of the roles and overwrites marks the
/// channel `@everyone` may not view private, and only that one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_structure_read_marks_the_channel_everyone_may_not_view_private() {
    let (mut p, api) = publisher_on_canned(false);
    let loaded = load_structure(&api, None).await.expect("the structure");
    p.on_loaded(loaded).await;
    let flags = |name: &str| {
        p.state
            .channels
            .iter()
            .find(|c| c.name == name)
            .map(|c| c.private)
    };
    assert_eq!(
        flags("vault"),
        Some(true),
        "its @everyone overwrite denies viewing"
    );
    assert_eq!(
        flags("general"),
        Some(false),
        "an open channel carries no lock"
    );
}

/// A read the instance refuses leaves the lock as it was: a channel that was private stays so, an open one stays open.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_privacy_read_keeps_the_old_flag() {
    use crate::state::channels::ChannelGroupState;
    let (mut p, api) = publisher_on_canned(true);
    let before = |id: [u8; 16], name: &str, private: bool| Channel {
        id: ChannelId(id),
        community_id: CommunityId(COMMUNITY),
        kind: 0,
        mode: 0,
        name: name.into(),
        topic: String::new(),
        parent_id: None,
        position: 0,
        slowmode: 0,
        text_group_id: None,
        group: ChannelGroupState::None,
        private,
    };
    p.state.channels = vec![
        before(VAULT, "vault", true),
        before(GENERAL, "general", false),
    ];
    let loaded = load_structure(&api, None).await.expect("the structure");
    assert!(
        loaded.private.is_empty(),
        "the refused reads leave the community out"
    );
    p.on_loaded(loaded).await;
    let flags = |name: &str| {
        p.state
            .channels
            .iter()
            .find(|c| c.name == name)
            .map(|c| c.private)
    };
    assert_eq!(flags("vault"), Some(true), "the old lock stays");
    assert_eq!(flags("general"), Some(false));
}

/// One structure read as the publisher makes it (it takes what privacy is owed), handled as its update is. Answers
/// whether the structure is to be read again at once.
async fn read_once(p: &mut Publisher) -> bool {
    let seq = p.structure.start();
    let due = p.privacy_due.replace(HashSet::new());
    let loaded = load_structure(&p.api, due.as_ref())
        .await
        .expect("the structure");
    p.on_structure_read(seq, loaded).await
}

/// The next retry's update and how long it took to come, or `None` when none comes within an hour.
async fn next_retry(rx: &mut mpsc::UnboundedReceiver<Update>) -> Option<(Duration, u64)> {
    let from = tokio::time::Instant::now();
    tokio::time::timeout(Duration::from_secs(3600), async {
        loop {
            match rx.recv().await {
                Some(Update::StructureRetry(generation)) => return (from.elapsed(), generation),
                Some(_) => {}
                None => std::future::pending().await,
            }
        }
    })
    .await
    .ok()
}

fn locked(p: &Publisher, id: [u8; 16]) -> bool {
    p.state
        .channels
        .iter()
        .any(|c| c.id == ChannelId(id) && c.private)
}

/// A wait of the retry: `delay_ms` and up to a quarter more (its jitter).
fn assert_backed_off(waited: Duration, delay_ms: u64) {
    let (low, high) = (delay_ms, delay_ms + delay_ms / 4 + 10);
    assert!(
        (u128::from(low)..=u128::from(high)).contains(&waited.as_millis()),
        "waited {waited:?}, not {low} to {high} ms"
    );
}

/// The roles or overwrites read fails for now (a 503, a 429) while the rest of the structure is read: the structure
/// lands, the flags are kept, only that community's privacy is owed, and the retry's read sets the lock.
#[tokio::test(start_paused = true)]
async fn a_privacy_read_that_failed_for_now_is_owed_again_and_the_retry_sets_the_lock() {
    for status in [503, 429] {
        let (mut p, mut rx, canned) = canned_publisher(status);
        assert!(!read_once(&mut p).await, "nothing is read again at once");
        assert_eq!(p.state.channels.len(), 2, "the structure landed");
        assert!(!locked(&p, VAULT), "the flag is kept as it was");
        assert_eq!(
            p.privacy_due,
            Some(HashSet::from([CommunityId(COMMUNITY)])),
            "the community whose read failed is owed, not every one"
        );
        let (_, generation) = next_retry(&mut rx).await.expect("a retry comes");
        assert!(p.retry_due(generation), "and it is due");
        canned.answers(COMMUNITY, 200);
        assert!(!read_once(&mut p).await);
        assert!(locked(&p, VAULT), "the retry sets the lock");
        assert!(!locked(&p, GENERAL));
        assert_eq!(p.privacy_due, named(&[]), "nothing is owed any more");
        assert_eq!(p.structure_retry.delay_ms, 0, "the back-off starts again");
        assert!(next_retry(&mut rx).await.is_none(), "no further retry");
    }
}

/// Lands partial reads until the retry gives up: the fifth in a row waits for nothing.
async fn fail_until_given_up(p: &mut Publisher, rx: &mut mpsc::UnboundedReceiver<Update>) {
    for delay_ms in [1_000, 2_000, 4_000, 8_000] {
        assert!(!read_once(p).await);
        let (waited, generation) = next_retry(rx).await.expect("a retry comes");
        assert_backed_off(waited, delay_ms);
        assert!(p.retry_due(generation));
    }
    assert!(!read_once(p).await);
    assert!(next_retry(rx).await.is_none(), "no sixth read for an hour");
}

/// The structure lands each time, but its privacy read keeps failing: a landed read does not start the back-off again,
/// and after five such reads in a row the timer stops. The community stays owed: the next change reads it.
#[tokio::test(start_paused = true)]
async fn privacy_reads_failing_in_a_row_back_off_and_stop_but_stay_owed() {
    let (mut p, mut rx, canned) = canned_publisher(500);
    fail_until_given_up(&mut p, &mut rx).await;
    assert_eq!(
        p.privacy_due,
        Some(HashSet::from([CommunityId(COMMUNITY)])),
        "still owed"
    );
    // A change of another community asks again, for the owed one too.
    canned.answers(COMMUNITY, 200);
    p.note_structure(Some(CommunityId(OTHER)));
    assert!(!read_once(&mut p).await);
    assert!(locked(&p, VAULT), "the lock is set");
    assert_eq!(p.privacy_due, named(&[]));
}

/// A read that lands whole, or a ready, starts the count of partial reads and their back-off again.
#[tokio::test(start_paused = true)]
async fn a_whole_read_or_a_ready_starts_the_partial_count_again() {
    let (mut p, mut rx, canned) = canned_publisher(500);
    for _ in 0..3 {
        assert!(!read_once(&mut p).await);
        let (_, generation) = next_retry(&mut rx).await.expect("a retry comes");
        assert!(p.retry_due(generation));
    }
    canned.answers(COMMUNITY, 200);
    assert!(!read_once(&mut p).await);
    canned.answers(COMMUNITY, 500);
    p.note_structure(Some(CommunityId(COMMUNITY)));
    fail_until_given_up(&mut p, &mut rx).await;
    assert!(p.on_connection(ConnectionEvent::Ready(Box::new(bare_ready()))));
    fail_until_given_up(&mut p, &mut rx).await;
}

/// A clean read is no reason to start the count again while another community is still owed: here the read of every
/// community lands partial after an op 54 for the other one started its own.
#[tokio::test(start_paused = true)]
async fn a_whole_read_beside_an_owed_community_does_not_start_the_partial_count_again() {
    let (mut p, mut rx, canned) = canned_publisher(500);
    canned.second(200);
    for reads in 1..=2 {
        p.note_structure(Some(CommunityId(COMMUNITY)));
        let first = p.structure.start();
        let due = p.privacy_due.replace(HashSet::new());
        let partial = load_structure(&p.api, due.as_ref()).await.unwrap();
        p.note_structure(Some(CommunityId(OTHER)));
        let second = p.structure.start();
        let due = p.privacy_due.replace(HashSet::new());
        let whole = load_structure(&p.api, due.as_ref()).await.unwrap();
        assert!(!p.on_structure_read(first, partial).await);
        assert!(!p.on_structure_read(second, whole).await);
        assert_eq!(p.privacy_due, Some(HashSet::from([CommunityId(COMMUNITY)])));
        assert_eq!(p.structure_retry.partial, reads, "still counted");
        let (_, generation) = next_retry(&mut rx).await.expect("a retry comes");
        assert!(p.retry_due(generation));
    }
}

/// A ready while the wait for a partial read runs reads everything itself: the wait ends unheard.
#[tokio::test(start_paused = true)]
async fn a_ready_ends_the_wait_of_a_partial_read() {
    let (mut p, mut rx, canned) = canned_publisher(500);
    assert!(!read_once(&mut p).await);
    canned.answers(COMMUNITY, 200);
    assert!(p.on_connection(ConnectionEvent::Ready(Box::new(bare_ready()))));
    assert!(!read_once(&mut p).await);
    assert!(locked(&p, VAULT));
    let (_, generation) = next_retry(&mut rx).await.expect("the old wait ends");
    assert!(!p.retry_due(generation), "and nothing is read for it");
}

/// An owed community this account leaves is owed no more: the next read does not list it, and asks nothing for it.
#[tokio::test(start_paused = true)]
async fn an_owed_community_that_is_left_is_owed_no_more() {
    let (mut p, mut rx, canned) = canned_publisher(200);
    canned.second(500);
    assert!(!read_once(&mut p).await);
    assert_eq!(p.privacy_due, Some(HashSet::from([CommunityId(OTHER)])));
    canned.private_status.lock().unwrap().remove(&OTHER);
    canned.private_reads.lock().unwrap().clear();
    let (_, generation) = next_retry(&mut rx).await.expect("a retry comes");
    assert!(p.retry_due(generation));
    assert!(!read_once(&mut p).await);
    assert_eq!(p.privacy_due, named(&[]));
    assert!(canned.private_reads.lock().unwrap().is_empty());
    assert!(next_retry(&mut rx).await.is_none(), "no further retry");
}

/// Failing privacy reads do not slow the retry of a whole read that fails after them: it has its own first wait.
#[tokio::test(start_paused = true)]
async fn partial_reads_do_not_slow_the_retry_of_a_failed_whole_read() {
    let (mut p, mut rx, _canned) = canned_publisher(500);
    for _ in 0..3 {
        assert!(!read_once(&mut p).await);
        let (_, generation) = next_retry(&mut rx).await.expect("a retry comes");
        assert!(p.retry_due(generation));
    }
    let seq = p.structure.start();
    fail_read(&mut p, seq, named(&[1]));
    let (waited, _) = next_retry(&mut rx).await.expect("a retry comes");
    assert_backed_off(waited, 1_000);
}

/// One community's privacy read fails and the other's succeeds: that one's lock is set, the failed one keeps its old
/// flag, and only the failed one is owed and asked for again.
#[tokio::test(start_paused = true)]
async fn a_failed_privacy_read_leaves_the_other_communitys_alone() {
    let (mut p, mut rx, canned) = canned_publisher(200);
    canned.second(200);
    assert!(!read_once(&mut p).await);
    assert!(locked(&p, VAULT) && locked(&p, OTHER_VAULT));
    // The other's lock is wrong here, so that only its own read can set it.
    for c in &mut p.state.channels {
        c.private = c.id == ChannelId(VAULT);
    }
    canned.answers(COMMUNITY, 500);
    p.note_structure(None);
    assert!(!read_once(&mut p).await);
    assert!(locked(&p, OTHER_VAULT), "read: its lock is set");
    assert!(locked(&p, VAULT), "failed: the old flag is kept");
    assert_eq!(p.privacy_due, Some(HashSet::from([CommunityId(COMMUNITY)])));
    let (_, generation) = next_retry(&mut rx).await.expect("a retry comes");
    assert!(p.retry_due(generation));
    canned.private_reads.lock().unwrap().clear();
    assert!(!read_once(&mut p).await);
    assert_eq!(
        *canned.private_reads.lock().unwrap(),
        [COMMUNITY],
        "only the failed one is asked again"
    );
}

/// However many communities' privacy reads fail in one structure read, the diagnostics (20 entries) get one entry a code.
#[tokio::test(start_paused = true)]
async fn a_structure_read_records_a_privacy_failure_once() {
    for (other, entries) in [(500, 1), (429, 2)] {
        let (mut p, mut rx, canned) = canned_publisher(500);
        canned.second(other);
        for _ in 0..2 {
            assert!(!read_once(&mut p).await);
            let mut recorded = 0;
            while let Ok(update) = rx.try_recv() {
                recorded += usize::from(matches!(update, Update::Apply(_)));
            }
            assert_eq!(recorded, entries, "500 and {other}: entries a read");
        }
    }
}

/// A partial read that lands while a retry is still pending (nobody has taken it yet) starts no second wait.
#[tokio::test(start_paused = true)]
async fn a_second_failed_privacy_read_starts_no_second_wait() {
    let (mut p, mut rx, _canned) = canned_publisher(500);
    assert!(!read_once(&mut p).await);
    p.note_structure(Some(CommunityId(COMMUNITY)));
    assert!(!read_once(&mut p).await);
    assert!(next_retry(&mut rx).await.is_some());
    assert!(next_retry(&mut rx).await.is_none(), "one wait at a time");
}

/// A refusal (403) stays one: nothing is owed and no retry comes, until the next ready or op 54 asks.
#[tokio::test(start_paused = true)]
async fn a_refused_privacy_read_is_not_retried() {
    let (mut p, mut rx, _canned) = canned_publisher(403);
    assert!(!read_once(&mut p).await);
    assert_eq!(p.privacy_due, named(&[]), "nothing is owed");
    assert!(next_retry(&mut rx).await.is_none(), "no retry comes");
}

/// The publisher's own loop: a refused privacy read is one structure read in an hour; one that keeps failing for now is
/// five, 1 s, 2 s, 4 s and 8 s apart. A community change after that is one more, not another five.
#[tokio::test(start_paused = true)]
async fn the_publishers_loop_reads_again_only_for_a_failure_that_may_pass_and_stops() {
    let hour = Duration::from_secs(3600);
    for (status, expected) in [(403, 1), (500, 5)] {
        let (p, rx, canned) = canned_publisher(status);
        let updates = p.updates.clone();
        let running = tokio::spawn(p.run(rx));
        updates.send(Update::Structure).unwrap();
        tokio::time::sleep(hour).await;
        let reads = canned.structure_reads.lock().unwrap().clone();
        assert_eq!(reads.len(), expected, "{status}");
        for (w, delay_ms) in reads.windows(2).zip([1_000, 2_000, 4_000, 8_000]) {
            assert_backed_off(w[1] - w[0], delay_ms);
        }
        updates
            .send(Update::StructureOf(CommunityId(COMMUNITY)))
            .unwrap();
        tokio::time::sleep(hour).await;
        let reads = canned.structure_reads.lock().unwrap().len();
        assert_eq!(reads, expected + 1, "{status}: a change reads once more");
        running.abort();
    }
}

/// An op 54 names its community: only that community's privacy is read again, the others keep their flags.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_structure_read_fetches_privacy_only_for_the_communities_named() {
    let (_p, api) = publisher_on_canned(false);
    let named = HashSet::from([CommunityId(COMMUNITY)]);
    let none = HashSet::new();
    let read = |due: Option<&HashSet<CommunityId>>| {
        let api = api.clone();
        let due = due.cloned();
        async move {
            load_structure(&api, due.as_ref())
                .await
                .expect("the structure")
                .private
        }
    };
    assert!(
        read(Some(&none)).await.is_empty(),
        "no community named: none read"
    );
    assert_eq!(read(Some(&named)).await.len(), 1, "the named one is read");
    assert_eq!(read(None).await.len(), 1, "a ready reads every community");
}

fn named(ids: &[u8]) -> Option<HashSet<CommunityId>> {
    Some(ids.iter().map(|i| CommunityId([*i; 16])).collect())
}

/// A ready reads every community's privacy again: a change made while the connection was down, and a community first
/// seen on the ready, would otherwise keep a wrong or missing lock.
#[tokio::test]
async fn a_ready_owes_every_communitys_privacy() {
    let (mut p, _rx, _state_rx, _core, _engine) = offline_publisher();
    p.privacy_due = named(&[]);
    p.note_structure(Some(CommunityId([1; 16])));
    assert_eq!(p.privacy_due, named(&[1]), "an op 54 names one community");
    assert!(p.on_connection(ConnectionEvent::Ready(Box::new(bare_ready()))));
    assert_eq!(p.privacy_due, None, "a ready owes every community");
}

/// An unscoped change owes every community; op 54s coalesce into one set, and name nothing once all are owed.
#[tokio::test]
async fn structure_changes_coalesce_into_what_privacy_is_owed() {
    let (mut p, _rx, _state_rx, _core, _engine) = offline_publisher();
    assert_eq!(p.privacy_due, None, "the first read reads every community");
    p.privacy_due = named(&[]);
    p.note_structure(Some(CommunityId([1; 16])));
    p.note_structure(Some(CommunityId([2; 16])));
    p.note_structure(Some(CommunityId([1; 16])));
    assert_eq!(p.privacy_due, named(&[1, 2]));
    p.note_structure(None);
    assert_eq!(p.privacy_due, None, "an unscoped change owes them all");
    p.note_structure(Some(CommunityId([3; 16])));
    assert_eq!(p.privacy_due, None, "naming one adds nothing to all");
}

fn loaded_due(due: Option<HashSet<CommunityId>>) -> Loaded {
    Loaded {
        communities: Vec::new(),
        channels: Vec::new(),
        members: HashMap::new(),
        private: HashMap::new(),
        unread: HashSet::new(),
        due,
    }
}

/// A read that does not land (a newer one landed first, or this account's own leave bumped the order) gives its privacy
/// back, and asks for a read again; one that lands does not.
#[tokio::test]
async fn a_rejected_read_owes_its_privacy_again() {
    let (mut p, _rx, _state_rx, _core, _engine) = offline_publisher();
    p.privacy_due = named(&[]);
    let (old, new) = (p.structure.start(), p.structure.start());
    assert!(!p.on_structure_read(new, loaded_due(named(&[]))).await);
    assert!(
        p.on_structure_read(old, loaded_due(named(&[7]))).await,
        "the older read was rejected: its community is owed, so read again"
    );
    assert_eq!(p.privacy_due, named(&[7]));
    // An own leave bumps the order: the read in flight is rejected too.
    let started = p.structure.start();
    p.list_written(CommunityId([9; 16]));
    assert!(p.on_structure_read(started, loaded_due(None)).await);
    assert_eq!(
        p.privacy_due, None,
        "a rejected full read owes every community"
    );
}

/// Reads 1 and 2 start (a channel is created between them); 2 fails and then 1, which began earlier, lands: the older
/// list does not show the channel, so the failure of 2 still stands and its retry still reads again. Only a read
/// started at or after the failed one ends the failure.
#[tokio::test]
async fn an_older_read_landing_does_not_clear_a_newer_reads_failure() {
    let (mut p, _rx, _state_rx, _core, _engine) = offline_publisher();
    let (older, newer) = (p.structure.start(), p.structure.start());
    let refused = StructureError {
        status: 429,
        code: "E_RATE_LIMITED".into(),
        message: "E_RATE_LIMITED".into(),
    };
    p.structure_failed(newer, false, &refused);
    assert!(p.structure_retry.failed && p.structure_retry.pending);
    assert!(!p.on_structure_read(older, loaded_due(named(&[]))).await);
    assert!(
        p.structure_retry.failed,
        "the older read does not show what the failed one would have: its retry is still owed"
    );
    assert_ne!(p.structure_retry.delay_ms, 0, "and its backoff stands");
    // A read started after the failed one lands: the failure ends.
    let third = p.structure.start();
    assert!(!p.on_structure_read(third, loaded_due(named(&[]))).await);
    assert!(!p.structure_retry.failed);
    assert_eq!(p.structure_retry.delay_ms, 0);
}

fn rate_limited() -> StructureError {
    StructureError {
        status: 429,
        code: "E_RATE_LIMITED".into(),
        message: "E_RATE_LIMITED".into(),
    }
}

/// Fails read `seq` with the set it was asked for, the way the update batch does, and answers the retry's wait.
fn fail_read(p: &mut Publisher, seq: u64, due: Option<HashSet<CommunityId>>) {
    let owed = p.privacy_unread(due);
    p.structure_failed(seq, owed, &rate_limited());
}

/// Read A (community 1) is superseded by read B (community 2), which lands; then A fails: its privacy is still read.
#[tokio::test]
async fn a_superseded_failure_still_retries_the_privacy_it_owed() {
    for a_due in [named(&[1]), None] {
        let (mut p, _rx, _state_rx, _core, _engine) = offline_publisher();
        p.privacy_due = named(&[]);
        let (a, b) = (p.structure.start(), p.structure.start());
        assert!(!p.on_structure_read(b, loaded_due(named(&[2]))).await);
        fail_read(&mut p, a, a_due.clone());
        assert_eq!(p.privacy_due, a_due, "the failed read's set is owed");
        assert!(p.structure_retry.pending, "a wait is pending");
        let generation = p.structure_retry.generation;
        assert!(p.retry_due(generation), "the retry reads the owed privacy");
    }
}

/// A fails first, then B (another community) lands and clears the failure: the pending retry still reads A's set.
#[tokio::test]
async fn a_newer_read_for_another_community_does_not_end_a_failures_privacy() {
    for a_due in [named(&[1]), None] {
        let (mut p, _rx, _state_rx, _core, _engine) = offline_publisher();
        p.privacy_due = named(&[]);
        let (a, b) = (p.structure.start(), p.structure.start());
        fail_read(&mut p, a, a_due.clone());
        assert!(!p.on_structure_read(b, loaded_due(named(&[2]))).await);
        assert!(!p.structure_retry.failed, "the failure itself is cleared");
        assert_eq!(p.privacy_due, a_due);
        let generation = p.structure_retry.generation;
        assert!(p.retry_due(generation), "the retry reads the owed privacy");
        // Once a read has taken the set, a later wait reads nothing.
        p.privacy_due = named(&[]);
        p.structure_retry.pending = true;
        assert!(!p.retry_due(generation));
    }
}

/// The read that failed lands on a later try (its own number, or a newer one): the failure ends.
#[tokio::test]
async fn a_read_landing_after_the_failed_one_clears_its_retry() {
    let (mut p, _rx, _state_rx, _core, _engine) = offline_publisher();
    let first = p.structure.start();
    let refused = StructureError {
        status: 429,
        code: "E_RATE_LIMITED".into(),
        message: "E_RATE_LIMITED".into(),
    };
    p.structure_failed(first, false, &refused);
    assert!(p.structure_retry.failed);
    let retried = p.structure.start();
    assert!(!p.on_structure_read(retried, loaded_due(named(&[]))).await);
    assert!(!p.structure_retry.failed);
}

/// A read that fails gives its set back too; a full one owes every community.
#[tokio::test]
async fn a_failed_read_owes_its_privacy_again() {
    let (mut p, _rx, _state_rx, _core, _engine) = offline_publisher();
    p.privacy_due = named(&[4]);
    assert!(p.privacy_unread(named(&[5])));
    assert_eq!(p.privacy_due, named(&[4, 5]), "its set joins what is owed");
    assert!(p.privacy_unread(None));
    assert_eq!(p.privacy_due, None, "a failed full read owes all");
    p.privacy_due = named(&[]);
    assert!(!p.privacy_unread(named(&[])), "nothing named, nothing owed");
}

fn offline_link(engine: Arc<Engine>, updates: mpsc::UnboundedSender<Update>) -> Arc<Link> {
    Arc::new(Link {
        engine,
        socket: SocketRequests::new(),
        auth: AuthToken::new("token"),
        server: url::Url::parse("http://127.0.0.1:9").unwrap(),
        options: GatewayOptions::default(),
        gateway: Mutex::new(None),
        updates,
        app_offline: AtomicBool::new(false),
        focus_asked: AtomicU64::new(0),
        pre_connect: None,
    })
}

fn has_gateway(link: &Link) -> bool {
    link.gateway.lock().unwrap().is_some()
}

/// The Link TOCTOU (screens plan Task 2): a renewal's restart checked `app_offline` before the app's disconnect landed;
/// its connect then runs after the disconnect. The app's choice wins: the connect reads `app_offline` under the
/// gateway's lock and connects nothing.
#[tokio::test]
async fn disconnect_during_connect_stays_offline() {
    let (tx, _rx) = mpsc::unbounded_channel();
    let (_core, _api, engine) = offline_parts(tx.clone());
    let link = offline_link(engine, tx);
    link.connect();
    assert!(has_gateway(&link));
    // The restart's `disconnect` ran (its check of app_offline passed a moment before); then the app's disconnect
    // (`Client::disconnect`: the flag first, then the gateway); then the restart's `connect`.
    link.disconnect();
    link.app_offline.store(true, Ordering::Release);
    link.disconnect();
    link.connect();
    assert!(!has_gateway(&link), "the app took the connection down");
    link.restart();
    assert!(!has_gateway(&link));
    // The app's own reconnect connects.
    link.app_offline.store(false, Ordering::Release);
    link.connect();
    assert!(has_gateway(&link));
    link.disconnect();
}

/// The connect's `Connecting` is queued before its gateway takes its first step, so the gateway's ready (sent through
/// the same channel) always lands after it. Queued after the gateway's start, a quick ready could land first and the
/// late `Connecting` left a connected client showing `Connecting` (the macOS CI's "timed out waiting for b online",
/// `readies: 1`).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_connects_connecting_is_queued_before_its_gateway_starts() {
    let (tx, rx) = mpsc::unbounded_channel();
    let (_core, _api, engine) = offline_parts(tx.clone());
    let rx = Arc::new(Mutex::new(rx));
    let (seen_tx, seen) = std::sync::mpsc::channel::<bool>();
    let seen_tx = Mutex::new(seen_tx);
    let queue = rx.clone();
    // The gateway's first step: whether the connect's `Connecting` is already queued.
    let check: crate::gateway::PreConnect = Arc::new(move || {
        let mut q = queue.lock().unwrap();
        let mut down = false;
        while let Ok(update) = q.try_recv() {
            down |= matches!(update, Update::Connection(ConnectionEvent::Down));
        }
        let _ = seen_tx.lock().unwrap().send(down);
        Box::pin(async { crate::gateway::PreConnectVerdict::Retry })
    });
    let link = Arc::new(Link {
        pre_connect: Some(check),
        ..Arc::into_inner(offline_link(engine, tx)).unwrap()
    });
    // Each round is a fresh connect racing its gateway's start on another worker.
    for round in 0..200 {
        link.connect();
        let down = seen.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(
            down,
            "round {round}: the gateway started before its connect's Connecting was queued"
        );
        link.disconnect();
        while rx.lock().unwrap().try_recv().is_ok() {}
    }
}

/// A refusal starts a renewal; before it ends, a gateway reaches ready (the app reconnected on a session the HTTP
/// layer had already renewed). The renewal's verdict must not tear that working gateway down and connect again.
#[test]
fn renewed_token_after_ready_does_not_restart() {
    let mut gate = RenewGate::default();
    assert!(matches!(gate.refused(), OnRefused::Renew(_)));
    gate.ready();
    assert_eq!(gate.done(Renewal::Renewed, false), AfterRenewal::Stay);
    // The next refusal is a new one, and its renewal restarts as usual.
    assert!(matches!(gate.refused(), OnRefused::Renew(_)));
    assert_eq!(gate.done(Renewal::Renewed, false), AfterRenewal::Restart);
    // A ready before a renewal starts is no reason to skip its restart.
    let mut gate = RenewGate::default();
    gate.ready();
    assert!(matches!(gate.refused(), OnRefused::Renew(_)));
    assert_eq!(gate.done(Renewal::Renewed, false), AfterRenewal::Restart);
    // A device the instance refused is signed out whatever came meanwhile.
    let mut gate = RenewGate::default();
    gate.refused();
    gate.ready();
    assert_eq!(gate.done(Renewal::SignedOut, false), AfterRenewal::SignOut);
}

/// A publisher of a `Ready` account on the offline parts, its update queue and its published state.
#[allow(clippy::type_complexity)]
fn offline_publisher() -> (
    Publisher,
    mpsc::UnboundedReceiver<Update>,
    watch::Receiver<Arc<AppState>>,
    CoreHandle,
    Arc<Engine>,
) {
    offline_publisher_on(Arc::new(Mutex::new(
        rusqlite::Connection::open_in_memory().unwrap(),
    )))
}

/// [`offline_publisher`] on the store `conn` (a test that writes the store under the core keeps it).
#[allow(clippy::type_complexity)]
fn offline_publisher_on(
    conn: Arc<Mutex<rusqlite::Connection>>,
) -> (
    Publisher,
    mpsc::UnboundedReceiver<Update>,
    watch::Receiver<Arc<AppState>>,
    CoreHandle,
    Arc<Engine>,
) {
    publisher_at(crate::http::UNREACHABLE, conn)
}

/// [`offline_publisher_on`] whose HTTP requests go to `base` ([`http_host`]).
#[allow(clippy::type_complexity)]
fn publisher_at(
    base: &str,
    conn: Arc<Mutex<rusqlite::Connection>>,
) -> (
    Publisher,
    mpsc::UnboundedReceiver<Update>,
    watch::Receiver<Arc<AppState>>,
    CoreHandle,
    Arc<Engine>,
) {
    let (tx, rx) = mpsc::unbounded_channel();
    let (core, api, engine) = parts_at(base, conn, tx.clone());
    let link = offline_link(engine.clone(), tx.clone());
    let (state_tx, state_rx) = watch::channel(Arc::new(AppState::default()));
    let initial = AppState {
        account: crate::state::AccountState {
            phase: AccountPhase::Ready,
            ..Default::default()
        },
        ..AppState::default()
    };
    let upkeep = Upkeep::new(
        core.clone(),
        api.clone(),
        tokio::runtime::Handle::current(),
        [1; 16],
        [2; 16],
    );
    let publisher = Publisher {
        state: initial,
        tx: state_tx,
        core: core.clone(),
        engine: engine.clone(),
        api,
        link,
        updates: tx,
        own_user: [1; 16],
        own_device: [2; 16],
        focus: None,
        focus_taken: 0,
        held: None,
        settling: None,
        pages: HashMap::new(),
        not_member: HashSet::new(),
        first_list_resyncs: HashMap::new(),
        late_rejoined: HashSet::new(),
        privacy_due: None,
        resyncing: HashSet::new(),
        listed: None,
        self_removed: Arc::default(),
        removal_seq: 0,
        renew: RenewGate::default(),
        upkeep,
        inner: Arc::default(),
        removals_due: false,
        structure: ReadOrder::default(),
        structure_retry: StructureRetry::default(),
        removals: Arc::new(Mutex::new(RemovalGate::with_owed(engine.removals_owed()))),
        taps: Taps::default(),
    };
    (publisher, rx, state_rx, core, engine)
}

/// The security fix of the ready's backup pass: a refreshed own device list that leaves this device out signs it out
/// (controller.ts `if (!own.listed) return this.enterRevoked()`), and the connection goes down.
#[tokio::test]
async fn an_unlisted_device_is_signed_out() {
    let (publisher, rx, mut state_rx, _core, _engine) = offline_publisher();
    let updates = publisher.updates.clone();
    let link = publisher.link.clone();
    link.connect();
    tokio::spawn(publisher.run(rx));
    updates.send(Update::Unlisted).unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if state_rx.borrow_and_update().account.phase == AccountPhase::Revoked {
                return;
            }
            state_rx.changed().await.unwrap();
        }
    })
    .await
    .expect("the account is reported Revoked");
    assert!(!has_gateway(&link), "the gateway is down");
}

/// Final review I1 (controller.ts `failInstanceSignerPin`): a session established again over HTTP whose instance fails
/// the signer pin stops the gateway and fails the account closed, as the gateway's own pre-connect refusal does. Through
/// the Api's refusal and the hook `client_api` (what `Client::start` builds) wires to it.
#[tokio::test]
async fn an_http_pin_refusal_stops_the_gateway_and_fails_the_account() {
    let (publisher, rx, mut state_rx, _core, _engine) = offline_publisher();
    let (api, link) = (publisher.api.clone(), publisher.link.clone());
    link.connect();
    assert!(has_gateway(&link));
    tokio::spawn(publisher.run(rx));
    let refused = api.refuse_pin("E_CORE_STATE");
    assert_eq!(refused.code, "E_CORE_STATE");
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if state_rx.borrow_and_update().account.phase == AccountPhase::Failed {
                return;
            }
            state_rx.changed().await.unwrap();
        }
    })
    .await
    .expect("the account is reported Failed");
    assert_eq!(
        state_rx.borrow().connection.status,
        ConnectionStatus::Offline
    );
    assert!(!has_gateway(&link), "the gateway is down");
}

/// What only this session could use goes with it, whichever way it ended.
#[tokio::test]
async fn an_ended_session_takes_the_bot_secrets_with_it() {
    use crate::features::bot::sealed::{Sealed, tests::Fake};
    use crate::state::bot::Conversation;
    for ended in [Renewal::SignedOut, Renewal::Restored, Renewal::OtherHost] {
        let what = format!("{ended:?}");
        let (publisher, rx, state_rx, _core, _engine) = offline_publisher();
        let updates = publisher.updates.clone();
        let (inner, _dir) = inner_of(&publisher, state_rx);
        let sealed = Sealed::new(Arc::new(Fake::default()));
        crate::features::bot::seal_with(&inner, sealed.clone());
        let here = Conversation {
            channel: ChannelId([1; 16]),
            thread: None,
        };
        let memory = sealed.memory();
        let uncertain = |m: &mut crate::features::bot::memory::CommandMemory| {
            m.uncertain(here, "/warn user:x reason:y", [1; 16], "warn");
        };
        uncertain(&mut memory.lock().unwrap());
        tokio::spawn(publisher.run(rx));
        updates.send(Update::Renewed(ended)).unwrap();
        applied(&updates).await;
        let left = memory.lock().unwrap().take_reopen(here);
        assert_eq!(left, None, "{what}");
    }
}

/// One request a test's own host got ([`http_host`]).
pub(crate) struct Asked {
    pub(crate) method: String,
    pub(crate) path: String,
    /// Whether it carried a session token.
    pub(crate) bearer: bool,
    pub(crate) body: Vec<u8>,
}

/// [`http_host`]'s status for a request it never answers, keeping the connection.
pub(crate) const SILENT: u16 = 0;
/// [`http_host`]'s status for a 200 whose body ends one byte before its length.
pub(crate) const CUT: u16 = 1;

/// A host of the test's own on the loopback: `answer` gives each request its status and body. Answers its address. Its
/// generation is 1, as [`bare_ready`]'s.
pub(crate) async fn http_host(
    answer: impl Fn(&Asked) -> (u16, Vec<u8>) + Send + Sync + 'static,
) -> url::Url {
    http_host_of(1, answer).await
}

/// [`http_host`] of this generation. As the real one, it names it in every answer that is not a refusal.
async fn http_host_of(
    generation: u64,
    answer: impl Fn(&Asked) -> (u16, Vec<u8>) + Send + Sync + 'static,
) -> url::Url {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    /// The request in `got`, once all of it is there.
    fn whole(got: &[u8]) -> Option<Asked> {
        let end = got.windows(4).position(|w| w == b"\r\n\r\n")?;
        let head = String::from_utf8_lossy(&got[..end]).into_owned();
        let header = |name: &str| {
            head.lines().skip(1).find_map(|l| {
                let (k, v) = l.split_once(':')?;
                k.eq_ignore_ascii_case(name).then(|| v.trim().to_owned())
            })
        };
        let len = header("content-length").map_or(0, |v| v.parse().unwrap());
        let body = got.get(end + 4..end + 4 + len)?.to_vec();
        let mut line = head.lines().next()?.split(' ');
        Some(Asked {
            method: line.next()?.to_owned(),
            path: line.next()?.to_owned(),
            bearer: header("authorization").is_some(),
            body,
        })
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let answer = Arc::new(answer);
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let answer = answer.clone();
            tokio::spawn(async move {
                let (mut got, mut buf) = (Vec::new(), vec![0; 65536]);
                let asked = loop {
                    match stream.read(&mut buf).await {
                        Ok(n) if n > 0 => got.extend_from_slice(&buf[..n]),
                        _ => return,
                    }
                    if let Some(asked) = whole(&got) {
                        break asked;
                    }
                };
                let (status, body) = answer(&asked);
                let (status, length) = match status {
                    SILENT => std::future::pending().await,
                    CUT => (200, body.len() + 1),
                    _ => (status, body.len()),
                };
                let named = match status {
                    ..400 => format!("x-dilla-generation: {generation}\r\n"),
                    _ => String::new(),
                };
                let head = format!(
                    "HTTP/1.1 {status} X\r\nconnection: close\r\n{named}content-length: {length}\r\n\r\n",
                );
                let _ = stream.write_all(head.as_bytes()).await;
                let _ = stream.write_all(&body).await;
            });
        }
    });
    url::Url::parse(&base).unwrap()
}

/// The instance's own refusal with `code`.
pub(crate) fn refusal(code: &str) -> Vec<u8> {
    crate::sync::requests::script::refusal(code, None)
}

/// What `POST /v1/devices/{id}/sessions/challenge` answers.
pub(crate) fn challenge_answer() -> Vec<u8> {
    let mut e = dilla_core::cbor::Encoder::new();
    e.array(2).bytes(&[7; 32]).uint(1 << 40);
    e.into_vec()
}

/// What `POST /v1/devices/{id}/sessions` answers for the seeded store's device: an enrolled session.
pub(crate) fn session_answer() -> Vec<u8> {
    let mut e = dilla_core::cbor::Encoder::new();
    e.array(7).text("renewed").uint(0);
    e.bytes(&[2; 16]).bytes(&[9; 16]);
    e.uint(1 << 40).uint(1 << 40).uint(1);
    e.into_vec()
}

/// What `GET /v1/auth/factors` answers for an account that owes none.
pub(crate) fn no_factor_owed() -> Vec<u8> {
    let mut e = dilla_core::cbor::Encoder::new();
    e.array(5).uint(0).uint(0).uint(0).uint(0).uint(0);
    e.into_vec()
}

/// `GET /v1/instance`'s document, as far as the client reads it here.
pub(crate) fn instance_document(id: [u8; 16], signer: [u8; 32]) -> Vec<u8> {
    instance_document_of(id, signer, 1)
}

fn instance_document_of(id: [u8; 16], signer: [u8; 32], generation: u64) -> Vec<u8> {
    let mut e = dilla_core::cbor::Encoder::new();
    e.array(11).null().null().null().bytes(&id);
    e.uint(generation).null().null().null();
    e.uint(1).null().bytes(&signer);
    e.into_vec()
}

/// The first published state that `is` holds for.
async fn until(
    state: &mut watch::Receiver<Arc<AppState>>,
    what: &str,
    is: impl Fn(&AppState) -> bool,
) -> Arc<AppState> {
    tokio::time::timeout(Duration::from_secs(20), state.wait_for(|s| is(s)))
        .await
        .unwrap_or_else(|_| panic!("timed out: {what}"))
        .unwrap()
        .clone()
}

/// Everything sent to the publisher before this is applied and published.
async fn applied(updates: &mpsc::UnboundedSender<Update>) {
    let (tx, done) = oneshot::channel();
    let nothing = Box::new(|_: &mut AppState| {});
    updates.send(Update::ApplyPublished(nothing, tx)).unwrap();
    done.await.unwrap().unwrap();
}

fn refused_session() -> Update {
    Update::Connection(ConnectionEvent::Refused(Refusal::Revoked, 4004))
}

/// The whole way of a removal: the gateway is refused, the instance refuses the device's key too, and refuses it again
/// [`REVOKE_CONFIRM`] later. Until then the app says that it connects; from then on it holds no session, and nothing that
/// still comes in connects it again.
#[tokio::test]
async fn a_removed_device_is_signed_out_by_the_second_refusal() {
    for code in ["E_UNAUTHENTICATED", "E_ACCOUNT_DELETED"] {
        let attempts = Arc::new(Mutex::new(Vec::new()));
        let seen = attempts.clone();
        let base = http_host(move |r| {
            if r.path.ends_with("/challenge") {
                return (201, challenge_answer());
            }
            if r.path.ends_with("/sessions") {
                seen.lock().unwrap().push(tokio::time::Instant::now());
            }
            (401, refusal(code))
        })
        .await;
        let (store, _) = seeded_community_store();
        let (publisher, rx, mut state_rx, core, _engine) = publisher_at(base.as_str(), store);
        with_core(&core, |c| c.session_store("stored", 1 << 40, 1 << 40))
            .await
            .unwrap();
        let (updates, link) = (publisher.updates.clone(), publisher.link.clone());
        link.connect();
        tokio::spawn(publisher.run(rx));
        updates.send(refused_session()).unwrap();
        applied(&updates).await;
        let asking = state_rx.borrow_and_update().clone();
        assert_eq!(asking.account.phase, AccountPhase::Ready, "{code}");
        assert_eq!(asking.connection.status, ConnectionStatus::Connecting);

        let out = until(&mut state_rx, "signed out", |s| {
            s.account.phase != AccountPhase::Ready
        })
        .await;
        assert_eq!(out.account.phase, AccountPhase::Revoked, "{code}");
        assert_eq!(out.account.failure, None);
        {
            // An establishment asks twice by itself (a nonce may be lost): the confirmation is a second one.
            let at = attempts.lock().unwrap();
            assert_eq!(at.len(), 4, "{code}");
            assert!(at[2] - at[1] >= REVOKE_CONFIRM, "{code}");
        }
        assert!(!has_gateway(&link), "the gateway is down");
        let session = with_core(&core, |c| c.session().unwrap()).await;
        assert_eq!(session, b"\xf6", "no session is stored");

        // What was still on its way: the end of a renewal that got a session, and a refusal.
        updates.send(Update::Renewed(Renewal::Renewed)).unwrap();
        updates.send(refused_session()).unwrap();
        applied(&updates).await;
        assert!(!has_gateway(&link), "nothing connects a removed device");
        let after = state_rx.borrow().clone();
        assert_eq!(after.account.phase, AccountPhase::Revoked);
        assert_eq!(after.connection.status, ConnectionStatus::Offline);
    }
}

/// An account that owes a factor has no gateway to be refused: the device learns that it was removed from the next thing
/// it asks (the factor screen's own requests). Elsewhere the gateway says it, and a refused request alone does not.
#[tokio::test]
async fn a_removal_is_noticed_while_a_factor_is_owed() {
    for (owed, removed) in [(true, true), (true, false), (false, true)] {
        let refused = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let sessions = refused.clone();
        let base = http_host(move |r| match r.path.as_str() {
            p if p.ends_with("/challenge") => (201, challenge_answer()),
            // Not removed: two quick refusals, as from a host that has just started.
            p if p.ends_with("/sessions")
                && (removed || sessions.fetch_add(1, Ordering::SeqCst) < 2) =>
            {
                (401, refusal("E_UNAUTHENTICATED"))
            }
            p if p.ends_with("/sessions") => (201, session_answer()),
            "/v1/instance" => (200, instance_document([1; 16], seed_signer())),
            _ if !removed && sessions.load(Ordering::SeqCst) > 2 => {
                let mut e = dilla_core::cbor::Encoder::new();
                e.array(5).uint(1).uint(0).uint(0).uint(0).uint(0);
                (200, e.into_vec())
            }
            _ => (401, refusal("E_UNAUTHENTICATED")),
        })
        .await;
        let (store, _) = seeded_community_store();
        let (mut publisher, rx, mut state_rx, _core, _engine) = publisher_at(base.as_str(), store);
        if owed {
            publisher.state.account.phase = AccountPhase::FactorSetup;
        } else {
            publisher.state.connection.status = ConnectionStatus::Online;
        }
        let (updates, api) = (publisher.updates.clone(), publisher.api.clone());
        tokio::spawn(publisher.run(rx));
        let answer = factors_owed(&api).await;
        assert!(answer.is_err(), "{answer:?}");
        applied(&updates).await;
        if owed && removed {
            until(&mut state_rx, "removed", |s| {
                s.account.phase == AccountPhase::Revoked
            })
            .await;
            continue;
        }
        if owed {
            // It was asked again, took this device, and still wants the factor.
            until(&mut state_rx, "asked again", |s| {
                refused.load(Ordering::SeqCst) > 2
                    && s.connection.status == ConnectionStatus::Offline
            })
            .await;
            applied(&updates).await;
        }
        let state = state_rx.borrow().clone();
        let stays = if owed {
            (AccountPhase::FactorSetup, ConnectionStatus::Offline)
        } else {
            (AccountPhase::Ready, ConnectionStatus::Online)
        };
        assert_eq!((state.account.phase, state.connection.status), stays);
    }
}

/// What a start asks the instance ([`start_session`]), by route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Session,
    Instance,
    List,
    Factors,
}

/// How [`start_session`] ended against a host that serves the seeded account, except that `refuse` says for a step and
/// the number of times it was asked before what the host answers instead. With `stored` the device still holds a session
/// that has not run out. Also the time of each session request.
async fn started_against(
    stored: bool,
    refuse: impl Fn(Step, usize) -> Option<(u16, Vec<u8>)> + Send + Sync + 'static,
) -> (Result<bool, ClientError>, Vec<tokio::time::Instant>) {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = asked.clone();
    let base = http_host(move |r| {
        let step = match r.path.as_str() {
            p if p.ends_with("/challenge") => return (201, challenge_answer()),
            p if p.ends_with("/sessions") => Step::Session,
            p if p.ends_with("/device-list") => Step::List,
            "/v1/instance" => Step::Instance,
            "/v1/auth/factors" => Step::Factors,
            _ => return (404, refusal("E_NOT_FOUND")),
        };
        let mut asked = seen.lock().unwrap();
        let before = asked.iter().filter(|(s, _)| *s == step).count();
        asked.push((step, tokio::time::Instant::now()));
        if let Some(answer) = refuse(step, before) {
            return answer;
        }
        match step {
            Step::Session => (201, session_answer()),
            Step::Instance => (200, instance_document([1; 16], seed_signer())),
            Step::List => (204, Vec::new()),
            Step::Factors => (200, no_factor_owed()),
        }
    })
    .await;
    let (store, _) = seeded_community_store();
    let (tx, _rx) = mpsc::unbounded_channel();
    let (core, api, _engine) = parts_at(base.as_str(), store, tx);
    if stored {
        with_core(&core, |c| c.session_store("stored", 1 << 40, 1 << 40))
            .await
            .unwrap();
    }
    let ended = start_session(&api, &core, &[2; 16], &[9; 16]).await;
    let mut asked = asked.lock().unwrap().clone();
    asked.retain(|(step, _)| *step == Step::Session);
    let sessions = asked.into_iter().map(|(_, at)| at).collect();
    (ended.map(|(_, owed)| owed), sessions)
}

/// A page of something in front of the instance.
fn login_page() -> (u16, Vec<u8>) {
    (401, b"<html>Sign in to the network</html>".to_vec())
}

/// A start holds the instance to the same rule as a running client: a removal is the instance's own refusal, given again
/// [`REVOKE_CONFIRM`] later. A device removed while it still held a session is told the same way.
#[tokio::test]
async fn a_removed_device_is_told_at_the_start_by_the_second_refusal() {
    for stored in [false, true] {
        for code in ["E_UNAUTHENTICATED", "E_ACCOUNT_DELETED"] {
            let (ended, at) = started_against(stored, move |step, _| {
                // With the device removed its session is refused at every route.
                (stored || step == Step::Session).then(|| (401, refusal(code)))
            })
            .await;
            assert!(matches!(ended, Err(ClientError::Revoked)), "{ended:?}");
            // The last two establishments ask twice each.
            let n = at.len();
            assert!(n >= 4, "{code}, stored {stored}: asked {n} times");
            assert!(at[n - 2] - at[n - 3] >= REVOKE_CONFIRM, "{code}, {stored}");
            assert!(at[n - 1] - at[0] < REVOKE_CONFIRM * 2, "{code}, {stored}");
        }
    }
}

/// Two quick refusals are one establishment: a host that has just started can give them. The start goes on when the
/// host then takes the device.
#[tokio::test]
async fn two_quick_refusals_do_not_end_a_start() {
    let (ended, at) = started_against(false, |step, n| {
        (step == Step::Session && n < 2).then(|| (401, refusal("E_UNAUTHENTICATED")))
    })
    .await;
    assert!(matches!(ended, Ok(false)), "{ended:?}");
    assert!(at[2] - at[1] >= REVOKE_CONFIRM);
}

/// A 401 that is not the instance's word about this device, at any step of a start, is tried again; one that stays is a
/// fault with its code, never a removal. So is the instance's own code at a step after it issued a session: only its
/// answer to the device's key counts.
#[tokio::test]
async fn a_start_takes_no_other_401_for_a_removal() {
    let page = || (login_page(), "E_HTTP");
    let own = || ((401, refusal("E_UNAUTHENTICATED")), "E_UNAUTHENTICATED");
    let cases = [
        (Step::Session, page()),
        (Step::Instance, page()),
        (Step::Instance, own()),
        (Step::List, page()),
        (Step::List, own()),
        (Step::Factors, page()),
        (Step::Factors, own()),
    ];
    for (at, (answer, code)) in cases {
        let always = answer.clone();
        let (ended, _) =
            started_against(false, move |step, _| (step == at).then(|| always.clone())).await;
        assert!(
            matches!(&ended, Err(ClientError::Sync(c)) if c == code),
            "{at:?} {code} for good: {ended:?}"
        );
        // One request is asked twice by itself, but a session only once: this lasts longer than that.
        let lasts = if at == Step::Session { 1 } else { 2 };
        let (ended, _) = started_against(false, move |step, n| {
            (step == at && n < lasts).then(|| answer.clone())
        })
        .await;
        assert!(
            matches!(ended, Ok(false)),
            "{at:?} {code} for a moment: {ended:?}"
        );
    }
}

/// The host's store failed for a moment while the device signed in: that is a 500 now, and a start asks again as it did
/// when it was a 401.
#[tokio::test]
async fn a_start_asks_again_after_a_fault_of_the_host() {
    let (ended, _) = started_against(false, |step, n| {
        (step == Step::Session && n < 1).then(|| (500, refusal("E_INTERNAL")))
    })
    .await;
    assert!(matches!(ended, Ok(false)), "{ended:?}");
}

/// A session the instance issues and then refuses is renewed again, and the second renewal waits before it asks.
#[tokio::test]
async fn a_renewal_after_a_refused_one_waits_before_it_asks() {
    let challenges = Arc::new(Mutex::new(Vec::new()));
    let seen = challenges.clone();
    let base = http_host(move |r| {
        if r.path.ends_with("/challenge") {
            seen.lock().unwrap().push(tokio::time::Instant::now());
            return (201, challenge_answer());
        }
        match r.path.as_str() {
            "/v1/instance" => (200, instance_document([1; 16], seed_signer())),
            "/v1/auth/factors" => (200, no_factor_owed()),
            _ => (201, session_answer()),
        }
    })
    .await;
    let (store, _) = seeded_community_store();
    let (publisher, rx, mut state_rx, _core, _engine) = publisher_at(base.as_str(), store);
    let (updates, link) = (publisher.updates.clone(), publisher.link.clone());
    tokio::spawn(publisher.run(rx));
    let mut refused_at = Vec::new();
    for _ in 0..2 {
        refused_at.push(tokio::time::Instant::now());
        updates.send(refused_session()).unwrap();
        // The renewal is over once it started a gateway.
        tokio::time::timeout(Duration::from_secs(20), async {
            while !has_gateway(&link) {
                applied(&updates).await;
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the renewal connects again");
        link.disconnect();
    }
    let at = challenges.lock().unwrap().clone();
    assert_eq!(at.len(), 2, "one establishment each");
    assert!(at[1] - refused_at[1] >= renewal_backoff(1));
    let state = until(&mut state_rx, "a state", |_| true).await;
    assert_eq!(state.account.phase, AccountPhase::Ready, "never signed out");
}

/// A session a running client got again is held to the pin before anything goes out over it: while the instance cannot be
/// read, no gateway is started and the renewal asks again; an instance that is another one ends it for good.
#[tokio::test]
async fn a_renewed_session_is_held_to_the_pin() {
    for (then, holds) in [
        (instance_document([1; 16], seed_signer()), true),
        (instance_document([5; 16], seed_signer()), false),
    ] {
        let instance = Arc::new(Mutex::new((503, Vec::new())));
        let asked = Arc::new(Mutex::new(Vec::new()));
        let (served, seen) = (instance.clone(), asked.clone());
        let base = http_host(move |r| {
            seen.lock().unwrap().push(r.path.clone());
            match r.path.as_str() {
                "/v1/instance" => served.lock().unwrap().clone(),
                "/v1/auth/factors" => (200, no_factor_owed()),
                p if p.ends_with("/challenge") => (201, challenge_answer()),
                _ => (201, session_answer()),
            }
        })
        .await;
        let sessions = || {
            let asked = asked.lock().unwrap();
            asked.iter().filter(|p| p.ends_with("/sessions")).count()
        };
        let (store, _) = seeded_community_store();
        let (publisher, rx, mut state_rx, _core, _engine) = publisher_at(base.as_str(), store);
        let (updates, link) = (publisher.updates.clone(), publisher.link.clone());
        tokio::spawn(publisher.run(rx));
        updates.send(refused_session()).unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        while sessions() < 2 {
            assert!(tokio::time::Instant::now() < deadline, "it asks again");
            applied(&updates).await;
            assert!(!has_gateway(&link), "the instance was not checked");
            tokio::task::yield_now().await;
        }
        assert!(
            !asked.lock().unwrap().iter().any(|p| p.contains("factors")),
            "nothing goes out over an unchecked session"
        );
        *instance.lock().unwrap() = (200, then);
        if holds {
            while !has_gateway(&link) {
                assert!(tokio::time::Instant::now() < deadline, "it connects");
                applied(&updates).await;
                tokio::task::yield_now().await;
            }
            link.disconnect();
        } else {
            let state = until(&mut state_rx, "the other host", |s| {
                s.account.phase == AccountPhase::Failed
            })
            .await;
            assert_eq!(state.account.failure, Some(AccountFailure::OtherHost));
            assert!(!has_gateway(&link));
        }
    }
}

/// Before a confirmed refusal counts as a removal the host is held to the pin and to the generation this device was last
/// connected to: another host's refusal, and that of one restored from a backup older than the device, have causes of
/// their own. The same at a start and in a running client. A host that shows its document to its members only names its
/// generation in its other answers.
#[tokio::test]
async fn a_restored_server_is_not_a_removal() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Cause {
        Removed,
        Restored,
        OtherHost,
    }
    let mut changed = seed_signer();
    changed[0] ^= 1;
    let served = |id, signer, generation| {
        let document = instance_document_of([id; 16], signer, generation);
        (generation, (200, document))
    };
    let private = |generation| (generation, (401, refusal("E_UNAUTHENTICATED")));
    // The generation this device was last connected to, the host's own with its document, and what the refusal means.
    let cases = [
        (Some(3), served(1, seed_signer(), 3), Cause::Removed),
        (Some(3), served(1, seed_signer(), 4), Cause::Restored),
        (Some(3), private(3), Cause::Removed),
        (Some(3), private(4), Cause::Restored),
        // Never connected: there is nothing to compare with.
        (None, served(1, seed_signer(), 4), Cause::Removed),
        (Some(3), served(5, seed_signer(), 3), Cause::OtherHost),
        (Some(3), served(1, changed, 4), Cause::OtherHost),
    ];
    // Side by side: each waits out the confirmation.
    let mut waiting = tokio::task::JoinSet::new();
    for (n, (last, (generation, document), cause)) in cases.into_iter().enumerate() {
        for running in [false, true] {
            let document = document.clone();
            waiting.spawn(async move {
                let what = format!("case {n}, running {running}");
                let base = http_host_of(generation, move |r| match r.path.as_str() {
                    "/v1/instance" => document.clone(),
                    p if p.ends_with("/challenge") => (201, challenge_answer()),
                    _ => (401, refusal("E_UNAUTHENTICATED")),
                })
                .await;
                let (store, _) = seeded_community_store();
                if !running {
                    let (tx, _rx) = mpsc::unbounded_channel();
                    let (core, api, _engine) = parts_at(base.as_str(), store, tx);
                    if let Some(last) = last {
                        with_core(&core, move |c| c.instance_generation_put(last))
                            .await
                            .unwrap();
                    }
                    let ended = start_session(&api, &core, &[2; 16], &[9; 16]).await;
                    let as_said = match &ended {
                        Err(ClientError::Revoked) => cause == Cause::Removed,
                        Err(ClientError::ServerRestored) => cause == Cause::Restored,
                        Err(ClientError::Sync(code)) => {
                            cause == Cause::OtherHost && code == "E_CORE_STATE"
                        }
                        _ => false,
                    };
                    assert!(as_said, "{what}: {cause:?}, not {ended:?}");
                    return;
                }
                let (publisher, rx, mut state_rx, core, _engine) =
                    publisher_at(base.as_str(), store);
                let (updates, link) = (publisher.updates.clone(), publisher.link.clone());
                link.connect();
                tokio::spawn(publisher.run(rx));
                if let Some(generation) = last {
                    // The ready keeps it in the store, for the next start as well.
                    let info = crate::gateway::ReadyInfo {
                        generation,
                        ..bare_ready()
                    };
                    let ready = ConnectionEvent::Ready(Box::new(info));
                    updates.send(Update::Connection(ready)).unwrap();
                    let kept = || with_core(&core, |c| c.instance_generation().unwrap());
                    tokio::time::timeout(Duration::from_secs(20), async {
                        while kept().await != last {
                            tokio::task::yield_now().await;
                        }
                    })
                    .await
                    .expect("the generation is kept");
                }
                updates.send(refused_session()).unwrap();
                let out = until(&mut state_rx, &what, |s| {
                    matches!(
                        s.account.phase,
                        AccountPhase::Revoked | AccountPhase::Failed
                    )
                })
                .await;
                let expected = match cause {
                    Cause::Removed => (AccountPhase::Revoked, None),
                    Cause::Restored => (AccountPhase::Failed, Some(AccountFailure::ServerRestored)),
                    Cause::OtherHost => (AccountPhase::Failed, Some(AccountFailure::OtherHost)),
                };
                assert_eq!((out.account.phase, out.account.failure), expected, "{what}");
                assert_eq!(out.connection.status, ConnectionStatus::Offline, "{what}");
                // Each of them is final, and leaves no session behind.
                updates.send(refused_session()).unwrap();
                applied(&updates).await;
                assert!(!has_gateway(&link), "{what}: the gateway is down");
                let session = with_core(&core, |c| c.session().unwrap()).await;
                assert_eq!(session, b"\xf6", "{what}: no session is stored");
            });
        }
    }
    while let Some(ended) = waiting.join_next().await {
        ended.unwrap();
    }
}

/// A host whose document cannot be read is no known host: its refusal is asked about again, for as long as a running
/// client asks and for as long as a start does, and is never called a removal.
#[tokio::test(start_paused = true)]
async fn a_refusal_of_an_unread_host_is_no_removal() {
    let revoked = || Err(SessionError::Revoked);
    let unread = || answered(503, "E_UNAVAILABLE");
    for (found, outcome) in [
        (Ok(()), Renewal::SignedOut),
        (Err(SessionError::Restored), Renewal::Restored),
        (Err(SessionError::OtherHost), Renewal::OtherHost),
    ] {
        let refusals = vec![revoked(), revoked(), revoked()];
        assert_eq!(
            renew_with(refusals, vec![unread(), found]).await,
            (outcome, vec![3, 1])
        );
    }
    let started = settle_session(|| async { revoked() }, || async { unread() }, start_retry);
    let ended = tokio::time::timeout(Duration::from_secs(60), started).await;
    let ended = ended.expect("a start ends");
    assert!(
        matches!(&ended, Err(SessionError::Api(e)) if e.is(503, "E_UNAVAILABLE")),
        "{ended:?}"
    );
}

/// The store lost its identity: that is this device's own failure, not the instance's word that it was removed. The
/// instance is not even asked.
#[tokio::test]
async fn a_store_without_an_identity_is_a_failure_and_no_removal() {
    let (publisher, rx, mut state_rx, _core, _engine) = offline_publisher();
    let (updates, link) = (publisher.updates.clone(), publisher.link.clone());
    link.connect();
    tokio::spawn(publisher.run(rx));
    updates.send(refused_session()).unwrap();
    let state = until(&mut state_rx, "a verdict", |s| {
        s.account.phase != AccountPhase::Ready && s.account.phase != AccountPhase::Loading
    })
    .await;
    assert_eq!(state.account.phase, AccountPhase::Failed);
    assert_eq!(state.account.failure, Some(AccountFailure::Broken));
    assert!(!has_gateway(&link));
}

/// The session that a first password starts on is held to the known host like any other: a host with a changed key gets no
/// socket. The known one gets a socket, and one that never says ready is an answer that did not come.
#[tokio::test]
async fn a_fresh_session_is_held_to_the_known_host() {
    let mut key = [0x66; 32];
    key[0] = 0x58;
    key[31] = 0xe6;
    for (signer, known) in [(key, false), (seed_signer(), true)] {
        let sockets = Arc::new(tokio::sync::Semaphore::new(0));
        let opened = sockets.clone();
        let base = http_host(move |r| match r.path.as_str() {
            "/gateway" => {
                opened.add_permits(1);
                (503, Vec::new())
            }
            "/v1/instance" => (200, instance_document([1; 16], signer)),
            p if p.ends_with("/challenge") => (201, challenge_answer()),
            p if p.ends_with("/sessions") => (201, session_answer()),
            _ => (404, refusal("E_NOT_FOUND")),
        })
        .await;
        let (store, _) = seeded_community_store();
        let (mut publisher, rx, state_rx, core, engine) = publisher_at(base.as_str(), store);
        let link = Arc::new(Link {
            server: base,
            pre_connect: Some(pin_check(publisher.api.clone(), core)),
            ..Arc::into_inner(offline_link(engine, publisher.updates.clone())).unwrap()
        });
        publisher.link = link.clone();
        let (inner, _dir) = inner_of(&publisher, state_rx);
        tokio::spawn(publisher.run(rx));
        let fresh = crate::features::factors::Factors::of(inner).fresh_session();
        if known {
            let _ = sockets.acquire().await.unwrap();
            tokio::time::pause();
            tokio::time::advance(crate::features::factors::FRESH_SESSION_WAIT).await;
            tokio::time::resume();
        }
        let refused = fresh.await.unwrap_err();
        let code = if known { "E_NETWORK" } else { "E_CORE_STATE" };
        assert!(refused.is(0, code), "{refused:?}");
        assert_eq!(has_gateway(&link), known);
        if !known {
            assert_eq!(sockets.available_permits(), 0, "nothing connects");
        }
    }
}

/// A document that does not decode (a hotel's login page) is no other instance: it is asked for again, and until it is
/// the pinned one no socket is opened and no session is held. A changed key or another instance's id refuses for good.
#[tokio::test]
async fn an_undecodable_instance_document_is_retried() {
    let pinned = instance_document([1; 16], seed_signer());
    let mut key = [0x66; 32];
    key[0] = 0x58;
    key[31] = 0xe6;
    let changed = instance_document([1; 16], key);
    let other = instance_document([5; 16], seed_signer());
    // A host shows its document to anyone, or to its members only.
    let cases = [(pinned, true), (changed, false), (other, false)]
        .into_iter()
        .flat_map(|(then, opens)| [(then.clone(), opens, false), (then, opens, true)]);
    for (n, (then, opens, public)) in cases.enumerate() {
        let document = Arc::new(Mutex::new(b"<html>Welcome to the hotel</html>".to_vec()));
        // The instance reads (with a session or not) and the sockets asked for.
        let reads = Arc::new(Mutex::new(Vec::new()));
        let sockets = Arc::new(AtomicU32::new(0));
        let (served, read, opened) = (document.clone(), reads.clone(), sockets.clone());
        let asked = Arc::new(AtomicU32::new(0));
        let any = asked.clone();
        let base = http_host(move |r| {
            any.fetch_add(1, Ordering::SeqCst);
            match r.path.as_str() {
                // Before the instance is known there is no socket at all, and one without a session is refused as anywhere.
                "/gateway" if !r.bearer => {
                    assert!(public, "a private host was read over a session");
                    (401, refusal("E_UNAUTHENTICATED"))
                }
                "/gateway" => {
                    opened.fetch_add(1, Ordering::SeqCst);
                    (503, Vec::new())
                }
                "/v1/instance" => {
                    read.lock().unwrap().push(r.bearer);
                    let document = served.lock().unwrap().clone();
                    // The page comes whoever asks.
                    if r.bearer || public || document.starts_with(b"<") {
                        (200, document)
                    } else {
                        (401, refusal("E_UNAUTHENTICATED"))
                    }
                }
                p if p.ends_with("/challenge") => (201, challenge_answer()),
                p if p.ends_with("/sessions") => (201, session_answer()),
                _ => (404, refusal("E_NOT_FOUND")),
            }
        })
        .await;
        let (store, _) = seeded_community_store();
        let (mut publisher, rx, mut state_rx, core, engine) = publisher_at(base.as_str(), store);
        let api = publisher.api.clone();
        with_core(&core, |c| c.session_store("stored", 1 << 40, 1 << 40))
            .await
            .unwrap();
        let link = Arc::new(Link {
            server: base,
            pre_connect: Some(pin_check(publisher.api.clone(), core.clone())),
            ..Arc::into_inner(offline_link(engine, publisher.updates.clone())).unwrap()
        });
        publisher.link = link.clone();
        link.connect();
        let updates = publisher.updates.clone();
        tokio::spawn(publisher.run(rx));
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        while reads.lock().unwrap().len() < 2 {
            assert!(tokio::time::Instant::now() < deadline, "asked again");
            applied(&updates).await;
            tokio::task::yield_now().await;
        }
        assert_eq!(sockets.load(Ordering::SeqCst), 0, "case {n}: no socket");
        assert_eq!(
            reads.lock().unwrap()[..2],
            [true, false],
            "case {n}: a session with a host that was not checked is not used on"
        );
        let state = state_rx.borrow_and_update().clone();
        assert_eq!(state.account.phase, AccountPhase::Ready, "case {n}");
        assert_eq!(state.connection.status, ConnectionStatus::Connecting);

        *document.lock().unwrap() = then;
        if opens {
            while sockets.load(Ordering::SeqCst) == 0 {
                assert!(tokio::time::Instant::now() < deadline, "it connects");
                applied(&updates).await;
                tokio::task::yield_now().await;
            }
            assert_eq!(state_rx.borrow().account.failure, None);
        } else {
            let state = until(&mut state_rx, "refused for good", |s| {
                s.account.phase != AccountPhase::Ready
            })
            .await;
            assert_eq!(state.account.phase, AccountPhase::Failed, "case {n}");
            assert_eq!(state.account.failure, Some(AccountFailure::OtherHost));
            assert!(!has_gateway(&link), "case {n}");
            assert_eq!(sockets.load(Ordering::SeqCst), 0, "case {n}: no socket");
            // Views and running tasks still ask. Nothing of it reaches that host, and no session is left for a next start.
            let before = asked.load(Ordering::SeqCst);
            let call = api.http_call::<crate::http::routes::GetFactors>(
                &[],
                crate::http::routes::NoBody,
                true,
            );
            assert!(call.await.is_err(), "case {n}");
            assert!(matches!(
                api.establish().await,
                Err(SessionError::OtherHost)
            ));
            assert_eq!(asked.load(Ordering::SeqCst), before, "case {n}: it asked");
            let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
            while with_core(&core, |c| c.session().unwrap()).await != b"\xf6" {
                assert!(tokio::time::Instant::now() < deadline, "no stored session");
                tokio::task::yield_now().await;
            }
        }
        link.disconnect();
    }
}

/// [`AccountState::failure`](crate::state::AccountState::failure) tells a broken store from another host, with the code
/// each one's next start reports; in every other phase there is none.
#[tokio::test]
async fn a_failure_names_its_cause() {
    assert_eq!(AccountFailure::Broken.code(), "E_CORE_STORAGE");
    assert_eq!(AccountFailure::OtherHost.code(), "E_CORE_STATE");
    assert_eq!(AccountFailure::ServerRestored.code(), "E_SERVER_RESTORED");
    type Cause = fn(&Arc<Api>, &mpsc::UnboundedSender<Update>);
    let causes: [(&str, Cause, AccountFailure); 3] = [
        (
            "a panicked job",
            |_, updates| updates.send(Update::Panicked).unwrap(),
            AccountFailure::Broken,
        ),
        (
            "the gateway's pin check",
            |_, updates| {
                let changed = ConnectionEvent::Refused(Refusal::InstanceSignerChanged, 0);
                updates.send(Update::Connection(changed)).unwrap();
            },
            AccountFailure::OtherHost,
        ),
        (
            "the pin check of a session renewed over HTTP",
            |api, _| drop(api.refuse_pin("E_CORE_STATE")),
            AccountFailure::OtherHost,
        ),
    ];
    for (what, cause, failure) in causes {
        let (publisher, rx, mut state_rx, _core, _engine) = offline_publisher();
        let (api, updates) = (publisher.api.clone(), publisher.updates.clone());
        tokio::spawn(publisher.run(rx));
        let ready = ConnectionEvent::Ready(Box::new(bare_ready()));
        updates.send(Update::Connection(ready)).unwrap();
        applied(&updates).await;
        let state = state_rx.borrow_and_update().account.clone();
        assert_eq!((state.phase, state.failure), (AccountPhase::Ready, None));
        cause(&api, &updates);
        let state = until(&mut state_rx, what, |s| {
            s.account.phase == AccountPhase::Failed
        })
        .await;
        assert_eq!(state.account.failure, Some(failure), "{what}");
        assert_eq!(state.connection.status, ConnectionStatus::Offline, "{what}");
    }
    // A failed one keeps its first cause.
    let (publisher, rx, state_rx, _core, _engine) = offline_publisher();
    let (api, updates) = (publisher.api.clone(), publisher.updates.clone());
    tokio::spawn(publisher.run(rx));
    updates.send(Update::Renewed(Renewal::Restored)).unwrap();
    let changed = ConnectionEvent::Refused(Refusal::InstanceSignerChanged, 0);
    updates.send(Update::Connection(changed)).unwrap();
    api.refuse_pin("E_CORE_STATE");
    applied(&updates).await;
    let first = state_rx.borrow().account.failure;
    assert_eq!(first, Some(AccountFailure::ServerRestored));
    // A removed device stays removed, whatever the host is found to be after it.
    let (publisher, rx, state_rx, _core, _engine) = offline_publisher();
    let (api, updates) = (publisher.api.clone(), publisher.updates.clone());
    tokio::spawn(publisher.run(rx));
    updates.send(Update::Unlisted).unwrap();
    let changed = ConnectionEvent::Refused(Refusal::InstanceSignerChanged, 0);
    updates.send(Update::Connection(changed)).unwrap();
    api.refuse_pin("E_CORE_STATE");
    applied(&updates).await;
    let state = state_rx.borrow().account.clone();
    assert_eq!((state.phase, state.failure), (AccountPhase::Revoked, None));
}

/// How a sign-out made here can go ([`sign_out_marked`]).
#[derive(Clone, Copy, Debug, PartialEq)]
enum SignOutCase {
    WrongKey,
    RootRefused,
    StateRefused,
    ListRefused,
    /// 409, and the served list still names this device.
    ListRace,
    /// 409, but the served list is the one this device sent: its first answer was lost.
    LostAnswer,
    /// No answer, and the served list still names this device.
    NoAnswerListed,
    /// No answer, and it does not.
    NoAnswerLanded,
    /// No answer, and nothing after it says what became of the list.
    NoAnswer,
    /// The same, on a gateway that stays up; asked again a while later, the host still lists this device.
    LaterListed,
    /// Asked again, it does not.
    LaterLanded,
    /// The same, but a ready takes the mark back while the list is read.
    LaterReady,
    Done,
}

/// Signing this device out here removes it at the instance, whose refusal can overtake the answer. The state says that it
/// is the person's own doing before the instance can know of it, and takes it back on each way the sign-out can fail.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sign_out_made_here_is_marked_before_the_host_can_answer() {
    use SignOutCase::*;
    sign_out_marked(&[
        WrongKey,
        RootRefused,
        StateRefused,
        ListRefused,
        ListRace,
        LostAnswer,
        NoAnswerListed,
        NoAnswerLanded,
        NoAnswer,
        Done,
    ])
    .await;
}

/// Without an answer the host is asked again until it says what became of the list. One thread: the clock is moved.
#[tokio::test]
async fn a_sign_out_without_an_answer_is_asked_after_until_the_host_says() {
    use SignOutCase::*;
    sign_out_marked(&[LaterListed, LaterLanded, LaterReady]).await;
}

async fn sign_out_marked(cases: &[SignOutCase]) {
    const REFUSED: u16 = 403;
    use SignOutCase::*;
    for &case in cases {
        // An account signed up on this device, its list published: what the host serves of it.
        let store = Arc::new(Mutex::new(rusqlite::Connection::open_in_memory().unwrap()));
        let (key, device, root, sealed, list) = {
            let mut core = dilla_core::client::ClientCore::open(store.clone()).unwrap();
            let key = core.signup_begin(&[1; 16]).unwrap();
            let list = core
                .signup_complete(&[2; 16], "dag", SEED_ADDED as u64, &seed_signer())
                .unwrap();
            core.device_list_published().unwrap();
            let device = Identity::decode(&core.identity().unwrap()).unwrap();
            let sealed = crate::sync::value::decode(&core.sealed_objects().unwrap()).unwrap();
            let sealed = crate::sync::value::arr(&sealed, 3).unwrap().to_vec();
            let bytes = |n: usize| crate::sync::value::bytes(&sealed[n]).unwrap();
            (key, device.device_id.unwrap(), bytes(0), bytes(1), list)
        };
        let object = |bytes: &[u8]| {
            let mut e = dilla_core::cbor::Encoder::new();
            e.array(2).bytes(bytes).uint(1);
            e.into_vec()
        };
        let (root, sealed) = (object(&root), object(&sealed));
        let served = Arc::new(Mutex::new(list));
        let sent = Arc::new(Mutex::new(Vec::new()));
        let (later_served, sent_list) = (served.clone(), sent.clone());
        // What the state said when each request that changes the account came in.
        let marks = Arc::new(Mutex::new(Vec::new()));
        let marked = marks.clone();
        let state = Arc::new(OnceLock::<watch::Receiver<Arc<AppState>>>::new());
        let states = state.clone();
        let gone = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let away = gone.clone();
        let unread = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let refused = unread.clone();
        let ready_to = Arc::new(OnceLock::<mpsc::UnboundedSender<Update>>::new());
        let ready = ready_to.clone();
        let base = http_host(move |r| {
            if gone.load(Ordering::SeqCst) {
                refused.fetch_add(1, Ordering::SeqCst);
                return if matches!(case, LaterListed | LaterLanded | LaterReady) {
                    (502, b"<html>Bad gateway</html>".to_vec())
                } else {
                    (401, refusal("E_UNAUTHENTICATED"))
                };
            }
            if r.method == "PUT" {
                let signing_out = states.get().unwrap().borrow().profile.signing_out;
                marked.lock().unwrap().push((r.path.clone(), signing_out));
            }
            match (r.method.as_str(), r.path.as_str()) {
                ("GET", "/v1/backups/0/0") if case == RootRefused => {
                    (REFUSED, refusal("E_FORBIDDEN"))
                }
                ("GET", "/v1/backups/0/0") => (200, root.clone()),
                ("GET", "/v1/backups/1/0") => (200, sealed.clone()),
                ("PUT", "/v1/backups/1/0") if case == StateRefused => {
                    (REFUSED, refusal("E_FORBIDDEN"))
                }
                ("PUT", "/v1/backups/1/0") => (204, Vec::new()),
                ("GET", p) if p.contains("/device-list?after=") => {
                    if case == LaterReady && !sent.lock().unwrap().is_empty() {
                        let event = ConnectionEvent::Ready(Box::new(bare_ready()));
                        ready
                            .get()
                            .unwrap()
                            .send(Update::Connection(event))
                            .unwrap();
                    }
                    let mut page = vec![0x81];
                    page.extend_from_slice(&served.lock().unwrap());
                    (200, page)
                }
                ("GET", p) if p.ends_with("/device-list") => (200, served.lock().unwrap().clone()),
                ("PUT", p) if p.ends_with("/device-list") => match case {
                    ListRefused => (REFUSED, refusal("E_FORBIDDEN")),
                    ListRace => (409, refusal("E_INVALID_REQUEST")),
                    LostAnswer => {
                        *served.lock().unwrap() = r.body.clone();
                        (409, refusal("E_INVALID_REQUEST"))
                    }
                    NoAnswerListed => (503, refusal("E_UNAVAILABLE")),
                    NoAnswerLanded => {
                        *served.lock().unwrap() = r.body.clone();
                        (503, refusal("E_UNAVAILABLE"))
                    }
                    NoAnswer | LaterListed | LaterLanded | LaterReady => {
                        *sent.lock().unwrap() = r.body.clone();
                        gone.store(true, Ordering::SeqCst);
                        (503, refusal("E_UNAVAILABLE"))
                    }
                    _ => (204, Vec::new()),
                },
                _ => (404, refusal("E_NOT_FOUND")),
            }
        })
        .await;
        let (mut publisher, rx, state_rx, _core, _engine) = publisher_at(base.as_str(), store);
        publisher.state.account.user_id = Some(UserId([2; 16]));
        publisher.state.account.device_id = Some(DeviceId(device));
        let (inner, _dir) = inner_of(&publisher, state_rx.clone());
        state.set(state_rx.clone()).unwrap();
        let updates = publisher.updates.clone();
        assert!(ready_to.set(updates.clone()).is_ok());
        tokio::spawn(publisher.run(rx));
        applied(&updates).await;
        let typed = if case == WrongKey {
            "A".repeat(52)
        } else {
            key
        };
        // Held to the end, as a running client holds it.
        let answer = crate::features::devices::Devices::of(inner.clone())
            .sign_out_and_remove(zeroize::Zeroizing::new(typed))
            .await
            .unwrap();
        applied(&updates).await;
        let profile = state_rx.borrow().profile.clone();
        let marks = marks.lock().unwrap().clone();
        let sent = marks.iter().any(|(p, _)| p.ends_with("/device-list"));
        assert_eq!(
            sent,
            !matches!(case, WrongKey | RootRefused | StateRefused),
            "{case:?}: the list reached the host"
        );
        assert!(
            marks
                .iter()
                .filter(|(p, _)| p.ends_with("/device-list"))
                .all(|(_, signing_out)| *signing_out),
            "{case:?}: marked before the list is sent"
        );
        let done = matches!(case, LostAnswer | NoAnswerLanded | Done);
        assert_eq!(answer.is_ok(), done, "{case:?}: {answer:?}");
        assert_eq!(profile.signed_out, done, "{case:?}");
        let open = matches!(case, NoAnswer | LaterListed | LaterLanded | LaterReady);
        assert_eq!(profile.signing_out, done || open, "{case:?}: taken back");
        assert_eq!(profile.sign_out_unanswered, open, "{case:?}");
        if !matches!(case, LaterListed | LaterLanded | LaterReady) {
            continue;
        }
        // The gateway was never down, so no ready says anything. The first question after it is not answered either.
        let later = |updates: mpsc::UnboundedSender<Update>| async move {
            tokio::time::pause();
            tokio::time::advance(crate::features::devices::UNANSWERED_ASK).await;
            tokio::time::resume();
            applied(&updates).await;
        };
        let before = unread.load(Ordering::SeqCst);
        later(updates.clone()).await;
        let asked = async {
            while unread.load(Ordering::SeqCst) == before {
                tokio::task::yield_now().await;
            }
        };
        let asked = tokio::time::timeout(Duration::from_secs(20), asked).await;
        asked.expect("it asks again");
        applied(&updates).await;
        assert!(state_rx.borrow().profile.sign_out_unanswered, "{case:?}");
        if matches!(case, LaterLanded | LaterReady) {
            *later_served.lock().unwrap() = sent_list.lock().unwrap().clone();
        }
        away.store(false, Ordering::SeqCst);
        let mut states = state_rx.clone();
        for _ in 0..50 {
            later(updates.clone()).await;
            let settled = |s: &AppState| s.profile.signed_out || !s.profile.sign_out_unanswered;
            let settled = states.wait_for(|s| settled(s));
            if let Ok(Ok(_)) = tokio::time::timeout(Duration::from_secs(1), settled).await {
                break;
            }
        }
        let profile = state_rx.borrow().profile.clone();
        assert_eq!(profile.signed_out, case == LaterLanded, "{case:?}");
        if case == LaterReady {
            // The question holds the client until it is done with the answer.
            let asked = async {
                while Arc::strong_count(&inner) > 1 {
                    tokio::task::yield_now().await;
                }
            };
            let asked = tokio::time::timeout(Duration::from_secs(20), asked).await;
            asked.expect("the question ends");
            assert!(!inner.engine().stopped(), "the client that is back goes on");
            assert!(!profile.signing_out && !profile.sign_out_unanswered);
        }
        if case == LaterListed {
            assert!(!profile.signing_out && !profile.sign_out_unanswered);
            // Another device removes this one later, on the same connection: that is no sign-out made here.
            updates.send(Update::Renewed(Renewal::SignedOut)).unwrap();
            applied(&updates).await;
            let state = state_rx.borrow().clone();
            assert_eq!(state.account.phase, AccountPhase::Revoked);
            assert!(!state.profile.signed_out && !state.profile.signing_out);
        }
    }
}

/// The host took the list that removes this device and its answer was lost. What it says next decides: a refusal is the
/// sign-out the person asked for, not a removal by somebody else; a connection means that the list never arrived.
#[tokio::test]
async fn an_unanswered_sign_out_is_settled_by_the_hosts_next_word() {
    let unanswered = |s: &mut AppState| {
        s.profile.signing_out = true;
        s.profile.sign_out_unanswered = true;
    };
    // The refusal can be confirmed before the sign-out here gives up on its answer.
    for refused_first in [false, true] {
        let (publisher, rx, mut state_rx, _core, _engine) = offline_publisher();
        let updates = publisher.updates.clone();
        let mut publisher = publisher;
        publisher.state.profile.signing_out = true;
        if !refused_first {
            unanswered(&mut publisher.state);
        }
        tokio::spawn(publisher.run(rx));
        updates.send(Update::Renewed(Renewal::SignedOut)).unwrap();
        if refused_first {
            applied(&updates).await;
            assert!(!state_rx.borrow_and_update().profile.signed_out);
            let patch = crate::features::devices::sign_out_unanswered;
            updates.send(Update::Apply(Box::new(patch))).unwrap();
        }
        let state = until(&mut state_rx, "signed out", |s| s.profile.signed_out).await;
        assert_eq!(state.account.phase, AccountPhase::Revoked);
    }
    let (mut publisher, rx, mut state_rx, _core, _engine) = offline_publisher();
    unanswered(&mut publisher.state);
    let updates = publisher.updates.clone();
    tokio::spawn(publisher.run(rx));
    let ready = ConnectionEvent::Ready(Box::new(bare_ready()));
    updates.send(Update::Connection(ready)).unwrap();
    let state = until(&mut state_rx, "taken back", |s| !s.profile.signing_out).await;
    assert!(!state.profile.sign_out_unanswered && !state.profile.signed_out);
    // Removed by another device later: no sign-out of the person's any more.
    updates.send(Update::Renewed(Renewal::SignedOut)).unwrap();
    applied(&updates).await;
    let state = state_rx.borrow().clone();
    assert_eq!(state.account.phase, AccountPhase::Revoked);
    assert!(!state.profile.signed_out);
}

/// The mark goes too when the sign-out unwinds half way: the account is then shown as what it is, failed.
#[tokio::test]
async fn a_failed_client_is_not_signing_out() {
    let (mut publisher, rx, mut state_rx, _core, _engine) = offline_publisher();
    publisher.state.profile.signing_out = true;
    let updates = publisher.updates.clone();
    tokio::spawn(publisher.run(rx));
    updates.send(Update::Panicked).unwrap();
    let state = until(&mut state_rx, "failed", |s| {
        s.account.phase == AccountPhase::Failed
    })
    .await;
    assert!(!state.profile.signing_out);
}

/// A panic in an engine job that does not poison the core (a bug in the engine, not the store): the engine stops and
/// the client reports `Failed`, as for a poisoned core, instead of answering `Stopped` with the account still `Ready`.
#[tokio::test]
async fn engine_panic_reports_failed_not_stopped() {
    let (publisher, rx, mut state_rx, core, engine) = offline_publisher();
    let running = tokio::spawn(publisher.run(rx));
    // A job on a lane, the way every frame, catch-up and commit runs.
    let job = engine.watched(async {
        let rows: Vec<u8> = Vec::new();
        let _ = rows[3];
    });
    tokio::spawn(job).await.unwrap();
    assert!(!core.is_poisoned(), "the panic did not hold the core");
    assert!(engine.stopped(), "nothing more runs on the engine");
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if state_rx.borrow_and_update().account.phase == AccountPhase::Failed {
                return;
            }
            state_rx.changed().await.unwrap();
        }
    })
    .await
    .expect("the account is reported Failed");
    // The publisher ends, as for a poisoned core.
    tokio::time::timeout(Duration::from_secs(5), running)
        .await
        .expect("the publisher stopped")
        .unwrap();
}

/// Bot flake 1 (2026-11-30, the held poll): an applied change is answered only once the snapshot that carries it is
/// published, so a caller that reads the snapshot after the answer sees its own change; an [`Update::Apply`] is applied
/// later on the publisher's loop. The publisher starts only after the change is queued, so without the wait the read
/// would always miss it. A stopped publisher answers `Stopped`.
#[tokio::test]
async fn an_applied_change_is_answered_after_its_snapshot_is_published() {
    let (publisher, rx, state_rx, _core, _engine) = offline_publisher();
    let updates = publisher.updates.clone();
    let (tx, mut done) = oneshot::channel();
    updates
        .send(Update::ApplyPublished(
            Box::new(|s: &mut AppState| s.connection.readies = 7),
            tx,
        ))
        .unwrap();
    assert!(
        done.try_recv().is_err(),
        "not answered before it is applied"
    );
    assert_ne!(state_rx.borrow().connection.readies, 7);
    tokio::spawn(publisher.run(rx));
    tokio::time::timeout(Duration::from_secs(5), done)
        .await
        .expect("answered")
        .expect("the publisher answers")
        .expect("applied");
    assert_eq!(
        state_rx.borrow().connection.readies,
        7,
        "the answered change is in the snapshot"
    );

    // A failed publisher answers the queued change Stopped instead of dropping it.
    let (publisher, rx, _state_rx, _core, _engine) = offline_publisher();
    let updates = publisher.updates.clone();
    updates.send(Update::Panicked).unwrap();
    let (tx, done) = oneshot::channel();
    updates
        .send(Update::ApplyPublished(Box::new(|_: &mut AppState| {}), tx))
        .unwrap();
    tokio::spawn(publisher.run(rx));
    let answer = tokio::time::timeout(Duration::from_secs(5), done)
        .await
        .expect("answered");
    assert!(
        matches!(answer, Ok(Err(ClientError::Stopped))),
        "{answer:?}"
    );
}

fn quick(_: u32) -> Duration {
    Duration::from_millis(5)
}

/// A confirmed refusal is a removal.
async fn stands() -> Result<(), SessionError> {
    Ok(())
}

#[tokio::test]
async fn a_transient_failure_is_retried_until_the_instance_answers() {
    // The instance unreachable twice, then a 503, then it answers: the session is renewed, never signed out.
    let calls = AtomicU32::new(0);
    let outcome = renew(
        || {
            let n = calls.fetch_add(1, Ordering::AcqRel);
            async move {
                match n {
                    0 | 1 => Err(SessionError::Api(ApiError::local(
                        0,
                        "E_NETWORK",
                        "unreachable",
                    ))),
                    2 => Err(SessionError::Api(ApiError::local(503, "E_HTTP", ""))),
                    _ => Ok(()),
                }
            }
        },
        stands,
        quick,
    )
    .await;
    assert_eq!(outcome, Renewal::Renewed);
    assert_eq!(calls.load(Ordering::Acquire), 4);
    // A store hiccup is not a verdict either.
    let calls = AtomicU32::new(0);
    let outcome = renew(
        || {
            let n = calls.fetch_add(1, Ordering::AcqRel);
            async move {
                if n == 0 {
                    Err(SessionError::Core("E_CORE_STORAGE".into()))
                } else {
                    Ok(())
                }
            }
        },
        stands,
        quick,
    )
    .await;
    assert_eq!(outcome, Renewal::Renewed);
}

/// The wait in seconds that `waited` stands for: each is spread by up to a quarter ([`spread`]).
fn nominal(waited: Duration) -> u64 {
    let of = [0, 1, 2, 3, 4, 8, 12, 16, 30, 300]
        .into_iter()
        .rfind(|s| Duration::from_secs(*s) <= waited);
    let of = of.unwrap();
    // The clock of a paused runtime counts whole milliseconds.
    let most = Duration::from_secs(of) * 5 / 4 + Duration::from_millis(2);
    assert!(waited <= most, "{waited:?} is no spread wait");
    of
}

/// [`renew`] over these answers, one per attempt: how it ended, and the waits between the attempts ([`nominal`]).
async fn renew_over(answers: Vec<Result<(), SessionError>>) -> (Renewal, Vec<u64>) {
    renew_with(answers, vec![Ok(())]).await
}

/// [`renew_over`], with what each confirmed refusal in turn is found to be.
async fn renew_with(
    answers: Vec<Result<(), SessionError>>,
    found: Vec<Result<(), SessionError>>,
) -> (Renewal, Vec<u64>) {
    let mut found = found.into_iter();
    let mut answers = answers.into_iter();
    let mut at = Vec::new();
    let outcome = renew(
        || {
            at.push(tokio::time::Instant::now());
            let answer = answers.next().expect("asked after the last answer");
            async move { answer }
        },
        || {
            let found = found.next().expect("one confirmed refusal too many");
            async move { found }
        },
        renewal_backoff,
    )
    .await;
    assert!(answers.next().is_none(), "an answer was never asked for");
    let waits = at.windows(2).map(|w| nominal(w[1] - w[0])).collect();
    (outcome, waits)
}

fn answered(status: u16, code: &str) -> Result<(), SessionError> {
    Err(SessionError::Api(ApiError::local(status, code, "")))
}

/// One refusal may be a host that has just started or whose database was busy: it is asked again after
/// [`REVOKE_CONFIRM`], and only a second refusal is the verdict.
#[tokio::test(start_paused = true)]
async fn one_refusal_is_asked_again_before_it_signs_out() {
    let revoked = || Err(SessionError::Revoked);
    assert_eq!(REVOKE_CONFIRM, Duration::from_secs(3));
    assert_eq!(
        renew_over(vec![revoked(), Ok(())]).await,
        (Renewal::Renewed, vec![3])
    );
    assert_eq!(
        renew_over(vec![revoked(), revoked()]).await,
        (Renewal::SignedOut, vec![3])
    );
    // No answer between the two is not the host taking its word back, nor is one that says only that somebody asked too
    // often: the removal is not put off by it.
    for between in [answered(0, "E_NETWORK"), answered(429, "E_RATE_LIMITED")] {
        assert_eq!(
            renew_over(vec![revoked(), between, revoked()]).await,
            (Renewal::SignedOut, vec![3, 1])
        );
    }
    // But a refusal does not wait for its second one for ever.
    let mut long = vec![revoked()];
    long.extend(vec![answered(0, "E_NETWORK"); 6]);
    long.extend([revoked(), revoked()]);
    assert_eq!(
        renew_over(long).await,
        (Renewal::SignedOut, vec![3, 1, 2, 4, 8, 16, 30, 3])
    );
    // Another answer is: a host in trouble, or something in front of it. The count starts over.
    for other in [
        answered(500, "E_INTERNAL"),
        answered(503, "E_HTTP"),
        answered(401, "E_HTTP"),
    ] {
        assert_eq!(
            renew_over(vec![revoked(), other.clone(), revoked(), Ok(())]).await,
            (Renewal::Renewed, vec![3, 1, 3])
        );
        assert_eq!(
            renew_over(vec![revoked(), other, revoked(), revoked()]).await,
            (Renewal::SignedOut, vec![3, 1, 3])
        );
    }
}

/// Only the instance's own refusal of the device signs out: the challenge not answered for it, or a scope it cannot use.
#[tokio::test(start_paused = true)]
async fn only_the_instances_refusal_signs_out() {
    let refusals = [SessionError::Revoked, SessionError::Scope];
    for first in &refusals {
        for second in &refusals {
            let answers = vec![Err(first.clone()), Err(second.clone())];
            assert_eq!(renew_over(answers).await.0, Renewal::SignedOut);
        }
    }
    // This device's own store has no identity: no word of the instance, and asking again changes nothing.
    assert_eq!(
        renew_over(vec![Err(SessionError::NoIdentity)]).await,
        (Renewal::NoIdentity, vec![])
    );
    // Everything else is asked again for as long as it lasts, never without a wait.
    let passing = [
        answered(0, "E_DECODE"),
        answered(401, "E_HTTP"),
        answered(403, "E_FORBIDDEN"),
        Err(SessionError::Core("E_CORE_STORAGE".into())),
        answered(500, "E_INTERNAL"),
        answered(0, "E_NETWORK"),
        Ok(()),
    ];
    assert_eq!(
        renew_over(passing.to_vec()).await,
        (Renewal::Renewed, vec![1, 2, 4, 8, 16, 30])
    );
}

/// An instance that names a time is not asked before it, within a bound. A start does not wait that long: it ends with the
/// code, as it does after its retries.
#[tokio::test(start_paused = true)]
async fn an_instance_is_left_alone_as_long_as_it_asks() {
    let busy = |status, seconds: u64| {
        let mut e = ApiError::local(status, "E_BUSY", "");
        e.retry_after_ms = Some(seconds * 1000);
        Err(SessionError::Api(e))
    };
    // A shorter time than the client's own wait changes nothing.
    let answers = vec![
        busy(429, 12),
        busy(503, 12),
        busy(429, 1),
        busy(429, 86_400),
    ];
    let waits = vec![12, 12, 4, 300];
    let answers = [answers, vec![Ok(())]].concat();
    assert_eq!(renew_over(answers).await, (Renewal::Renewed, waits));

    for (seconds, asked) in [(1, START_RETRIES + 1), (12, 1)] {
        for status in [429, 503] {
            let calls = AtomicU32::new(0);
            let session = || {
                calls.fetch_add(1, Ordering::AcqRel);
                async { busy(status, seconds) }
            };
            let ended = settle_session(session, stands, start_retry).await;
            assert!(
                matches!(&ended, Err(SessionError::Api(e)) if e.is(status, "E_BUSY")),
                "{ended:?}"
            );
            assert_eq!(
                calls.load(Ordering::Acquire),
                asked,
                "{status}, {seconds} s"
            );
        }
    }
}

/// Two refusals make a pair within a minute by either clock: the runtime's stands still while the computer sleeps, and the
/// computer's can be set back.
#[test]
fn a_refusal_before_the_computer_slept_does_not_count() {
    let (now, hour) = (Duration::from_secs(4), Duration::from_secs(3600));
    assert!(still_counts(now, now));
    assert!(!still_counts(now, hour), "asleep in between");
    assert!(!still_counts(hour, Duration::ZERO), "set back in between");
    assert!(RefusedAt::now().counts());
}

/// Devices that were turned away together come back apart, and none sooner than its wait.
#[test]
fn waits_are_spread_by_up_to_a_quarter() {
    let wait = Duration::from_secs(4);
    let spreads: std::collections::BTreeSet<_> = (0..200).map(|_| spread(wait)).collect();
    assert!(spreads.len() > 50, "{} different waits", spreads.len());
    assert!(*spreads.first().unwrap() >= wait);
    assert!(*spreads.last().unwrap() <= wait + wait / 4);
    assert_eq!(spread(Duration::ZERO), Duration::ZERO);
}

#[test]
fn renewal_backoff_doubles_to_thirty_seconds() {
    let waits: Vec<u64> = (1..=8).map(|n| renewal_backoff(n).as_secs()).collect();
    assert_eq!(waits, [1, 2, 4, 8, 16, 30, 30, 30]);
}

/// Review M1: a core call the runtime's shutdown cancelled is the client stopping, not a poisoned core (Forget's close
/// logged a false E_CORE_POISONED panic); a call that panicked still is.
#[tokio::test]
async fn a_cancelled_core_call_is_a_stop_not_poison() {
    use crate::sync::api::{CoreFailure, CorePoisoned, core_outcome};
    let cancelled = tokio::spawn(std::future::pending::<Result<(), CorePoisoned>>());
    cancelled.abort();
    let joined = cancelled.await;
    assert_eq!(core_outcome(joined), Err(CoreFailure::Stopped));
    let panicked = tokio::spawn(async { panic!("a core call fails") }).await;
    assert_eq!(
        core_outcome::<()>(panicked.map(|()| Ok(()))),
        Err(CoreFailure::Poisoned)
    );
    assert_eq!(
        core_outcome::<()>(Ok(Err(CorePoisoned))),
        Err(CoreFailure::Poisoned)
    );
}

#[tokio::test]
async fn a_poisoned_core_stops_the_engine_and_is_never_used_again() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    let core: CoreHandle = Arc::new(Mutex::new(
        dilla_core::client::ClientCore::open(Arc::new(Mutex::new(conn))).unwrap(),
    ));
    // A core call that panics while it holds the core.
    let panicked = crate::sync::api::try_core(&core, |_| panic!("a core call fails")).await;
    assert_eq!(panicked.err(), Some(crate::sync::api::CorePoisoned));
    assert!(core.is_poisoned());
    let ran = Arc::new(AtomicU32::new(0));
    let r = ran.clone();
    let again = crate::sync::api::try_core(&core, move |_| {
        r.fetch_add(1, Ordering::AcqRel);
    })
    .await;
    assert!(again.is_err());
    assert_eq!(
        ran.load(Ordering::Acquire),
        0,
        "nothing runs on a poisoned core"
    );

    let auth = AuthToken::new("token");
    let http = ReqwestHttp::new(
        url::Url::parse(crate::http::UNREACHABLE).unwrap(),
        auth.clone(),
    )
    .unwrap();
    let api = Arc::new(Api::new(
        http,
        SocketRequests::new(),
        auth,
        core.clone(),
        Arc::new(|_: &str| {}),
    ));
    let (tx, _rx) = mpsc::unbounded_channel();
    let instance = crate::sync::api::InstanceInfo {
        instance_id: [1; 16],
        generation: 1,
        policy_version: 1,
        external_sender_pub: [0; 32],
    };
    let engine = Engine::new(
        core,
        api,
        Arc::new(Hooks {
            tx,
            inner: Arc::default(),
        }),
        instance,
    );
    assert!(
        engine.stopped(),
        "the engine treats a poisoned core as stopped"
    );
    assert!(
        engine.groups().await.is_empty(),
        "the publisher's read answers nothing, it does not unwind"
    );
}

fn transient(groups: &[[u8; 16]]) -> HashMap<[u8; 16], FeedFailure> {
    groups
        .iter()
        .map(|g| (*g, FeedFailure::Transient("E_NETWORK".into())))
        .collect()
}

fn refused(g: [u8; 16]) -> HashMap<[u8; 16], FeedFailure> {
    HashMap::from([(
        g,
        FeedFailure::Terminal(TimelineUnavailable::FeedRefused {
            status: 403,
            code: "E_FORBIDDEN".into(),
        }),
    )])
}

/// Review fix (round 1): a ready's removal read carries its generation, so an older ready's answer cannot clear a newer
/// one's gate; groups whose read failed stay unreadable and are retried with the key-package backoff until cleared.
#[test]
fn removal_gate_tokens_and_unread_groups() {
    let (g1, g2) = ([1u8; 16], [2u8; 16]);
    let mut gate = RemovalGate::default();
    let (one, at_one) = gate.start();
    let (two, at_two) = gate.start();
    assert!(
        !gate.read(one, (at_one, HashMap::new())),
        "an older ready's answer"
    );
    assert!(!gate.readable(&g1), "the newer ready's read is still out");
    assert!(gate.read(two, (at_two, transient(&[g2]))));
    assert!(gate.readable(&g1));
    assert!(!gate.readable(&g2), "its read failed");
    let (wait, at, groups) = gate.next_retry().unwrap();
    assert_eq!((wait, groups.clone()), (Duration::from_secs(5), vec![g2]));
    assert!(gate.next_retry().is_none(), "one retry at a time");
    gate.retried(&groups, (at, transient(&[g2])));
    let (wait, at, groups) = gate.next_retry().unwrap();
    assert_eq!(wait, Duration::from_secs(10));
    // A retry that read the group takes it off.
    gate.retried(&groups, (at, HashMap::new()));
    assert!(gate.readable(&g2));
    assert!(gate.next_retry().is_none());
    assert_eq!(gate.delay_ms, 0, "the backoff starts again");
}

/// Review fix (round 2): a terminal failure (a permanent 403) is the channel's state and is not retried; a transient one
/// still is. With tokio's clock paused and advanced past every backoff step, no retry is ever due for the refused group.
#[tokio::test(start_paused = true)]
async fn a_refused_feed_is_terminal_and_never_retried() {
    let (g1, g2) = ([1u8; 16], [2u8; 16]);
    let mut gate = RemovalGate::default();
    let (generation, at) = gate.start();
    let mut answers = refused(g1);
    answers.extend(transient(&[g2]));
    assert!(gate.read(generation, (at, answers)));
    assert!(!gate.readable(&g1) && !gate.readable(&g2));
    assert!(matches!(
        gate.failed.get(&g1),
        Some(TimelineUnavailable::FeedRefused { status: 403, .. })
    ));
    // Only the transient group is retried, however long the clock runs.
    for _ in 0..12 {
        let Some((wait, at, groups)) = gate.next_retry() else {
            break;
        };
        assert_eq!(groups, vec![g2], "the refused group is never retried");
        tokio::time::advance(wait).await;
        gate.retried(&groups, (at, transient(&[g2])));
    }
    assert!(gate.failed.contains_key(&g1));
    // A transient answer for g2 now refused for good stops its retries too.
    gate.retried(&[], (gate.clock, refused(g2)));
    assert!(gate.unread.is_empty());
    assert!(gate.next_retry().is_none(), "nothing is retried any more");
    // A later successful read (an apply, an open, the next ready) clears either.
    gate.cleared(&g1);
    assert!(gate.readable(&g1));
}

/// Review fix (round 2): an apply's own read can clear a group before the ready's read (which started earlier) reports
/// it unread; that stale answer must not gate the group again.
#[test]
fn a_clearing_after_a_read_started_wins_over_its_answer() {
    let g = [3u8; 16];
    let mut gate = RemovalGate::default();
    let (generation, started) = gate.start();
    gate.cleared(&g);
    assert!(gate.read(generation, (started, refused(g))));
    assert!(gate.readable(&g), "the stale answer is skipped");
    // A read that starts after the clearing is not stale.
    let (generation, started) = gate.start();
    assert!(gate.read(generation, (started, transient(&[g]))));
    assert!(!gate.readable(&g));
    // The same holds for a retry's answer.
    let (_, at, groups) = gate.next_retry().unwrap();
    gate.cleared(&g);
    gate.retried(&groups, (at, transient(&[g])));
    assert!(gate.readable(&g));
}

/// Task 1 (after-reset batch): a group whose feed an apply could not read is held back until a read clears it.
#[test]
fn an_apply_unread_feed_holds_the_group_until_a_read() {
    let g = [5u8; 16];
    let mut gate = RemovalGate::default();
    gate.unread(g, crate::sync::removals::not_read_yet());
    assert!(!gate.readable(&g), "held back");
    let (_, _, groups) = gate.next_retry().expect("a retry is armed");
    assert_eq!(groups, [g]);
    gate.cleared(&g);
    assert!(gate.readable(&g), "released by the read");
}

/// Task 1 review (fail-open race): a retry reads G's feed (cleared), then the catch-up's apply on the same lane fails
/// its read (unread); the retry's answer, which lists G as read, lands after that and must not release G.
#[test]
fn a_retry_that_started_before_an_apply_unread_does_not_release_it() {
    let (g, h) = ([6u8; 16], [7u8; 16]);
    let mut gate = RemovalGate::default();
    gate.unread(g, crate::sync::removals::not_read_yet());
    gate.unread(h, crate::sync::removals::not_read_yet());
    let (_, started, groups) = gate.next_retry().expect("a retry is armed");
    gate.cleared(&g);
    gate.unread(g, crate::sync::removals::not_read_yet());
    gate.retried(&groups, (started, HashMap::new()));
    assert!(
        !gate.readable(&g),
        "the apply's failure came after the retry's read"
    );
    assert!(gate.readable(&h), "a group read by the retry is released");
    let (_, _, groups) = gate.next_retry().expect("retried again");
    assert!(groups.contains(&g));
}

/// Task 1 review, round 2: a rejoin's hold ([`RemovalGate::hold`], as `joined_again` holds a server joined again) that
/// lands after a retry started is not released by that retry's answer, even an empty one.
#[test]
fn a_hold_after_a_retry_started_is_not_released_by_it() {
    let (g, h) = ([8u8; 16], [9u8; 16]);
    let mut gate = RemovalGate::default();
    gate.hold(h);
    let (_, started, groups) = gate.next_retry().expect("a retry is armed");
    gate.hold(g);
    gate.retried(&groups, (started, HashMap::new()));
    gate.retried(&[g], (started, HashMap::new()));
    assert!(!gate.readable(&g), "held since after the retry started");
    assert!(gate.readable(&h), "read by the retry");
    let (_, _, groups) = gate.next_retry().expect("retried again");
    assert_eq!(groups, [g]);
}

/// Fix round 4: a gone row (state 4) is no longer held. Its feed read answers it read ([`crate::sync::feed_unreadable`]),
/// so the first retry releases it and the gate's one backoff starts again at 5 s for the next group held; held, it
/// answered not active on every retry and kept that backoff at 5 min. A rejoin does not hold it either
/// ([`rejoin_holds`]): the core call that turns it active again marks it owed.
#[test]
fn a_gone_row_does_not_keep_the_backoff_at_5_min_for_another_group() {
    let (gone, live, other) = ([10u8; 16], [11u8; 16], [12u8; 16]);
    let community = CommunityId([8; 16]);
    let row = |group_id, state| GroupRow {
        group_id,
        kind: 0,
        community_id: Some(community.0),
        target_id: [7; 16],
        state,
        epoch: 1,
        next_seq: 1,
        proposals_pending: 0,
        pending_commit: false,
    };
    let rows = [row(gone, 4), row(live, 2)];
    let channel = |id: u8, group| Channel {
        id: ChannelId([id; 16]),
        community_id: community,
        kind: 0,
        mode: 0,
        name: String::new(),
        topic: String::new(),
        parent_id: None,
        position: 0,
        slowmode: 0,
        text_group_id: Some(GroupId(group)),
        group: crate::state::channels::ChannelGroupState::None,
        private: false,
    };
    let channels = [channel(1, gone), channel(2, live)];
    assert_eq!(
        rejoin_holds(&[community], &channels, &rows),
        HashSet::from([live]),
        "a rejoin holds no gone row"
    );
    // A gone row held anyway (it was held while active, then removed): the retry answers it read.
    let answers = |rows: &[GroupRow]| -> HashMap<[u8; 16], FeedFailure> {
        rows.iter()
            .filter_map(|r| match crate::sync::feed_unreadable(r) {
                Some(Err(why)) => Some((r.group_id, why)),
                _ => None,
            })
            .collect()
    };
    let mut gate = RemovalGate::default();
    gate.hold(gone);
    let (wait, at, groups) = gate.next_retry().expect("retried");
    assert_eq!(wait, Duration::from_secs(5));
    gate.retried(&groups, (at, answers(&[row(gone, 4)])));
    assert!(
        gate.readable(&gone),
        "released (it shows no timeline while gone)"
    );
    // The next group held starts the backoff again.
    gate.hold(other);
    let (wait, _, _) = gate.next_retry().expect("retried");
    assert_eq!(wait, Duration::from_secs(5), "not pinned at 5 min");
}

/// Fix round 4 (activation TOCTOU), the Welcome path: a gone row with its stored history that a core call turns active
/// again ([`crate::sync::RemovalsOwed::activating`], which wraps `welcomes_apply`) is unreadable to a refresh right
/// after that call, before any hold reaches the gate (activate's is a message). The join path, and the mark's release
/// by a feed read, are `sync::tests::a_joined_community_group_is_owed_from_its_join_until_its_feed_reads`.
#[test]
fn a_group_turned_active_is_unreadable_before_any_hold_reaches_the_gate() {
    let g = [10u8; 16];
    let store = Arc::new(Mutex::new(rusqlite::Connection::open_in_memory().unwrap()));
    let mut core = dilla_core::client::ClientCore::open(store.clone()).unwrap();
    // The Ed25519 base point: a valid public key for the instance signer.
    let mut signer = [0x66; 32];
    signer[0] = 0x58;
    core.signup_begin(&[1; 16]).unwrap();
    core.signup_complete(&[2; 16], "dag", 1_800_000_000, &signer)
        .unwrap();
    core.group_create(&g, Some(&[8; 16]), &[7; 16], 1, &signer)
        .unwrap();
    core.group_registered(&g, 1).unwrap();
    let set_state = |state: u8| {
        store
            .lock()
            .unwrap()
            .execute(
                "UPDATE app_groups SET state=?2 WHERE group_id=?1",
                rusqlite::params![g.as_slice(), state],
            )
            .unwrap();
    };
    set_state(4);
    let owed = crate::sync::RemovalsOwed::default();
    let gate = RemovalGate::with_owed(owed.clone());
    assert!(gate.readable(&g));
    // The Welcome's transition of a gone row (`UPDATE app_groups SET state=2`), inside the wrapped core call.
    let ((), turned) = owed.activating(&mut core, |_| Vec::new(), |_| set_state(2));
    assert_eq!(turned, vec![g]);
    assert!(!gate.readable(&g), "the refresh finds it unreadable");
}

/// Review fix (round 3): a group that is not active (state 0, 1, 3) is a transient failure, so it stays gated through
/// every retry and is released only by a feed read that succeeded.
#[test]
fn a_non_active_group_stays_gated_until_a_read() {
    let g = [4u8; 16];
    let not_active = HashMap::from([(g, FeedFailure::Transient("E_GROUP_NOT_ACTIVE".into()))]);
    let mut gate = RemovalGate::default();
    let (generation, started) = gate.start();
    assert!(gate.read(generation, (started, not_active.clone())));
    assert!(!gate.readable(&g));
    for _ in 0..3 {
        let (_, at, groups) = gate.next_retry().unwrap();
        gate.retried(&groups, (at, not_active.clone()));
        assert!(!gate.readable(&g), "a retry that could not read keeps it");
    }
    gate.cleared(&g);
    assert!(gate.readable(&g));
}

/// controller.ts `checkInstanceSignerPin` at the start (a sign-in no longer swallows a pin failure, and the start checks
/// the pin again as `enterReady` does): the key the instance serves now must be the one pinned at enrolment, for the
/// instance the identity names; a changed key or another instance fails the start closed, and the pin is not replaced.
#[tokio::test]
async fn the_start_fails_closed_on_another_instance_signer_key() {
    // Two valid Ed25519 points: the core tests' instance key and the curve's base point.
    const PINNED: [u8; 32] = [
        0xdb, 0x99, 0x5f, 0xe2, 0x51, 0x69, 0xd1, 0x41, 0xca, 0xb9, 0xbb, 0xba, 0x92, 0xba, 0xa0,
        0x1f, 0x9f, 0x2e, 0x1e, 0xce, 0x7d, 0xf4, 0xcb, 0x2a, 0xc0, 0x51, 0x90, 0xf3, 0x7f, 0xcc,
        0x1f, 0x9d,
    ];
    let mut other = [0x66u8; 32];
    other[0] = 0x58;
    let instance_id = [3u8; 16];
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    let mut core =
        dilla_core::client::ClientCore::open(Arc::new(Mutex::new(conn))).expect("an empty store");
    core.signup_begin(&instance_id).expect("signup begin");
    core.signup_complete(&[4u8; 16], "ada", 1_800_000_000, &PINNED)
        .expect("signup complete pins the key");
    let core: CoreHandle = Arc::new(Mutex::new(core));
    let info = |instance_id, external_sender_pub| crate::sync::api::InstanceInfo {
        instance_id,
        generation: 1,
        policy_version: 1,
        external_sender_pub,
    };

    check_instance_signer_pin(&core, &info(instance_id, PINNED))
        .await
        .expect("the pinned key starts");
    for (what, served) in [
        ("a changed key", info(instance_id, other)),
        ("another instance", info([5u8; 16], PINNED)),
    ] {
        match check_instance_signer_pin(&core, &served).await {
            Err(ClientError::Sync(code)) => assert_eq!(code, "E_CORE_STATE", "{what}"),
            r => panic!("{what} must fail the start closed, got {r:?}"),
        }
    }
    // The refusals replaced nothing: the pinned key still starts, the other one still does not.
    check_instance_signer_pin(&core, &info(instance_id, PINNED))
        .await
        .expect("the pin is unchanged");
    assert!(
        check_instance_signer_pin(&core, &info(instance_id, other))
            .await
            .is_err()
    );
}

/// Wave 2 H (controller.ts `mintTicket` and `checkInstanceSignerPin`): the check before each connection. An unreachable
/// instance, a 5xx or a document that does not decode is tried again; a changed signer key or another instance stops the
/// gateway, closed.
#[test]
fn the_pre_connect_pin_check_fails_closed() {
    use crate::gateway::PreConnectVerdict as V;
    let network = ApiError::local(0, "E_NETWORK", "down");
    let unavailable = ApiError::local(503, "E_HTTP", "");
    let garbled = ApiError::local(0, "E_DECODE", "a list");
    assert_eq!(pin_verdict(Err(&network), None), V::Retry);
    assert_eq!(pin_verdict(Err(&unavailable), None), V::Retry);
    // A captive portal's page says nothing about the instance: asked again, and nothing connects meanwhile
    // (`an_undecodable_instance_document_is_retried`).
    assert_eq!(pin_verdict(Err(&garbled), None), V::Retry);
    // Review HL I1: the read is an authenticated route; a 401 after `http_call`'s own re-establish failed is a device
    // the instance no longer knows (revoked while asleep). It ends the gateway as revoked, so the renewal and sign-out
    // path runs (controller.ts: a refused `establish` enters Revoked) instead of retrying forever.
    let revoked = ApiError::local(401, "E_UNAUTHENTICATED", "revoked");
    assert_eq!(pin_verdict(Err(&revoked), None), V::Revoked);
    // A second factor owed stays a retry: `Update::FactorRequired` moves the phase already.
    let factor = ApiError::local(403, "E_FACTOR_REQUIRED", "");
    assert_eq!(pin_verdict(Err(&factor), None), V::Retry);
    assert_eq!(pin_verdict(Ok(()), Some(Ok(()))), V::Go);
    assert_eq!(
        pin_verdict(Ok(()), Some(Err(ClientError::Sync("E_CORE_STATE".into())))),
        V::Refuse
    );
    assert_eq!(
        pin_verdict(Ok(()), Some(Err(ClientError::Sync("E_CORE_INPUT".into())))),
        V::Refuse
    );
    // Review HL m1 (controller.ts `checkInstanceSignerPin` rethrows every other error to the gateway's retry): a
    // transient core error during the pin write (a busy store) is tried again, never a failed account.
    assert_eq!(
        pin_verdict(Ok(()), Some(Err(ClientError::Sync("E_STORE".into())))),
        V::Retry
    );
    assert_eq!(
        pin_verdict(Ok(()), Some(Err(ClientError::Stopped))),
        V::Retry
    );
}

/// signup.ts `publishDeviceList`'s 409 branch: a served list at the candidate's version (a PUT whose answer was lost) or
/// newer is adopted; none, or an older one, is the list race the 409 says.
#[test]
fn a_409_adopts_a_served_list_at_or_past_the_candidate() {
    assert_eq!(
        list_conflict(Some(3), 3),
        ListConflict::Adopt,
        "the lost answer"
    );
    assert_eq!(
        list_conflict(Some(4), 3),
        ListConflict::Adopt,
        "a later list"
    );
    assert_eq!(
        list_conflict(Some(2), 3),
        ListConflict::Race,
        "an older list"
    );
    assert_eq!(list_conflict(None, 3), ListConflict::Race, "no list served");
}

/// Review I1 (controller.ts `listWritten`, `seq < listApplied`): a structure read that began before this account's own
/// leave and lands after it is discarded, so it neither lists the server again (which would clear the self-removed
/// mark) nor makes the next read tell a removal.
#[tokio::test]
async fn a_stale_read_after_an_own_leave_tells_no_removal() {
    use crate::state::Community;
    let (mut p, _rx, _state_rx, _core, _engine) = offline_publisher();
    let gone = CommunityId([7; 16]);
    let community = |name: &str| Community {
        id: gone,
        name: name.into(),
        owner: UserId([1; 16]),
        policy_version: 1,
    };
    let loaded = |communities: Vec<Community>| Loaded {
        communities,
        channels: Vec::new(),
        members: HashMap::new(),
        private: HashMap::new(),
        unread: HashSet::new(),
        due: None,
    };
    // The server is listed; a read starts; the leave runs and ends; then the read lands.
    let first = p.structure.start();
    assert!(p.structure.lands(first));
    p.on_loaded(loaded(vec![community("Midgard")])).await;
    let stale = p.structure.start();
    p.self_removed.lock().unwrap().begin(gone);
    p.self_removed.lock().unwrap().end(gone, None);
    p.list_written(gone);
    assert!(!p.structure.lands(stale), "the older read is discarded");
    // The next read, started after the leave, does not list it: no notice.
    let fresh = p.structure.start();
    assert!(p.structure.lands(fresh));
    p.on_loaded(loaded(Vec::new())).await;
    assert!(p.state.removal_notices.is_empty());
}

/// The release run of desktop-gpui-v0.2.0-alpha.16 (`releases::a_rename_from_the_setting_renames_the_channel`): a
/// structure read that read the list before a rename the instance took, and lands after the rename's own write, is not
/// applied over it (it would show the old name until the next read), and the structure is read again, since that read may
/// also have carried another change. A read started after the write lands as usual.
#[tokio::test]
async fn a_stale_read_after_an_own_rename_keeps_the_new_name() {
    use crate::state::{Channel, ChannelGroupState, Community};
    let (mut p, rx, state_rx, _core, _engine) = offline_publisher();
    let midgard = CommunityId([7; 16]);
    let general = ChannelId([8; 16]);
    let listed = |name: &str| Loaded {
        communities: vec![Community {
            id: midgard,
            name: "Midgard".into(),
            owner: UserId([1; 16]),
            policy_version: 1,
        }],
        channels: vec![Channel {
            id: general,
            community_id: midgard,
            kind: 0,
            mode: 0,
            name: name.into(),
            topic: String::new(),
            parent_id: None,
            position: 0,
            slowmode: 0,
            text_group_id: None,
            group: ChannelGroupState::None,
            private: false,
        }],
        members: HashMap::new(),
        private: HashMap::new(),
        unread: HashSet::new(),
        due: Some(HashSet::new()),
    };
    let first = p.structure.start();
    assert!(p.structure.lands(first));
    p.on_loaded(listed("general")).await;
    // A read starts (an op 54) and reads the old name; the rename goes through and is written; then the read lands.
    let stale = p.structure.start();
    let updates = p.updates.clone();
    tokio::spawn(p.run(rx));
    updates
        .send(Update::Written(
            Box::new(move |s: &mut AppState| {
                if let Some(c) = s.channels.iter_mut().find(|c| c.id == general) {
                    c.name = "ship-talk".into();
                }
            }),
            oneshot::channel().0,
        ))
        .unwrap();
    updates
        .send(Update::Loaded(stale, Box::new(listed("general"))))
        .unwrap();
    let settled = || async {
        let (tx, done) = oneshot::channel();
        updates
            .send(Update::ApplyPublished(Box::new(|_: &mut AppState| {}), tx))
            .unwrap();
        tokio::time::timeout(Duration::from_secs(5), done)
            .await
            .expect("answered")
            .expect("the publisher answers")
            .expect("applied");
    };
    settled().await;
    let name = |s: &AppState| s.channel(general).map(|c| c.name.clone());
    assert_eq!(
        name(&state_rx.borrow()).as_deref(),
        Some("ship-talk"),
        "the read that began before the rename is not applied over it"
    );
    // A read that started after the write lands (its number is past every one started so far).
    updates
        .send(Update::Loaded(
            stale + 100,
            Box::new(listed("release-notes")),
        ))
        .unwrap();
    settled().await;
    assert_eq!(
        name(&state_rx.borrow()).as_deref(),
        Some("release-notes"),
        "a newer read lands"
    );

    // The write asks for the structure again only while a read may be in flight: read_order.rs,
    // `a_write_reads_again_only_while_a_read_is_in_flight`.
}

/// An instance that takes every request (204, no body) and reports each route it was asked.
struct Takes {
    socket: Arc<SocketRequests>,
    asked: mpsc::UnboundedSender<String>,
}

impl crate::sync::requests::RequestSink for Takes {
    fn send_now(&self, frame: Vec<u8>) -> Result<(), crate::seams::GatewayError> {
        use crate::gateway::frames::{self, Op, Value};
        let f = frames::decode(&frame).expect("a request frame");
        let id = f.payload[0].as_uint().expect("an id");
        let _ = self
            .asked
            .send(f.payload[2].as_text().expect("a route").to_owned());
        let reply = frames::encode(&frames::Frame {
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

/// The release run of desktop-gpui-v0.2.0-alpha.17 (`releases::a_rename_from_the_setting_renames_the_channel`, after
/// #235): the rename's answer came before the snapshot carrying it was published. The publisher was busy (a group the
/// Bot was joining changed, and its re-read waited for the core), so a caller reading the state after the answer still
/// saw the old name. The answer of a write now comes once the snapshot carrying it is published. The core is held here
/// as the commit held it there, so the publisher stays busy for as long as the test wants.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_renames_answer_comes_with_the_renamed_channel_published() {
    use crate::features::server_admin::Parent;
    use crate::state::{Channel, ChannelGroupState};
    let (mut p, rx, state_rx, core, engine) = offline_publisher();
    let midgard = CommunityId([7; 16]);
    let general = ChannelId([8; 16]);
    p.state.channels.push(Channel {
        id: general,
        community_id: midgard,
        kind: 0,
        mode: 0,
        name: "general".into(),
        topic: String::new(),
        parent_id: None,
        position: 0,
        slowmode: 0,
        text_group_id: None,
        group: ChannelGroupState::None,
        private: false,
    });
    let (asked_tx, mut asked) = mpsc::unbounded_channel();
    let socket = p.link.socket.clone();
    socket.attach_sink(Some(Arc::new(Takes {
        socket: socket.clone(),
        asked: asked_tx,
    })));
    socket.on_ready("one".into());
    let dir = tempfile::tempdir().unwrap();
    let inner = Arc::new(Inner {
        removals: p.removals.clone(),
        link: p.link.clone(),
        engine,
        api: p.api.clone(),
        updates: p.updates.clone(),
        state: state_rx.clone(),
        runtime: tokio::runtime::Handle::current(),
        prefs: Prefs::instance(dir.path()),
        drafts: Default::default(),
        upkeep: Upkeep::new(
            core.clone(),
            p.api.clone(),
            tokio::runtime::Handle::current(),
            [1; 16],
            [2; 16],
        ),
        self_removed: Arc::default(),
        blobs: Arc::default(),
        sync_applier: crate::features::sync::Applier::default(),
        sharer: Arc::default(),
        receiver: Arc::default(),
        soundboard: Arc::new(crate::features::soundboard::Runtime::new(
            crate::features::soundboard::clips::ClipStore::memory(),
        )),
        pictures: Arc::new(crate::features::avatars::cache::ImageCache::memory()),
        avatars: Arc::default(),
        emoji: Arc::default(),
        previews: Arc::default(),
        pins_waiting: Arc::default(),
        returned: Default::default(),
        searches: Arc::default(),
        purges: Default::default(),
        settled_removals: Default::default(),
        session_warnings: Default::default(),
        taps: Taps::default(),
    });
    let client = Client {
        runtime: None,
        inner,
        instance: InstanceConfig {
            id: crate::seams::InstanceId(1),
            server: url::Url::parse("http://127.0.0.1:9").unwrap(),
            data_dir: dir.path().to_path_buf(),
        },
        serial: 0,
        scratch: None,
    };
    let updates = p.updates.clone();
    tokio::spawn(p.run(rx));
    // The channel is published under its old name first.
    let (tx, shown) = oneshot::channel();
    updates
        .send(Update::ApplyPublished(Box::new(|_: &mut AppState| {}), tx))
        .unwrap();
    shown.await.unwrap().unwrap();
    let name = move |s: &AppState| s.channel(general).map(|c| c.name.clone());
    assert_eq!(name(&state_rx.borrow()).as_deref(), Some("general"));
    // The publisher gets busy: a group changed, and its re-read waits for the core, which a thread of its own holds until
    // it is let go.
    let (locked, is_locked) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let holder = {
        let core = core.clone();
        std::thread::spawn(move || {
            let _held = core.lock().unwrap();
            locked.send(()).unwrap();
            let _ = released.recv();
        })
    };
    is_locked.recv().unwrap();
    updates.send(Update::Group([9; 16])).unwrap();
    let admin = client.server_admin();
    let renamed = {
        let state = state_rx.clone();
        let reply = admin.update_channel(general, Some("ship-talk"), None, Parent::Keep, None);
        tokio::spawn(async move {
            reply.wait().await.expect("renamed");
            name(&state.borrow())
        })
    };
    let route = asked.recv().await.expect("the rename was sent");
    assert!(route.starts_with("/v1/channels/"), "a channel route");
    // A write that answers before it is published answers now, while the publisher is still busy. One that waits for
    // its snapshot does not answer until the core is let go.
    let mut renamed = renamed;
    let early = tokio::time::timeout(Duration::from_secs(1), &mut renamed).await;
    drop(release);
    holder.join().unwrap();
    let seen = match early {
        Ok(answered) => answered.expect("the rename's task"),
        Err(_) => tokio::time::timeout(Duration::from_secs(5), renamed)
            .await
            .expect("answered once the publisher is free")
            .expect("the rename's task"),
    };
    assert_eq!(
        seen.as_deref(),
        Some("ship-talk"),
        "once the rename answers, the published state carries it"
    );
    drop(client);
}

/// A client on the offline parts, on a runtime of its own (dropped with it), and its data directory: one of its own per
/// test, removed when the returned guard drops.
fn offline_client() -> (Client, tempfile::TempDir) {
    offline_client_on(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap(),
    )
}

/// [`offline_client`] on `rt`.
fn offline_client_on(rt: tokio::runtime::Runtime) -> (Client, tempfile::TempDir) {
    let conn = Arc::new(Mutex::new(rusqlite::Connection::open_in_memory().unwrap()));
    offline_client_with(rt, conn)
}

/// [`offline_client_on`] on the store `conn`.
fn offline_client_with(
    rt: tokio::runtime::Runtime,
    conn: Arc<Mutex<rusqlite::Connection>>,
) -> (Client, tempfile::TempDir) {
    let (client, dir, _rx) = offline_client_tapped(rt, conn);
    (client, dir)
}

/// [`offline_client_with`], keeping the receiver of what the client publishes (nothing applies it unless a test does).
fn offline_client_tapped(
    rt: tokio::runtime::Runtime,
    conn: Arc<Mutex<rusqlite::Connection>>,
) -> (Client, tempfile::TempDir, mpsc::UnboundedReceiver<Update>) {
    let dir = tempfile::tempdir().unwrap();
    let (tx, rx) = mpsc::unbounded_channel();
    let inner = {
        let _entered = rt.enter();
        let (core, api, engine) = offline_parts_on(conn, tx.clone());
        let (_state_tx, state_rx) = watch::channel(Arc::new(AppState::default()));
        Arc::new(Inner {
            removals: Arc::new(Mutex::new(RemovalGate::with_owed(engine.removals_owed()))),
            link: offline_link(engine.clone(), tx.clone()),
            engine,
            api: api.clone(),
            updates: tx,
            state: state_rx,
            runtime: rt.handle().clone(),
            prefs: Prefs::instance(dir.path()),
            drafts: Default::default(),
            upkeep: Upkeep::new(core, api, rt.handle().clone(), [1; 16], [2; 16]),
            self_removed: Arc::default(),
            blobs: Arc::default(),
            sync_applier: crate::features::sync::Applier::default(),
            sharer: Arc::default(),
            receiver: Arc::default(),
            soundboard: Arc::new(crate::features::soundboard::Runtime::new(
                crate::features::soundboard::clips::ClipStore::memory(),
            )),
            pictures: Arc::new(crate::features::avatars::cache::ImageCache::memory()),
            avatars: Arc::default(),
            emoji: Arc::default(),
            previews: Arc::default(),
            pins_waiting: Arc::default(),
            returned: Default::default(),
            searches: Arc::default(),
            purges: Default::default(),
            settled_removals: Default::default(),
            session_warnings: Default::default(),
            taps: Taps::default(),
        })
    };
    let client = Client {
        runtime: Some(rt),
        inner,
        instance: InstanceConfig {
            id: crate::seams::InstanceId(1),
            server: url::Url::parse("http://127.0.0.1:9").unwrap(),
            data_dir: dir.path().to_path_buf(),
        },
        serial: 0,
        scratch: None,
    };
    (client, dir, rx)
}

/// `waited` reaches the task each of the client's spawns starts inside it, and only that task.
#[test]
fn waited_reaches_the_spawned_task() {
    use crate::sync::requests::waited_now;
    let (client, _dir) = offline_client();
    let seen =
        |rx: oneshot::Receiver<Result<bool, ClientError>>| rx.blocking_recv().unwrap().unwrap();
    let spawn = || client.spawn(async { Ok(waited_now()) });
    let inner = || client.inner.spawn(async { Ok(waited_now()) });
    let holding = || client.inner.spawn_holding((), async { Ok(waited_now()) });
    // #238 fix round 2: a send's task (Client::send_text spawns the same way) answers after the snapshot showing it;
    // the dialog's deadline still reaches it.
    let send = || client.inner.spawn_send(async { Ok(waited_now()) });
    assert!(seen(waited(send)), "Inner::spawn_send inside");
    assert!(!seen(send()), "Inner::spawn_send outside");
    assert!(seen(waited(spawn)), "Client::spawn inside");
    assert!(seen(waited(inner)), "Inner::spawn inside");
    assert!(seen(waited(holding)), "Inner::spawn_holding inside");
    assert!(!seen(spawn()), "Client::spawn outside");
    assert!(!seen(inner()), "Inner::spawn outside");
    assert!(!seen(holding()), "Inner::spawn_holding outside");
    // The flag ends with `start`, a panic included.
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        waited(|| panic!("a submit that unwinds"))
    }));
    assert!(!seen(inner()), "cleared after an unwinding start");
}

/// A `ready` with nothing in it.
fn bare_ready() -> crate::gateway::ReadyInfo {
    crate::gateway::ReadyInfo {
        n: 1,
        device_id: [2; 16],
        user_id: [1; 16],
        generation: 1,
        resume_token: [0; 32],
        wire: 2,
        e2ee: 1,
        media: 1,
        keypackages_remaining: 100,
        groups: Vec::new(),
        boot_id: [3; 16],
    }
}

/// Live bug T8 fix round 1: the op 55 frames sent while the gateway was down are lost (the instance clears a member's
/// away after 30 s with no connection), so every held AFK list is read again after a ready; it stays drawn meanwhile.
#[tokio::test]
async fn a_ready_marks_the_held_afk_lists_to_be_read_again() {
    use crate::state::ring::{AfkSnapshot, Away};
    let (mut publisher, _rx, _state_rx, _core, _engine) = offline_publisher();
    let held = crate::state::CommunityId([5; 16]);
    publisher.state.ring.afk.insert(
        held,
        AfkSnapshot {
            channel: Some(crate::state::ChannelId([7; 16])),
            away: vec![Away {
                user: crate::state::UserId([9; 16]),
                since: 3,
            }],
            ..AfkSnapshot::default()
        },
    );
    assert!(publisher.state.ring.afk_stale.is_empty());
    publisher.on_connection(ConnectionEvent::Ready(Box::new(bare_ready())));
    assert_eq!(
        publisher.state.ring.afk_stale,
        [held].into_iter().collect(),
        "the held list is read again"
    );
    assert_eq!(
        publisher.state.ring.afk[&held].away.len(),
        1,
        "and still drawn meanwhile"
    );
}

/// A ready reads every held AFK list again with no view asking: one `GET …/afk` per held community.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_ready_reads_every_held_afk_list_again() {
    use crate::state::ring::AfkSnapshot;
    use crate::sync::requests::script::Script;
    let (mut p, _rx, _state_rx, _core, _engine) = offline_publisher();
    let (inner, mut published, _dir) = offline_inner(
        Arc::new(Mutex::new(rusqlite::Connection::open_in_memory().unwrap())),
        seeded_state(),
    );
    let script = Arc::new(Script::default());
    let socket = inner.link.socket.clone();
    socket.attach_sink(Some(
        script.clone() as Arc<dyn crate::sync::requests::RequestSink>
    ));
    socket.on_ready("one".into());
    let _ = p.inner.set(Arc::downgrade(&inner));
    for held in [[5u8; 16], [6u8; 16]] {
        p.state
            .ring
            .afk
            .insert(crate::state::CommunityId(held), AfkSnapshot::default());
    }
    p.on_connection(ConnectionEvent::Ready(Box::new(bare_ready())));
    script.request(1).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(script.written(), 2, "one GetAfk per held community");
    let routes: HashSet<String> = (0..2).map(|n| script.route(n)).collect();
    assert_eq!(routes.len(), 2, "each community once");
    // Both reads land: the held lists are no longer stale.
    for n in 0..2 {
        afk_answer(&script, &socket, n, 200).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    let mut shown = AppState::default();
    shown.ring.afk_stale = p.state.ring.afk_stale.clone();
    assert_eq!(shown.ring.afk_stale.len(), 2);
    published.apply(&mut shown);
    assert!(
        shown.ring.afk_stale.is_empty(),
        "landed reads clear the stale marks"
    );
}

/// A ready within the back-off of a failed AFK read does not drop that list's refresh: it is read once the back-off is
/// over, with no view asking (PR #303 review).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_ready_during_the_afk_back_off_reads_after_it() {
    use crate::state::ring::AfkSnapshot;
    let (mut p, _rx, _state_rx, _core, _engine) = offline_publisher();
    let (inner, script, socket, _published, _dir) = afk_client();
    let _ = p.inner.set(Arc::downgrade(&inner));
    let c = crate::state::CommunityId([5; 16]);
    p.state.ring.afk.insert(c, AfkSnapshot::default());
    let first = crate::features::ring::read_afk(&inner, c, false);
    afk_answer(&script, &socket, 0, 500).await;
    assert!(first.await.unwrap().is_err(), "the read failed");
    p.on_connection(ConnectionEvent::Ready(Box::new(bare_ready())));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(script.written(), 1, "nothing is read within the back-off");
    tokio::time::timeout(
        crate::features::ring::AFK_RETRY + Duration::from_secs(3),
        script.request(1),
    )
    .await
    .expect("the held list is read after the back-off");
    afk_answer(&script, &socket, 1, 200).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(script.written(), 2, "a single delayed read");
}

/// Answers the `n`th request the scripted socket got with an AFK list (status 200) or a failure.
async fn afk_answer(
    script: &crate::sync::requests::script::Script,
    socket: &Arc<crate::sync::requests::SocketRequests>,
    n: usize,
    status: u16,
) {
    use crate::gateway::frames::Value;
    let (id, _) = script.request(n).await;
    let body = Value::Array(vec![
        Value::Null,
        Value::Uint(60),
        Value::Array(vec![]),
        Value::Uint(0),
        Value::Array(vec![]),
    ])
    .encode();
    socket.on_response(&crate::sync::requests::script::response(id, status, &body));
}

/// A client over a scripted socket (up), for the AFK reads.
fn afk_client() -> (
    Arc<Inner>,
    Arc<crate::sync::requests::script::Script>,
    Arc<crate::sync::requests::SocketRequests>,
    Published,
    tempfile::TempDir,
) {
    let (inner, published, dir) = offline_inner(
        Arc::new(Mutex::new(rusqlite::Connection::open_in_memory().unwrap())),
        seeded_state(),
    );
    let script = Arc::new(crate::sync::requests::script::Script::default());
    let socket = inner.link.socket.clone();
    socket.attach_sink(Some(
        script.clone() as Arc<dyn crate::sync::requests::RequestSink>
    ));
    socket.on_ready("one".into());
    (inner, script, socket, published, dir)
}

/// Who can see a channel is not known without the overwrites: the member list's read says that it failed, and the roles
/// and the presence that came are there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_member_read_without_the_overwrites_has_failed() {
    use crate::gateway::frames::Value;
    use crate::sync::requests::script::{Script, refusal, response};
    for fails in [true, false] {
        let (inner, mut published, _dir) = offline_inner(
            Arc::new(Mutex::new(rusqlite::Connection::open_in_memory().unwrap())),
            seeded_state(),
        );
        let script = Arc::new(Script::default());
        let socket = inner.api().socket().clone();
        socket.attach_sink(Some(script.clone()));
        socket.on_ready("one".into());
        let community = seeded_state().communities[0].id;
        let members = crate::features::members::Members::of(inner);
        let open = tokio::spawn(async move { members.open(community).await });
        for n in 0..4 {
            let (id, _) = script.request(n).await;
            let route = script.route(n);
            let answer = if route.ends_with("/permissions") {
                Value::Array(vec![Value::Uint(0), Value::Uint(0)]).encode()
            } else {
                Value::Array(vec![]).encode()
            };
            let answer = match fails && route.ends_with("/overwrites") {
                true => response(id, 500, &refusal("E_INTERNAL", None)),
                false => response(id, 200, &answer),
            };
            socket.on_response(&answer);
        }
        let read = open.await.unwrap();
        assert_eq!(read.err().map(|e| e.status), fails.then_some(500));
        let mut state = seeded_state();
        published.apply(&mut state);
        assert!(state.roles.access.contains_key(&community));
        assert!(state.people.presence.contains_key(&community));
        assert_eq!(state.roles.overwrites.contains_key(&community), !fails);
    }
}

/// An op 54 during an in-flight read reads once more after it lands: exactly two GetAfk frames, however many op 54s came.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_op_54_during_an_afk_read_reads_again_once() {
    let (inner, script, socket, _published, _dir) = afk_client();
    let c = crate::state::CommunityId([5; 16]);
    let first = crate::features::ring::read_afk(&inner, c, false);
    script.request(0).await;
    drop(crate::features::ring::read_afk(&inner, c, true));
    drop(crate::features::ring::read_afk(&inner, c, true));
    assert_eq!(script.written(), 1, "refused reads send nothing");
    afk_answer(&script, &socket, 0, 200).await;
    let _ = first.await;
    script.request(1).await;
    afk_answer(&script, &socket, 1, 200).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(script.written(), 2, "one more read, not two");
}

/// An op 54 during the back-off after a failed read is read once the back-off is over, by one sleeper however many came.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_op_54_during_the_afk_back_off_reads_after_it() {
    let (inner, script, socket, _published, _dir) = afk_client();
    let c = crate::state::CommunityId([5; 16]);
    let first = crate::features::ring::read_afk(&inner, c, false);
    afk_answer(&script, &socket, 0, 500).await;
    assert!(first.await.unwrap().is_err(), "the read failed");
    drop(crate::features::ring::read_afk(&inner, c, true));
    drop(crate::features::ring::read_afk(&inner, c, true));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(script.written(), 1, "nothing is read within the back-off");
    // The one sleeper reads once the back-off is over.
    tokio::time::timeout(
        crate::features::ring::AFK_RETRY + Duration::from_secs(3),
        script.request(1),
    )
    .await
    .expect("the refresh is read after the back-off");
    afk_answer(&script, &socket, 1, 200).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(script.written(), 2, "a single delayed read");
}

/// Live bug T8 fix round 1 (minor 2): a view asks for the AFK list on every frame; a read refused by the book (one in
/// flight) answers at once and spawns nothing. The runtime here is never driven: a spawned answer would never come.
#[test]
fn a_refused_afk_read_spawns_nothing() {
    let (client, _dir) = offline_client_on(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    let community = crate::state::CommunityId([5; 16]);
    let _in_flight = client.ring().load_afk(community);
    let mut refused = client.ring().load_afk(community);
    assert!(
        matches!(refused.try_recv(), Ok(Ok(()))),
        "the refused read answers at once"
    );
}

// ---- Part C wave 2, Task 8 fix round 1: synced settings the core kept for a group not known yet ----

/// An offline client and its store, holding the synced settings entries `rows` (`(key, value)`, stamped (1, 0)) as a
/// merge leaves an entry for a channel this device does not know: stored, not handed out.
fn client_holding(
    rows: &[(&str, &str)],
) -> (Client, tempfile::TempDir, Arc<Mutex<rusqlite::Connection>>) {
    let conn = Arc::new(Mutex::new(rusqlite::Connection::open_in_memory().unwrap()));
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let (client, dir) = offline_client_with(rt, conn.clone());
    for (k, v) in rows {
        conn.lock()
            .unwrap()
            .execute(
                "INSERT INTO app_sync_keys (kind, key, hlc_wall_ms, hlc_counter, value, local) \
                 VALUES (4, CAST(?1 AS BLOB), 1, 0, CAST(?2 AS BLOB), 0)",
                rusqlite::params![k, v],
            )
            .unwrap();
    }
    (client, dir, conn)
}

/// A group of `channel` (in `community`) appears in the store, as a join writes it.
fn group_appears(
    conn: &Mutex<rusqlite::Connection>,
    group: [u8; 16],
    channel: [u8; 16],
    community: [u8; 16],
) {
    conn.lock()
        .unwrap()
        .execute(
            "INSERT INTO app_groups (group_id, kind, target_id, community_id, state, next_seq) \
             VALUES (?1, 1, ?2, ?3, 2, 1)",
            rusqlite::params![group.as_slice(), channel.as_slice(), community.as_slice()],
        )
        .unwrap();
}

/// Review I3/I4: a synced mute held for a channel this device did not know is applied when a group of that channel is
/// first seen, also while sync's status is still `Off` (the engine not started yet).
#[test]
fn a_held_mute_applies_when_its_channel_is_first_seen() {
    let channel = ChannelId([0x6c; 16]);
    let key = format!("notify.mute.channel.{}", channel.hex());
    let (client, _dir, conn) = client_holding(&[(&key, "1")]);
    assert_eq!(
        client.sync().status(),
        crate::state::account::SyncStatus::Off
    );
    group_appears(&conn, [0x6d; 16], channel.0, [0x6e; 16]);
    crate::features::sync::group_seen(&client.inner, [0x6d; 16]);
    client.sync().settled().blocking_recv().unwrap();
    assert_eq!(client.prefs().get::<String>(&key).as_deref(), Some("1"));
    assert_eq!(client.sync().setting_records(), 0, "applied, not recorded");
}

/// Ruling R19: a synced notification mode for a channel and its server, held until the channel is known, applies here.
#[test]
fn a_synced_channel_mode_applies_here() {
    let channel = ChannelId([0x6c; 16]);
    let community = CommunityId([0x6e; 16]);
    let ch_mode = format!("notify.channel.{}", channel.hex());
    let server_mode = format!("notify.community.{}", community.hex());
    let everyone = format!("notify.everyone.community.{}", community.hex());
    let (client, _dir, conn) = client_holding(&[
        (&ch_mode, "mentions"),
        (&server_mode, "nothing"),
        (&everyone, "1"),
    ]);
    group_appears(&conn, [0x6d; 16], channel.0, community.0);
    // Sync is on here: the drain does not wait for the first sight's gate.
    crate::features::sync::group_joined(&client.inner);
    crate::features::sync::group_seen(&client.inner, [0x6d; 16]);
    client.sync().settled().blocking_recv().unwrap();
    let prefs = client.prefs();
    assert_eq!(prefs.get::<String>(&ch_mode).as_deref(), Some("mentions"));
    assert_eq!(
        prefs.get::<String>(&server_mode).as_deref(),
        Some("nothing")
    );
    assert!(crate::features::notify::suppresses_everyone(
        &prefs, community
    ));
}

/// Review minor 2: a merged setting is applied with the value its entry holds when it is written, not the merge's
/// copy, so a change recorded since (here: the entry moved on to `everything`) is never reverted.
#[test]
fn a_merged_setting_is_applied_with_the_value_its_entry_holds_now() {
    use crate::gateway::frames::Value;
    let (client, _dir, _conn) = client_holding(&[("notify.default", "everything")]);
    let changed = Value::Array(vec![Value::Array(vec![
        Value::Text("notify.default".into()),
        Value::Text("nothing".into()),
    ])])
    .encode();
    crate::features::sync::on_applied(&client.inner, 4, changed);
    client.sync().settled().blocking_recv().unwrap();
    assert_eq!(
        client.prefs().get::<String>("notify.default").as_deref(),
        Some("everything")
    );
    assert_eq!(client.sync().setting_records(), 0);
}

/// Runs `f` on a thread of its own and answers whether it returned within 10 s: a setter that waited for the core lock
/// the test holds would not (the bound fails the test instead of hanging it).
fn returns_soon(f: impl FnOnce() + Send + 'static) -> bool {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        f();
        let _ = tx.send(());
    });
    rx.recv_timeout(Duration::from_secs(10)).is_ok()
}

/// Fix round 2 (I1): a synced setter on the UI thread never waits for the core: with the core lock held elsewhere (a
/// merge, an MLS ingest), the notification, push-to-talk and app key setters all return, and their records follow once
/// the core is free.
#[test]
fn a_synced_setter_returns_while_the_core_is_busy() {
    let (client, _dir, _conn) = client_holding(&[]);
    let core = client.inner.engine().core().clone();
    let held = core.lock().unwrap();
    let (notify, voice, sync) = (client.notify(), client.voice_prefs(), client.sync());
    assert!(
        returns_soon(move || {
            notify
                .set_default(crate::features::notify::DefaultChoice::Everything)
                .unwrap();
            voice
                .set(crate::features::voice_prefs::Setting::PttChord(Some(
                    "ctrl-space".into(),
                )))
                .unwrap();
            sync.record_key(
                crate::features::voice_prefs::VoiceAction::Mute,
                Some("ctrl-alt-f9"),
            );
        }),
        "the setters returned with the core busy"
    );
    drop(held);
    client.sync().settled().blocking_recv().unwrap();
    assert_eq!(
        client.prefs().get::<String>("notify.default").as_deref(),
        Some("everything")
    );
}

/// Fix round 2 (I1): a merged setting whose key has a local change still waiting to be recorded is not applied: the
/// local value stays (its record carries a newer stamp and wins anyway).
#[test]
fn an_applied_setting_with_a_pending_local_record_keeps_the_local_value() {
    use crate::gateway::frames::Value;
    let (client, _dir, _conn) = client_holding(&[("notify.default", "nothing")]);
    let core = client.inner.engine().core().clone();
    let held = core.lock().unwrap();
    // The merge's apply waits for the core; the person's change comes meanwhile.
    let changed = Value::Array(vec![Value::Array(vec![
        Value::Text("notify.default".into()),
        Value::Text("nothing".into()),
    ])])
    .encode();
    crate::features::sync::on_applied(&client.inner, 4, changed);
    let notify = client.notify();
    assert!(returns_soon(move || {
        notify
            .set_default(crate::features::notify::DefaultChoice::Everything)
            .unwrap();
    }));
    drop(held);
    client.sync().settled().blocking_recv().unwrap();
    assert_eq!(
        client.prefs().get::<String>("notify.default").as_deref(),
        Some("everything"),
        "the local change is not reverted"
    );
}

/// [`client_holding`] on a device that syncs (its store holds K_backup).
fn syncing_client_holding(
    rows: &[(&str, &str)],
) -> (Client, tempfile::TempDir, Arc<Mutex<rusqlite::Connection>>) {
    let (client, dir, conn) = client_holding(rows);
    conn.lock()
        .unwrap()
        .execute(
            "INSERT INTO app_meta (k, v) VALUES ('k_backup', ?1)",
            [[7u8; 32].as_slice()],
        )
        .unwrap();
    (client, dir, conn)
}

fn wall_ms() -> u64 {
    u64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap()
}

/// Merges another device's entry for `key` at `value`, stamped `wall`, into the store (as a merge leaves it).
fn merged_entry(conn: &Mutex<rusqlite::Connection>, key: &str, value: &str, wall: u64) {
    conn.lock()
        .unwrap()
        .execute(
            "INSERT INTO app_sync_keys (kind, key, hlc_wall_ms, hlc_counter, value, local) \
             VALUES (4, CAST(?1 AS BLOB), ?2, 0, CAST(?3 AS BLOB), 0) \
             ON CONFLICT (kind, key) DO UPDATE SET hlc_wall_ms = excluded.hlc_wall_ms, \
             hlc_counter = 0, value = excluded.value",
            rusqlite::params![key, i64::try_from(wall).unwrap(), value],
        )
        .unwrap();
}

/// The value the core's synced settings entry `key` holds.
fn entry_value(client: &Client, key: &str) -> Option<String> {
    client
        .inner
        .engine()
        .core()
        .lock()
        .unwrap()
        .sync_setting_value(key)
        .unwrap()
}

/// Review round 3 (minor 2), round 4: a change made here is recorded as of when it was made. Another device's change
/// made after it (stamped between the set and now), merged before the queued record ran, wins: nothing is recorded,
/// and its value is applied here.
#[test]
fn a_newer_merged_change_wins_over_a_queued_record() {
    let (client, _dir, conn) = syncing_client_holding(&[]);
    let core = client.inner.engine().core().clone();
    let held = core.lock().unwrap();
    let notify = client.notify();
    assert!(returns_soon(move || {
        notify
            .set_default(crate::features::notify::DefaultChoice::Everything)
            .unwrap();
    }));
    // Merged meanwhile: another device's change, made after this one (a later millisecond, not past now).
    let set_by = wall_ms();
    while wall_ms() <= set_by {
        std::hint::spin_loop();
    }
    merged_entry(&conn, "notify.default", "nothing", wall_ms());
    drop(held);
    client.sync().settled().blocking_recv().unwrap();
    assert_eq!(client.sync().setting_records(), 0, "nothing recorded");
    assert_eq!(
        client.prefs().get::<String>("notify.default").as_deref(),
        Some("nothing"),
        "the newer change is applied here"
    );
}

/// Review round 4: an entry stamped in the future (a listed device's skewed clock, within the 24 h the merge admits)
/// is not a later change: the change made here is recorded and wins, so a skewed device never reverts it.
#[test]
fn a_future_stamped_entry_does_not_revert_a_change_made_here() {
    let (client, _dir, conn) = syncing_client_holding(&[]);
    merged_entry(&conn, "notify.default", "nothing", wall_ms() + 60_000);
    client
        .notify()
        .set_default(crate::features::notify::DefaultChoice::Everything)
        .unwrap();
    client.sync().settled().blocking_recv().unwrap();
    assert_eq!(client.sync().setting_records(), 1, "recorded");
    assert_eq!(
        client.prefs().get::<String>("notify.default").as_deref(),
        Some("everything")
    );
    assert_eq!(
        entry_value(&client, "notify.default").as_deref(),
        Some("everything"),
        "the change wins in the record"
    );
    // The next change of the key too (the device clock now runs ahead with the skewed stamp).
    client
        .notify()
        .set_default(crate::features::notify::DefaultChoice::DmsMentions)
        .unwrap();
    client.sync().settled().blocking_recv().unwrap();
    assert_eq!(client.sync().setting_records(), 2);
    assert_eq!(
        entry_value(&client, "notify.default").as_deref(),
        Some("dms-mentions")
    );
}

/// Review round 4: a refused record retried after a newer change of the same key was recorded (under a clock a skewed
/// stamp raised) never writes over that newer change.
#[test]
fn a_retried_record_never_overrides_a_newer_change() {
    let (client, _dir, conn) = syncing_client_holding(&[]);
    let rename = |from: &str, to: &str| {
        conn.lock()
            .unwrap()
            .execute(&format!("ALTER TABLE {from} RENAME TO {to}"), [])
            .unwrap();
    };
    rename("app_sync_keys", "app_sync_keys_away");
    client
        .notify()
        .set_default(crate::features::notify::DefaultChoice::Everything)
        .unwrap();
    client.sync().settled().blocking_recv().unwrap();
    assert_eq!(client.inner.sync_applier().retries_waiting(), 1);
    rename("app_sync_keys_away", "app_sync_keys");
    // A skewed device's entry, merged: the device clock runs ahead with it, so the newer change is stamped in the
    // future too.
    let ahead = wall_ms() + 60_000;
    merged_entry(&conn, "notify.default", "dms-mentions", ahead);
    conn.lock()
        .unwrap()
        .execute(
            "INSERT INTO app_sync_clock (k, wall_ms, counter) VALUES ('hlc', ?1, 0) \
             ON CONFLICT (k) DO UPDATE SET wall_ms = excluded.wall_ms, counter = 0",
            [i64::try_from(ahead).unwrap()],
        )
        .unwrap();
    client
        .notify()
        .set_default(crate::features::notify::DefaultChoice::Nothing)
        .unwrap();
    client.sync().settled().blocking_recv().unwrap();
    assert_eq!(
        entry_value(&client, "notify.default").as_deref(),
        Some("nothing")
    );
    crate::features::sync::group_joined(&client.inner);
    client.sync().settled().blocking_recv().unwrap();
    assert_eq!(client.inner.sync_applier().retries_waiting(), 0);
    assert_eq!(
        entry_value(&client, "notify.default").as_deref(),
        Some("nothing"),
        "the older retried change does not win"
    );
    assert_eq!(
        client.prefs().get::<String>("notify.default").as_deref(),
        Some("nothing")
    );
}

/// Review round 3 (minor 3): a record the core refuses is not lost: it is tried again on the next drain, and recorded
/// once the core takes it; one it keeps refusing is dropped after three tries in all.
#[test]
fn a_refused_record_is_tried_again_on_the_next_drain() {
    let (client, _dir, conn) = syncing_client_holding(&[]);
    let break_store = |on: bool| {
        let (from, to) = if on {
            ("app_sync_keys", "app_sync_keys_away")
        } else {
            ("app_sync_keys_away", "app_sync_keys")
        };
        conn.lock()
            .unwrap()
            .execute(&format!("ALTER TABLE {from} RENAME TO {to}"), [])
            .unwrap();
    };
    let drain = || {
        crate::features::sync::group_joined(&client.inner);
        client.sync().settled().blocking_recv().unwrap();
    };
    break_store(true);
    client
        .notify()
        .set_default(crate::features::notify::DefaultChoice::Everything)
        .unwrap();
    client.sync().settled().blocking_recv().unwrap();
    assert_eq!(client.sync().setting_records(), 0, "refused");
    assert_eq!(client.inner.sync_applier().retries_waiting(), 1);
    break_store(false);
    drain();
    assert_eq!(client.sync().setting_records(), 1, "recorded on the retry");
    assert_eq!(client.inner.sync_applier().retries_waiting(), 0);

    // Refused on every try: dropped after the third.
    break_store(true);
    client
        .notify()
        .set_default(crate::features::notify::DefaultChoice::Nothing)
        .unwrap();
    client.sync().settled().blocking_recv().unwrap();
    drain();
    assert_eq!(
        client.inner.sync_applier().retries_waiting(),
        1,
        "second try refused"
    );
    drain();
    assert_eq!(
        client.inner.sync_applier().retries_waiting(),
        0,
        "dropped after three"
    );
    break_store(false);
    drain();
    assert_eq!(client.sync().setting_records(), 1, "nothing more recorded");
}

/// Sets the device clock `ahead_ms` past now (a merge from a device slightly ahead) and answers that wall.
fn clock_ahead(conn: &Mutex<rusqlite::Connection>, ahead_ms: u64) -> u64 {
    let wall = wall_ms() + ahead_ms;
    conn.lock()
        .unwrap()
        .execute(
            "INSERT INTO app_sync_clock (k, wall_ms, counter) VALUES ('hlc', ?1, 0) \
             ON CONFLICT (k) DO UPDATE SET wall_ms = excluded.wall_ms, counter = 0",
            [i64::try_from(wall).unwrap()],
        )
        .unwrap();
    wall
}

/// Review round 5 (minor 1): this device's own record, stamped by a clock a merge raised slightly ahead, is not
/// another device's later change: the next change of the key, made before that stamp and recorded after it, is
/// recorded and kept.
#[test]
fn an_own_record_stamped_ahead_does_not_supersede_the_next_change() {
    let (client, _dir, conn) = syncing_client_holding(&[]);
    let ahead = clock_ahead(&conn, 50);
    client
        .notify()
        .set_default(crate::features::notify::DefaultChoice::Everything)
        .unwrap();
    client.sync().settled().blocking_recv().unwrap();
    assert_eq!(client.sync().setting_records(), 1);
    // The next change is made before the first record's stamp; its record runs once that stamp is past.
    let core = client.inner.engine().core().clone();
    let held = core.lock().unwrap();
    let notify = client.notify();
    assert!(returns_soon(move || {
        notify
            .set_default(crate::features::notify::DefaultChoice::Nothing)
            .unwrap();
    }));
    while wall_ms() <= ahead {
        std::hint::spin_loop();
    }
    drop(held);
    client.sync().settled().blocking_recv().unwrap();
    assert_eq!(client.sync().setting_records(), 2, "recorded");
    assert_eq!(
        entry_value(&client, "notify.default").as_deref(),
        Some("nothing")
    );
    assert_eq!(
        client.prefs().get::<String>("notify.default").as_deref(),
        Some("nothing"),
        "kept"
    );
}

/// Review round 5 (minor 2): a setter whose preference write fails does not count as a newer change: an earlier
/// change of the key, waiting for a retry, is still recorded.
#[test]
fn a_failed_write_does_not_supersede_a_waiting_record() {
    let (client, _dir, conn) = syncing_client_holding(&[]);
    let rename = |from: &str, to: &str| {
        conn.lock()
            .unwrap()
            .execute(&format!("ALTER TABLE {from} RENAME TO {to}"), [])
            .unwrap();
    };
    rename("app_sync_keys", "app_sync_keys_away");
    client
        .notify()
        .set_default(crate::features::notify::DefaultChoice::Everything)
        .unwrap();
    client.sync().settled().blocking_recv().unwrap();
    assert_eq!(client.inner.sync_applier().retries_waiting(), 1);
    assert_eq!(
        crate::features::sync::write_recorded(
            &client.inner,
            "notify.default",
            || Err::<(), ()>(())
        ),
        Err(())
    );
    rename("app_sync_keys_away", "app_sync_keys");
    crate::features::sync::group_joined(&client.inner);
    client.sync().settled().blocking_recv().unwrap();
    assert_eq!(
        entry_value(&client, "notify.default").as_deref(),
        Some("everything"),
        "the waiting change is recorded"
    );
}

fn listed(ids: &[&str]) -> Vec<crate::state::voice_prefs::AudioDevice> {
    ids.iter()
        .map(|id| crate::state::voice_prefs::AudioDevice {
            id: (*id).into(),
            name: "Device".into(),
        })
        .collect()
}

/// Upgrade from a build that listed raw ALSA: a saved `alsa:` microphone resets to System default when the sound server
/// lists, is persisted, and says so once.
#[test]
fn a_foreign_saved_device_resets_once() {
    use crate::features::voice_prefs::{Setting, VoiceValues};
    use crate::state::voice_prefs::{AudioDevices, AudioNotice};
    let (client, _dir, _conn) = client_holding(&[]);
    let voice = client.voice_prefs();
    voice
        .set(Setting::Input(Some("alsa:sysdefault:CARD=CardA".into())))
        .unwrap();
    let list = || AudioDevices {
        inputs: listed(&["pulseaudio:node-a"]),
        ..AudioDevices::default()
    };
    assert_eq!(voice.set_devices(list()), [AudioNotice::InputReset]);
    assert_eq!(voice.values().input, None);
    assert_eq!(VoiceValues::read(&client.prefs()).input, None);
    // Once: the same list again raises nothing.
    assert!(voice.set_devices(list()).is_empty());
}

/// A device of the same host that is merely unplugged stays saved, so the choice comes back when it is plugged in.
#[test]
fn an_unplugged_device_of_the_same_host_is_kept() {
    use crate::features::voice_prefs::Setting;
    use crate::state::voice_prefs::AudioDevices;
    let (client, _dir, _conn) = client_holding(&[]);
    let voice = client.voice_prefs();
    voice
        .set(Setting::Input(Some("pulseaudio:gone".into())))
        .unwrap();
    let raised = voice.set_devices(AudioDevices {
        inputs: listed(&["pulseaudio:node-a"]),
        ..AudioDevices::default()
    });
    assert!(raised.is_empty());
    assert_eq!(voice.values().input.as_deref(), Some("pulseaudio:gone"));
}

/// A failed listing (empty) and a stopgap ALSA list (the sound server is restarting) judge nothing.
#[test]
fn an_empty_or_stopgap_list_resets_nothing() {
    use crate::features::voice_prefs::Setting;
    use crate::state::voice_prefs::AudioDevices;
    let (client, _dir, _conn) = client_holding(&[]);
    let voice = client.voice_prefs();
    voice
        .set(Setting::Input(Some("pulseaudio:mic".into())))
        .unwrap();
    voice
        .set(Setting::Output(Some("pulseaudio:spk".into())))
        .unwrap();
    assert!(voice.set_devices(AudioDevices::default()).is_empty());
    let stopgap = AudioDevices {
        inputs: listed(&["alsa:default"]),
        outputs: listed(&["alsa:default"]),
        fallback: true,
    };
    assert!(voice.set_devices(stopgap).is_empty());
    let v = voice.values();
    assert_eq!(v.input.as_deref(), Some("pulseaudio:mic"));
    assert_eq!(v.output.as_deref(), Some("pulseaudio:spk"));
}

/// Final review I2: the Voice section's list judges one way too. Without socket activation the sound server's socket is
/// gone while it restarts, and the host lists raw ALSA without flagging a stopgap: a saved `pulseaudio:` choice stays,
/// with no notice, for microphone and speaker alike.
#[test]
fn a_saved_sound_server_device_is_kept_against_an_alsa_list() {
    use crate::features::voice_prefs::Setting;
    use crate::state::voice_prefs::AudioDevices;
    let (client, _dir, _conn) = client_holding(&[]);
    let voice = client.voice_prefs();
    voice
        .set(Setting::Input(Some("pulseaudio:mic".into())))
        .unwrap();
    voice
        .set(Setting::Output(Some("pulseaudio:spk".into())))
        .unwrap();
    let raised = voice.set_devices(AudioDevices {
        inputs: listed(&["alsa:default", "alsa:sysdefault:CARD=A"]),
        outputs: listed(&["alsa:default", "alsa:sysdefault:CARD=A"]),
        fallback: false,
    });
    assert!(raised.is_empty());
    let v = voice.values();
    assert_eq!(v.input.as_deref(), Some("pulseaudio:mic"));
    assert_eq!(v.output.as_deref(), Some("pulseaudio:spk"));
}

/// The speaker resets on its own list, with its own notice.
#[test]
fn a_foreign_saved_speaker_resets_with_its_own_notice() {
    use crate::features::voice_prefs::Setting;
    use crate::state::voice_prefs::{AudioDevices, AudioNotice};
    let (client, _dir, _conn) = client_holding(&[]);
    let voice = client.voice_prefs();
    voice
        .set(Setting::Output(Some("alsa:hw:CARD=B".into())))
        .unwrap();
    let raised = voice.set_devices(AudioDevices {
        inputs: listed(&["pulseaudio:a"]),
        outputs: listed(&["pulseaudio:b"]),
        fallback: false,
    });
    assert_eq!(raised, [AudioNotice::OutputReset]);
    assert_eq!(voice.values().output, None);
}

/// Picking a device through `VoicePrefs::set` answers its reset notice in the client's state, so it does not return when
/// Settings reopens; the same for a lost speaker and for a device that fell back to System default. Other settings
/// answer nothing.
#[test]
fn picking_a_device_answers_its_notice() {
    use crate::features::voice_prefs::Setting;
    use crate::state::voice_prefs::AudioNotice::*;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let conn = Arc::new(Mutex::new(rusqlite::Connection::open_in_memory().unwrap()));
    let (client, _dir, mut rx) = offline_client_tapped(rt, conn);
    let voice = client.voice_prefs();
    let mut state = AppState::default();
    let mut apply = |rx: &mut mpsc::UnboundedReceiver<Update>| {
        while let Ok(update) = rx.try_recv() {
            if let Update::Apply(f) = update {
                f(&mut state);
            }
        }
        state.voice_prefs.notices.clone()
    };
    for notice in [
        InputReset,
        OutputReset,
        SpeakerLost,
        MicLost,
        MicSwitched,
        SpeakerSwitched,
    ] {
        voice.note(notice);
    }
    assert_eq!(apply(&mut rx).len(), 6);
    voice
        .set(Setting::Input(Some("pulseaudio:a".into())))
        .unwrap();
    assert_eq!(
        apply(&mut rx),
        [OutputReset, SpeakerLost, MicLost, SpeakerSwitched]
    );
    voice.set(Setting::InputVolume(100)).unwrap();
    assert_eq!(
        apply(&mut rx),
        [OutputReset, SpeakerLost, MicLost, SpeakerSwitched]
    );
    voice.set(Setting::Output(None)).unwrap();
    assert_eq!(apply(&mut rx), [MicLost]);
}

/// The start-up check is one-way: a saved raw-ALSA id resets when the sound server lists, and an ALSA list resets
/// nothing. At login the server may not be up yet, so an ALSA list (not flagged a stopgap) must not wipe a
/// `pulseaudio:` choice. It judges by the Voice section's rule (final review I2: one rule for both).
#[test]
fn the_startup_check_is_one_way() {
    use crate::features::voice_prefs::Setting;
    use crate::state::voice_prefs::{AudioDevices, AudioNotice};
    let run = |saved: &str, ids: &[&str], fallback: bool| {
        let (client, _dir, _conn) = client_holding(&[]);
        let voice = client.voice_prefs();
        voice.set(Setting::Input(Some(saved.into()))).unwrap();
        let raised = voice.migrate_devices(&AudioDevices {
            inputs: listed(ids),
            fallback,
            ..AudioDevices::default()
        });
        (raised, voice.values().input)
    };
    // The migration.
    assert_eq!(
        run("alsa:hw:CARD=A", &["pulseaudio:a"], false),
        (vec![AudioNotice::InputReset], None)
    );
    // The server not up yet: ALSA listed, a saved pulseaudio choice stays.
    assert_eq!(
        run("pulseaudio:mic", &["alsa:default"], false),
        (vec![], Some("pulseaudio:mic".into()))
    );
    // ALSA against ALSA, a stopgap and an empty list: nothing.
    assert!(run("alsa:a", &["alsa:b"], false).0.is_empty());
    assert!(run("alsa:a", &["pulseaudio:a"], true).0.is_empty());
    assert!(run("alsa:a", &[], false).0.is_empty());
    // Another host's id against the sound server's list resets, as in the Voice section.
    assert_eq!(
        run("coreaudio:x", &["pulseaudio:a"], false),
        (vec![AudioNotice::InputReset], None)
    );
}

#[test]
fn host_tags_are_whole_and_a_colonless_id_has_none() {
    use crate::features::voice_prefs::values::host_tag;
    assert_eq!(host_tag("alsa:hw:CARD=X"), Some("alsa"));
    assert_eq!(host_tag("builtin"), None);
}

/// No colon in the saved id resets against a list of tagged ids; a tag that only starts alike does not match; one
/// shared host among mixed hosts keeps the choice.
#[test]
fn saved_ids_are_judged_by_whole_tag_against_mixed_lists() {
    use crate::features::voice_prefs::Setting;
    use crate::state::voice_prefs::{AudioDevices, AudioNotice};
    let judge = |saved: &str, ids: &[&str]| {
        let (client, _dir, _conn) = client_holding(&[]);
        let voice = client.voice_prefs();
        voice.set(Setting::Input(Some(saved.into()))).unwrap();
        voice.set_devices(AudioDevices {
            inputs: listed(ids),
            ..AudioDevices::default()
        })
    };
    assert_eq!(
        judge("legacy-id", &["pulseaudio:a"]),
        [AudioNotice::InputReset]
    );
    assert_eq!(
        judge("pulse:a", &["pulseaudio:a"]),
        [AudioNotice::InputReset]
    );
    assert!(judge("alsa:a", &["pulseaudio:a", "alsa:b"]).is_empty());
}

/// A publisher on a store holding one lost channel group `G` (kind 0, state 3) of the server `midgard`, and the list
/// that shows `midgard` with that channel.
fn first_list_publisher() -> (
    Publisher,
    mpsc::UnboundedReceiver<Update>,
    GroupId,
    CommunityId,
    Loaded,
) {
    use crate::state::{Channel, ChannelGroupState, Community};
    let conn = Arc::new(Mutex::new(rusqlite::Connection::open_in_memory().unwrap()));
    let (p, rx, _state, _core, _engine) = offline_publisher_on(conn.clone());
    let (g, midgard, general) = (
        GroupId([0x47; 16]),
        CommunityId([7; 16]),
        ChannelId([8; 16]),
    );
    conn.lock()
        .unwrap()
        .execute(
            "INSERT INTO app_groups (group_id, kind, target_id, community_id, state, next_seq) \
             VALUES (?1, 0, ?2, ?3, 3, 1)",
            rusqlite::params![g.0.as_slice(), general.0.as_slice(), midgard.0.as_slice()],
        )
        .unwrap();
    let loaded = Loaded {
        communities: vec![Community {
            id: midgard,
            name: "Midgard".into(),
            owner: UserId([1; 16]),
            policy_version: 1,
        }],
        channels: vec![Channel {
            id: general,
            community_id: midgard,
            kind: 0,
            mode: 0,
            name: "general".into(),
            topic: String::new(),
            parent_id: None,
            position: 0,
            slowmode: 0,
            text_group_id: Some(g),
            group: ChannelGroupState::None,
            private: false,
        }],
        members: HashMap::new(),
        private: HashMap::new(),
        unread: HashSet::new(),
        due: Some(HashSet::new()),
    };
    (p, rx, g, midgard, loaded)
}

/// Lands `loaded` as the publisher's next structure read.
async fn lands(p: &mut Publisher, loaded: Loaded) {
    let read = p.structure.start();
    assert!(p.structure.lands(read));
    p.on_loaded(loaded).await;
}

/// The readmit flake of PR #264: the ready's resync of `G` was refused before the readmission, and its not-member
/// report reaches the publisher after the first list, which already shows the server. That late report is the server
/// joined again: its removal feeds are read first and the engine resyncs. Once: the same report again does nothing.
#[tokio::test]
async fn a_not_member_reported_after_the_first_list_rejoins_its_server_once() {
    let (mut p, _rx, g, midgard, loaded) = first_list_publisher();
    p.on_membership(g, Membership::Resyncing).await;
    lands(&mut p, loaded).await;
    assert_eq!(p.first_list_resyncs, HashMap::from([(g, midgard)]));
    assert!(
        gate(&p.removals).unread.is_empty(),
        "not known joined again yet"
    );

    p.on_membership(g, Membership::NotMember).await;
    assert!(p.first_list_resyncs.is_empty());
    assert!(
        gate(&p.removals).unread.contains(&g.0),
        "the server is joined again"
    );
    assert!(p.late_rejoined.contains(&midgard));

    gate(&p.removals).unread.clear();
    p.on_membership(g, Membership::NotMember).await;
    assert!(gate(&p.removals).unread.is_empty(), "once");
}

/// The window is the ready's resyncs still out at the first list: a not-member reported later in the session (a resync
/// that failed for another reason, a revoked private channel) is never a rejoin.
#[tokio::test]
async fn a_not_member_after_the_first_list_window_is_no_rejoin() {
    let (mut p, _rx, g, _midgard, loaded) = first_list_publisher();
    lands(&mut p, loaded).await;
    assert!(
        p.first_list_resyncs.is_empty(),
        "no resync out at the first list"
    );
    p.on_membership(g, Membership::Resyncing).await;
    p.on_membership(g, Membership::NotMember).await;
    assert!(gate(&p.removals).unread.is_empty());
    assert!(p.late_rejoined.is_empty());
}

/// A member report ends a group's window: a later not-member of it is no rejoin.
#[tokio::test]
async fn a_member_report_ends_the_first_list_window() {
    let (mut p, _rx, g, _midgard, loaded) = first_list_publisher();
    p.on_membership(g, Membership::Resyncing).await;
    lands(&mut p, loaded).await;
    p.on_membership(g, Membership::Member).await;
    assert!(p.first_list_resyncs.is_empty());
    p.on_membership(g, Membership::NotMember).await;
    assert!(gate(&p.removals).unread.is_empty());
}

/// A server a later list leaves out (a kick) is out of the window: its late not-member is no rejoin.
#[tokio::test]
async fn a_server_a_later_list_drops_is_no_late_rejoin() {
    let (mut p, _rx, g, _midgard, loaded) = first_list_publisher();
    p.on_membership(g, Membership::Resyncing).await;
    lands(&mut p, loaded).await;
    let empty = Loaded {
        communities: Vec::new(),
        channels: Vec::new(),
        members: HashMap::new(),
        private: HashMap::new(),
        unread: HashSet::new(),
        due: Some(HashSet::new()),
    };
    lands(&mut p, empty).await;
    assert!(p.first_list_resyncs.is_empty());
    p.on_membership(g, Membership::NotMember).await;
    assert!(gate(&p.removals).unread.is_empty());
}

/// The report landing before the first list: that list counts the server joined again at once (`before == None`), and
/// nothing is left in the window.
#[tokio::test]
async fn a_not_member_before_the_first_list_rejoins_at_that_list() {
    let (mut p, _rx, g, _midgard, loaded) = first_list_publisher();
    p.on_membership(g, Membership::Resyncing).await;
    p.on_membership(g, Membership::NotMember).await;
    lands(&mut p, loaded).await;
    assert!(gate(&p.removals).unread.contains(&g.0));
    assert!(p.first_list_resyncs.is_empty());
}

/// [`syncing_client_holding`] keeping what the client publishes, applied by the test ([`drained`]).
fn syncing_tapped() -> (
    Client,
    tempfile::TempDir,
    Arc<Mutex<rusqlite::Connection>>,
    mpsc::UnboundedReceiver<Update>,
) {
    let conn = Arc::new(Mutex::new(rusqlite::Connection::open_in_memory().unwrap()));
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let (client, dir, rx) = offline_client_tapped(rt, conn.clone());
    conn.lock()
        .unwrap()
        .execute(
            "INSERT INTO app_meta (k, v) VALUES ('k_backup', ?1)",
            [[7u8; 32].as_slice()],
        )
        .unwrap();
    (client, dir, conn, rx)
}

/// Applies everything the client published since to `state`.
fn drained(rx: &mut mpsc::UnboundedReceiver<Update>, state: &mut AppState) {
    while let Ok(update) = rx.try_recv() {
        if let Update::Apply(f) = update {
            f(state);
        }
    }
}

/// Wire 10: the skin tone and the recent emoji are written at once, published, and recorded for the account.
#[test]
fn the_emoji_settings_are_recorded_and_published() {
    use crate::state::emoji::RecentEntry;
    let (client, _dir, _conn, mut rx) = syncing_tapped();
    client.emoji().set_tone(Some(dilla_emoji::Tone::MediumDark));
    client
        .emoji()
        .picked(RecentEntry::Unicode("\u{1f44d}".into()));
    client.emoji().picked(RecentEntry::Custom([7; 16]));
    client
        .emoji()
        .picked(RecentEntry::Unicode("\u{1f44d}".into()));
    client.sync().settled().blocking_recv().unwrap();
    // A pick made before an earlier one's record ran supersedes it: at least the tone's and the last list's.
    assert!(client.sync().setting_records() >= 2);
    assert_eq!(entry_value(&client, "emoji.tone").as_deref(), Some("4"));
    let want = vec![
        RecentEntry::Unicode("\u{1f44d}".into()),
        RecentEntry::Custom([7; 16]),
    ];
    let value = entry_value(&client, "emoji.recent").expect("the list is recorded");
    assert_eq!(
        crate::features::emoji::decode_recent(&value),
        Some(want.clone())
    );
    assert!(value.len() <= 1024);
    let mut state = AppState::default();
    drained(&mut rx, &mut state);
    assert_eq!(state.emoji.tone, Some(dilla_emoji::Tone::MediumDark));
    assert_eq!(state.emoji.recent, want);
    // No tone is a tombstone.
    client.emoji().set_tone(None);
    client.sync().settled().blocking_recv().unwrap();
    drained(&mut rx, &mut state);
    assert_eq!(state.emoji.tone, None);
    assert_eq!(entry_value(&client, "emoji.tone"), None);
    assert_eq!(client.prefs().get::<String>("emoji.tone"), None);
}

/// Wire 10: another device's tone and list apply here; a stored value that does not decode is ignored, never a crash.
#[test]
fn merged_emoji_settings_apply_and_invalid_ones_are_ignored() {
    use crate::gateway::frames::Value;
    use crate::state::emoji::RecentEntry;
    let (client, _dir, conn, mut rx) = syncing_tapped();
    let mut state = AppState::default();
    let mut applied = |keys: &[&str]| {
        let rows = keys
            .iter()
            .map(|k| Value::Array(vec![Value::Text((*k).to_owned()), Value::Null]))
            .collect();
        crate::features::sync::on_applied(&client.inner, 4, Value::Array(rows).encode());
        client.sync().settled().blocking_recv().unwrap();
        drained(&mut rx, &mut state);
        state.emoji.clone()
    };
    merged_entry(&conn, "emoji.tone", "9", wall_ms());
    merged_entry(&conn, "emoji.recent", "%%", wall_ms());
    let shown = applied(&["emoji.tone", "emoji.recent"]);
    assert_eq!(shown.tone, None);
    assert!(shown.recent.is_empty());
    assert_eq!(client.prefs().get::<String>("emoji.tone"), None);
    assert_eq!(client.prefs().get::<String>("emoji.recent"), None);
    let list = vec![
        RecentEntry::Custom([9; 16]),
        RecentEntry::Unicode("\u{1f600}".into()),
    ];
    merged_entry(&conn, "emoji.tone", "2", wall_ms());
    merged_entry(
        &conn,
        "emoji.recent",
        &crate::features::emoji::encode_recent(&list),
        wall_ms(),
    );
    let shown = applied(&["emoji.tone", "emoji.recent"]);
    assert_eq!(shown.tone, Some(dilla_emoji::Tone::MediumLight));
    assert_eq!(shown.recent, list);
    assert_eq!(
        client.sync().setting_records(),
        0,
        "applying records nothing"
    );
}

// ---- Fix round 5: a store holding a community group's messages, read with no network ----

/// The community, channel and group of [`seeded_community_store`].
pub(crate) const SEED_COMMUNITY: [u8; 16] = [8; 16];
pub(crate) const SEED_CHANNEL: [u8; 16] = [7; 16];
pub(crate) const SEED_GROUP: [u8; 16] = [10; 16];

/// When the seeded store's device was added, by its signed list.
pub(crate) const SEED_ADDED: i64 = 1_700_000_000;

/// A store whose core holds the active community group [`SEED_GROUP`] of [`SEED_CHANNEL`], with two own confirmed
/// messages: a root "the root message" and a thread reply to it, "a reply in the thread". Answers the store and the
/// root's id.
pub(crate) fn seeded_community_store() -> (Arc<Mutex<rusqlite::Connection>>, [u8; 16]) {
    let store = Arc::new(Mutex::new(rusqlite::Connection::open_in_memory().unwrap()));
    let mut core = dilla_core::client::ClientCore::open(store.clone()).unwrap();
    let signer = seed_signer();
    core.signup_begin(&[1; 16]).unwrap();
    core.signup_complete(&[2; 16], "dag", SEED_ADDED as u64, &signer)
        .unwrap();
    core.group_create(
        &SEED_GROUP,
        Some(&SEED_COMMUNITY),
        &SEED_CHANNEL,
        1,
        &signer,
    )
    .unwrap();
    core.group_registered(&SEED_GROUP, 1).unwrap();
    let mut send = |seq: u64, body: &str, thread: Option<[u8; 16]>| {
        send_own(&mut core, SEED_GROUP, seq, body, thread)
    };
    let root = send(1, "the root message", None);
    send(2, "a reply in the thread", Some(root));
    drop(core);
    (store, root)
}

/// Stores an own confirmed message `body` at `seq` in `group` (a reply in `thread`): its id.
pub(crate) fn send_own(
    core: &mut dilla_core::client::ClientCore,
    group: [u8; 16],
    seq: u64,
    body: &str,
    thread: Option<[u8; 16]>,
) -> [u8; 16] {
    use dilla_core::cbor::Encoder;
    let mut e = Encoder::new();
    e.array(5)
        .uint(0)
        .opt_bytes(None)
        .text(body)
        .array(0)
        .opt_bytes(thread.as_ref().map(|t| t.as_slice()));
    let prepared = core
        .send_prepare(&group, &e.into_vec(), 1_800_000_000)
        .unwrap();
    let msg = crate::sync::value::Rows::of(&prepared)
        .ok()
        .and_then(|rows| {
            rows.iter()
                .next()
                .and_then(|v| crate::sync::value::bin16(v).ok())
        })
        .expect("send_prepare answers [msg_id]");
    core.send_encrypt(&msg).unwrap();
    let mut answer = Encoder::new();
    answer
        .array(3)
        .uint(seq)
        .bytes(&[seq as u8; 32])
        .uint(1_800_000_000 + seq);
    core.send_confirm(&msg, &answer.into_vec()).unwrap();
    msg
}

/// The instance signer [`seeded_community_store`] signed up with (the Ed25519 base point).
pub(crate) fn seed_signer() -> [u8; 32] {
    let mut signer = [0x66; 32];
    signer[0] = 0x58;
    signer
}

/// What an offline client publishes, applied by the test ([`offline_inner`]).
pub(crate) struct Published(mpsc::UnboundedReceiver<Update>);

impl Published {
    /// Applies every change published so far to `state`.
    pub(crate) fn apply(&mut self, state: &mut AppState) {
        self.apply_each(state, |_| ());
    }

    /// [`Self::apply`], showing `seen` the state after each change.
    pub(crate) fn apply_each(&mut self, state: &mut AppState, mut seen: impl FnMut(&AppState)) {
        while let Ok(u) = self.0.try_recv() {
            if let Update::Apply(f) = u {
                f(state);
                seen(state);
            }
        }
    }
}

/// An offline client's [`Inner`] over `store` (no network), its snapshot `initial` for good (nothing applies what it
/// publishes unless the test does, [`Published::apply`]), its removal gate open (a ready's feed read has ended). Call
/// it inside a tokio runtime.
pub(crate) fn offline_inner(
    store: Arc<Mutex<rusqlite::Connection>>,
    initial: AppState,
) -> (Arc<Inner>, Published, tempfile::TempDir) {
    let (inner, published, dir) = offline_inner_closed(store, initial);
    open_removals(&inner);
    (inner, published, dir)
}

/// [`offline_inner`] whose gate is as a client starts: no ready's feed read has ended.
pub(crate) fn offline_inner_closed(
    store: Arc<Mutex<rusqlite::Connection>>,
    initial: AppState,
) -> (Arc<Inner>, Published, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let (tx, rx) = mpsc::unbounded_channel();
    let (core, api, engine) = offline_parts_on(store, tx.clone());
    let (state_tx, state_rx) = watch::channel(Arc::new(initial));
    // Kept: a dropped sender leaves the receiver's value, but the snapshot is read through it.
    std::mem::forget(state_tx);
    let inner = Arc::new(Inner {
        removals: Arc::new(Mutex::new(RemovalGate::with_owed(engine.removals_owed()))),
        link: offline_link(engine.clone(), tx.clone()),
        engine,
        api: api.clone(),
        updates: tx,
        state: state_rx,
        runtime: tokio::runtime::Handle::current(),
        prefs: Prefs::instance(dir.path()),
        drafts: Default::default(),
        upkeep: Upkeep::new(
            core,
            api,
            tokio::runtime::Handle::current(),
            [1; 16],
            [2; 16],
        ),
        self_removed: Arc::default(),
        blobs: Arc::default(),
        sync_applier: crate::features::sync::Applier::default(),
        sharer: Arc::default(),
        receiver: Arc::default(),
        soundboard: Arc::new(crate::features::soundboard::Runtime::new(
            crate::features::soundboard::clips::ClipStore::memory(),
        )),
        pictures: Arc::new(crate::features::avatars::cache::ImageCache::memory()),
        avatars: Arc::default(),
        emoji: Arc::default(),
        previews: Arc::default(),
        pins_waiting: Arc::default(),
        returned: Default::default(),
        searches: Arc::default(),
        purges: Default::default(),
        settled_removals: Default::default(),
        session_warnings: Default::default(),
        taps: Taps::default(),
    });
    (inner, Published(rx), dir)
}

/// The app state of a ready account listing [`SEED_COMMUNITY`] and its text channel [`SEED_CHANNEL`].
pub(crate) fn seeded_state() -> AppState {
    AppState {
        account: crate::state::AccountState {
            phase: AccountPhase::Ready,
            user_id: Some(UserId([2; 16])),
            device_id: Some(DeviceId([1; 16])),
            ..Default::default()
        },
        communities: vec![crate::state::channels::Community {
            id: CommunityId(SEED_COMMUNITY),
            name: String::new(),
            owner: UserId([2; 16]),
            policy_version: 1,
        }],
        channels: vec![Channel {
            id: ChannelId(SEED_CHANNEL),
            community_id: CommunityId(SEED_COMMUNITY),
            kind: 0,
            mode: 0,
            name: String::new(),
            topic: String::new(),
            parent_id: None,
            position: 0,
            slowmode: 0,
            text_group_id: Some(GroupId(SEED_GROUP)),
            group: crate::state::channels::ChannelGroupState::None,
            private: false,
        }],
        ..AppState::default()
    }
}

/// The publisher's gate holds `group` (a feed read failed: [`Update::RemovalsUnread`]).
pub(crate) fn hold_removals(inner: &Inner, group: [u8; 16]) {
    gate(&inner.removals).unread(group, crate::sync::removals::not_read_yet());
}

/// `group`'s feed was read ([`Update::RemovalsCleared`]).
pub(crate) fn clear_removals(inner: &Inner, group: [u8; 16]) {
    gate(&inner.removals).cleared(&group);
}

/// Task 1c: the one rule every reader of stored messages asks ([`stored_access`]). A gone row shows nothing; any other
/// row is held while the gate holds it and waits while a ready's read is in flight; a community group also waits until
/// the first ready's read has ended. The state decides nothing else: a resyncing (3) or joining (1) row reads.
#[test]
fn the_stored_messages_rule() {
    let g = [10u8; 16];
    let row = |community: Option<[u8; 16]>, state| GroupRow {
        group_id: g,
        kind: 0,
        community_id: community,
        target_id: [7; 16],
        state,
        epoch: 1,
        next_seq: 1,
        proposals_pending: 0,
        pending_commit: false,
    };
    let community = Some([8; 16]);
    // The server [8; 16] and its channel [7; 16] with this group, listed.
    let listed = seeded_state();
    let mut gate = RemovalGate::default();
    assert_eq!(
        stored_access(&row(community, 2), &gate, &listed),
        StoredAccess::Wait,
        "no ready's feed read yet"
    );
    assert_eq!(
        stored_access(&row(None, 2), &gate, &listed),
        StoredAccess::Read,
        "a DM has no feed"
    );
    let (generation, started) = gate.start();
    assert_eq!(
        stored_access(&row(None, 2), &gate, &listed),
        StoredAccess::Wait
    );
    assert!(gate.read(generation, (started, HashMap::new())));
    for state in [0, 1, 2, 3] {
        assert_eq!(
            stored_access(&row(community, state), &gate, &listed),
            StoredAccess::Read,
            "state {state}"
        );
    }
    assert_eq!(
        stored_access(&row(community, 4), &gate, &listed),
        StoredAccess::Held
    );
    assert_eq!(
        stored_access(&row(None, 4), &gate, &listed),
        StoredAccess::Held
    );
    gate.hold(g);
    assert_eq!(
        stored_access(&row(community, 3), &gate, &listed),
        StoredAccess::Held
    );
    gate.cleared(&g);
    assert_eq!(
        stored_access(&row(community, 3), &gate, &listed),
        StoredAccess::Read
    );
    // Out of the server (left, kicked, banned), or its channel no longer listed with this group: held.
    let mut out = listed.clone();
    out.communities.clear();
    assert_eq!(
        stored_access(&row(community, 2), &gate, &out),
        StoredAccess::Held
    );
    let mut hidden = listed.clone();
    hidden.channels.clear();
    assert_eq!(
        stored_access(&row(community, 2), &gate, &hidden),
        StoredAccess::Held
    );
    let mut moved = listed.clone();
    moved.channels[0].text_group_id = Some(GroupId([11; 16]));
    assert_eq!(
        stored_access(&row(community, 2), &gate, &moved),
        StoredAccess::Held
    );
    assert_eq!(
        stored_access(&row(None, 2), &gate, &out),
        StoredAccess::Read,
        "a DM is in no server"
    );
}

/// Fix round 5: an external join over a gone row (state 4 → 1, its history kept) is held while it joins, by the mark
/// its stage set ([`crate::sync::RemovalsOwed::activating`]), before any hold reaches the gate.
#[test]
fn a_gone_row_staged_joining_is_held_before_any_hold_reaches_the_gate() {
    let (store, _) = seeded_community_store();
    let mut core = dilla_core::client::ClientCore::open(store.clone()).unwrap();
    let set_state = |state: u8| {
        store
            .lock()
            .unwrap()
            .execute(
                "UPDATE app_groups SET state=?2 WHERE group_id=?1",
                rusqlite::params![SEED_GROUP.as_slice(), state],
            )
            .unwrap();
    };
    set_state(4);
    let owed = crate::sync::RemovalsOwed::default();
    let mut gate = RemovalGate::with_owed(owed.clone());
    let (generation, started) = gate.start();
    gate.read(generation, (started, HashMap::new()));
    let listed = seeded_state();
    let ((), turned) = owed.activating(&mut core, |_| vec![SEED_GROUP], |_| set_state(1));
    assert_eq!(turned, vec![SEED_GROUP]);
    let row = crate::sync::GroupRow::decode_one(&core.group_row(&SEED_GROUP).unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(row.state, 1);
    assert_eq!(stored_access(&row, &gate, &listed), StoredAccess::Held);
    // Active, its mark still set (no feed read yet): still held.
    set_state(2);
    let row = crate::sync::GroupRow::decode_one(&core.group_row(&SEED_GROUP).unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(stored_access(&row, &gate, &listed), StoredAccess::Held);
}

/// Final review O1: a ready whose group rows cannot be read answers nothing, so no stored message is shown on its word. The
/// rows are read again by themselves, and the gate opens on that answer.
#[tokio::test(start_paused = true)]
async fn a_ready_that_cannot_read_the_groups_keeps_the_gate_closed() {
    let (store, _) = seeded_community_store();
    let (mut p, mut rx, state, _core, engine) = offline_publisher_on(store.clone());
    let (_inner, _dir) = inner_of(&p, state);
    let rename = |sql: &str| store.lock().unwrap().execute_batch(sql).unwrap();
    // Waiting for a resync: its read answers without an instance.
    rename("UPDATE app_groups SET state=3; ALTER TABLE app_groups RENAME TO app_groups_gone");
    p.removals_due = true;
    p.load_structure();
    let mut read = async |within: u64| {
        tokio::time::timeout(Duration::from_secs(within), async {
            loop {
                if let Update::RemovalsRead { answers, .. } = rx.recv().await.unwrap() {
                    return answers.1;
                }
            }
        })
        .await
        .ok()
    };
    assert!(read(60).await.is_none(), "an answer without the rows");
    assert!(gate(&p.removals).pending.is_some());
    rename("ALTER TABLE app_groups_gone RENAME TO app_groups");
    let answers = read(600).await.expect("the rows are read again");
    assert!(
        matches!(answers.get(&SEED_GROUP), Some(FeedFailure::Transient(_))),
        "{answers:?}"
    );
    engine.stop();
}

/// A ready's read of every removal feed ended with nothing unread ([`Update::RemovalsRead`]): the gate opens.
pub(crate) fn open_removals(inner: &Inner) {
    let mut g = gate(&inner.removals);
    let (generation, started) = g.start();
    g.read(generation, (started, HashMap::new()));
}

/// A ready's read of every removal feed starts (a reconnect): every group waits until [`open_removals`].
pub(crate) fn await_removals(inner: &Inner) {
    gate(&inner.removals).start();
}

/// The snapshots `inner` reads.
pub(crate) fn state_of(inner: &Inner) -> watch::Receiver<Arc<AppState>> {
    inner.state.clone()
}

/// Task 1c: a channel whose group needs a resync (state 3: an apply failed, the membership was lost, a resync was
/// discarded) keeps the timeline its read feed covers; it is not blanked until the next ready.
#[tokio::test]
async fn a_channel_needing_a_resync_keeps_its_timeline() {
    let (store, _) = seeded_community_store();
    let (mut p, _rx, _state, _core, _engine) = offline_publisher_on(store.clone());
    p.state = seeded_state();
    {
        let mut g = gate(&p.removals);
        let (generation, started) = g.start();
        g.read(generation, (started, HashMap::new()));
    }
    store
        .lock()
        .unwrap()
        .execute(
            "UPDATE app_groups SET state=3 WHERE group_id=?1",
            [SEED_GROUP.as_slice()],
        )
        .unwrap();
    p.refresh_channels(&HashSet::from([SEED_CHANNEL])).await;
    let shown = p
        .state
        .timelines
        .get(&ChannelId(SEED_CHANNEL))
        .map(|t| t.bodies().join("|"));
    assert!(
        shown
            .as_deref()
            .is_some_and(|b| b.contains("the root message")),
        "{shown:?}"
    );
}

/// Puts in `s` something of each kind a channel shows of its stored messages: a timeline, a pin, a mention row, a
/// search hit, a thread summary and list (root `root`).
pub(crate) fn show_stored(s: &mut AppState, c: ChannelId, root: MessageId) {
    use crate::state::messages::{PinnedItem, Timeline};
    use crate::state::search::SearchHit;
    use crate::state::threads::ThreadSummary;
    use crate::state::unread::MentionRow;
    s.timelines.insert(
        c,
        Timeline {
            channel_id: c,
            group: Default::default(),
            items: Vec::new(),
            has_earlier: false,
        },
    );
    s.messages.pins.insert(
        c,
        vec![PinnedItem {
            msg_id: root,
            seq: 1,
            sender_user: None,
            excerpt: "pinned".into(),
            pinned_by: UserId([1; 16]),
            pinned_seq: 2,
            ts: 0,
            thread_root: None,
        }],
    );
    s.mentions.rows.push(MentionRow {
        channel: c,
        community: None,
        seq: 1,
        msg_id: root,
        thread_root: None,
        sender: UserId([1; 16]),
        ts: 0,
        unread: true,
        excerpt: "a mention".into(),
    });
    s.search.hits.push(SearchHit {
        channel: c,
        community: None,
        seq: 1,
        snippet: "a hit".into(),
        author: None,
        ts: None,
        thread_root: None,
    });
    s.threads.summaries.insert(
        c,
        HashMap::from([(
            root,
            ThreadSummary {
                count: 1,
                last_ts: 0,
                unread: 0,
                mentions: 0,
            },
        )]),
    );
    s.threads.list.insert(c, Vec::new());
}

/// Opens the thread `root` of `channel` in `s`, with replies shown.
pub(crate) fn open_thread_of(s: &mut AppState, channel: ChannelId, root: MessageId) {
    use crate::state::threads::{OpenThread, ThreadData};
    s.threads.open = Some(OpenThread { channel, root });
    s.threads.threads.insert(
        root,
        ThreadData {
            channel,
            root: None,
            replies: Vec::new(),
            has_earlier: true,
            count: 3,
        },
    );
}

/// Task 1c: a held group's take-down clears everything shown of its stored messages: the timeline, pins, mention rows,
/// search hits, thread summaries and list, and the open thread's replies. Another channel's are left.
#[test]
fn a_take_down_clears_everything_shown_of_the_channel() {
    let (held, other) = (ChannelId([7; 16]), ChannelId([9; 16]));
    let root = MessageId([3; 16]);
    let mut s = AppState::default();
    for c in [held, other] {
        show_stored(&mut s, c, root);
    }
    open_thread_of(&mut s, held, root);
    take_down_stored(&mut s, held);
    assert!(!s.timelines.contains_key(&held) && s.timelines.contains_key(&other));
    assert!(!s.messages.pins.contains_key(&held) && s.messages.pins.contains_key(&other));
    assert!(s.mentions.rows.iter().all(|r| r.channel == other) && s.mentions.rows.len() == 1);
    assert!(s.search.hits.iter().all(|h| h.channel == other) && s.search.hits.len() == 1);
    assert!(!s.threads.summaries.contains_key(&held) && s.threads.summaries.contains_key(&other));
    assert!(!s.threads.list.contains_key(&held) && s.threads.list.contains_key(&other));
    assert_eq!(
        s.threads.threads[&root].count, 0,
        "the open thread shows nothing of it"
    );
    assert!(s.threads.threads[&root].replies.is_empty());
}

/// Task 1c fix round 1: the gate's release counter ([`RemovalGate::released`]) moves only when a group is let go: a
/// read clearing a group nothing held (every applied message of a community group reads its feed) moves it not, so the
/// mentions inbox and the tracked threads are not read again for it.
#[test]
fn only_a_real_release_moves_the_gate() {
    let (g, h) = ([3u8; 16], [4u8; 16]);
    let mut gate = RemovalGate::default();
    let (generation, started) = gate.start();
    let at = gate.released;
    assert!(gate.read(generation, (started, HashMap::new())));
    assert_ne!(gate.released, at, "the first read ends the wait");
    let at = gate.released;
    gate.cleared_by_read(&g, false);
    assert_eq!(
        gate.released, at,
        "a readable group's read releases nothing"
    );
    gate.cleared_by_read(&g, true);
    assert_ne!(
        gate.released, at,
        "a read that took the owed mark off releases"
    );
    gate.hold(g);
    let at = gate.released;
    gate.cleared_by_read(&g, false);
    assert_ne!(gate.released, at, "a held group's read releases");
    // A ready's read: the newest ends the wait; an older one releases only what it lets go.
    let (old, old_started) = gate.start();
    let (newest, started) = gate.start();
    let at = gate.released;
    assert!(!gate.read(old, (old_started, HashMap::new())));
    assert_eq!(gate.released, at, "an older read with nothing let go");
    assert!(gate.read(newest, (started, transient(&[h]))));
    assert_ne!(gate.released, at);
    // A retry: only a group leaving the unread set releases.
    gate.hold(g);
    let (_, at_tick, groups) = gate.next_retry().unwrap();
    let at = gate.released;
    gate.retried(&groups, (at_tick, transient(&[g, h])));
    assert_eq!(gate.released, at, "still unread");
    let (_, at_tick, groups) = gate.next_retry().unwrap();
    gate.retried(&groups, (at_tick, transient(&[h])));
    assert_ne!(gate.released, at, "g read");
}

/// Task 1c fix round 1: the publisher reads the mentions inbox again on a real release only
/// ([`Update::RemovalsCleared`]): an applied message's feed read in a readable group does not reset the inbox.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mentions_reload_only_on_a_real_release() {
    let (mut p, rx, _state_rx, _core, _engine) = offline_publisher();
    let (inner, mut published, _dir) = offline_inner(
        Arc::new(Mutex::new(rusqlite::Connection::open_in_memory().unwrap())),
        seeded_state(),
    );
    p.removals = inner.removals.clone();
    let _ = p.inner.set(Arc::downgrade(&inner));
    let updates = p.updates.clone();
    tokio::spawn(p.run(rx));
    let g = [0x31u8; 16];
    // A reload asks the publisher to begin it ([`Inner::publish_settled`] on the inner's channel).
    let reloads = |published: &mut Published| {
        let mut n = 0;
        while let Ok(u) = published.0.try_recv() {
            if matches!(u, Update::ApplyPublished(..)) {
                n += 1;
            }
        }
        n
    };
    let settle = || async {
        let (tx, rx) = oneshot::channel();
        updates
            .send(Update::ApplyPublished(Box::new(|_| {}), tx))
            .unwrap();
        let _ = rx.await;
        tokio::time::sleep(Duration::from_millis(300)).await;
    };
    updates.send(Update::RemovalsCleared(g, false)).unwrap();
    settle().await;
    assert_eq!(reloads(&mut published), 0, "nothing was released");
    hold_removals(&inner, g);
    updates.send(Update::RemovalsCleared(g, false)).unwrap();
    settle().await;
    assert_eq!(reloads(&mut published), 1, "the held group was released");
    updates.send(Update::RemovalsCleared(g, true)).unwrap();
    settle().await;
    assert_eq!(reloads(&mut published), 1, "its owed mark was taken off");
}

/// Final review (I1): a release of the gate is a change for the newest search, whose hits were kept back or left the list
/// while a group could not be read; a clearing that releases nothing is none.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_search_is_read_again_when_the_gate_releases() {
    let (mut p, rx, _state_rx, _core, _engine) = offline_publisher();
    let (inner, _published, _dir) = offline_inner(
        Arc::new(Mutex::new(rusqlite::Connection::open_in_memory().unwrap())),
        seeded_state(),
    );
    p.removals = inner.removals.clone();
    let _ = p.inner.set(Arc::downgrade(&inner));
    let updates = p.updates.clone();
    tokio::spawn(p.run(rx));
    let g = [0x31u8; 16];
    let cleared = || async {
        updates.send(Update::RemovalsCleared(g, false)).unwrap();
        // The batch after it is applied once it has ended.
        for _ in 0..2 {
            let (tx, rx) = oneshot::channel();
            updates
                .send(Update::ApplyPublished(Box::new(|_| {}), tx))
                .unwrap();
            let _ = rx.await;
        }
    };
    let before = inner.searches().changes();
    cleared().await;
    assert_eq!(inner.searches().changes(), before, "nothing was released");
    hold_removals(&inner, g);
    cleared().await;
    assert_eq!(inner.searches().changes(), before + 1);
}

/// Whether `s` shows nothing of `channel`'s stored messages ([`show_stored`], [`open_thread_of`] with `root`).
pub(crate) fn nothing_shown_of(s: &AppState, channel: ChannelId, root: MessageId) -> bool {
    !s.timelines.contains_key(&channel)
        && !s.messages.pins.contains_key(&channel)
        && s.mentions.rows.iter().all(|r| r.channel != channel)
        && s.search.hits.iter().all(|h| h.channel != channel)
        && !s.threads.summaries.contains_key(&channel)
        && !s.threads.list.contains_key(&channel)
        && s.threads.threads[&root].count == 0
        && s.threads.threads[&root].replies.is_empty()
}

/// A structure read listing [`seeded_state`]'s server and channel, less what `drop` leaves out.
fn seeded_loaded(server: bool, channel: bool) -> Loaded {
    let s = seeded_state();
    Loaded {
        communities: if server { s.communities } else { Vec::new() },
        channels: if server && channel {
            s.channels
        } else {
            Vec::new()
        },
        members: HashMap::new(),
        private: HashMap::new(),
        unread: HashSet::new(),
        due: None,
    }
}

/// Task 1c fix round 2: a structure read that no longer lists a server (left, kicked, banned), or lists the server
/// without a channel (deleted, no longer visible), takes down everything its channels show of their stored messages:
/// timeline, pins, mention rows, search hits and thread data. A channel still listed keeps what it shows.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_structure_read_without_a_server_or_channel_takes_down_what_it_showed() {
    let channel = ChannelId(SEED_CHANNEL);
    let root = MessageId([3; 16]);
    for (server, kept, why) in [
        (false, false, "the server is no longer listed"),
        (true, false, "the channel was deleted"),
        (true, true, "still listed"),
    ] {
        // The group is held (a store without it would be taken down as gone): the read gate is open.
        let (store, _) = seeded_community_store();
        let (mut p, _rx, _state_rx, _core, _engine) = offline_publisher_on(store);
        {
            let mut g = gate(&p.removals);
            let (generation, started) = g.start();
            g.read(generation, (started, HashMap::new()));
        }
        p.state = seeded_state();
        show_stored(&mut p.state, channel, root);
        open_thread_of(&mut p.state, channel, root);
        let seq = p.structure.start();
        assert!(p.structure.lands(seq));
        p.on_loaded(seeded_loaded(server, kept)).await;
        if kept {
            assert!(
                p.state.mentions.rows.iter().any(|r| r.channel == channel),
                "{why}"
            );
            assert!(
                p.state.search.hits.iter().any(|h| h.channel == channel),
                "{why}"
            );
            assert!(p.state.messages.pins.contains_key(&channel), "{why}");
        } else {
            assert!(nothing_shown_of(&p.state, channel, root), "{why}");
        }
    }
}

/// An [`Inner`] wired to the publisher `p` (its updates, gate, engine and the snapshots `state`), as the client builds
/// it: what `inner` publishes, `p`'s loop applies.
fn inner_of(
    p: &Publisher,
    state: watch::Receiver<Arc<AppState>>,
) -> (Arc<Inner>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let inner = Arc::new(Inner {
        removals: p.removals.clone(),
        link: p.link.clone(),
        engine: p.engine.clone(),
        api: p.api.clone(),
        updates: p.updates.clone(),
        state,
        runtime: tokio::runtime::Handle::current(),
        prefs: Prefs::instance(dir.path()),
        drafts: Default::default(),
        upkeep: Upkeep::new(
            p.core.clone(),
            p.api.clone(),
            tokio::runtime::Handle::current(),
            [1; 16],
            [2; 16],
        ),
        self_removed: Arc::default(),
        blobs: Arc::default(),
        sync_applier: crate::features::sync::Applier::default(),
        sharer: Arc::default(),
        receiver: Arc::default(),
        soundboard: Arc::new(crate::features::soundboard::Runtime::new(
            crate::features::soundboard::clips::ClipStore::memory(),
        )),
        pictures: Arc::new(crate::features::avatars::cache::ImageCache::memory()),
        avatars: Arc::default(),
        emoji: Arc::default(),
        previews: Arc::default(),
        pins_waiting: Arc::default(),
        returned: Default::default(),
        searches: Arc::default(),
        purges: Default::default(),
        settled_removals: Default::default(),
        session_warnings: Default::default(),
        taps: Taps::default(),
    });
    let _ = p.inner.set(Arc::downgrade(&inner));
    (inner, dir)
}

/// Task 1c fix round 2: a reader that skipped a group because its channel was not listed yet (the mentions inbox before
/// the first structure read) reads it again when the list lands, with no release of the gate: the newly listed channel
/// moves the release counter.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mentions_of_a_server_listed_later_appear_without_a_release() {
    let (store, _) = seeded_community_store();
    // The root is made another member's mention of this account (the core lists no own message).
    store
        .lock()
        .unwrap()
        .execute(
            "UPDATE app_messages SET sender_user=?2, mention=1 WHERE group_id=?1 AND thread_id IS NULL",
            rusqlite::params![SEED_GROUP.as_slice(), [5u8; 16].as_slice()],
        )
        .unwrap();
    let (mut p, rx, mut state_rx, _core, _engine) = offline_publisher_on(store);
    {
        let mut g = gate(&p.removals);
        let (generation, started) = g.start();
        g.read(generation, (started, HashMap::new()));
    }
    let mut unlisted = seeded_state();
    unlisted.communities.clear();
    unlisted.channels.clear();
    p.state = unlisted;
    let (inner, _dir) = inner_of(&p, state_rx.clone());
    let seq = p.structure.start();
    let updates = p.updates.clone();
    tokio::spawn(p.run(rx));
    crate::features::mentions::Mentions::of(inner.clone())
        .load()
        .await
        .unwrap()
        .unwrap();
    assert!(
        state_rx.borrow_and_update().mentions.rows.is_empty(),
        "not listed: nothing shown"
    );
    let released = inner.removals_released();
    updates
        .send(Update::Loaded(seq, Box::new(seeded_loaded(true, true))))
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if !state_rx.borrow_and_update().mentions.rows.is_empty() {
                break;
            }
            state_rx.changed().await.unwrap();
        }
    })
    .await
    .expect("the mention appears once its server is listed");
    assert_ne!(inner.removals_released(), released);
    assert_eq!(
        state_rx.borrow().mentions.rows[0].excerpt,
        "the root message"
    );
}

/// A gated group (a community group whose removal feeds were not read yet) moves no read marker: its messages are not
/// shown, so they are not read; a gone row and a released group differ.
#[test]
fn a_gated_group_does_not_move_the_read_marker() {
    let row = |state| GroupRow {
        group_id: [1; 16],
        kind: 1,
        community_id: None,
        target_id: [7; 16],
        state,
        epoch: 1,
        next_seq: 5,
        proposals_pending: 0,
        pending_commit: false,
    };
    let state = AppState::default();
    let mut gate = RemovalGate::default();
    // A DM group is readable; a gone row is not.
    assert!(!read_blocked(&row(2), &gate, &state));
    assert!(read_blocked(&row(4), &gate, &state));
    // A group the gate holds is not read until its release.
    gate.unread.insert([1; 16]);
    assert!(read_blocked(&row(2), &gate, &state));
    gate.unread.clear();
    assert!(!read_blocked(&row(2), &gate, &state));
}

/// Copilot round (PR #294): what `refresh_channels` read for a channel is asked again just before the loop publishes
/// ([`Publisher::take_down_held`]): a group held while the reads waited on the core is taken down, a readable one kept.
#[tokio::test]
async fn a_group_held_during_the_refresh_reads_is_taken_down_before_the_publish() {
    let channel = ChannelId(SEED_CHANNEL);
    let root = MessageId([3; 16]);
    let (store, _) = seeded_community_store();
    let (mut p, _rx, _state_rx, _core, engine) = offline_publisher_on(store);
    {
        let mut g = gate(&p.removals);
        let (generation, started) = g.start();
        g.read(generation, (started, HashMap::new()));
    }
    p.state = seeded_state();
    show_stored(&mut p.state, channel, root);
    open_thread_of(&mut p.state, channel, root);
    let rows = engine.groups().await;
    let channels = HashSet::from([SEED_CHANNEL]);
    p.take_down_held(&channels, &rows);
    assert!(p.state.timelines.contains_key(&channel), "readable: kept");
    // A hold lands while the reads wait (a feed read failed, or the engine marked the group owed).
    gate(&p.removals).unread(SEED_GROUP, crate::sync::removals::not_read_yet());
    p.take_down_held(&channels, &rows);
    assert!(nothing_shown_of(&p.state, channel, root));
}

/// The structure read's retry waits 1 s, then doubles each time to 30 s.
#[test]
fn the_structure_retry_backs_off_from_1_s_to_30_s() {
    let mut delay = 0;
    let mut seen = Vec::new();
    for _ in 0..8 {
        delay = structure_retry_delay_ms(delay);
        seen.push(delay);
    }
    assert_eq!(
        seen,
        [1_000, 2_000, 4_000, 8_000, 16_000, 30_000, 30_000, 30_000]
    );
}
