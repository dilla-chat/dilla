//! Task 2 (screens plan): a moderator's signed removal against a real dillad, mirroring
//! `e2e/web/moderation-removal-recovery.spec.ts`. Alice owns the community (so she holds `manage_messages`); Bob writes
//! the message. Alice signs the removal proof with her device key (`ClientCore::sign_removal`, from her store) and posts
//! it to `POST /v1/groups/{group}/moderation/removals` over a gateway socket, as the web client does. In both tests the
//! removed body ends up in neither Bob's `AppState` nor any `TimelineItem.body`.

#[path = "support/world.rs"]
mod world;

use std::time::Duration;

use dilla_client::Client;
use dilla_client::features::moderation::Removal;
use dilla_client::features::roles::{perm, viewer_channel_bits};
use dilla_client::state::messages::Gone;
use dilla_client::state::{AppState, ChannelId, CommunityId, MessageId, TimelineItemState};
use dilla_client::store::open_store;
use dilla_client::sync::GroupRow;
use dilla_core::cbor::decode_strict;
use world::*;

const BODY: &str = "late-history removal target";

/// The message's seq in `client`'s timeline, once it is stored.
async fn stored_seq(client: &Client, channel: ChannelId) -> u64 {
    let s = wait_for(client, Duration::from_secs(20), "the message stored", |s| {
        s.timelines
            .get(&channel)
            .is_some_and(|t| t.items.iter().any(|i| i.body == BODY && i.seq.is_some()))
    })
    .await;
    s.timelines[&channel]
        .items
        .iter()
        .find(|i| i.body == BODY)
        .and_then(|i| i.seq)
        .unwrap()
}

/// Alice's removal of `seq` in `channel`'s group: the proof signed from her store (her client is stopped), then posted
/// over a socket of her sign-up session. Answers the HTTP status of the post.
async fn remove(host: &Host, alice: &Person, channel: ChannelId, seq: u64) -> u16 {
    let now = host_now(host).await;
    remove_signed(host, alice, channel, seq, now, now + 30).await
}

/// [`remove`] with a proof signed at `now` that is good until `expires`.
async fn remove_signed(
    host: &Host,
    alice: &Person,
    channel: ChannelId,
    seq: u64,
    now: u64,
    expires: u64,
) -> u16 {
    let (group, body) = {
        let mut core = open_store(&alice.cfg, alice.kc.as_ref()).unwrap();
        let rows = GroupRow::decode_all(&core.groups().unwrap()).unwrap();
        let group = rows
            .iter()
            .find(|r| r.kind == 0 && r.target_id == channel.0 && r.state == 2)
            .expect("alice holds the channel's group")
            .group_id;
        let mut request = [0u8; 16];
        getrandom::fill(&mut request).unwrap();
        let body = core
            .sign_removal(&request, &group, seq, expires, now)
            .expect("signed removal");
        (group, body)
    };
    let socket = Socket::open(host, alice).await;
    let (status, _) = socket
        .request(
            "POST",
            format!("/v1/groups/{}/moderation/removals", hex(&group)),
            body,
        )
        .await;
    status
}

/// The removed message is a tombstone, and its plaintext is nowhere in the published state.
fn tombstoned(s: &AppState, channel: ChannelId, seq: u64) -> bool {
    let Some(t) = s.timelines.get(&channel) else {
        return false;
    };
    let gone = t
        .items
        .iter()
        .filter(|i| i.seq == Some(seq))
        .all(|i| i.state == TimelineItemState::Deleted && i.body.is_empty());
    gone && t.items.iter().all(|i| !i.body.contains(BODY))
}

