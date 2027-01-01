//! Task 11's client tests for the threads area (standard procedure S2), against a real dillad (dilla-testhost).
//!
//! Ports `e2e/web/threads.spec.ts` (tests 1 to 3; 4 and 5 need search and pins, Task 28) and the reply part of
//! `e2e/web/conversation.spec.ts`. Two Rust clients, A and B, play Ada and Björn: the web spec's browser and its native
//! peer. Needs `target/dilla-testhost` and the WASI core, like `tests/sync.rs`; the tests are `#[ignore]`d.

use std::time::Duration;

use dilla_client::Client;
use dilla_client::features::threads::ReadFrom;
use dilla_client::state::messages::Quoted;
use dilla_client::state::threads::OpenThread;
use dilla_client::state::{AppState, ChannelId, CommunityId, MessageId, TimelineItemState, UserId};
use dilla_client::testing::host::{
    Host, Person, clear_session, community_with, sign_up, start, start_host, wait_for,
};

const WAIT: Duration = Duration::from_secs(30);

/// Two people in one community with #general and #general-2, signed up, set up and with their sessions cleared.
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

/// Both clients hold the channel's group.
async fn both_in(a: &Client, b: &Client, channel: ChannelId) {
    a.open_channel(channel).await.unwrap().expect("a opens it");
    b.open_channel(channel).await.unwrap().expect("b joins it");
}

fn item_with<'a>(
    s: &'a AppState,
    channel: ChannelId,
    body: &str,
) -> Option<&'a dilla_client::state::TimelineItem> {
    s.timelines
        .get(&channel)?
        .items
        .iter()
        .find(|i| i.body == body)
}

fn channel_lists(s: &AppState, channel: ChannelId, body: &str) -> bool {
    item_with(s, channel, body).is_some()
}

fn thread_bodies(s: &AppState, root: MessageId) -> Vec<String> {
    s.threads
        .threads
        .get(&root)
        .map(|d| d.replies.iter().map(|r| r.body.clone()).collect())
        .unwrap_or_default()
}

fn count_of(s: &AppState, channel: ChannelId, root: MessageId) -> u32 {
    s.threads.summary(channel, root).map_or(0, |x| x.count)
}

/// A root posted by `a` in `channel`, held by both. Answers its id.
async fn root_by(a: &Client, b: &Client, channel: ChannelId, body: &str) -> MessageId {
    a.send_text(channel, body.into())
        .await
        .unwrap()
        .expect("queued");
    wait_for(b, WAIT, "b to hold the root", |s| {
        item_with(s, channel, body).is_some_and(|i| i.seq.is_some())
    })
    .await;
    let s = wait_for(a, WAIT, "a to store the root", |s| {
        item_with(s, channel, body).is_some_and(|i| i.seq.is_some())
    })
    .await;
    item_with(&s, channel, body).unwrap().msg_id.unwrap()
}

