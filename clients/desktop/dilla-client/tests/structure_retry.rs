//! A rate-limited server-list read is retried, not dropped (desktop alpha.46: the startup burst's 429 left the server
//! list empty, with no banner, until a restart).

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
