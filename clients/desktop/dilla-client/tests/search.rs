//! Task 23's client tests for the search area (standard procedure S2), against a real dillad (dilla-testhost).
//!
//! Needs `target/dilla-testhost` and the WASI core (see `tests/sync.rs`); the tests are `#[ignore]`d so a plain `cargo test`
//! needs no Go toolchain, and the desktop-gpui CI job runs them with `--ignored` on Linux.
//!
//! The search is local: `Search::query` asks the core's own store (scope everywhere) and publishes the hits into
//! `AppState::search`. These tests read what the second device sent, search it by a prefix without the accent, and check the
//! hit's channel, author and time, the stale-answer gate and `clear`.

use std::time::Duration;

use dilla_client::Client;
use dilla_client::state::{AppState, ChannelId, CommunityId, UserId};
use dilla_client::testing::host::{
    ChannelSpec, Host, Person, advance_clock, clear_session, community_with, sign_up, start,
    start_host, wait_for,
};

/// Two people in one community, signed up, set up and with their sessions cleared.
async fn two_people(tag: &str) -> (Host, Person, Person, [u8; 16]) {
    two_people_with(tag, &[]).await
}

/// [`two_people`] in a community with `channels` after #general.
async fn two_people_with(
    tag: &str,
    channels: &'static [ChannelSpec<'static>],
) -> (Host, Person, Person, [u8; 16]) {
    let host = tokio::task::spawn_blocking({
        let tag = tag.to_owned();
        move || start_host(&tag, "127.0.0.1:0", None)
    })
    .await
    .unwrap();
    let invite = host.invites.last().unwrap().clone();
    let a = sign_up(&host, &invite, "alice", "Alice", tag).await;
    let b = sign_up(&host, &invite, "bob", "Bob", tag).await;
    tokio::task::spawn_blocking(move || {
        let c = community_with(&host, &a, "gpui", &[&b], channels);
        clear_session(&a);
        clear_session(&b);
        (host, a, b, c)
    })
    .await
    .unwrap()
}

async fn general(client: &Client, community: [u8; 16]) -> ChannelId {
    channel(client, community, "general").await
}

async fn channel(client: &Client, community: [u8; 16], name: &str) -> ChannelId {
    let s = wait_for(client, Duration::from_secs(30), "the channel list", |s| {
        s.channel_named(CommunityId(community), name).is_some()
    })
    .await;
    s.channel_named(CommunityId(community), name).unwrap().id
}

/// Sends `body` from `from` to `channel` and waits until `to` holds it.
async fn send_to(from: &Client, to: &Client, channel: ChannelId, body: &str) {
    from.send_text(channel, body.into()).await.unwrap().unwrap();
    wait_for(to, Duration::from_secs(20), "the message", |s| {
        s.timelines
            .get(&channel)
            .is_some_and(|t| t.items.iter().any(|i| i.body == body))
    })
    .await;
}

fn found(s: &AppState, snippet: &str) -> bool {
    s.search.hits.iter().any(|h| h.snippet == snippet)
}