/// e2e/web/threads.spec.ts, "a reply in a thread shows its count on both sides, the pane sits in the aside, and a reload
/// keeps it".
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn thread_reply_count_both_sides_aside_and_kept_after_restart() {
    let (_host, pa, pb, c) = two_people("thread-count").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let general = channel_named(&a, c, "general").await;
    channel_named(&b, c, "general").await;
    both_in(&a, &b, general).await;
    let root = root_by(&a, &b, general, "plan").await;

    // Ada opens the thread: the aside's state names it, empty so far.
    a.threads().track(general);
    a.threads()
        .open(general, root)
        .await
        .unwrap()
        .expect("opens");
    let s = wait_for(&a, WAIT, "the thread to be read", |s| {
        s.threads.threads.contains_key(&root)
    })
    .await;
    assert_eq!(
        s.threads.open,
        Some(OpenThread {
            channel: general,
            root
        })
    );
    assert_eq!(
        s.threads.threads[&root]
            .root
            .as_ref()
            .map(|r| r.body.as_str()),
        Some("plan")
    );
    assert!(s.threads.threads[&root].replies.is_empty());

    // Björn replies through the thread id: it shows in the pane and as a count on the root, never in the channel.
    b.threads()
        .send_in_thread(general, root, "ok".into())
        .await
        .unwrap()
        .expect("queued");
    let s = wait_for(&a, WAIT, "Björn's reply in the pane and its count", |s| {
        thread_bodies(s, root) == ["ok"] && count_of(s, general, root) == 1
    })
    .await;
    assert!(
        !channel_lists(&s, general, "ok"),
        "a thread reply is not a row of the channel"
    );
    let reply = &s.threads.threads[&root].replies[0];
    assert_eq!(reply.sender_user, Some(UserId(pb.user_id)));
    assert!(!reply.own, "Björn's reply is not Ada's");

    // Ada replies from the pane: Björn receives it, and both counts read 2.
    let go = a
        .threads()
        .send_in_thread(general, root, "go".into())
        .await
        .unwrap()
        .expect("queued");
    let s = wait_for(&a, WAIT, "Ada's own reply stored and counted", |s| {
        s.threads.threads.get(&root).is_some_and(|d| {
            d.replies.len() == 2
                && d.replies[1].state == TimelineItemState::Ok
                && d.replies[1].seq.is_some()
                && d.replies[1].msg_id == Some(go)
        }) && count_of(s, general, root) == 2
    })
    .await;
    assert!(s.threads.threads[&root].replies[1].own);
    assert!(
        !channel_lists(&s, general, "go"),
        "not even Ada's own reply is a row of the channel"
    );
    b.threads().track(general);
    let s = wait_for(&b, WAIT, "Björn's count of 2", |s| {
        count_of(s, general, root) == 2
    })
    .await;
    assert!(!channel_lists(&s, general, "ok") && !channel_lists(&s, general, "go"));
    assert!(channel_lists(&s, general, "plan"), "the root stays");

    // A second thread closes the first (the worker keeps one open), and closing forgets what was read.
    a.threads().close();
    let s = wait_for(&a, WAIT, "the pane to close", |s| s.threads.open.is_none()).await;
    assert!(s.threads.threads.is_empty());
    assert_eq!(
        s.threads.last_open,
        Some(OpenThread {
            channel: general,
            root
        })
    );
    // `reopen_last` stays for its other callers; since alpha.30 the header button lists the channel's threads instead of
    // reopening the last one (wave B's Q9, reversed: `the_list_shows_the_channels_threads_by_last_reply`).
    a.threads().reopen_last().await.unwrap().expect("reopens");
    wait_for(&a, WAIT, "the last thread again", |s| {
        thread_bodies(s, root) == ["ok", "go"]
    })
    .await;

    // A thread's draft is its own: it survives a restart and never touches the channel's.
    a.threads().set_draft(root, "half a repl");
    assert_eq!(a.threads().draft(root), "half a repl");
    a.threads().set_draft(root, "");
    assert_eq!(a.threads().draft(root), "");
    a.threads().set_draft(root, "kept");

    // A reload keeps the count and the thread.
    a.stop();
    clear_session(&pa);
    let a = start(&pa).await;
    channel_named(&a, c, "general").await;
    a.threads().track(general);
    let s = wait_for(&a, WAIT, "the count after a restart", |s| {
        count_of(s, general, root) == 2
    })
    .await;
    assert!(
        !channel_lists(&s, general, "ok"),
        "the channel still leaves the reply out"
    );
    a.threads()
        .open(general, root)
        .await
        .unwrap()
        .expect("opens");
    wait_for(&a, WAIT, "both replies after a restart", |s| {
        thread_bodies(s, root) == ["ok", "go"]
    })
    .await;
    assert_eq!(
        a.threads().draft(root),
        "kept",
        "the draft survives the restart"
    );
}

/// The header's Threads button lists the channel's threads from the local core, in its order (latest reply first), each
/// with its root's excerpt and its reply count.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn the_list_shows_the_channels_threads_by_last_reply() {
    let (_host, pa, pb, c) = two_people("thread-list").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let general = channel_named(&a, c, "general").await;
    channel_named(&b, c, "general").await;
    both_in(&a, &b, general).await;
    let plan = root_by(&a, &b, general, "plan").await;
    let ship = root_by(&a, &b, general, "ship it").await;
    a.threads().track(general);
    assert!(
        a.threads().list(general).await.unwrap().is_ok(),
        "a read of no threads is fine"
    );
    assert!(a.state().borrow().threads.list_of(general).is_empty());

    // A reply under "ship it", then two under "plan".
    for (root, text, count) in [(ship, "one", 1), (plan, "two", 1), (plan, "three", 2)] {
        b.threads()
            .send_in_thread(general, root, text.into())
            .await
            .unwrap()
            .expect("queued");
        wait_for(&a, WAIT, "the reply to be counted", |s| {
            count_of(s, general, root) == count
        })
        .await;
    }
    a.threads().list(general).await.unwrap().expect("read");
    let s = a.state().borrow().clone();
    let list = s.threads.list_of(general);
    // The core stamps a reply with the time it was received, in seconds, and orders by it (ties by thread id): the test
    // host delivers these within one stamp, so the order of two threads is not the order of their replies. What the
    // client keeps is the core's order, with each thread's count and root excerpt.
    assert!(
        list.windows(2).all(|w| w[0].last_ts >= w[1].last_ts),
        "the core's order, latest reply first: {list:?}"
    );
    let mut counts: Vec<_> = list.iter().map(|e| (e.root, e.count)).collect();
    counts.sort();
    let mut want = vec![(plan, 2), (ship, 1)];
    want.sort();
    assert_eq!(counts, want, "both threads, with counts");
    let excerpt = |root| {
        list.iter()
            .find(|e| e.root == root)
            .map(|e| e.excerpt.as_str())
    };
    assert_eq!(excerpt(plan), Some("plan"));
    assert_eq!(excerpt(ship), Some("ship it"));
}