fn body_nowhere(s: &AppState) {
    // R21 keeps decrypted texts out of the state's Debug output: they are read directly.
    assert!(
        !dilla_client::testing::holds_text(s, BODY),
        "the removed body is still in the state"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn removal_reaches_live_client_as_tombstone() {
    let (host, alice, bob, c) = two_people("rm-live").await;
    let a = start(&alice).await;
    let b = start(&bob).await;
    let channel = general(&a, c).await;
    general(&b, c).await;
    both_in(&a, &b, channel).await;
    b.send_text(channel, BODY.into())
        .await
        .unwrap()
        .expect("queued");
    let seq = stored_seq(&b, channel).await;
    stored_seq(&a, channel).await;
    // Alice signs from her store: her client lets go of it first.
    stop(a).await;
    assert_eq!(
        remove(&host, &alice, channel, seq).await,
        200,
        "the removal is accepted"
    );
    let s = wait_for(&b, Duration::from_secs(30), "bob's tombstone", |s| {
        tombstoned(s, channel, seq)
    })
    .await;
    body_nowhere(&s);
    // Its signed entry says who removed it. Bob's own delete of a later message names nobody, also not on another device.
    let who = |s: &AppState, msg| {
        let row = s.timelines.get(&channel)?.items.iter();
        row.clone().find(|i| i.msg_id == Some(msg))?.gone()
    };
    let at = |s: &AppState, seq| {
        let row = s.timelines[&channel].items.iter();
        row.clone().find(|i| i.seq == Some(seq)).unwrap().msg_id
    };
    let removed = at(&s, seq).unwrap();
    wait_for(&b, Duration::from_secs(30), "who removed it", |s| {
        who(s, removed) == Some(Gone::ByModerator)
    })
    .await;
    let a = start(&alice).await;
    let sent = b.send_text(channel, "a slip".into()).await.unwrap();
    let own = sent.expect("queued");
    for client in [&a, &b] {
        wait_for(client, Duration::from_secs(30), "bob's own message", |s| {
            let mut rows = s.timelines.get(&channel).into_iter().flat_map(|t| &t.items);
            rows.any(|i| i.body == "a slip" && i.seq.is_some())
        })
        .await;
    }
    b.messages().delete(channel, own).await.unwrap().unwrap();
    for client in [&a, &b] {
        wait_for(client, Duration::from_secs(30), "bob's own delete", |s| {
            who(s, own) == Some(Gone::ByAuthor) && who(s, removed) == Some(Gone::ByModerator)
        })
        .await;
    }
}

#[cfg(feature = "testing")]
/// Bob's device, with the message in its store, goes away; Alice removes it. Answers `(host, bob, channel, seq)`.
///
/// The channel shares no history (policy off, Part C wave 4): otherwise Alice, its owner, answers Bob's join with a
/// type 7 that the instance may store after Bob last read the group, and his restart's catch-up applies it and reads
/// the removal feed on the way (`apply_hook`), a second read the feed tests here do not count on.
async fn removed_while_bob_is_away(tag: &str) -> (Host, Person, ChannelId, u64) {
    let (host, alice, bob, channel, seq) = bob_is_away(tag).await;
    assert_eq!(remove(&host, &alice, channel, seq).await, 200);
    // Past the instance's resume window, so nothing it parked for Bob reaches his next connection.
    advance_clock(&host, 150).await;
    (host, bob, channel, seq)
}

/// [`removed_while_bob_is_away`] before the removal. Answers `(host, alice, bob, channel, seq)`.
#[cfg(feature = "testing")]
async fn bob_is_away(tag: &str) -> (Host, Person, Person, ChannelId, u64) {
    let (host, alice, bob, c) = two_people(tag).await;
    let a = start(&alice).await;
    let b = start(&bob).await;
    let channel = general(&a, c).await;
    general(&b, c).await;
    a.server_admin()
        .set_history_policy(channel, 0)
        .wait()
        .await
        .expect("the channel shares no history");
    both_in(&a, &b, channel).await;
    b.send_text(channel, BODY.into())
        .await
        .unwrap()
        .expect("queued");
    let seq = stored_seq(&b, channel).await;
    stored_seq(&a, channel).await;
    stop(b).await;
    stop(a).await;
    (host, alice, bob, channel, seq)
}

/// Every snapshot `client` publishes until `pred` holds (at most `within`), each checked to hold no removed body.
#[cfg(feature = "testing")]
async fn every_snapshot_until(
    snapshots: &mut tokio::sync::mpsc::UnboundedReceiver<std::sync::Arc<AppState>>,
    within: Duration,
    what: &str,
    pred: impl Fn(&AppState) -> bool,
) -> (std::sync::Arc<AppState>, usize) {
    let mut seen = 0;
    let deadline = tokio::time::Instant::now() + within;
    loop {
        let s = tokio::time::timeout_at(deadline, snapshots.recv())
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for {what} after {seen} snapshots"))
            .expect("the client publishes");
        seen += 1;
        body_nowhere(&s);
        if pred(&s) {
            return (s, seen);
        }
    }
}

#[cfg(feature = "testing")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn removal_while_offline_is_a_tombstone_after_restart() {
    let (_host, bob, channel, seq) = removed_while_bob_is_away("rm-offline").await;
    // Every snapshot from the restart on (the first included): none holds the plaintext, and the first timeline
    // shows the tombstone.
    let (b, mut snapshots) = start_observed(&bob).await;
    let (s, _) = every_snapshot_until(
        &mut snapshots,
        Duration::from_secs(30),
        "bob's timeline",
        |s| s.timelines.contains_key(&channel),
    )
    .await;
    assert!(
        tombstoned(&s, channel, seq),
        "{:#?}",
        s.timelines.get(&channel)
    );
    // And it stays one (the store's record, not a frame), across another restart.
    tokio::time::sleep(Duration::from_secs(2)).await;
    while let Ok(s) = snapshots.try_recv() {
        body_nowhere(&s);
    }
    stop(b).await;
    let (_b, mut snapshots) = start_observed(&bob).await;
    let (s, _) = every_snapshot_until(
        &mut snapshots,
        Duration::from_secs(30),
        "bob's timeline again",
        |s| s.timelines.contains_key(&channel),
    )
    .await;
    assert!(tombstoned(&s, channel, seq));
}

/// The feed's answer takes three seconds, or breaks on the way: until it is read to its end, the channel shows nothing,
/// and the removed message is in no snapshot, before or after.
#[cfg(feature = "testing")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_slow_or_broken_feed_answer_never_publishes_the_body() {
    for (tag, code) in [("rm-slow", None), ("rm-broken", Some("E_NETWORK"))] {
        let (_host, bob, channel, seq) = removed_while_bob_is_away(tag).await;
        let group = bob_group(&bob, channel);
        let late = Duration::from_secs(3);
        dilla_client::sync::removals::faults::delay_next_feed_page(group, late, code);
        let started = std::time::Instant::now();
        let (b, mut snapshots) = start_observed(&bob).await;
        let within = Duration::from_secs(40);
        let (s, _) = every_snapshot_until(&mut snapshots, within, "the channel's timeline", |s| {
            s.timelines.contains_key(&channel)
        })
        .await;
        assert!(started.elapsed() >= late, "{tag}: it waited for its feed");
        assert!(tombstoned(&s, channel, seq), "{tag}");
        stop(b).await;
    }
}

