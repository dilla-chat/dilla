//! Batch 4's client tests for unread catch-up and the mentions inbox, against a real dillad (dilla-testhost).
//!
//! B posts and A reads. Needs `target/dilla-testhost` and the WASI core, like `tests/threads.rs`; the tests are `#[ignore]`d.

use std::time::Duration;

use dilla_client::Client;
use dilla_client::state::{AppState, ChannelId, CommunityId, DividerKey, MessageId};
use dilla_client::testing::host::{
    Host, Person, clear_session, community_with, hex, read_marker, sign_up, start, start_host,
    wait_for,
};

const WAIT: Duration = Duration::from_secs(30);
const IGNORE: &str = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)";

/// Ada (A, the reader) and Björn (B, the poster) in one community with #general and #general-2.
async fn two_people(tag: &str) -> (Host, Person, Person, [u8; 16]) {
    let host = tokio::task::spawn_blocking({
        let tag = tag.to_owned();
        move || start_host(&tag, "127.0.0.1:0", None)
    })
    .await
    .unwrap();
    let invite = host.invites.last().unwrap().clone();
    let a = sign_up(&host, &invite, "ada", "ada", tag).await;
    let b = sign_up(&host, &invite, "bjorn", "bjorn", tag).await;
    tokio::task::spawn_blocking(move || {
        let c = community_with(&host, &a, "gpui", &[&b], &[(0, "general-2", None)]);
        clear_session(&a);
        clear_session(&b);
        (host, a, b, c)
    })
    .await
    .unwrap()
}

async fn channel_named(client: &Client, community: [u8; 16], name: &'static str) -> ChannelId {
    let s = wait_for(client, WAIT, "the channel list", |s| {
        s.channel_named(CommunityId(community), name).is_some()
    })
    .await;
    s.channel_named(CommunityId(community), name).unwrap().id
}

async fn both_in(a: &Client, b: &Client, channel: ChannelId) {
    a.open_channel(channel).await.unwrap().expect("a opens it");
    b.open_channel(channel).await.unwrap().expect("b joins it");
}

fn seq_of(s: &AppState, channel: ChannelId, body: &str) -> Option<u64> {
    s.timelines
        .get(&channel)?
        .items
        .iter()
        .find(|i| i.body == body)?
        .seq
}