/// The list is a GROUP BY over every reply, so a refresh reads it only for a channel whose list a window shows
/// (`Threads::list` until `unlist`): a tracked channel's new replies leave it alone, and the read costs no extra trip.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_refresh_reads_the_list_only_while_one_is_shown() {
    let (_host, pa, pb, c) = two_people("thread-list-hot").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let general = channel_named(&a, c, "general").await;
    channel_named(&b, c, "general").await;
    both_in(&a, &b, general).await;
    let plan = root_by(&a, &b, general, "plan").await;
    a.threads().track(general);
    let reply = |text: &'static str| async {
        b.threads()
            .send_in_thread(general, plan, text.into())
            .await
            .unwrap()
            .expect("queued");
    };
    let count_of_list = |a: &Client| {
        a.state()
            .borrow()
            .threads
            .list_of(general)
            .first()
            .map_or(0, |e| e.count)
    };
    reply("one").await;
    wait_for(&a, WAIT, "the count", |s| count_of(s, general, plan) == 1).await;
    assert!(
        a.state().borrow().threads.list.is_empty(),
        "no window shows the list, so a refresh does not read it"
    );
    // Shown: it is read on open and again on every refresh.
    a.threads().list(general).await.unwrap().expect("read");
    assert_eq!(count_of_list(&a), 1);
    reply("two").await;
    wait_for(&a, WAIT, "the list follows", |_| count_of_list(&a) == 2).await;
    // Closed: it is left alone again, once the unlist is in the state a refresh reads.
    a.threads().unlist(general);
    wait_for(&a, WAIT, "the unlist", |s| {
        !s.threads.listing.contains(&general)
    })
    .await;
    reply("three").await;
    wait_for(&a, WAIT, "the count", |s| count_of(s, general, plan) == 3).await;
    assert_eq!(
        count_of_list(&a),
        2,
        "an unlisted channel's list is not read"
    );
}

/// A list read that answers after `untrack` must not bring the list back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_list_read_after_untrack_is_dropped() {
    let (_host, pa, pb, c) = two_people("thread-list-untrack").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let general = channel_named(&a, c, "general").await;
    channel_named(&b, c, "general").await;
    both_in(&a, &b, general).await;
    let plan = root_by(&a, &b, general, "plan").await;
    b.threads()
        .send_in_thread(general, plan, "one".into())
        .await
        .unwrap()
        .expect("queued");
    a.threads().track(general);
    wait_for(&a, WAIT, "the count", |s| count_of(s, general, plan) == 1).await;
    a.threads().untrack(general);
    // `list` answers once its publishes are in the state (publish_settled), so a wrong one would show here already.
    a.threads().list(general).await.unwrap().expect("answers");
    let s = a.state().borrow().clone();
    assert!(
        s.threads.list.is_empty(),
        "no list for an untracked channel"
    );
    assert!(s.threads.listing.is_empty());
}