/// Review fix (round 1): the first read of the feed after the restart fails. The channel's timeline is not published
/// (it shows as loading) in any snapshot until the read is retried (5 s, the key-package backoff), and then it shows the
/// tombstone; the plaintext appears in no snapshot at all.
#[cfg(feature = "testing")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_failed_feed_read_never_publishes_the_body_and_is_retried() {
    let (_host, bob, channel, seq) = removed_while_bob_is_away("rm-retry").await;
    let group = {
        let core = open_store(&bob.cfg, bob.kc.as_ref()).unwrap();
        GroupRow::decode_all(&core.groups().unwrap())
            .unwrap()
            .into_iter()
            .find(|r| r.kind == 0 && r.target_id == channel.0)
            .expect("bob holds the channel's group")
            .group_id
    };
    dilla_client::sync::removals::faults::fail_next_feed_reads(group, 1);
    let started = std::time::Instant::now();
    let (_b, mut snapshots) = start_observed(&bob).await;
    // The structure (the channel list) is published while the feed is unread, without the channel's timeline.
    let (_, before) = every_snapshot_until(
        &mut snapshots,
        Duration::from_secs(30),
        "the channel list",
        |s| s.channel(channel).is_some(),
    )
    .await;
    let (s, after) = every_snapshot_until(
        &mut snapshots,
        Duration::from_secs(40),
        "the tombstone",
        |s| tombstoned(s, channel, seq),
    )
    .await;
    assert!(
        started.elapsed() >= Duration::from_secs(5),
        "the timeline waited for the retry"
    );
    assert!(
        before + after >= 2,
        "every snapshot was checked: {before} + {after}"
    );
    body_nowhere(&s);
}