/// e2e/web/search-settings.spec.ts `native edit is searched by prefix and deleted text disappears after a positive result`,
/// the part this task owns: a message the other device sent is found by a prefix of a word without its accent, the hit
/// names its channel, author and time, and a query for something absent finds nothing.
///
/// What this test covers: the search half (prefix, no accent, newest first, hit fields). The full edit and delete test is
/// `edit_found_by_prefix_deleted_text_gone` below, compiled out until Task 9's commands exist. The edit and delete themselves (the spec's `peer.edit` and `peer.deleteMessage`) need the messages area's edit and
/// delete commands (Task 9), which this branch does not have: the end-to-end half of the test, "the old text is gone from
/// the results after a delete", is on Task 28's list. The core's search (`core search.rs`) already drops a deleted row's
/// text from its index; this test checks the index follows a row's text.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn prefix_search_finds_accentless_and_orders_newest_first() {
    let (_host, pa, pb, c) = two_people("search").await;
    let alice = start(&pa).await;
    let bob = start(&pb).await;
    let channel = general(&alice, c).await;
    general(&bob, c).await;
    alice
        .open_channel(channel)
        .await
        .unwrap()
        .expect("alice opens the channel");
    bob.open_channel(channel)
        .await
        .unwrap()
        .expect("bob joins the channel");
    bob.send_text(channel, "café lamp".into())
        .await
        .unwrap()
        .expect("queued");
    bob.send_text(channel, "lamp after".into())
        .await
        .unwrap()
        .expect("queued");
    wait_for(
        &alice,
        Duration::from_secs(20),
        "alice to hold both messages",
        |s| {
            s.timelines.get(&channel).is_some_and(|t| {
                t.items.iter().any(|i| i.body == "café lamp")
                    && t.items.iter().any(|i| i.body == "lamp after")
            })
        },
    )
    .await;

    // By a prefix, without the accent.
    let answered = alice.search().query("cafe");
    answered.await.unwrap().expect("the search answers");
    let s = wait_for(&alice, Duration::from_secs(10), "the hit", |s| {
        s.search.query == "cafe" && !s.search.loading && found(s, "café lamp")
    })
    .await;
    let hit = &s.search.hits[0];
    assert_eq!(hit.channel, channel);
    assert_eq!(hit.community, Some(CommunityId(c)));
    assert!(hit.ts.is_some(), "a readable row carries its time");
    assert_eq!(hit.thread_root, None);
    // The author is bob, by the name the members list gives.
    let bob_name = s
        .members
        .values()
        .flatten()
        .find(|m| m.user_id == UserId(pb.user_id))
        .map(|m| {
            if m.display.is_empty() {
                m.username.clone()
            } else {
                m.display.clone()
            }
        });
    assert!(bob_name.is_some(), "bob is a member");
    assert_eq!(hit.author, bob_name);

    // The newest message first, and both for the shared word.
    alice.search().query("lamp").await.unwrap().unwrap();
    let s = wait_for(&alice, Duration::from_secs(10), "both hits", |s| {
        s.search.query == "lamp" && s.search.hits.len() == 2
    })
    .await;
    assert_eq!(s.search.hits[0].snippet, "lamp after");
    assert_eq!(s.search.hits[1].snippet, "café lamp");

    // Something absent finds nothing, and says it is no longer loading.
    alice.search().query("lantern").await.unwrap().unwrap();
    let s = wait_for(&alice, Duration::from_secs(10), "no hits", |s| {
        s.search.query == "lantern" && !s.search.loading
    })
    .await;
    assert!(s.search.hits.is_empty());

    // Clearing forgets the query and its hits.
    alice.search().clear();
    let s = wait_for(&alice, Duration::from_secs(10), "cleared", |s| {
        s.search.query.is_empty()
    })
    .await;
    assert!(s.search.hits.is_empty() && !s.search.loading);
    alice.stop();
    bob.stop();
}

/// Two queries in a row leave the second's hits. The deterministic proof that an older answer arriving last never publishes
/// is the unit test `a_stale_answer_never_publishes` (`features/search.rs`), which orders the answers by hand.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn two_queries_in_a_row_leave_the_newer_ones_hits() {
    let (_host, pa, pb, c) = two_people("search-gate").await;
    let alice = start(&pa).await;
    let bob = start(&pb).await;
    let channel = general(&alice, c).await;
    general(&bob, c).await;
    alice.open_channel(channel).await.unwrap().unwrap();
    bob.open_channel(channel).await.unwrap().unwrap();
    bob.send_text(channel, "one boat".into())
        .await
        .unwrap()
        .unwrap();
    bob.send_text(channel, "two oars".into())
        .await
        .unwrap()
        .unwrap();
    wait_for(&alice, Duration::from_secs(20), "both messages", |s| {
        s.timelines
            .get(&channel)
            .is_some_and(|t| t.items.iter().any(|i| i.body == "two oars"))
    })
    .await;
    let first = alice.search().query("boat");
    let second = alice.search().query("oars");
    let _ = first.await;
    second.await.unwrap().unwrap();
    let s = wait_for(&alice, Duration::from_secs(10), "the newer answer", |s| {
        s.search.query == "oars" && !s.search.loading
    })
    .await;
    assert_eq!(
        s.search
            .hits
            .iter()
            .map(|h| h.snippet.as_str())
            .collect::<Vec<_>>(),
        ["two oars"]
    );
    alice.stop();
    bob.stop();
}