/// e2e/web/threads.spec.ts, "a mention in a thread badges the channel, and the reply stays out of the channel".
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn thread_mention_badges_channel_reply_stays_out() {
    let (_host, pa, pb, c) = two_people("thread-mention").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let general = channel_named(&a, c, "general").await;
    let second = channel_named(&a, c, "general-2").await;
    channel_named(&b, c, "general").await;
    channel_named(&b, c, "general-2").await;
    both_in(&a, &b, general).await;
    both_in(&a, &b, second).await;
    let root = root_by(&a, &b, general, "plan").await;
    // Ada sits in the other channel, so the mention in #general's thread has to badge #general's row.
    a.focus(Some(second));
    a.mark_read(general).await.unwrap().expect("read");
    let s = wait_for(&a, WAIT, "no mention badge yet", |s| {
        s.unread.get(&general).is_none_or(|b| b.mentions == 0)
    })
    .await;
    assert_eq!(s.unread.get(&general).map_or(0, |b| b.mentions), 0);

    // Control: a mention-free thread reply in a channel Ada is not viewing gives no mention badge.
    b.threads()
        .send_in_thread(general, root, "plain".into())
        .await
        .unwrap()
        .expect("queued");
    // A thread reply is counted in its thread, never in the channel's unread count (batch 4).
    a.threads().track(general);
    let s = wait_for(&a, WAIT, "an unread reply on the thread's summary", |s| {
        s.threads
            .summary(general, root)
            .is_some_and(|x| x.unread == 1)
    })
    .await;
    assert_eq!(s.unread_of(general), 0);
    assert_eq!(s.unread.get(&general).map_or(0, |b| b.mentions), 0);

    let ada = dilla_client::testing::host::hex(&pa.user_id);
    b.threads()
        .send_in_thread(general, root, format!("<@{ada}> ok"))
        .await
        .unwrap()
        .expect("queued");
    let s = wait_for(
        &a,
        WAIT,
        "the mention in the thread to badge the channel",
        |s| s.unread.get(&general).is_some_and(|b| b.mentions == 1),
    )
    .await;
    assert!(
        !s.timelines[&general]
            .bodies()
            .iter()
            .any(|b| b.contains("ok")),
        "the reply stays out"
    );

    // Control: a mention in the other channel adds to that row, not to #general's.
    b.send_text(second, format!("<@{ada}> side"))
        .await
        .unwrap()
        .expect("queued");
    let s = wait_for(&a, WAIT, "the other channel's own mention", |s| {
        s.timelines
            .get(&second)
            .is_some_and(|t| t.items.iter().any(|i| i.body.ends_with("side")))
    })
    .await;
    assert_eq!(s.unread[&general].mentions, 1);

    // Ada opens #general: its thread chip reads 2, and the thread's mention stays until the thread itself is read.
    a.focus(Some(general));
    let s = wait_for(&a, WAIT, "the chip's count of 2", |s| {
        count_of(s, general, root) == 2
    })
    .await;
    assert_eq!(s.unread[&general].mentions, 1);
    a.threads()
        .open(general, root)
        .await
        .unwrap()
        .expect("opens");
    let s = wait_for(&a, WAIT, "the thread read and its badge cleared", |s| {
        s.unread.get(&general).is_none_or(|b| b.mentions == 0)
    })
    .await;
    assert!(
        !s.timelines[&general]
            .bodies()
            .iter()
            .any(|b| b.contains("ok") || *b == "plain")
    );
}

/// e2e/web/threads.spec.ts, "Ada edits and deletes her own reply in the thread".
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn edit_and_delete_own_thread_reply() {
    let (_host, pa, pb, c) = two_people("thread-edit").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let general = channel_named(&a, c, "general").await;
    channel_named(&b, c, "general").await;
    both_in(&a, &b, general).await;
    let root = root_by(&a, &b, general, "plan").await;
    a.threads().track(general);
    a.threads()
        .open(general, root)
        .await
        .unwrap()
        .expect("opens");
    b.threads().track(general);
    b.threads()
        .open(general, root)
        .await
        .unwrap()
        .expect("opens");

    let first = a
        .threads()
        .send_in_thread(general, root, "first".into())
        .await
        .unwrap()
        .expect("queued");
    wait_for(&a, WAIT, "Ada's reply stored", |s| {
        s.threads.threads.get(&root).is_some_and(|d| {
            d.replies
                .iter()
                .any(|r| r.msg_id == Some(first) && r.seq.is_some())
        })
    })
    .await;
    wait_for(&b, WAIT, "Björn to read it", |s| {
        thread_bodies(s, root) == ["first"]
    })
    .await;

    a.messages()
        .edit(general, first, "edited".into())
        .await
        .unwrap()
        .expect("queued");
    let s = wait_for(&a, WAIT, "the edit shown", |s| {
        s.threads.threads.get(&root).is_some_and(|d| {
            d.replies.len() == 1 && d.replies[0].edited && d.replies[0].body == "edited"
        })
    })
    .await;
    assert_eq!(thread_bodies(&s, root), ["edited"], "the old text is gone");
    wait_for(&b, WAIT, "Björn to read the edit", |s| {
        thread_bodies(s, root) == ["edited"]
    })
    .await;

    a.messages()
        .delete(general, first)
        .await
        .unwrap()
        .expect("queued");
    let s = wait_for(&a, WAIT, "the delete shown", |s| {
        s.threads.threads.get(&root).is_some_and(|d| {
            d.replies.len() == 1 && d.replies[0].state == TimelineItemState::Deleted
        })
    })
    .await;
    assert_eq!(
        s.threads.threads[&root].replies[0].body, "",
        "a deleted reply keeps no text"
    );
    // The channel never listed the reply, edited or not, and the root survives.
    assert!(!channel_lists(&s, general, "edited") && !channel_lists(&s, general, "first"));
    assert!(channel_lists(&s, general, "plan"));
}