/// An entry of the feed that no client can verify: the instance accepted it, as it once did, a second before the time
/// Alice's signed device list gives her device (its clock was ahead at sign-in). Bob's store stops before that entry, as
/// one does that it closed the channel for. His channel opens: he reads it and sends to it, and only the removed message
/// is hidden, as one whose removal this device could not check.
#[cfg(feature = "testing")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_removal_from_before_its_device_was_added_hides_only_its_message() {
    let (host, alice, bob, channel, seq) = bob_is_away("rm-ahead").await;
    let added = {
        let core = open_store(&alice.cfg, alice.kc.as_ref()).unwrap();
        // The PUT body: `[version, list, ...]`.
        let list = decode_strict(&core.device_list_body().unwrap(), |d| {
            let len = d.array_len()?;
            d.uint()?;
            let list = d.bytes()?.to_vec();
            (2..len).try_for_each(|_| d.skip().map(|_| ()))?;
            Ok(list)
        });
        let list = dilla_core::identity::DeviceList::decode(&list.expect("a list body"));
        list.expect("her list").unsigned.entries[0].added_at
    };
    let answer = remove_signed(&host, &alice, channel, seq, added, added + 29).await;
    assert_eq!(answer, 200);
    let db = rusqlite::Connection::open(host.database()).unwrap();
    db.busy_timeout(Duration::from_secs(10)).unwrap();
    let earlier = i64::try_from(added - 1).unwrap();
    let changed = db.execute("UPDATE moderation_removals SET accepted_at=?1", [earlier]);
    assert_eq!(changed.unwrap(), 1);
    drop(db);
    advance_clock(&host, 150).await;

    let (b, mut snapshots) = start_observed(&bob).await;
    let (s, _) = every_snapshot_until(
        &mut snapshots,
        Duration::from_secs(30),
        "bob's timeline",
        |s| s.timelines.contains_key(&channel),
    )
    .await;
    assert!(tombstoned(&s, channel, seq));
    let items = &s.timelines[&channel].items;
    let row = items.iter().find(|i| i.seq == Some(seq)).unwrap();
    assert!(row.is_unverified_removal());
    b.send_text(channel, "still here".into())
        .await
        .unwrap()
        .expect("queued");
    let s = wait_for(&b, Duration::from_secs(20), "his own message", |s| {
        let t = s.timelines.get(&channel);
        t.is_some_and(|t| {
            t.items
                .iter()
                .any(|i| i.body == "still here" && i.seq.is_some())
        })
    })
    .await;
    assert!(!s.messages.unavailable.contains_key(&channel));
    b.search().query("removal").await.unwrap().unwrap();
    assert!(b.state().borrow().search.hits.is_empty(), "nor found");
    stop(b).await;

    // A restart changes nothing: the row is hidden, and its text is kept aside.
    let (b, mut snapshots) = start_observed(&bob).await;
    let (s, _) = every_snapshot_until(
        &mut snapshots,
        Duration::from_secs(30),
        "bob's timeline after a restart",
        |s| s.timelines.contains_key(&channel),
    )
    .await;
    let items = &s.timelines[&channel].items;
    let row = items.iter().find(|i| i.seq == Some(seq)).unwrap();
    assert!(row.is_unverified_removal());
    stop(b).await;
    let conn = dilla_client::store::open_connection(&bob.cfg, bob.kc.as_ref()).unwrap();
    let kept: String = conn
        .lock()
        .unwrap()
        .query_row(
            "SELECT body FROM app_removal_held WHERE seq=?1",
            [i64::try_from(seq).unwrap()],
            |r| r.get(0),
        )
        .expect("what the entry set aside");
    assert_eq!(kept, BODY);
}

