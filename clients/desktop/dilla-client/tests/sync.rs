//! The sync engine against a real dillad (dilla-testhost): two Rust clients in one channel exchange messages, a client
//! that was away catches up exactly once and in order, and unread counts follow what arrives and what is read.
//!
//! Needs `target/dilla-testhost` (`go build -o target/dilla-testhost ./cmd/dilla-testhost`, or `DILLA_TESTHOST`) and
//! the WASI core (`DILLA_CORE_WASI`, else `target/wasm32-wasip1/release/dilla_core_wasi.wasm`); the tests are
//! `#[ignore]`d so a plain `cargo test` needs no Go toolchain (the desktop-gpui CI job has one and runs them on Linux with
//! `cargo test -p dilla-client --test sync -- --ignored`).
//!
//! Every account is made the way the app makes one: a sign-up from the client core's own identity (the instance's
//! bootstrap invite), its device list published, an authenticator app enrolled over the real `/v1/auth/totp/*` routes
//! (every account owes a second factor before a session opens the gateway). The community, its channel and the
//! invite are set up through the testkit's `HttpDs` on the sign-up session; the stored session is then cleared, so each
//! `Client` establishes its own from the device key.

use std::time::{Duration, Instant};

use dilla_client::Client;
use dilla_client::http::routes::{self as r, NoBody};
use dilla_client::http::{AuthToken, ReqwestHttp};
use dilla_client::seams::Http;
use dilla_client::state::{AppState, ChannelId, TimelineItemState, UserId};
use dilla_client::testing::host::{
    Host, Person, clear_session, community, hex, sign_up, start, start_host, wait_for,
};

/// Two people in one community, signed up, set up and with their sessions cleared.
async fn two_people(tag: &str) -> (Host, Person, Person, [u8; 16]) {
    let host = tokio::task::spawn_blocking({
        let tag = tag.to_owned();
        move || start_host(&tag, "127.0.0.1:0", None)
    })
    .await
    .unwrap();
    let invite = host.invites.last().unwrap().clone();
    let a = sign_up(&host, &invite, "alice", "alice", tag).await;
    let b = sign_up(&host, &invite, "bob", "bob", tag).await;
    let (host, a, b, c) = tokio::task::spawn_blocking(move || {
        let c = community(&host, &a, "gpui", &[&b]);
        clear_session(&a);
        clear_session(&b);
        (host, a, b, c)
    })
    .await
    .unwrap();
    (host, a, b, c)
}

async fn general(client: &Client, community: [u8; 16]) -> ChannelId {
    let s = wait_for(client, Duration::from_secs(30), "the channel list", |s| {
        s.channel_named(dilla_client::state::CommunityId(community), "general")
            .is_some()
    })
    .await;
    s.channel_named(dilla_client::state::CommunityId(community), "general")
        .unwrap()
        .id
}

/// Both clients hold the channel's group: `a` registers it, `b` joins it, and `a` has applied `b`'s join.
async fn both_in(a: &Client, b: &Client, channel: ChannelId) {
    a.open_channel(channel)
        .await
        .unwrap()
        .expect("a opens the channel");
    b.open_channel(channel)
        .await
        .unwrap()
        .expect("b joins the channel");
}