/// Moderation Task 5 fix round 1, I2: the server refuses what a timed-out person changes. Their edit of a reply says so on
/// the reply, in the pane, until they discard it or try again; a new reply says so too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_refused_edit_of_a_reply_shows_in_the_pane() {
    use dilla_client::features::moderation::TimeoutLength;
    let (_host, pa, pb, c) = two_people("thread-refused").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let general = channel_named(&a, c, "general").await;
    channel_named(&b, c, "general").await;
    both_in(&a, &b, general).await;
    let root = root_by(&a, &b, general, "plan").await;
    let opened = b.threads().open(general, root).await.unwrap();
    opened.expect("opens");
    let sent = b.threads().send_in_thread(general, root, "first".into());
    let first = sent.await.unwrap().expect("queued");
    let of = |s: &AppState, msg: MessageId| {
        let d = s.threads.threads.get(&root)?;
        d.replies.iter().find(|r| r.msg_id == Some(msg)).cloned()
    };
    wait_for(&b, WAIT, "the reply stored", |s| {
        of(s, first).is_some_and(|r| r.seq.is_some())
    })
    .await;

    let (community, bjorn) = (CommunityId(c), UserId(pb.user_id));
    let ten = TimeoutLength::TenMinutes;
    let timed_out = a.moderation().timeout(community, bjorn, ten).await;
    timed_out.expect("timed out");
    let edited = b.messages().edit(general, first, "edited".into());
    edited.await.unwrap().expect("queued");
    let refused = |s: &AppState| {
        let r = of(s, first)?;
        let edit = r.actions.iter().find(|x| x.failed && x.kind == 1)?;
        Some((r.body.clone(), edit.msg_id))
    };
    let s = wait_for(&b, WAIT, "the refusal in the pane", |s| {
        refused(s).is_some()
    })
    .await;
    let (body, edit) = refused(&s).unwrap();
    assert_eq!(body, "first");
    let discarded = b.messages().discard(edit).await.unwrap();
    discarded.expect("discarded");
    wait_for(&b, WAIT, "the line gone", |s| {
        of(s, first).is_some_and(|r| r.actions.is_empty())
    })
    .await;
    let sent = b.threads().send_in_thread(general, root, "second".into());
    let second = sent.await.unwrap().expect("queued");
    wait_for(&b, WAIT, "the refused reply in the pane", |s| {
        of(s, second).is_some_and(|r| r.state == TimelineItemState::Failed)
    })
    .await;

    // Once the timeout is lifted, the retry of a refused edit goes through.
    let edited = b.messages().edit(general, first, "edited".into());
    edited.await.unwrap().expect("queued");
    let s = wait_for(&b, WAIT, "refused again", |s| refused(s).is_some()).await;
    let (_, edit) = refused(&s).unwrap();
    let clear = TimeoutLength::Clear;
    let lifted = a.moderation().timeout(community, bjorn, clear).await;
    lifted.expect("lifted");
    b.messages().retry(edit).await.unwrap().expect("queued");
    wait_for(&b, WAIT, "the edit stored", |s| {
        of(s, first).is_some_and(|r| r.body == "edited" && r.actions.is_empty())
    })
    .await;
}

/// e2e/web/conversation.spec.ts, "edit, reply, react, pin and delete" (its reply part): the post names the original, the
/// peer's timeline resolves it, and the original does not become a thread.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn reply_chip_jumps_to_original() {
    let (_host, pa, pb, c) = two_people("reply-chip").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let general = channel_named(&a, c, "general").await;
    channel_named(&b, c, "general").await;
    both_in(&a, &b, general).await;
    let sent = root_by(&a, &b, general, "what time is it").await;

    b.threads()
        .reply(general, sent, "noon".into())
        .await
        .unwrap()
        .expect("queued");
    let s = wait_for(&a, WAIT, "Björn's reply with its original", |s| {
        item_with(s, general, "noon").is_some_and(|i| i.reply.is_some())
    })
    .await;
    let answer = item_with(&s, general, "noon").unwrap();
    let reply = answer.reply.as_ref().unwrap();
    assert_eq!(reply.msg_id, sent, "the reply line names the original");
    assert_eq!(reply.state, Quoted::Shown, "the original is held");
    assert_eq!(reply.sender_user, Some(UserId(pa.user_id)));
    assert_eq!(reply.excerpt, "what time is it");
    assert!(reply.seq.is_some(), "the jump knows the row to scroll to");
    assert!(
        s.threads
            .summaries
            .get(&general)
            .is_none_or(|m| m.is_empty()),
        "a reply is not a thread"
    );

    // The reply bar's target: set, taken once by the send of its channel, never by another's.
    use dilla_client::state::threads::ReplyTarget;
    let target = ReplyTarget {
        channel: general,
        msg_id: sent,
        sender: Some(UserId(pa.user_id)),
        excerpt: "what time is it".into(),
    };
    a.threads().set_replying(Some(target.clone()));
    wait_for(&a, WAIT, "the target", |s| {
        s.threads.replying.as_ref() == Some(&target)
    })
    .await;
    let other = channel_named(&a, c, "general-2").await;
    assert!(a.threads().take_replying(other).is_none());
    assert_eq!(a.threads().take_replying(general), Some(target));
    wait_for(&a, WAIT, "the target cleared", |s| {
        s.threads.replying.is_none()
    })
    .await;
}