/// Bob's group for `channel`, read from his store (his client stopped).
#[cfg(feature = "testing")]
fn bob_group(bob: &Person, channel: ChannelId) -> [u8; 16] {
    let core = open_store(&bob.cfg, bob.kc.as_ref()).unwrap();
    GroupRow::decode_all(&core.groups().unwrap())
        .unwrap()
        .into_iter()
        .find(|r| r.kind == 0 && r.target_id == channel.0)
        .expect("bob holds the channel's group")
        .group_id
}

/// Review fix (round 2): a feed the instance refuses for good (a permanent 403) is terminal. The channel shows that
/// state (a typed reason in `messages.unavailable`, no timeline, no plaintext in any snapshot) and the read is not
/// retried: no further feed read is made over the whole backoff schedule's first steps.
#[cfg(feature = "testing")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_refused_feed_is_the_channels_state_and_is_not_retried() {
    use dilla_client::state::messages::TimelineUnavailable;
    use dilla_client::sync::removals::faults;
    let (_host, bob, channel, _seq) = removed_while_bob_is_away("rm-refused").await;
    let group = bob_group(&bob, channel);
    faults::fail_next_feed_reads_with(group, 1_000, 403, "E_FORBIDDEN");
    let (_b, mut snapshots) = start_observed(&bob).await;
    let (s, _) = every_snapshot_until(
        &mut snapshots,
        Duration::from_secs(30),
        "the channel's refused state",
        |s| s.messages.unavailable.contains_key(&channel),
    )
    .await;
    assert_eq!(
        s.messages.unavailable[&channel],
        TimelineUnavailable::FeedRefused {
            status: 403,
            code: "E_FORBIDDEN".into()
        }
    );
    assert!(!s.timelines.contains_key(&channel), "no timeline is shown");
    let reads = faults::failed_reads(group);
    // Past the first three retry steps (5 s, 10 s): nothing reads the feed again.
    tokio::time::sleep(Duration::from_secs(16)).await;
    while let Ok(s) = snapshots.try_recv() {
        body_nowhere(&s);
        assert!(s.messages.unavailable.contains_key(&channel));
    }
    assert_eq!(
        faults::failed_reads(group),
        reads,
        "no retry of a refused feed"
    );
    drop(_b);
}