/// e2e/web/search-settings.spec.ts `native edit is searched by prefix and deleted text disappears after a positive result`,
/// in full: bob edits "old lantern" to "café lamp", alice finds it by "cafe", bob deletes it, and "lamp" no longer finds it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn edit_found_by_prefix_deleted_text_gone() {
    let (_host, pa, pb, c) = two_people("search-edit").await;
    let alice = start(&pa).await;
    let bob = start(&pb).await;
    let channel = general(&alice, c).await;
    general(&bob, c).await;
    alice.open_channel(channel).await.unwrap().unwrap();
    bob.open_channel(channel).await.unwrap().unwrap();
    let first = bob
        .send_text(channel, "old lantern".into())
        .await
        .unwrap()
        .unwrap();
    bob.messages()
        .edit(channel, first, "café lamp".into())
        .await
        .unwrap()
        .unwrap();
    wait_for(&alice, Duration::from_secs(20), "the edit", |s| {
        s.timelines
            .get(&channel)
            .is_some_and(|t| t.items.iter().any(|i| i.body == "café lamp"))
    })
    .await;
    alice.search().query("cafe").await.unwrap().unwrap();
    wait_for(&alice, Duration::from_secs(10), "the edited hit", |s| {
        s.search.query == "cafe" && found(s, "café lamp")
    })
    .await;
    bob.messages()
        .delete(channel, first)
        .await
        .unwrap()
        .unwrap();
    bob.send_text(channel, "lamp after delete".into())
        .await
        .unwrap()
        .unwrap();
    wait_for(&alice, Duration::from_secs(20), "the later message", |s| {
        s.timelines
            .get(&channel)
            .is_some_and(|t| t.items.iter().any(|i| i.body == "lamp after delete"))
    })
    .await;
    alice.search().query("lamp").await.unwrap().unwrap();
    let s = wait_for(&alice, Duration::from_secs(10), "the later hit", |s| {
        s.search.query == "lamp" && found(s, "lamp after delete")
    })
    .await;
    assert!(
        !found(&s, "café lamp"),
        "the deleted text is gone from the results"
    );
}

/// The results of a search that has ended follow their messages, with no new query: a deleted message's leaves, an edited
/// one's leaves or takes the new text, a blocked person's leave, and a new message elsewhere drops nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn listed_hits_follow_their_messages() {
    let (_host, pa, pb, c) = two_people("search-stale").await;
    let alice = start(&pa).await;
    let bob = start(&pb).await;
    let channel = general(&alice, c).await;
    general(&bob, c).await;
    alice.open_channel(channel).await.unwrap().unwrap();
    bob.open_channel(channel).await.unwrap().unwrap();
    for body in ["comet one", "comet two", "comet three", "comet four"] {
        send_to(&bob, &alice, channel, body).await;
    }
    alice.search().query("comet").await.unwrap().unwrap();
    let all = Duration::from_secs(20);
    wait_for(&alice, all, "four hits", |s| {
        s.search.hits.len() == 4 && !s.search.loading
    })
    .await;
    let id_of = |body: &str| {
        let s = bob.state().borrow().clone();
        let items = &s.timelines[&channel].items;
        items
            .iter()
            .find(|i| i.body == body)
            .and_then(|i| i.msg_id)
            .unwrap()
    };
    let (one, two, three) = (id_of("comet one"), id_of("comet two"), id_of("comet three"));
    bob.messages().delete(channel, one).await.unwrap().unwrap();
    wait_for(&alice, all, "the deleted one gone", |s| {
        !found(s, "comet one")
    })
    .await;
    for (id, body) in [(two, "a lamp"), (three, "comet anew")] {
        bob.messages()
            .edit(channel, id, body.into())
            .await
            .unwrap()
            .unwrap();
    }
    let s = wait_for(&alice, all, "the edits", |s| {
        found(s, "comet anew") && !found(s, "comet two")
    })
    .await;
    assert_eq!(s.search.hits.len(), 2, "comet anew and comet four");
    send_to(&bob, &alice, channel, "something else").await;
    let s = alice.state().borrow().clone();
    assert_eq!((s.search.hits.len(), s.search.loading), (2, false));
    let theirs = s.timelines[&channel].items[0].sender_user.unwrap();
    alice.blocks().block(theirs).await.unwrap().unwrap();
    wait_for(&alice, all, "the blocked person's gone", |s| {
        s.search.hits.is_empty()
    })
    .await;
}