fn bodies_from(s: &AppState, channel: ChannelId, author: [u8; 16]) -> Vec<String> {
    s.timelines
        .get(&channel)
        .map(|t| {
            t.items
                .iter()
                .filter(|i| {
                    i.state == TimelineItemState::Ok && i.sender_user == Some(UserId(author))
                })
                .map(|i| i.body.clone())
                .collect()
        })
        .unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn two_devices_exchange_text() {
    let (_host, pa, pb, c) = two_people("exchange").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let channel = general(&a, c).await;
    general(&b, c).await;
    both_in(&a, &b, channel).await;
    // Both show the channel, as the app does once a person looks at it. A message whose sender's list this device has not
    // read yet is held until a trust pass reads it, and after a ready the passes nobody waits for stay back until the
    // open page is shown, or `PAGE_WAIT` (5 s) long: with no page open, b would show a's message only at that bound.
    a.open_page(channel);
    b.open_page(channel);

    a.send_text(channel, "hello from gpui".into())
        .await
        .unwrap()
        .expect("queued");
    let sent = Instant::now();
    // Well inside `PAGE_WAIT`: a message held for the page's sake would show only at that bound.
    let s = wait_for(&b, Duration::from_secs(3), "b to show a's message", |s| {
        bodies_from(s, channel, pa.user_id) == ["hello from gpui"]
    })
    .await;
    assert!(sent.elapsed() <= Duration::from_secs(3));
    let item = s.timelines[&channel]
        .items
        .iter()
        .find(|i| i.body == "hello from gpui")
        .unwrap();
    assert_eq!(
        item.sender_user,
        Some(UserId(pa.user_id)),
        "a is the author"
    );
    assert!(!item.own);
    // And a sees its own message confirmed (stored, with a seq), once.
    wait_for(
        &a,
        Duration::from_secs(5),
        "a's message to be stored",
        |s| {
            s.timelines.get(&channel).is_some_and(|t| {
                t.items
                    .iter()
                    .filter(|i| i.body == "hello from gpui")
                    .count()
                    == 1
                    && t.items
                        .iter()
                        .any(|i| i.body == "hello from gpui" && i.own && i.seq.is_some())
            })
        },
    )
    .await;
    // The way back: b answers, a reads it.
    b.send_text(channel, "hello from b".into())
        .await
        .unwrap()
        .expect("queued");
    wait_for(&a, Duration::from_secs(5), "a to show b's message", |s| {
        s.timelines
            .get(&channel)
            .is_some_and(|t| t.items.iter().any(|i| i.body == "hello from b" && !i.own))
    })
    .await;
}

/// Controller ruling: a session the instance stops taking (here: expired on its clock) is re-established from the
/// device key and the gateway started again on it; the account is not signed out.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn expired_session_reauthenticates() {
    use dilla_client::state::{AccountPhase, ConnectionStatus};
    let (host, pa, pb, c) = two_people("reauth").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let channel = general(&a, c).await;
    general(&b, c).await;
    both_in(&a, &b, channel).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    a.disconnect();
    // Past every session lifetime on the instance's clock.
    let advanced = reqwest::Client::new()
        .post(format!("{}/debug/clock", host.control))
        .header("content-type", "application/json")
        .body(r#"{"seconds":3456000}"#)
        .send()
        .await
        .unwrap();
    assert!(
        advanced.status().is_success(),
        "clock: {}",
        advanced.status()
    );
    a.reconnect();
    let s = wait_for(&a, Duration::from_secs(30), "a online again", |s| {
        s.connection.status == ConnectionStatus::Online || s.account.phase != AccountPhase::Ready
    })
    .await;
    assert_eq!(s.account.phase, AccountPhase::Ready, "not signed out");
    // The new session carries traffic: a's post reaches b.
    a.send_text(channel, "after the renewal".into())
        .await
        .unwrap()
        .expect("queued");
    wait_for(&b, Duration::from_secs(20), "b to read it", |s| {
        bodies_from(s, channel, pa.user_id) == ["after the renewal"]
    })
    .await;
}

/// Fix round 2 (N1): a start that fails, called straight from an async task, answers its error instead of panicking
/// (the runtime it built is shut down in the background, never dropped there). The store is signed up and its session
/// cleared, so the start reaches the network: the server it names does not answer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn start_offline_from_an_async_task_is_an_error() {
    let (_host, pa, _pb, _c) = two_people("offline").await;
    let mut cfg = pa.cfg.clone();
    cfg.server = url::Url::parse("http://127.0.0.1:9").unwrap();
    let started = Client::start(cfg, pa.kc.clone());
    assert!(
        matches!(started, Err(dilla_client::ClientError::Network(_))),
        "{:?}",
        started.err()
    );
}

