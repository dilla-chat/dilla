//! A rate-limited server-list read is retried, not dropped (desktop alpha.46: the startup burst's 429 left the server
//! list empty, with no banner, until a restart). And what a start shows before that read: the lists of the last one.

// Its test needs the fault hooks: run it with `--features testing`.
#![cfg(feature = "testing")]

#[path = "support/world.rs"]
mod world;

use std::time::Duration;

use dilla_client::client::structure_faults;
use dilla_client::state::{CommunityId, ConnectionStatus};
use world::*;

/// The structure read of the one ready is refused (429), and again on its first retry. No second ready and no op 54
/// comes: the client reads it again on its own backoff, and the server and its channels appear.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_rate_limited_server_list_read_is_retried_without_a_second_ready() {
    let (_host, _alice, bob, c) = two_people("structure-retry").await;
    structure_faults::fail_next_structure_reads(bob.device_id, 2);
    let b = start(&bob).await;
    let s = wait_for(&b, Duration::from_secs(40), "bob lists the server", |s| {
        s.communities.iter().any(|x| x.id == CommunityId(c))
    })
    .await;
    assert_eq!(s.connection.status, ConnectionStatus::Online);
    assert_eq!(s.connection.readies, 1, "no second ready came");
    assert!(
        s.channels
            .iter()
            .any(|ch| ch.community_id == CommunityId(c)),
        "its channels came with it"
    );
    stop(b).await;
}

/// A start shows the names before it has read the lists itself, and no message. Until then the owner of the server can
/// change nothing in it, and what they write waits; then it goes out.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn kept_lists_name_things_and_permit_nothing() {
    let (_host, alice, bob, c) = two_people("kept-names").await;
    let (a, b) = (start(&alice).await, start(&bob).await);
    let channel = general(&a, c).await;
    general(&b, c).await;
    both_in(&a, &b, channel).await;
    b.send_text(channel, "before".into())
        .await
        .unwrap()
        .expect("queued");
    let reads = |body: &'static str, who: [u8; 16]| {
        move |s: &dilla_client::state::AppState| {
            bodies_from(s, channel, who).iter().any(|b| b == body)
        }
    };
    let long = Duration::from_secs(30);
    wait_for(&a, long, "bob's post", reads("before", bob.user_id)).await;
    stop(a).await;

    structure_faults::hold_structure_reads(alice.device_id);
    let a = start(&alice).await;
    let s = wait_for(&a, long, "the kept names", |s| !s.channels.is_empty()).await;
    assert!(!s.communities_loaded, "not read yet");
    assert_eq!(s.members[&CommunityId(c)].len(), 2);
    wait_for(&a, long, "a ready", |s| s.connection.readies > 0).await;
    let shown = a.state().borrow().link();
    assert_eq!(shown, dilla_client::state::ConnectionStatus::Connecting);
    let admin = a.server_admin();
    let refused = admin.create_invite(CommunityId(c), 1, 60).wait().await;
    assert_eq!(refused.unwrap_err().code, "E_NETWORK");
    let refused = admin.delete_channel(channel).wait().await;
    assert_eq!(refused.unwrap_err().code, "E_NETWORK");
    a.send_text(channel, "meanwhile".into())
        .await
        .unwrap()
        .expect("queued");
    tokio::time::sleep(Duration::from_secs(3)).await;
    let s = a.state().borrow().clone();
    assert!(
        !s.communities_loaded && s.timelines.is_empty(),
        "no message"
    );
    assert!(!reads("meanwhile", alice.user_id)(&b.state().borrow()));

    structure_faults::release_structure_reads(alice.device_id);
    wait_for(&a, long, "the page", reads("before", bob.user_id)).await;
    wait_for(&a, long, "alice's own lists", |s| s.communities_loaded).await;
    wait_for(&b, long, "alice's post", reads("meanwhile", alice.user_id)).await;
    let made = a.server_admin().create_invite(CommunityId(c), 1, 60);
    made.wait().await.expect("permitted now");
    stop(a).await;
    stop(b).await;
}

/// Kicked while away: the next start names the server until it has read the lists, and shows nothing written there. Then
/// it goes, from the kept lists too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_server_that_is_gone_is_named_once_and_shows_nothing() {
    let (host, alice, bob, c) = two_people("kept-gone").await;
    let (a, b) = (start(&alice).await, start(&bob).await);
    let channel = general(&a, c).await;
    general(&b, c).await;
    both_in(&a, &b, channel).await;
    let long = Duration::from_secs(30);
    a.send_text(channel, "for members".into())
        .await
        .unwrap()
        .expect("queued");
    wait_for(&b, long, "alice's post", |s| {
        !bodies_from(s, channel, alice.user_id).is_empty()
    })
    .await;
    stop(b).await;
    let kick = format!(
        r#"{{"actor":"{}","target":"{}","community":"{}"}}"#,
        hex(&alice.device_id),
        hex(&bob.device_id),
        hex(&c)
    );
    let kicked = reqwest::Client::new()
        .post(format!("{}/debug/kick", host.control))
        .header("content-type", "application/json")
        .body(kick);
    assert_eq!(kicked.send().await.unwrap().status().as_u16(), 204);

    structure_faults::hold_structure_reads(bob.device_id);
    let (b, mut seen) = start_observed(&bob).await;
    wait_for(&b, long, "the kept name", |s| !s.communities.is_empty()).await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    structure_faults::release_structure_reads(bob.device_id);
    let s = wait_for(&b, long, "bob's own lists", |s| s.communities_loaded).await;
    assert!(s.communities.is_empty() && s.channels.is_empty());
    assert!(
        s.removal_notices.is_empty(),
        "as at a start without kept lists"
    );
    while let Ok(s) = seen.try_recv() {
        assert!(!s.timelines.contains_key(&channel), "nothing written there");
    }
    tokio::time::sleep(Duration::from_secs(1)).await;
    stop(b).await;

    structure_faults::hold_structure_reads(bob.device_id);
    let b = start(&bob).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(b.state().borrow().communities.is_empty(), "not kept");
    structure_faults::release_structure_reads(bob.device_id);
    stop(b).await;
    stop(a).await;
}