/// The refresh loop's cost: a publish of something else (a reply target, presence) reads no timeline and no thread; a
/// peer's thread reply, which moves the group, is read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn an_unrelated_publish_triggers_no_reads() {
    let (_host, pa, pb, c) = two_people("thread-reads").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let general = channel_named(&a, c, "general").await;
    channel_named(&b, c, "general").await;
    both_in(&a, &b, general).await;
    let root = root_by(&a, &b, general, "plan").await;
    a.threads().track(general);
    a.threads()
        .open(general, root)
        .await
        .unwrap()
        .expect("opens");
    wait_for(&a, WAIT, "the thread", |s| {
        s.threads.threads.contains_key(&root)
    })
    .await;
    // Let the loop settle: everything the opening published has been looked at. The trust passes a ready holds back for
    // its page (up to `PAGE_WAIT`, as no page is shown here) run first: their reads of the lists and the removal feeds
    // report the groups changed, which the loop reads for, and they are no publish of this test's. A held root that the
    // other device takes at once (it reads its sender's list then) brings the test here before they ran.
    let deadline = tokio::time::Instant::now() + WAIT;
    while a.trust_passes_stay_back() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the passes never went"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // Then until the reads stand still for two seconds: what those passes reported has been read.
    let mut seen = a.threads().reads();
    let mut still = tokio::time::Instant::now();
    while still.elapsed() < Duration::from_secs(2) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the reads never settled"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
        let now = a.threads().reads();
        if now != seen {
            (seen, still) = (now, tokio::time::Instant::now());
        }
    }
    let before = a.threads().reads();
    for _ in 0..5 {
        a.threads().set_replying(None);
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
    assert_eq!(
        a.threads().reads(),
        before,
        "an unrelated publish read the core"
    );
    b.threads()
        .send_in_thread(general, root, "ok".into())
        .await
        .unwrap()
        .expect("queued");
    wait_for(&a, WAIT, "the reply", |s| thread_bodies(s, root) == ["ok"]).await;
    assert!(a.threads().reads() > before, "a thread reply is read");
    // Two clients in one process: b's sends are its own.
    assert_eq!(a.threads().pending_sends(), 0);
}

/// ThreadView's missing root: a thread of a group this device does not hold publishes an empty thread, so the pane says
/// the root cannot be shown.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn opening_a_thread_of_an_unheld_group_publishes_an_empty_thread() {
    let (_host, pa, _pb, c) = two_people("thread-unheld").await;
    let a = start(&pa).await;
    let second = channel_named(&a, c, "general-2").await;
    let root = MessageId([5; 16]);
    let _ = a.threads().open(second, root).await.unwrap();
    let s = wait_for(&a, WAIT, "the empty thread", |s| {
        s.threads.threads.contains_key(&root)
    })
    .await;
    let data = &s.threads.threads[&root];
    assert!(data.root.is_none() && data.replies.is_empty() && data.count == 0);
    assert_eq!(
        s.threads.open,
        Some(OpenThread {
            channel: second,
            root
        })
    );
}