/// A message that arrives in a channel whose feed does not hold together reads that feed again, and it is as broken as
/// before: every snapshot keeps the reason, so the channel never says that it is loading.
#[cfg(feature = "testing")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_message_leaves_the_reason_of_a_broken_feed_in_place() {
    use dilla_client::state::messages::TimelineUnavailable;
    use dilla_client::sync::removals::faults;
    let (_host, alice, bob, channel, _seq) = bob_is_away("rm-broken").await;
    let group = bob_group(&bob, channel);
    faults::break_feed_of(bob.device_id, group, "E_REMOVAL_FEED");
    let a = start(&alice).await;
    a.open_channel(channel).await.unwrap().unwrap();
    let (b, mut snapshots) = start_observed(&bob).await;
    let broken = |s: &AppState| {
        matches!(
            s.messages.unavailable.get(&channel),
            Some(TimelineUnavailable::FeedInvalid { code }) if code == "E_REMOVAL_FEED"
        )
    };
    let shown = tokio::time::timeout(Duration::from_secs(30), async {
        while !broken(&snapshots.recv().await.expect("the client publishes")) {}
    });
    shown.await.expect("the channel's reason");
    // The ready's own catch-up reads the feed too.
    tokio::time::sleep(Duration::from_secs(2)).await;
    while snapshots.try_recv().is_ok() {}
    // How far his device read the channel, from its store.
    let conn = dilla_client::store::open_connection(&bob.cfg, bob.kc.as_ref()).unwrap();
    let next_seq = || -> i64 {
        let sql = "SELECT next_seq FROM app_groups WHERE group_id=?1";
        let conn = conn.lock().unwrap();
        conn.query_row(sql, [group.as_slice()], |r| r.get(0))
            .unwrap()
    };
    let next = next_seq();
    a.send_text(channel, "one more".into())
        .await
        .unwrap()
        .expect("queued");
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while next_seq() == next {
        assert!(std::time::Instant::now() < deadline, "no message came");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_secs(1)).await;
    while let Ok(s) = snapshots.try_recv() {
        assert!(broken(&s), "the reason is gone");
        assert!(!s.timelines.contains_key(&channel));
    }
    stop(b).await;
}

/// Review fix (round 2): the feed answers the 404 of a lost leaf on an active group. As engine.ts `openChannel` does,
/// the group is resynced and its feed read once more, at once (not after the 5 s backoff), and the message is a
/// tombstone; no snapshot shows its plaintext.
#[cfg(feature = "testing")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_lost_leaf_is_resynced_and_the_feed_read_again() {
    use dilla_client::sync::removals::faults;
    let (_host, bob, channel, seq) = removed_while_bob_is_away("rm-lost").await;
    let group = bob_group(&bob, channel);
    faults::fail_next_feed_reads_with(group, 1, 404, "E_NOT_FOUND");
    let started = std::time::Instant::now();
    let (_b, mut snapshots) = start_observed(&bob).await;
    let (s, _) = every_snapshot_until(
        &mut snapshots,
        Duration::from_secs(30),
        "the tombstone",
        |s| tombstoned(s, channel, seq),
    )
    .await;
    assert_eq!(faults::failed_reads(group), 1, "the 404 was answered once");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "read again after the resync, not after the backoff ({:?})",
        started.elapsed()
    );
    assert!(!s.messages.unavailable.contains_key(&channel));
    drop(_b);
}

/// Review fix (round 3, Jonas 2026-11-13: history stays hidden until the removals are read, stricter than the web): Bob's
/// group is waiting for a resync (state 3) when he comes back, and its store still holds the message removed while he
/// was away. No snapshot shows a timeline for the channel (nor the plaintext) until the group is active again and its
/// feed is read; then the first timeline shows the tombstone. Meanwhile the channel shows the group's own state.
#[cfg(feature = "testing")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_resyncing_group_stays_hidden_until_its_feed_is_read() {
    let (_host, bob, channel, seq) = removed_while_bob_is_away("rm-resync").await;
    let group = bob_group(&bob, channel);
    {
        // The group as a lost leaf leaves it: waiting for a resync.
        let conn = dilla_client::store::open_connection(&bob.cfg, bob.kc.as_ref()).unwrap();
        let conn = conn.lock().unwrap();
        let n = conn
            .execute(
                "UPDATE app_groups SET state=3 WHERE group_id=?1",
                [group.as_slice()],
            )
            .unwrap();
        assert_eq!(n, 1);
    }
    let started = std::time::Instant::now();
    let (_b, mut snapshots) = start_observed(&bob).await;
    let mut seen = 0;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(45);
    loop {
        let s = tokio::time::timeout_at(deadline, snapshots.recv())
            .await
            .unwrap_or_else(|_| panic!("no tombstone after {seen} snapshots"))
            .unwrap();
        seen += 1;
        body_nowhere(&s);
        if let Some(t) = s.timelines.get(&channel) {
            assert!(
                tombstoned(&s, channel, seq),
                "the first timeline shown is after the feed read: {t:#?}"
            );
            break;
        }
    }
    assert!(seen >= 2, "{seen} snapshots");
    // The group's activation reads its feed at once: no wait for the publisher's first backoff tick (5 s).
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "shown {:?} after the start",
        started.elapsed()
    );
}