/// Task 28 item 23: a running client answers the instance it serves (the desktop's step-up and factor screens read it
/// from the client, not from a registry keyed by the client's address).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_client_answers_its_instance() {
    let (_host, pa, _pb, _c) = two_people("instance").await;
    let a = Client::start(pa.cfg.clone(), pa.kc.clone()).expect("a starts");
    let cfg = a.instance();
    assert_eq!(cfg.id, pa.cfg.id);
    assert_eq!(cfg.server, pa.cfg.server);
    assert_eq!(cfg.data_dir, pa.cfg.data_dir);
}

/// Fix round 1: the instance's session sweep closes a live connection 4004 (not resumable) whose session no longer
/// resolves: deleted, pruned or past its hard expiry (protocol/02 § Device sessions item 6, internal/gateway/heartbeat.go
/// `sweepSessions`). As controller.ts `onRevokedSocket` does, the client establishes a new session from the device key
/// and carries on; only a device whose challenge is refused would be signed out.
///
/// The session rows are deleted and the clock moved one second (one liveness tick, which runs the sweep) while the
/// connection is up: a clock jump past the expiry itself trips the heartbeat deadline first, and the reconnect then
/// meets 4003 at identify (`expired_session_reauthenticates` covers that path).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn live_expiry_sweep_reauthenticates() {
    use dilla_client::state::{AccountPhase, ConnectionStatus};
    let (host, pa, pb, c) = two_people("sweep").await;
    // Called straight from the async test: start must not panic inside a runtime (fix round 1, ruling 3).
    let a = Client::start(pa.cfg.clone(), pa.kc.clone()).expect("a starts from inside a runtime");
    let b = start(&pb).await;
    let channel = general(&a, c).await;
    general(&b, c).await;
    both_in(&a, &b, channel).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(
        a.state().borrow().connection.status,
        ConnectionStatus::Online
    );
    let readies = a.state().borrow().connection.readies;
    // Every session of a's device goes (the sign-up session's token still authorises the delete).
    let base = url::Url::parse(&host.public).unwrap();
    ReqwestHttp::new(base, AuthToken::new(pa.token.as_str()))
        .unwrap()
        .call::<r::DeleteSessions>(&[&hex(&pa.device_id)], NoBody)
        .await
        .expect("sessions deleted");
    // One liveness tick on the instance's clock, with a still connected: its sweep closes the socket 4004.
    let advanced = reqwest::Client::new()
        .post(format!("{}/debug/clock", host.control))
        .header("content-type", "application/json")
        .body(r#"{"seconds":1,"sweep":true}"#)
        .send()
        .await
        .unwrap();
    assert!(
        advanced.status().is_success(),
        "clock: {}",
        advanced.status()
    );
    // The sweep cuts a's socket and a comes back on a renewed session: a new ready (the renewal can be quicker than
    // the published "connecting" in between, so the count is the proof, not that transient state).
    let s = wait_for(
        &a,
        Duration::from_secs(40),
        "a's ready on a renewed session",
        |s| {
            (s.connection.readies > readies && s.connection.status == ConnectionStatus::Online)
                || s.account.phase != AccountPhase::Ready
        },
    )
    .await;
    assert_eq!(s.account.phase, AccountPhase::Ready, "a is not signed out");
    wait_for(&b, Duration::from_secs(40), "b online again", |s| {
        s.connection.status == ConnectionStatus::Online && s.account.phase == AccountPhase::Ready
    })
    .await;
    a.send_text(channel, "after the sweep".into())
        .await
        .unwrap()
        .expect("queued");
    wait_for(&b, Duration::from_secs(20), "b to read it", |s| {
        bodies_from(s, channel, pa.user_id) == ["after the sweep"]
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn resume_after_sleep_no_gap_no_dup() {
    let (host, pa, pb, c) = two_people("resume").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let channel = general(&a, c).await;
    general(&b, c).await;
    both_in(&a, &b, channel).await;

    // Let b's join settle (its activation catch-up done), so what it gets later comes from the catch-up after its ready.
    tokio::time::sleep(Duration::from_secs(2)).await;
    // b's gateway goes away for 30 s while a sends five messages.
    b.disconnect();
    wait_for(&b, Duration::from_secs(5), "b offline", |s| {
        s.connection.status != dilla_client::state::ConnectionStatus::Online
    })
    .await;
    let want: Vec<String> = (1..=5).map(|i| format!("while you slept {i}")).collect();
    for text in &want {
        a.send_text(channel, text.clone())
            .await
            .unwrap()
            .expect("queued");
    }
    wait_for(&a, Duration::from_secs(10), "a's five stored", |s| {
        s.timelines.get(&channel).is_some_and(|t| {
            want.iter()
                .all(|w| t.items.iter().any(|i| &i.body == w && i.seq.is_some()))
        })
    })
    .await;
    // The instance parks b's connection for its resume window (120 s on its clock) and would hand the parked frames to
    // b's next connection; past the window they are gone, as after a real sleep, and b must catch up on its own.
    let advanced = reqwest::Client::new()
        .post(format!("{}/debug/clock", host.control))
        .header("content-type", "application/json")
        .body(r#"{"seconds":150}"#)
        .send()
        .await
        .unwrap();
    assert!(
        advanced.status().is_success(),
        "clock: {}",
        advanced.status()
    );
    tokio::time::sleep(Duration::from_secs(30)).await;
    assert!(
        bodies_from(&b.state().borrow(), channel, pa.user_id).is_empty(),
        "nothing arrived while b was away"
    );

    b.reconnect();
    let s = wait_for(&b, Duration::from_secs(20), "b to catch up", |s| {
        bodies_from(s, channel, pa.user_id).len() >= 5
    })
    .await;
    // Give any duplicate a moment to show, then check exactly those five, in order.
    tokio::time::sleep(Duration::from_secs(2)).await;
    let got = bodies_from(&b.state().borrow(), channel, pa.user_id);
    assert_eq!(
        got,
        want,
        "exactly the five, in order, no duplicates (first read: {:?})",
        bodies_from(&s, channel, pa.user_id)
    );
    let seqs: Vec<u64> = b.state().borrow().timelines[&channel]
        .items
        .iter()
        .filter(|i| i.sender_user == Some(UserId(pa.user_id)))
        .map(|i| i.seq.unwrap())
        .collect();
    assert!(
        seqs.windows(2).all(|w| w[0] < w[1]),
        "ascending seqs: {seqs:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn unread_counts() {
    let (_host, pa, pb, c) = two_people("unread").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let channel = general(&a, c).await;
    general(&b, c).await;
    both_in(&a, &b, channel).await;
    // b looks at nothing: the channel is unfocused.
    b.focus(None);
    for i in 1..=3 {
        a.send_text(channel, format!("unread {i}"))
            .await
            .unwrap()
            .expect("queued");
    }
    wait_for(&b, Duration::from_secs(10), "three unread", |s| {
        bodies_from(s, channel, pa.user_id).len() == 3 && s.unread_of(channel) == 3
    })
    .await;
    b.mark_read(channel).await.unwrap().expect("marked read");
    wait_for(&b, Duration::from_secs(5), "nothing unread", |s| {
        s.unread_of(channel) == 0
    })
    .await;
}

/// `person`'s group for `channel`, read from their store (their client stopped).
fn group_of(person: &Person, channel: ChannelId) -> [u8; 16] {
    let core = dilla_client::store::open_store(&person.cfg, person.kc.as_ref()).unwrap();
    dilla_client::sync::GroupRow::decode_all(&core.groups().unwrap())
        .unwrap()
        .into_iter()
        .find(|r| r.kind == 0 && r.target_id == channel.0)
        .expect("the channel's group is held")
        .group_id
}

/// What a locked-channel restart test sets up: a and b in `general` and in a private channel only b is let into; b's
/// app closed (its client stopped), a posts three messages in each, past the instance's resume window. Answers the
/// host, a's client (still running), the people, b's private group and the channels (open, private) with the bodies
/// a posted.
async fn locked_channel_while_b_is_away(
    tag: &str,
) -> (
    Host,
    Client,
    Person,
    Person,
    [u8; 16],
    [ChannelId; 2],
    Vec<String>,
) {
    use dilla_client::features::signup::{NewChannelKind, PrivateAccess};
    let (host, pa, pb, c) = two_people(tag).await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let open = general(&a, c).await;
    general(&b, c).await;
    both_in(&a, &b, open).await;
    let private = PrivateAccess {
        roles: Vec::new(),
        members: vec![UserId(pb.user_id)],
    };
    let locked = a
        .onboarding()
        .create_channel_with(
            dilla_client::state::CommunityId(c),
            NewChannelKind::Text,
            "locked",
            None,
            &[],
            Some(&private),
        )
        .await
        .expect("a makes the private channel");
    wait_for(
        &b,
        Duration::from_secs(20),
        "b sees the private channel",
        |s| s.channel(locked).is_some(),
    )
    .await;
    both_in(&a, &b, locked).await;
    // Let b's joins settle (their activation catch-ups done), so the backlog is the ready's to read.
    tokio::time::sleep(Duration::from_secs(2)).await;
    // The app closed: the client stopped, not only its gateway.
    tokio::task::spawn_blocking(move || b.stop()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let want: Vec<String> = (1..=3)
        .map(|i| format!("while the app was closed {i}"))
        .collect();
    for channel in [open, locked] {
        for text in &want {
            a.send_text(channel, text.clone())
                .await
                .unwrap()
                .expect("queued");
        }
    }
    wait_for(&a, Duration::from_secs(10), "a's messages stored", |s| {
        [open, locked].iter().all(|channel| {
            s.timelines.get(channel).is_some_and(|t| {
                want.iter()
                    .all(|w| t.items.iter().any(|i| &i.body == w && i.seq.is_some()))
            })
        })
    })
    .await;
    // Past the resume window (120 s on the instance's clock): b's next connection gets no parked frame.
    let advanced = reqwest::Client::new()
        .post(format!("{}/debug/clock", host.control))
        .header("content-type", "application/json")
        .body(r#"{"seconds":150}"#)
        .send()
        .await
        .unwrap();
    assert!(
        advanced.status().is_success(),
        "clock: {}",
        advanced.status()
    );
    let group = group_of(&pb, locked);
    (host, a, pa, pb, group, [open, locked], want)
}

/// b, started again, shows `want` in both channels within 20 s, with nothing more posted.
async fn backlog_shows(b: &Client, author: [u8; 16], channels: [ChannelId; 2], want: &[String]) {
    wait_for(b, Duration::from_secs(20), "both backlogs", |s| {
        channels
            .iter()
            .all(|channel| bodies_from(s, *channel, author) == want)
    })
    .await;
    assert!(
        !dilla_client::client::read_faults::backlog_pending(b, channels[1]).await,
        "the private channel's backlog is read"
    );
}

/// Jonas (2026-12-20): a member who had the app closed saw no history in a locked channel until a new message arrived.
/// The ready's catch-up of the private group fails once; it is retried on the backoff, so both backlogs show with no
/// further post.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_locked_channel_backlog_shows_after_restart_without_a_new_message() {
    let (_host, _a, pa, pb, group, channels, want) =
        locked_channel_while_b_is_away("locked-backlog").await;
    dilla_client::client::read_faults::fail_next_catch_up(pb.device_id, group, 1);
    let b = start(&pb).await;
    backlog_shows(&b, pa.user_id, channels, &want).await;
}

/// The same, with the private group's removal feed failing twice (503): the ready's feed read and the catch-up's own.
/// The catch-up reads on, the timeline stays held until the feed reads, and the backlog shows with no further post.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_locked_channel_backlog_shows_after_restart_when_its_feed_failed() {
    let (_host, _a, pa, pb, group, channels, want) =
        locked_channel_while_b_is_away("locked-feed").await;
    dilla_client::sync::removals::faults::fail_next_feed_reads_with(group, 2, 503, "E_UNAVAILABLE");
    let b = start(&pb).await;
    backlog_shows(&b, pa.user_id, channels, &want).await;
}

/// b misses a's first message, and the read that the second one asks for fails once. The channel is quiet from there on;
/// both messages are shown all the same.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_gap_in_a_quiet_channel_is_closed_after_a_failed_read() {
    use dilla_client::client::read_faults;
    let (_host, pa, pb, c) = two_people("gap-channel").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let channel = general(&a, c).await;
    general(&b, c).await;
    both_in(&a, &b, channel).await;
    let group = read_faults::group_of(&b, channel).await.expect("b's group");
    // Let the join's own reads end: the one that fails below is the gap's.
    tokio::time::sleep(Duration::from_secs(2)).await;
    read_faults::lose_next_frame(pb.device_id, group);
    read_faults::fail_next_catch_up(pb.device_id, group, 1);
    let want = ["lost on its way", "with a gap before it"];
    for text in want {
        a.send_text(channel, text.into())
            .await
            .unwrap()
            .expect("queued");
    }
    wait_for(&b, Duration::from_secs(20), "both messages", |s| {
        bodies_from(s, channel, pa.user_id) == want
    })
    .await;
}

/// The catch-up a call send asks for after an epoch refusal (`call_send`) is a job of its own on the group's lane: a send
/// that stops waiting for it (its bound, or the line's) cuts none of its work. b misses a's message; b's send asks for a
/// catch-up that is held and gives up on it; let go, the catch-up still reads the message and ends.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_catch_up_a_send_gave_up_on_still_reads_to_the_end() {
    use dilla_client::client::read_faults;
    let (_host, pa, pb, c) = two_people("send-catch-up").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let channel = general(&a, c).await;
    general(&b, c).await;
    both_in(&a, &b, channel).await;
    let group = read_faults::group_of(&b, channel).await.expect("b's group");
    read_faults::lose_next_frame(pb.device_id, group);
    a.send_text(channel, "missed".into())
        .await
        .unwrap()
        .expect("queued");
    let deadline = Instant::now() + Duration::from_secs(20);
    while read_faults::frame_still_to_lose(pb.device_id, group) {
        assert!(Instant::now() < deadline, "the frame never reached b");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let read = read_faults::catch_ups_read(pb.device_id, group);
    let mut hold = read_faults::hold_catch_up(pb.device_id);
    let answered = read_faults::catch_up_for_a_send(&b, group, Duration::from_millis(300)).await;
    assert!(!answered, "the send stopped waiting");
    hold.engaged().await;
    drop(hold);
    wait_for(
        &b,
        Duration::from_secs(20),
        "the catch-up reads the message",
        |s| bodies_from(s, channel, pa.user_id) == ["missed"],
    )
    .await;
    // The message shows from the apply hook, before the catch-up steps the cursor and counts itself read: its job ends
    // first.
    lane_settled(&b, group, "the catch-up ends").await;
    assert!(
        read_faults::catch_ups_read(pb.device_id, group) > read,
        "read to its end"
    );
}

/// Waits until nothing is queued or running on `group`'s lane in `c`'s engine.
async fn lane_settled(c: &Client, group: [u8; 16], what: &str) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !dilla_client::client::read_faults::lane_idle(c, group) {
        assert!(Instant::now() < deadline, "{what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The catch-ups sends ask for are merged (re-review minor 1): while one waits for its turn on the group's lane, a later
/// ask shares its answer. Five sends give up while b's catch-ups are held: the one running and one queued are all that
/// read, not five.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn the_catch_ups_of_sends_that_gave_up_are_merged() {
    use dilla_client::client::read_faults;
    let (_host, pa, pb, c) = two_people("send-catch-ups").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let channel = general(&a, c).await;
    general(&b, c).await;
    both_in(&a, &b, channel).await;
    let group = read_faults::group_of(&b, channel).await.expect("b's group");
    lane_settled(&b, group, "the join's jobs end").await;
    let read = read_faults::catch_ups_read(pb.device_id, group);
    let mut hold = read_faults::hold_catch_up(pb.device_id);
    let ask = || read_faults::catch_up_for_a_send(&b, group, Duration::from_millis(100));
    assert!(!ask().await, "the first send stops waiting");
    // The first catch-up runs (held) before the others ask: asked while it still waited to start, they would share it.
    hold.engaged().await;
    for _ in 0..4 {
        assert!(!ask().await, "each send stops waiting");
    }
    drop(hold);
    lane_settled(&b, group, "the catch-ups end").await;
    assert_eq!(
        read_faults::catch_ups_read(pb.device_id, group) - read,
        2,
        "the one running and one queued"
    );
}

/// The start (plan 2026-12-29, step 3a): a device that comes back reads everybody's device lists again, but not before the
/// page a person opened is shown, which it does at once then and not only when the longest wait is over.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_start_shows_the_open_page_before_it_reads_the_lists() {
    use dilla_client::sync::trust::faults::fail_device_list_reads;
    let (_host, alice, bob, c) = two_people("page-first").await;
    let (a, b) = (start(&alice).await, start(&bob).await);
    let channel = general(&a, c).await;
    both_in(&a, &b, channel).await;
    a.send_text(channel, "comet".into())
        .await
        .unwrap()
        .expect("queued");
    let read = |s: &AppState| bodies_from(s, channel, alice.user_id) == ["comet"];
    wait_for(&b, Duration::from_secs(30), "bob reads it", read).await;
    tokio::task::spawn_blocking(move || b.stop()).await.unwrap();

    let lists = fail_device_list_reads(bob.device_id, alice.user_id);
    lists.hold_trust_reads();
    let b = start(&bob).await;
    let ready = |s: &AppState| s.connection.readies > 0;
    wait_for(&b, Duration::from_secs(30), "the ready", ready).await;
    let at = Instant::now();
    assert!(
        !lists.trust_read_waiting(Duration::from_millis(1500)).await,
        "no page is open yet"
    );
    b.open_page(channel);
    assert!(lists.trust_read_waiting(Duration::from_secs(30)).await);
    let took = at.elapsed();
    assert!(took < Duration::from_secs(4), "with the page: {took:?}");
    assert!(read(&b.state().borrow()), "the page came first");
}

/// A message held for its sender's list (plan-held-message-wait, 1 Jan): b has no page open, so the passes nobody waits
/// for stay back for `PAGE_WAIT` (5 s) after its ready, but the pass for a new message held until a's list is read runs
/// at once, and b shows (and could tell of) the message well before that.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_held_message_does_not_wait_for_the_page() {
    let (_host, pa, pb, c) = two_people("held-now").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let channel = general(&a, c).await;
    general(&b, c).await;
    both_in(&a, &b, channel).await;
    let ready = |s: &AppState| s.connection.readies > 0;
    wait_for(&b, Duration::from_secs(30), "b's ready", ready).await;

    a.send_text(channel, "no page".into())
        .await
        .unwrap()
        .expect("queued");
    let sent = Instant::now();
    // Else the passes no longer stay back, and this would pass without the pass of the held message.
    assert!(b.trust_passes_stay_back(), "b's wait for its page is over");
    wait_for(&b, Duration::from_secs(5), "b to show a's message", |s| {
        bodies_from(s, channel, pa.user_id) == ["no page"]
    })
    .await;
    let took = sent.elapsed();
    // Still before the page's pass: only the pass of the held message can have read a's list.
    assert!(
        b.trust_passes_stay_back(),
        "b's wait for its page ended first"
    );
    assert!(
        took < Duration::from_millis(1500),
        "b showed it after {took:?}"
    );
}