/// e2e/web/threads.spec.ts, "two people thread in a DM": Ada posts a root in the DM with Björn; Björn answers it in its
/// thread. Ada's DM shows the root's count, the reply is held out of the DM's timeline, and opening the thread shows the
/// reply in the pane while the timeline still holds it out.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn two_people_thread_in_a_dm() {
    let (_host, pa, pb, _c) = two_people("thread-dm").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    a.dms().start();
    b.dms().start();
    let dm = a
        .dms()
        .open_dm(UserId(pb.user_id))
        .await
        .unwrap()
        .expect("the DM opens");
    a.dms()
        .open(dm)
        .await
        .unwrap()
        .expect("a registers the DM's group");
    wait_for(&b, WAIT, "b to list and join the DM", |s| {
        s.dms
            .get(dm)
            .is_some_and(|d| d.group == dilla_client::state::ChannelGroupState::Active)
    })
    .await;
    a.threads().track(dm);
    a.dms()
        .send_text(dm, "dm root".into())
        .await
        .unwrap()
        .expect("queued");
    let s = wait_for(&a, WAIT, "the root stored", |s| {
        item_with(s, dm, "dm root")
            .is_some_and(|i| i.seq.is_some() && i.state == TimelineItemState::Ok)
    })
    .await;
    let root = item_with(&s, dm, "dm root").unwrap().msg_id.unwrap();
    // Björn holds the root (heard), then answers it in its thread.
    wait_for(&b, WAIT, "b holds the root", |s| {
        item_with(s, dm, "dm root").is_some_and(|i| i.seq.is_some())
    })
    .await;
    b.threads()
        .send_in_thread(dm, root, "dm reply".into())
        .await
        .unwrap()
        .expect("the reply is queued");
    let s = wait_for(&a, WAIT, "the root's count", |s| count_of(s, dm, root) == 1).await;
    assert!(
        !channel_lists(&s, dm, "dm reply"),
        "the reply is held out of the DM timeline"
    );
    a.threads().open(dm, root).await.unwrap().expect("opens");
    let s = wait_for(&a, WAIT, "the reply in the pane", |s| {
        thread_bodies(s, root) == ["dm reply"]
    })
    .await;
    assert_eq!(s.threads.open, Some(OpenThread { channel: dm, root }));
    assert!(
        !channel_lists(&s, dm, "dm reply"),
        "still out of the timeline with the pane open"
    );
}

/// Task 17: a thread of 201 replies opens on its newest 200; "load earlier" prepends the rest, and a later refresh keeps it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn load_earlier_pages_a_long_thread() {
    let (_host, pa, pb, c) = two_people("thread-earlier").await;
    let alice = start(&pa).await;
    let bob = start(&pb).await;
    let ch = channel_named(&alice, c, "general").await;
    channel_named(&bob, c, "general").await;
    both_in(&alice, &bob, ch).await;
    let root = root_by(&alice, &bob, ch, "plan").await;
    alice.threads().track(ch);
    alice
        .threads()
        .open(ch, root)
        .await
        .unwrap()
        .expect("opens");
    for n in 0..201 {
        alice
            .threads()
            .send_in_thread(ch, root, format!("r{n}"))
            .await
            .unwrap()
            .expect("queued");
    }
    // Bob reads the thread only once every reply is stored and has reached him.
    wait_for(&alice, WAIT, "all 201 replies stored", |s| {
        s.threads
            .threads
            .get(&root)
            .is_some_and(|d| d.replies.len() == 201 && d.replies.iter().all(|r| r.seq.is_some()))
    })
    .await;
    bob.threads().track(ch);
    wait_for(&bob, WAIT, "Bob to hold the 201 replies", |s| {
        count_of(s, ch, root) == 201
    })
    .await;
    bob.threads().open(ch, root).await.unwrap().expect("opens");
    wait_for(&bob, WAIT, "the newest page", |s| {
        s.threads.threads.get(&root).is_some_and(|d| {
            d.replies.len() == 200
                && d.has_earlier
                && d.replies.first().is_some_and(|r| r.body == "r1")
        })
    })
    .await;
    assert!(matches!(bob.threads().load_earlier().await, Ok(Ok(()))));
    wait_for(&bob, WAIT, "the earlier page", |s| {
        s.threads.threads.get(&root).is_some_and(|d| {
            d.replies.len() == 201
                && !d.has_earlier
                && d.replies.first().is_some_and(|r| r.body == "r0")
        })
    })
    .await;
    alice
        .threads()
        .send_in_thread(ch, root, "r201".into())
        .await
        .unwrap()
        .expect("queued");
    wait_for(&bob, WAIT, "the refresh keeps the earlier page", |s| {
        s.threads
            .threads
            .get(&root)
            .is_some_and(|d| d.replies.len() == 202)
    })
    .await;
}