/// The connection drops and returns with results open: while the removal feeds are read again the list stays, and it is
/// there after, whole. Every channel's feed that is read reports its messages changed before the last one is read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn listed_hits_stay_through_a_reconnect() {
    let more: &[ChannelSpec] = &[(0, "one", None), (0, "two", None), (0, "three", None)];
    let (_host, pa, pb, c) = two_people_with("search-reconnect", more).await;
    let alice = start(&pa).await;
    let bob = start(&pb).await;
    for name in ["general", "one", "two", "three"] {
        let open = channel(&alice, c, name).await;
        channel(&bob, c, name).await;
        alice.open_channel(open).await.unwrap().unwrap();
        bob.open_channel(open).await.unwrap().unwrap();
        send_to(&bob, &alice, open, &format!("comet in {name}")).await;
    }
    alice.search().query("comet").await.unwrap().unwrap();
    let wait = Duration::from_secs(30);
    let s = wait_for(&alice, wait, "four hits", |s| {
        s.search.hits.len() == 4 && !s.search.loading
    })
    .await;
    let hits = s.search.hits.clone();
    let mut snapshots = alice.snapshots();
    // The feeds of a local instance are read within milliseconds, so the wait for them is met in some rounds only.
    let last = channel(&alice, c, "three").await;
    for round in 0..10 {
        let readies = alice.state().borrow().connection.readies;
        alice.disconnect();
        alice.reconnect();
        wait_for(&alice, wait, "a new ready", |s| {
            s.connection.readies > readies
        })
        .await;
        // Its channels are read again: a message sent now is shown.
        send_to(&bob, &alice, last, &format!("a lantern {round}")).await;
        let s = wait_for(&alice, wait, "the hits again", |s| s.search.hits == hits).await;
        assert!(!s.search.loading, "round {round}");
    }
    while let Ok(s) = snapshots.try_recv() {
        assert_eq!(s.search.hits, hits, "the list stayed as it was throughout");
    }
    alice.stop();
    bob.stop();
}

/// A channel with 60 matches and the open one with 2 newer ones: the page of 50 holds both of the open channel's, first.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_busy_channel_does_not_hide_the_open_ones_newer_matches() {
    let (host, pa, pb, c) = two_people_with("search-busy", &[(0, "quiet", None)]).await;
    let alice = start(&pa).await;
    let bob = start(&pb).await;
    let busy = general(&alice, c).await;
    let quiet = channel(&alice, c, "quiet").await;
    channel(&bob, c, "quiet").await;
    for open in [quiet, busy] {
        alice.open_channel(open).await.unwrap().unwrap();
        bob.open_channel(open).await.unwrap().unwrap();
    }
    for i in 1..60 {
        bob.send_text(busy, format!("comet {i}"))
            .await
            .unwrap()
            .unwrap();
    }
    send_to(&bob, &alice, busy, "comet 60").await;
    // The test instance's clock stands still: the open channel's matches are received a second later.
    tokio::task::block_in_place(|| advance_clock(&host, 1));
    alice.open_channel(quiet).await.unwrap().unwrap();
    send_to(&bob, &alice, quiet, "a quiet comet").await;
    send_to(&bob, &alice, quiet, "a second quiet comet").await;
    alice.search().query("comet").await.unwrap().unwrap();
    let s = wait_for(&alice, Duration::from_secs(10), "the hits", |s| {
        s.search.query == "comet" && !s.search.loading
    })
    .await;
    assert_eq!(s.search.hits.len(), 50);
    let first: Vec<_> = s.search.hits[..3]
        .iter()
        .map(|h| (h.channel, h.snippet.as_str()))
        .collect();
    assert_eq!(
        first,
        [
            (quiet, "a second quiet comet"),
            (quiet, "a quiet comet"),
            (busy, "comet 60")
        ]
    );
    assert!(
        s.search
            .hits
            .iter()
            .all(|h| h.author.is_some() && h.ts.is_some()),
        "every hit names its author and time"
    );
    // The busy channel alone: none of the newer matches elsewhere.
    alice
        .search()
        .query_in(busy, "comet")
        .await
        .unwrap()
        .unwrap();
    let s = wait_for(&alice, Duration::from_secs(10), "the scoped hits", |s| {
        s.search.scope == Some(busy) && !s.search.loading
    })
    .await;
    assert_eq!(s.search.hits.len(), 50);
    assert!(s.search.hits.iter().all(|h| h.channel == busy));
    alice.stop();
    bob.stop();
}