/// The marker a stopped Ada's store holds for `ch`: waits until the store is closed, so no write of the old runtime can
/// follow, then reads it. (The first message read can also cover rows that are no bubble, such as Ada's own history
/// share, so it is not always the sequence number of "seen".)
async fn stopped_marker(a: Client, pa: &Person, ch: ChannelId) -> u64 {
    let probe = a.store_probe();
    a.stop();
    for _ in 0..200 {
        if probe.is_closed() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(probe.is_closed(), "the store closes once Ada has stopped");
    read_marker(pa, ch.0)
}

/// What a timed-out backlog wait needs to say which step is missing: not listed, not stored or not read. Counts and
/// flags only, no ids, names or message content.
fn backlog_state(s: &AppState, ch: ChannelId) -> String {
    format!(
        "communities_loaded={} communities={} timeline_exists={} timeline_items={} unread={} messages_unavailable={}",
        s.communities_loaded,
        s.communities.len(),
        s.timelines.contains_key(&ch),
        s.timelines.get(&ch).map_or(0, |t| t.items.len()),
        s.unread_of(ch),
        s.messages.unavailable.contains_key(&ch),
    )
}

/// Waits for the backlog (x3) to be shown and read; a timeout names the state, not the whole `AppState`.
async fn wait_backlog_read(
    a: &Client,
    within: Duration,
    ch: ChannelId,
) -> std::sync::Arc<AppState> {
    let mut rx = a.state();
    let deadline = std::time::Instant::now() + within;
    loop {
        let s = rx.borrow_and_update().clone();
        if seq_of(&s, ch, "x3").is_some() && s.unread_of(ch) == 0 {
            return s;
        }
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        assert!(
            !left.is_zero(),
            "timed out waiting for the backlog read with its divider: {}",
            backlog_state(&s, ch)
        );
        let _ = tokio::time::timeout(left, rx.changed()).await;
    }
}

/// The divider is the stored marker (the line the person sees above the backlog), and that marker lies from "seen" up
/// to, not including, the first backlog message.
fn assert_divider_is_marker(s: &AppState, ch: ChannelId, marker: u64) {
    assert_eq!(
        s.dividers.get(&top(ch)),
        Some(&marker),
        "the divider is the marker from before the backlog"
    );
    let seen = seq_of(s, ch, "seen").unwrap();
    let x1 = seq_of(s, ch, "x1").unwrap();
    assert!(
        seen <= marker && marker < x1,
        "the marker {marker} lies from seen ({seen}) up to the backlog ({x1})"
    );
}

fn top(channel: ChannelId) -> DividerKey {
    DividerKey {
        channel,
        thread: None,
    }
}

/// B posts `bodies` in `channel`; A holds all of them (stored, so with a sequence number) before this answers.
async fn b_posts(a: &Client, b: &Client, channel: ChannelId, bodies: &[&str]) {
    for body in bodies {
        b.send_text(channel, (*body).into())
            .await
            .unwrap()
            .expect("queued");
    }
    let last = bodies.last().copied().unwrap();
    wait_for(a, WAIT, "a to hold b's posts", |s| {
        seq_of(s, channel, last).is_some()
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn focusing_a_channel_captures_the_divider_before_it_marks_read() {
    let _ = IGNORE;
    let (_host, pa, pb, c) = two_people("unread-divider").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let ch = channel_named(&a, c, "general").await;
    channel_named(&b, c, "general").await;
    both_in(&a, &b, ch).await;

    b_posts(&a, &b, ch, &["one", "two", "three"]).await;
    wait_for(&a, WAIT, "three unread", |s| s.unread_of(ch) == 3).await;
    assert!(
        a.state().borrow().dividers.is_empty(),
        "nothing is focused, so no divider yet"
    );

    a.focus(Some(ch));
    let s = wait_for(&a, WAIT, "the channel read with its divider", |s| {
        s.unread_of(ch) == 0 && s.dividers.contains_key(&top(ch))
    })
    .await;
    assert_eq!(s.dividers[&top(ch)], 0, "the marker as it stood on opening");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn mark_unread_holds_until_the_channel_is_left() {
    let (_host, pa, pb, c) = two_people("unread-hold").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let ch = channel_named(&a, c, "general").await;
    let other = channel_named(&a, c, "general-2").await;
    channel_named(&b, c, "general").await;
    both_in(&a, &b, ch).await;

    b_posts(&a, &b, ch, &["m1", "m2", "m3"]).await;
    a.focus(Some(ch));
    let s = wait_for(&a, WAIT, "the channel read", |s| s.unread_of(ch) == 0).await;
    let second = seq_of(&s, ch, "m2").unwrap();

    a.mark_unread(ch, second)
        .await
        .unwrap()
        .expect("marks unread");
    let s = wait_for(&a, WAIT, "two unread and the divider", |s| {
        s.unread_of(ch) == 2 && s.dividers.get(&top(ch)) == Some(&(second - 1))
    })
    .await;
    assert_eq!(s.unread_of(ch), 2);

    // A stays on the channel: the held auto-read lets the count grow.
    b_posts(&a, &b, ch, &["m4"]).await;
    wait_for(&a, WAIT, "three unread while held", |s| {
        s.unread_of(ch) == 3
    })
    .await;

    // Focus moves away (the divider goes), and back: the divider is the marker at the reopen, the channel is read.
    a.focus(Some(other));
    wait_for(&a, WAIT, "the divider gone", |s| {
        !s.dividers.contains_key(&top(ch))
    })
    .await;
    a.focus(Some(ch));
    let s = wait_for(&a, WAIT, "the channel read again with its divider", |s| {
        s.unread_of(ch) == 0 && s.dividers.contains_key(&top(ch))
    })
    .await;
    assert_eq!(s.dividers[&top(ch)], second - 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn opening_a_thread_reads_it_and_the_channel_count_skips_replies() {
    let (_host, pa, pb, c) = two_people("unread-thread").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let ch = channel_named(&a, c, "general").await;
    channel_named(&b, c, "general").await;
    both_in(&a, &b, ch).await;

    b_posts(&a, &b, ch, &["root"]).await;
    let s = wait_for(&a, WAIT, "the root listed", |s| {
        seq_of(s, ch, "root").is_some()
    })
    .await;
    let root: MessageId = s.timelines[&ch]
        .items
        .iter()
        .find(|i| i.body == "root")
        .and_then(|i| i.msg_id)
        .unwrap();
    a.focus(Some(ch));
    wait_for(&a, WAIT, "the root read", |s| s.unread_of(ch) == 0).await;
    a.threads().track(ch);

    for reply in ["r1", "r2"] {
        b.threads()
            .send_in_thread(ch, root, reply.into())
            .await
            .unwrap()
            .expect("queued");
    }
    let s = wait_for(&a, WAIT, "two unread replies on the summary", |s| {
        s.threads.summary(ch, root).is_some_and(|x| x.unread == 2)
    })
    .await;
    assert_eq!(s.unread_of(ch), 0, "a reply is not a top-level unread row");

    a.threads().open(ch, root).await.unwrap().expect("opens");
    let s = wait_for(&a, WAIT, "the thread read", |s| {
        s.threads.summary(ch, root).is_some_and(|x| x.unread == 0)
            && s.dividers.contains_key(&DividerKey {
                channel: ch,
                thread: Some(root),
            })
    })
    .await;
    assert_eq!(
        s.dividers[&DividerKey {
            channel: ch,
            thread: Some(root)
        }],
        0,
        "the thread's marker as it stood on opening"
    );

    a.threads().close();
    let s = wait_for(&a, WAIT, "the thread divider gone", |s| {
        !s.dividers.contains_key(&DividerKey {
            channel: ch,
            thread: Some(root),
        })
    })
    .await;
    assert_eq!(s.threads.open, None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn the_mentions_inbox_pages_newest_first() {
    let (_host, pa, pb, c) = two_people("unread-mentions").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let ch = channel_named(&a, c, "general").await;
    channel_named(&b, c, "general").await;
    both_in(&a, &b, ch).await;

    let me = hex(&pa.user_id);
    for n in 0..30 {
        b.send_text(ch, format!("<@{me}> n{n}"))
            .await
            .unwrap()
            .expect("queued");
    }
    wait_for(&a, WAIT, "thirty mentions", |s| {
        s.unread.get(&ch).is_some_and(|b| b.mentions == 30)
    })
    .await;
    assert_eq!(
        dilla_client::state::mention_total(&a.state().borrow()),
        30,
        "the badge total"
    );

    a.mentions().load().await.unwrap().expect("loads");
    let s = a.state().borrow().clone();
    assert_eq!(s.mentions.rows.len(), 25);
    assert!(s.mentions.more);
    assert!(!s.mentions.loading);
    assert!(s.mentions.rows.iter().all(|r| r.channel == ch && r.unread));
    assert!(
        s.mentions.rows.windows(2).all(|w| w[0].seq > w[1].seq),
        "newest first"
    );
    let newest_of_first_page = s.mentions.rows[24].seq;

    a.mentions().more().await.unwrap().expect("more");
    let s = a.state().borrow().clone();
    assert_eq!(s.mentions.rows.len(), 30);
    assert!(!s.mentions.more);
    assert!(s.mentions.rows[25].seq < newest_of_first_page);
    assert!(
        s.mentions.rows.windows(2).all(|w| w[0].seq > w[1].seq),
        "still newest first"
    );
}

/// The id of the top-level message `body` of `channel`, as the state lists it.
fn msg_of(s: &AppState, channel: ChannelId, body: &str) -> Option<MessageId> {
    s.timelines
        .get(&channel)?
        .items
        .iter()
        .find(|i| i.body == body)?
        .msg_id
}

fn thread_key(channel: ChannelId, root: MessageId) -> DividerKey {
    DividerKey {
        channel,
        thread: Some(root),
    }
}

fn reply_seq(s: &AppState, root: MessageId, body: &str) -> Option<u64> {
    s.threads
        .threads
        .get(&root)?
        .replies
        .iter()
        .find(|r| r.body == body)?
        .seq
}

/// B posts and waits until its own posts are stored.
async fn b_posts_alone(b: &Client, channel: ChannelId, bodies: &[&str]) {
    for body in bodies {
        b.send_text(channel, (*body).into())
            .await
            .unwrap()
            .expect("queued");
    }
    let last = bodies.last().copied().unwrap();
    wait_for(b, WAIT, "b to store its posts", |s| {
        seq_of(s, channel, last).is_some()
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn two_quick_more_calls_append_each_row_once() {
    let (_host, pa, pb, c) = two_people("unread-mentions-twice").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let ch = channel_named(&a, c, "general").await;
    channel_named(&b, c, "general").await;
    both_in(&a, &b, ch).await;
    let me = hex(&pa.user_id);
    for n in 0..30 {
        b.send_text(ch, format!("<@{me}> n{n}"))
            .await
            .unwrap()
            .expect("queued");
    }
    wait_for(&a, WAIT, "thirty mentions", |s| {
        s.unread.get(&ch).is_some_and(|b| b.mentions == 30)
    })
    .await;
    a.mentions().load().await.unwrap().expect("loads");
    // A scroll sentinel that fires twice.
    let (m1, m2) = (a.mentions(), a.mentions());
    let (x, y) = tokio::join!(m1.more(), m2.more());
    x.unwrap().expect("first more");
    y.unwrap().expect("second more");
    let s = a.state().borrow().clone();
    let ids: std::collections::HashSet<_> = s.mentions.rows.iter().map(|r| r.msg_id).collect();
    assert_eq!(s.mentions.rows.len(), 30);
    assert_eq!(ids.len(), 30, "no row twice");
    assert!(!s.mentions.more);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn thread_mark_unread_holds_until_the_pane_closes_or_another_thread_opens() {
    let (_host, pa, pb, c) = two_people("unread-thread-hold").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let ch = channel_named(&a, c, "general").await;
    channel_named(&b, c, "general").await;
    both_in(&a, &b, ch).await;

    b_posts(&a, &b, ch, &["root", "other"]).await;
    let s = wait_for(&a, WAIT, "both roots listed", |s| {
        msg_of(s, ch, "other").is_some()
    })
    .await;
    let (root, other) = (
        msg_of(&s, ch, "root").unwrap(),
        msg_of(&s, ch, "other").unwrap(),
    );
    a.focus(Some(ch));
    wait_for(&a, WAIT, "the roots read", |s| s.unread_of(ch) == 0).await;
    a.threads().track(ch);
    for reply in ["r1", "r2"] {
        b.threads()
            .send_in_thread(ch, root, reply.into())
            .await
            .unwrap()
            .expect("queued");
    }
    wait_for(&a, WAIT, "two unread replies", |s| {
        s.threads.summary(ch, root).is_some_and(|x| x.unread == 2)
    })
    .await;
    a.threads().open(ch, root).await.unwrap().expect("opens");
    let s = wait_for(&a, WAIT, "the thread read", |s| {
        s.threads.summary(ch, root).is_some_and(|x| x.unread == 0)
            && reply_seq(s, root, "r2").is_some()
    })
    .await;
    let second = reply_seq(&s, root, "r2").unwrap();

    a.threads()
        .mark_unread(ch, root, second)
        .await
        .unwrap()
        .expect("marks unread");
    let s = wait_for(&a, WAIT, "one unread reply and the divider", |s| {
        s.threads.summary(ch, root).is_some_and(|x| x.unread == 1)
            && s.dividers.get(&thread_key(ch, root)) == Some(&(second - 1))
    })
    .await;
    assert_eq!(s.threads.open.map(|o| o.root), Some(root));

    // A reply arrives while the pane is open and held: the count grows, nothing reads it.
    b.threads()
        .send_in_thread(ch, root, "r3".into())
        .await
        .unwrap()
        .expect("queued");
    wait_for(&a, WAIT, "two unread while held", |s| {
        s.threads.summary(ch, root).is_some_and(|x| x.unread == 2)
    })
    .await;

    // Closing the pane releases the hold, and the reopen reads the thread with a divider from the held marker.
    a.threads().close();
    wait_for(&a, WAIT, "the pane closed", |s| s.threads.open.is_none()).await;
    a.threads().open(ch, root).await.unwrap().expect("reopens");
    let s = wait_for(&a, WAIT, "the thread read again", |s| {
        s.threads.summary(ch, root).is_some_and(|x| x.unread == 0)
            && s.dividers.contains_key(&thread_key(ch, root))
    })
    .await;
    assert_eq!(s.dividers[&thread_key(ch, root)], second - 1);

    // Another thread opening releases a hold as well.
    a.threads()
        .mark_unread(ch, root, second)
        .await
        .unwrap()
        .expect("marks unread again");
    wait_for(&a, WAIT, "unread again", |s| {
        s.threads.summary(ch, root).is_some_and(|x| x.unread == 2)
    })
    .await;
    a.threads()
        .open(ch, other)
        .await
        .unwrap()
        .expect("opens other");
    a.threads()
        .open(ch, root)
        .await
        .unwrap()
        .expect("opens root");
    wait_for(
        &a,
        WAIT,
        "the first thread read after the other was open",
        |s| s.threads.summary(ch, root).is_some_and(|x| x.unread == 0),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_restart_with_unread_in_the_focused_channel_keeps_its_divider() {
    let (_host, pa, pb, c) = two_people("unread-cold-start").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let ch = channel_named(&a, c, "general").await;
    channel_named(&b, c, "general").await;
    both_in(&a, &b, ch).await;

    b_posts(&a, &b, ch, &["seen"]).await;
    a.focus(Some(ch));
    wait_for(&a, WAIT, "the first message read", |s| s.unread_of(ch) == 0).await;

    // Ada quits; three messages come in meanwhile; she starts again with the channel focused at launch.
    let marker = stopped_marker(a, &pa, ch).await;
    clear_session(&pa);
    b_posts_alone(&b, ch, &["x1", "x2", "x3"]).await;
    let a = start(&pa).await;
    a.focus(Some(ch));
    let s = wait_backlog_read(&a, WAIT, ch).await;
    assert_divider_is_marker(&s, ch, marker);
}

/// The restart test above, with the restart's structure read refused twice (429 on the per-device read meter, as in
/// desktop alpha.46): no second ready and no op 54 comes, so only the client's own retry lists the server again. Without
/// that retry the channel stays held and the backlog is never shown or read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_restart_whose_structure_read_is_refused_still_reads_its_backlog_with_its_divider() {
    use dilla_client::client::structure_faults;
    let (_host, pa, pb, c) = two_people("unread-refused-restart").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let ch = channel_named(&a, c, "general").await;
    channel_named(&b, c, "general").await;
    both_in(&a, &b, ch).await;

    b_posts(&a, &b, ch, &["seen"]).await;
    a.focus(Some(ch));
    wait_for(&a, WAIT, "the first message read", |s| s.unread_of(ch) == 0).await;

    let marker = stopped_marker(a, &pa, ch).await;
    clear_session(&pa);
    b_posts_alone(&b, ch, &["x1", "x2", "x3"]).await;
    structure_faults::fail_next_structure_reads(pa.device_id, 2);
    let a = start(&pa).await;
    a.focus(Some(ch));
    let s = wait_backlog_read(&a, Duration::from_secs(40), ch).await;
    assert_divider_is_marker(&s, ch, marker);
}

/// The gpui9 client-shard flake of the test above: the launch focus came after the first ready (a loaded runner
/// scheduled the test late) but before that ready's catch-up stored the backlog. The divider was only kept for a focus
/// before the first ready, so the backlog was read with no divider. A focus taken while the channel's store is behind
/// the head the ready names keeps the marker until the backlog is visible, as one before the ready does.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_launch_focus_after_the_ready_but_before_the_backlog_keeps_its_divider() {
    use dilla_client::client::read_faults;
    let (_host, pa, pb, c) = two_people("unread-late-focus").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let ch = channel_named(&a, c, "general").await;
    let other = channel_named(&a, c, "general-2").await;
    channel_named(&b, c, "general").await;
    both_in(&a, &b, ch).await;

    b_posts(&a, &b, ch, &["seen"]).await;
    a.focus(Some(ch));
    wait_for(&a, WAIT, "the first message read", |s| s.unread_of(ch) == 0).await;

    let marker = stopped_marker(a, &pa, ch).await;
    clear_session(&pa);
    b_posts_alone(&b, ch, &["x1", "x2", "x3"]).await;
    // Ada starts again; her ready is in, its catch-up (the backlog) is held; then the channel is focused.
    let catch_up = read_faults::hold_catch_up(pa.device_id);
    let a = start(&pa).await;
    wait_for(&a, WAIT, "the ready", |s| s.connection.readies >= 1).await;
    a.focus(Some(ch));
    // Answered after the focus is taken (the publisher takes them in order); `other` is a channel Ada never opened, so
    // nothing is marked.
    a.mark_read(other).await.unwrap().expect("the round trip");
    assert!(
        seq_of(&a.state().borrow(), ch, "x1").is_none(),
        "the backlog is not stored yet"
    );
    drop(catch_up);
    let s = wait_backlog_read(&a, WAIT, ch).await;
    assert_divider_is_marker(&s, ch, marker);
}

/// The other side of the test above (review of 06b6ac3b0): a launch focus that holds the read marker for a backlog that
/// brings nothing lets it go when the catch-up ends. A message that then comes in live, read as it lands, gets no
/// "new messages" divider.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_launch_focus_on_an_empty_backlog_reads_live_messages_without_a_divider() {
    use dilla_client::client::read_faults;
    let (_host, pa, pb, c) = two_people("unread-empty-backlog").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let ch = channel_named(&a, c, "general").await;
    let other = channel_named(&a, c, "general-2").await;
    channel_named(&b, c, "general").await;
    both_in(&a, &b, ch).await;

    b_posts(&a, &b, ch, &["seen"]).await;
    a.focus(Some(ch));
    wait_for(&a, WAIT, "the first message read", |s| s.unread_of(ch) == 0).await;

    // Ada quits and starts again with nothing new; the channel is focused while the ready's catch-up is held.
    a.stop();
    clear_session(&pa);
    let catch_up = read_faults::hold_catch_up(pa.device_id);
    let a = start(&pa).await;
    wait_for(&a, WAIT, "the ready", |s| s.connection.readies >= 1).await;
    a.focus(Some(ch));
    // The rest of the ready's job (and what it reports) is done before the catch-up goes: its end is the last word.
    let deadline = std::time::Instant::now() + WAIT;
    while !read_faults::ready_job_done(&a) {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for the ready's job"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    a.mark_read(other).await.unwrap().expect("the round trip");
    drop(catch_up);
    // The catch-up reads nothing new and ends; the round trip after it is answered once the publisher took its report.
    let deadline = std::time::Instant::now() + WAIT;
    while read_faults::backlog_pending(&a, ch).await {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for the catch-up to end"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    a.mark_read(other).await.unwrap().expect("the round trip");

    // B writes while Ada watches the channel: read as it lands, under no divider.
    b.send_text(ch, "live".into())
        .await
        .unwrap()
        .expect("queued");
    let s = wait_for(&a, WAIT, "the live message read", |s| {
        seq_of(s, ch, "live").is_some() && s.unread_of(ch) == 0
    })
    .await;
    assert_eq!(
        s.dividers.get(&top(ch)),
        None,
        "a message that came in while the channel was shown has no divider"
    );
}

/// A blocked sender's mention rows leave an opened inbox at once and return on unblock; an inbox nobody opened is not read
/// by the change.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_block_change_rereads_an_opened_mentions_inbox() {
    let (_host, pa, pb, c) = two_people("unread-block-mentions").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let ch = channel_named(&a, c, "general").await;
    channel_named(&b, c, "general").await;
    both_in(&a, &b, ch).await;
    let (me, bjorn) = (hex(&pa.user_id), dilla_client::state::UserId(pb.user_id));
    for n in 0..2 {
        b.send_text(ch, format!("<@{me}> m{n}"))
            .await
            .unwrap()
            .expect("queued");
    }
    wait_for(&a, WAIT, "two mentions", |s| {
        s.unread.get(&ch).is_some_and(|b| b.mentions == 2)
    })
    .await;

    // Never opened: the change reads nothing into it.
    a.blocks().block(bjorn).await.unwrap().expect("blocks");
    assert!(a.state().borrow().mentions.rows.is_empty());
    a.blocks().unblock(bjorn).await.unwrap().expect("unblocks");
    assert!(
        a.state().borrow().mentions.rows.is_empty(),
        "an inbox nobody opened stays unread"
    );

    a.mentions().load().await.unwrap().expect("loads");
    assert_eq!(a.state().borrow().mentions.rows.len(), 2);
    a.blocks().block(bjorn).await.unwrap().expect("blocks");
    assert!(
        a.state().borrow().mentions.rows.is_empty(),
        "the blocked sender's rows are gone as the block answers"
    );
    a.blocks().unblock(bjorn).await.unwrap().expect("unblocks");
    assert_eq!(
        a.state().borrow().mentions.rows.len(),
        2,
        "and back on unblock"
    );
}

/// A thread's unread count leaves a blocked replier out as the block answers, and counts them again on unblock.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_block_change_refreshes_the_thread_counts() {
    let (_host, pa, pb, c) = two_people("unread-block-threads").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let ch = channel_named(&a, c, "general").await;
    channel_named(&b, c, "general").await;
    both_in(&a, &b, ch).await;
    let bjorn = dilla_client::state::UserId(pb.user_id);
    b_posts(&a, &b, ch, &["root"]).await;
    let s = wait_for(&a, WAIT, "the root listed", |s| {
        msg_of(s, ch, "root").is_some()
    })
    .await;
    let root = msg_of(&s, ch, "root").unwrap();
    a.focus(Some(ch));
    wait_for(&a, WAIT, "the root read", |s| s.unread_of(ch) == 0).await;
    a.threads().track(ch);
    for reply in ["r1", "r2"] {
        b.threads()
            .send_in_thread(ch, root, reply.into())
            .await
            .unwrap()
            .expect("queued");
    }
    wait_for(&a, WAIT, "two unread replies", |s| {
        s.threads.summary(ch, root).is_some_and(|x| x.unread == 2)
    })
    .await;
    a.blocks().block(bjorn).await.unwrap().expect("blocks");
    let s = a.state().borrow().clone();
    assert!(
        s.threads.summary(ch, root).is_none_or(|x| x.unread == 0),
        "the blocked replier's unread replies are gone as the block answers"
    );
    a.blocks().unblock(bjorn).await.unwrap().expect("unblocks");
    let s = a.state().borrow().clone();
    assert!(
        s.threads.summary(ch, root).is_some_and(|x| x.unread == 2),
        "and counted again on unblock"
    );
}

/// The mention flake of the gpui9 release run (dilla-desktop's `a_clicked_mention_leaves_its_channel_read`): the UI
/// left the focused channel (`focus(None)`, the mentions inbox) while the publisher was still re-reading it, and a
/// message that landed in it meanwhile was marked read by that re-read, before the publisher took the new focus. A
/// channel the UI has left is not read by a re-read that was under way: the message stays unread.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_message_landing_as_the_channel_is_left_stays_unread() {
    use dilla_client::client::read_faults;
    let (_host, pa, pb, c) = two_people("unread-left").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let ch = channel_named(&a, c, "general").await;
    channel_named(&b, c, "general").await;
    both_in(&a, &b, ch).await;
    b_posts(&a, &b, ch, &["before"]).await;
    a.focus(Some(ch));
    let s = wait_for(&a, WAIT, "the channel read", |s| s.unread_of(ch) == 0).await;
    let before = seq_of(&s, ch, "before").unwrap();

    // B's message lands in A's store; A's publisher holds as it re-reads the channel (as a loaded runner's does): it
    // took the head, with the message, and has not marked it yet.
    let mut hold = read_faults::hold_channel_refresh(pa.device_id, ch.0, before);
    b.send_text(ch, "as A leaves".into())
        .await
        .unwrap()
        .expect("queued");
    tokio::time::timeout(WAIT, hold.engaged())
        .await
        .expect("A's re-read of the channel holds");
    // The UI leaves the channel while that re-read is under way.
    a.focus(None);
    drop(hold);
    let s = wait_for(&a, WAIT, "A to show the message", |s| {
        seq_of(s, ch, "as A leaves").is_some()
    })
    .await;
    assert_eq!(
        s.unread_of(ch),
        1,
        "the channel was left before its re-read marked it: the message stays unread"
    );
}

/// The same race in the thread pane: a reply lands in the open thread, the area's refresh reads the thread's head, and
/// the pane closes before that read marks it. The reply was never shown: it stays unread.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_reply_landing_as_the_thread_closes_stays_unread() {
    use dilla_client::client::read_faults;
    let (_host, pa, pb, c) = two_people("unread-thread-left").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let ch = channel_named(&a, c, "general").await;
    channel_named(&b, c, "general").await;
    both_in(&a, &b, ch).await;
    b_posts(&a, &b, ch, &["root"]).await;
    let s = wait_for(&a, WAIT, "the root listed", |s| {
        seq_of(s, ch, "root").is_some()
    })
    .await;
    let root = msg_of(&s, ch, "root").unwrap();
    let root_seq = seq_of(&s, ch, "root").unwrap();
    a.focus(Some(ch));
    wait_for(&a, WAIT, "the root read", |s| s.unread_of(ch) == 0).await;
    a.threads().track(ch);
    a.threads().open(ch, root).await.unwrap().expect("opens");

    // B's reply lands; A's refresh of the open thread holds once it took the head, with the reply, unmarked.
    let mut hold = read_faults::hold_thread_read(pa.device_id, root.0, root_seq);
    b.threads()
        .send_in_thread(ch, root, "as the pane closes".into())
        .await
        .unwrap()
        .expect("queued");
    tokio::time::timeout(WAIT, hold.engaged())
        .await
        .expect("A's read of the open thread holds");
    // The pane closes while that read is under way.
    a.threads().close();
    drop(hold);
    let s = wait_for(&a, WAIT, "the reply on the summary", |s| {
        s.threads.summary(ch, root).is_some_and(|x| x.count == 1)
    })
    .await;
    assert_eq!(
        s.threads.summary(ch, root).map(|x| x.unread),
        Some(1),
        "the pane closed before the read marked the thread: the reply stays unread"
    );
}

/// Nightly 2026-12-22 (thread_mark_unread_holds_until_the_pane_closes_or_another_thread_opens): a refresh's read of the
/// open thread that started before "Mark unread" held it went on to mark the thread read after the hold, so the marked
/// replies were read again and a reply arriving under the hold counted one, not two. Mark unread lands while such a read
/// is under way (it has taken the head, with a new reply, unmarked): the read must not mark the thread.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn mark_unread_landing_during_a_read_of_the_open_thread_holds() {
    use dilla_client::client::read_faults;
    let (_host, pa, pb, c) = two_people("unread-thread-hold-race").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let ch = channel_named(&a, c, "general").await;
    channel_named(&b, c, "general").await;
    both_in(&a, &b, ch).await;
    b_posts(&a, &b, ch, &["root"]).await;
    let s = wait_for(&a, WAIT, "the root listed", |s| {
        msg_of(s, ch, "root").is_some()
    })
    .await;
    let root = msg_of(&s, ch, "root").unwrap();
    a.focus(Some(ch));
    wait_for(&a, WAIT, "the root read", |s| s.unread_of(ch) == 0).await;
    a.threads().track(ch);
    for reply in ["r1", "r2"] {
        b.threads()
            .send_in_thread(ch, root, reply.into())
            .await
            .unwrap()
            .expect("queued");
    }
    wait_for(&a, WAIT, "two unread replies", |s| {
        s.threads.summary(ch, root).is_some_and(|x| x.unread == 2)
    })
    .await;
    a.threads().open(ch, root).await.unwrap().expect("opens");
    let s = wait_for(&a, WAIT, "the thread read", |s| {
        s.threads.summary(ch, root).is_some_and(|x| x.unread == 0)
            && reply_seq(s, root, "r2").is_some()
    })
    .await;
    let second = reply_seq(&s, root, "r2").unwrap();

    // r3 lands; A's refresh of the open thread holds once it took the head, with r3, unmarked.
    let mut hold = read_faults::hold_thread_read(pa.device_id, root.0, second);
    b.threads()
        .send_in_thread(ch, root, "r3".into())
        .await
        .unwrap()
        .expect("queued");
    tokio::time::timeout(WAIT, hold.engaged())
        .await
        .expect("A's read of the open thread holds");
    // Mark unread from r2 while that read is under way: r2 and r3 are unread.
    a.threads()
        .mark_unread(ch, root, second)
        .await
        .unwrap()
        .expect("marks unread");
    drop(hold);

    // The held read goes on and must not read the thread: r4 under the hold makes three.
    b.threads()
        .send_in_thread(ch, root, "r4".into())
        .await
        .unwrap()
        .expect("queued");
    let s = wait_for(&a, WAIT, "the reply on the summary", |s| {
        s.threads.summary(ch, root).is_some_and(|x| x.count == 4)
    })
    .await;
    assert_eq!(
        s.threads.summary(ch, root).map(|x| x.unread),
        Some(3),
        "Mark unread held the thread: r2, r3 and r4 stay unread"
    );
}