/// Follow-ups batch 1, Task 6: a thread reply's own read of the open thread runs beside the loop's. One that started
/// before a delete and ends after the read that saw the delete does not land: it would put the deleted reply back, and
/// nothing would read the thread again (the loop's signature does not move).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_stale_thread_read_never_puts_a_deleted_reply_back() {
    let (_host, pa, pb, c) = two_people("thread-stale-read").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let general = channel_named(&a, c, "general").await;
    channel_named(&b, c, "general").await;
    both_in(&a, &b, general).await;
    let root = root_by(&a, &b, general, "plan").await;
    let first = b
        .threads()
        .send_in_thread(general, root, "first".into())
        .await
        .unwrap()
        .expect("queued");
    a.threads().track(general);
    a.threads()
        .open(general, root)
        .await
        .unwrap()
        .expect("opens");
    wait_for(&a, WAIT, "Björn's reply in the pane", |s| {
        thread_bodies(s, root).iter().any(|b| b == "first")
    })
    .await;

    // The reply's own read (never the loop's: the hold is for a send's) reads the core before the delete, and is held
    // there.
    let hold = a.threads().hold_next_read(ReadFrom::Send);
    let send = a.threads().send_in_thread(general, root, "second".into());
    tokio::time::timeout(WAIT, hold.reached)
        .await
        .expect("the send's read reached the hold within WAIT (a hang fails here)")
        .expect("a read is held");

    // Björn deletes his reply: the loop's later read sees it gone and lands.
    b.messages()
        .delete(general, first)
        .await
        .unwrap()
        .expect("queued");
    wait_for(&a, WAIT, "the delete shown", |s| {
        let bodies = thread_bodies(s, root);
        !bodies.iter().any(|b| b == "first") && bodies.iter().any(|b| b == "second")
    })
    .await;

    // The held read, older than the one shown, ends now.
    hold.release.send(()).expect("the read waits");
    assert!(
        !hold.landed.await.unwrap(),
        "a read older than the shown one does not land"
    );

    // The reply's answer comes once the snapshot after its own read is published; a refresh after it reads the thread.
    send.await.unwrap().expect("queued");
    a.threads().refresh().await.unwrap().expect("refreshed");
    let open = OpenThread {
        channel: general,
        root,
    };
    let s = wait_for(&a, WAIT, "the pane after the reply", |s| {
        s.threads.open == Some(open) && thread_bodies(s, root).iter().any(|b| b == "second")
    })
    .await;
    assert!(
        !thread_bodies(&s, root).iter().any(|b| b == "first"),
        "the deleted reply stays gone"
    );
}

/// Task 6 review I2: a reply's read of thread A, released after the pane switched to B and B's read landed, does not land
/// and does not take B's place: B's pane keeps B's page, and B's later reads still land. (The ordering itself, a read of
/// A that starts after B's and must not refuse it, is pinned by the unit test
/// `features::threads::tests::a_read_of_a_thread_no_longer_shown_never_lands`.)
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_read_of_the_previous_thread_never_lands_over_the_next() {
    let (_host, pa, pb, c) = two_people("thread-switch-read").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let general = channel_named(&a, c, "general").await;
    channel_named(&b, c, "general").await;
    both_in(&a, &b, general).await;
    let root_a = root_by(&a, &b, general, "plan").await;
    let root_b = root_by(&a, &b, general, "lunch").await;
    a.threads().track(general);
    a.threads()
        .open(general, root_a)
        .await
        .unwrap()
        .expect("opens A");
    wait_for(&a, WAIT, "thread A read", |s| {
        s.threads.threads.contains_key(&root_a)
    })
    .await;

    // A reply in A: its own read of A is held after it read the core.
    let hold = a.threads().hold_next_read(ReadFrom::Send);
    let send = a.threads().send_in_thread(general, root_a, "in-a".into());
    tokio::time::timeout(WAIT, hold.reached)
        .await
        .expect("A's read reached the hold within WAIT (a hang fails here)")
        .expect("A's read is held");

    // The pane switches to B, and B's read lands.
    a.threads()
        .open(general, root_b)
        .await
        .unwrap()
        .expect("opens B");
    let thread_b = OpenThread {
        channel: general,
        root: root_b,
    };
    wait_for(&a, WAIT, "thread B shown", |s| {
        s.threads.open == Some(thread_b)
            && s.threads
                .threads
                .get(&root_b)
                .and_then(|d| d.root.as_ref())
                .is_some_and(|r| r.body == "lunch")
    })
    .await;

    // A's read ends now: it does not land.
    hold.release.send(()).expect("the read waits");
    assert!(
        !hold.landed.await.unwrap(),
        "a read of the previous thread does not land"
    );
    send.await.unwrap().expect("queued");

    // B's pane keeps B, and a later read of B lands: Björn's reply in B shows.
    b.threads()
        .send_in_thread(general, root_b, "in-b".into())
        .await
        .unwrap()
        .expect("queued");
    let s = wait_for(&a, WAIT, "Björn's reply in B", |s| {
        s.threads.open == Some(thread_b) && thread_bodies(s, root_b).iter().any(|b| b == "in-b")
    })
    .await;
    assert!(
        !s.threads.threads.contains_key(&root_a),
        "A's page is not put back"
    );
    assert!(
        !thread_bodies(&s, root_b).iter().any(|b| b == "in-a"),
        "B's pane holds only B's replies"
    );
}