/// Alice may remove other people's messages in `channel`, and her app knows it.
async fn moderates(a: &Client, community: [u8; 16], channel: ChannelId) {
    let ends = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        let _ = a.roles().load_access(CommunityId(community)).await;
        let bits = viewer_channel_bits(&a.state().borrow(), channel).unwrap_or(0);
        if bits & u64::from(perm::MANAGE_MESSAGES) != 0 {
            return;
        }
        assert!(tokio::time::Instant::now() < ends, "the rights");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// The replies of the open thread of `root`, and how many of them say [`BODY`].
fn replies(s: &AppState, root: MessageId) -> (usize, usize) {
    let shown = s.threads.threads.get(&root).map(|d| &d.replies);
    let rows = shown.into_iter().flatten();
    (
        rows.clone().count(),
        rows.filter(|i| i.body.contains(BODY)).count(),
    )
}

/// The place of the message `msg` in its group, as `s` shows it.
fn place(s: &AppState, channel: ChannelId, msg: MessageId) -> Option<u64> {
    let log = s.timelines.get(&channel).into_iter().flat_map(|t| &t.items);
    let threads = s.threads.threads.values().flat_map(|d| &d.replies);
    log.chain(threads).find(|i| i.msg_id == Some(msg))?.seq
}

/// Bob's root, a reply in its thread and a message beside it. The last two mention Alice, are pinned, and say [`BODY`]; the
/// thread, its channel's thread list, the pins and the mentions are open in both apps while `remove` takes them away.
async fn words_leave_what_is_open(tag: &str, by_moderator: bool) {
    let (host, alice, bob, c) = two_people(tag).await;
    follow_wall_clock(&host).await;
    let a = start(&alice).await;
    let b = start(&bob).await;
    let channel = general(&a, c).await;
    general(&b, c).await;
    both_in(&a, &b, channel).await;
    let within = Duration::from_secs(30);
    let sent = b.send_text(channel, "plan".into()).await.unwrap();
    let root = sent.expect("queued");
    for client in [&a, &b] {
        let what = "the root";
        wait_for(client, within, what, |s| place(s, channel, root).is_some()).await;
        client.threads().open(channel, root).await.unwrap().unwrap();
        client.threads().list(channel).await.unwrap().unwrap();
    }
    let words = format!("<@{}> {BODY}", hex(&alice.user_id));
    let reply = b.threads().send_in_thread(channel, root, words.clone());
    let reply = reply.await.unwrap().expect("queued");
    let beside = b.send_text(channel, words).await.unwrap().expect("queued");
    for client in [&a, &b] {
        wait_for(client, within, "both messages", |s| {
            [reply, beside]
                .iter()
                .all(|m| place(s, channel, *m).is_some())
        })
        .await;
    }
    for msg in [reply, beside] {
        a.messages().pin(channel, msg, true).await.unwrap().unwrap();
    }
    // The dialog opens once both pins are there.
    for client in [&a, &b] {
        let ends = tokio::time::Instant::now() + within;
        loop {
            client.messages().load_pins(channel).await.unwrap().unwrap();
            tokio::time::sleep(Duration::from_millis(100)).await;
            let s = client.state().borrow().clone();
            if s.messages.pins.get(&channel).is_some_and(|p| p.len() == 2) {
                break;
            }
            assert!(tokio::time::Instant::now() < ends, "the pins");
        }
    }
    a.mentions().load().await.unwrap().unwrap();
    assert_eq!(a.state().borrow().mentions.rows.len(), 2);
    for client in [&a, &b] {
        assert_eq!(replies(&client.state().borrow(), root), (1, 1));
    }

    moderates(&a, c, channel).await;
    for msg in [reply, beside] {
        if by_moderator {
            let seq = place(&a.state().borrow(), channel, msg).unwrap();
            let mo = a.moderation();
            let gone = mo.remove_message(channel, msg, seq, "not here");
            assert_eq!(gone.await.unwrap().removal, Removal::Accepted);
        } else {
            b.messages().delete(channel, msg).await.unwrap().unwrap();
        }
    }
    // Nothing is opened, closed or pressed again. Activity looks at its rows after the rest: they are waited for too.
    for (name, client) in [("alice", &a), ("bob", &b)] {
        let s = wait_for(client, within, "the words to go", |s| {
            !dilla_client::testing::holds_text(s, BODY) && s.mentions.rows.is_empty()
        });
        let s = s.await;
        assert!(s.threads.open.is_some(), "{name}: the thread stays open");
        assert_eq!(
            s.messages.pins.get(&channel).map(Vec::len),
            Some(0),
            "{name}"
        );
        assert!(s.mentions.rows.is_empty(), "{name}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_moderators_removal_takes_the_words_out_of_what_is_open() {
    words_leave_what_is_open("rm-open-mod", true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn an_authors_delete_takes_the_words_out_of_what_is_open() {
    words_leave_what_is_open("rm-open-own", false).await;
}

/// A thread and a mentions inbox that were read further back than their first page: the removed message is on the last one. Its
/// words go, and both stay as long as they were.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn the_words_leave_the_earlier_pages_and_the_rest_stays() {
    const ALL: usize = 203;
    const MENTIONS: usize = 30;
    let (host, alice, bob, c) = two_people("rm-open-far").await;
    follow_wall_clock(&host).await;
    let a = start(&alice).await;
    let b = start(&bob).await;
    let channel = general(&a, c).await;
    general(&b, c).await;
    both_in(&a, &b, channel).await;
    let within = Duration::from_secs(60);
    let sent = b.send_text(channel, "plan".into()).await.unwrap();
    let root = sent.expect("queued");
    let what = "the root";
    wait_for(&a, within, what, |s| place(s, channel, root).is_some()).await;
    a.threads().track(channel);
    let me = hex(&alice.user_id);
    let mut first = None;
    for n in 0..ALL {
        let words = match n {
            0 => format!("<@{me}> {BODY}"),
            n if n < MENTIONS => format!("<@{me}> n{n}"),
            n => format!("n{n}"),
        };
        let sent = b.threads().send_in_thread(channel, root, words);
        let sent = sent.await.unwrap().expect("queued");
        first.get_or_insert(sent);
    }
    let first = first.unwrap();
    wait_for(&a, within, "every reply", |s| {
        s.threads
            .summary(channel, root)
            .is_some_and(|t| t.count as usize == ALL)
    })
    .await;
    a.threads().open(channel, root).await.unwrap().unwrap();
    wait_for(&a, within, "the newest page", |s| {
        replies(s, root) == (200, 0)
    })
    .await;
    a.threads().load_earlier().await.unwrap().unwrap();
    wait_for(&a, within, "all of them", |s| replies(s, root) == (ALL, 1)).await;
    a.mentions().load().await.unwrap().unwrap();
    a.mentions().more().await.unwrap().unwrap();
    assert_eq!(a.state().borrow().mentions.rows.len(), MENTIONS);

    moderates(&a, c, channel).await;
    let seq = place(&a.state().borrow(), channel, first).unwrap();
    let mo = a.moderation();
    let gone = mo.remove_message(channel, first, seq, "not here");
    assert_eq!(gone.await.unwrap().removal, Removal::Accepted);
    // Activity looks at its rows after the rest.
    let s = wait_for(&a, within, "the words to go", |s| {
        !dilla_client::testing::holds_text(s, BODY) && s.mentions.rows.len() < MENTIONS
    })
    .await;
    assert_eq!(replies(&s, root), (ALL, 0), "its place in the thread stays");
    assert_eq!(s.mentions.rows.len(), MENTIONS - 1);
}
