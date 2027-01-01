//! Part C wave 3, Task 15: the history archive's writer and the restore on a new device
//! (`dilla_client::account::archive`), against a real dillad.
//!
//! Every test needs `target/dilla-testhost` (`go build -o target/dilla-testhost ./cmd/dilla-testhost`) and the WASI core
//! it runs (`target/wasm32-wasip1/release/dilla_core_wasi.wasm`), like `tests/account_sync.rs`; they are `#[ignore]`d.
//! The writer runs only on the sync engine's tick, which a test drives with `Client::sync_tick_now` and waits on through
//! `Client::archive_reports`; the restore is waited on through the app state's `restore`.

use std::time::Duration;

use dilla_client::Client;
use dilla_client::http::routes::{self as r, NoBody};
use dilla_client::http::{AuthToken, ReqwestHttp};
use dilla_client::seams::Http;
use dilla_client::state::restore::{ArchiveReport, ArchiveUsage, RestoreState};
use dilla_client::state::{AppState, ChannelId, CommunityId, DeviceId, UserId};
use dilla_client::sync::api::CoreHandle;
use dilla_client::testing::host::{
    Host, Person, clear_session, community_with, hex, second_device, sign_up, start, start_host,
    start_host_with_archive_quota, wait_for,
};
use dilla_core::cbor::decode_strict;

const WAIT: Duration = Duration::from_secs(30);

/// Ada alone in a server with #general and #random, on `host`.
async fn ada_alone(host: Host, tag: &str) -> (Host, Person, [u8; 16]) {
    let invite = host.invites.last().unwrap().clone();
    let ada = sign_up(&host, &invite, "ada", "ada", tag).await;
    tokio::task::spawn_blocking(move || {
        let c = community_with(&host, &ada, "archive", &[], &[(0, "random", None)]);
        clear_session(&ada);
        (host, ada, c)
    })
    .await
    .unwrap()
}

async fn host(tag: &str) -> Host {
    let tag = tag.to_owned();
    tokio::task::spawn_blocking(move || start_host(&tag, "127.0.0.1:0", None))
        .await
        .unwrap()
}

async fn channel(client: &Client, community: [u8; 16], name: &str) -> ChannelId {
    let s = wait_for(client, WAIT, "the channel list", |s| {
        s.channel_named(CommunityId(community), name).is_some()
    })
    .await;
    s.channel_named(CommunityId(community), name).unwrap().id
}

fn shows(s: &AppState, channel: ChannelId, author: [u8; 16], body: &str) -> bool {
    s.timelines.get(&channel).is_some_and(|t| {
        t.items
            .iter()
            .any(|i| i.sender_user == Some(UserId(author)) && i.body == body)
    })
}

/// The device's sync engine has started (it holds K_backup and a ready found it listed): its tick can be driven. Its
/// archive writer uploads on every tick with a new entry (the cadence, 1 MiB or a day, is the unit tests').
async fn syncing(client: &Client) {
    client.archive_flush_every_tick(true);
    tokio::time::timeout(WAIT, client.sync_reports().wait_for(|r| r.passes >= 1))
        .await
        .expect("the sync engine started")
        .unwrap();
}

/// One upload tick now; answers the archive writer's report once its pass ended.
async fn tick(client: &Client) -> ArchiveReport {
    let mut reports = client.archive_reports();
    let before = reports.borrow().passes;
    client.sync_tick_now();
    tokio::time::timeout(WAIT, reports.wait_for(|r| r.passes > before))
        .await
        .expect("the archive pass ran")
        .unwrap()
        .clone()
}

/// Opens `channel` and posts `bodies` there, each delivered and on the poster's own timeline.
async fn post(client: &Client, me: [u8; 16], channel: ChannelId, bodies: &[&str]) {
    client
        .open_channel(channel)
        .await
        .unwrap()
        .expect("the channel opens");
    for body in bodies {
        client
            .send_text(channel, (*body).to_owned())
            .await
            .unwrap()
            .expect("queued");
    }
    // Stored with their sequence numbers (delivered, not only echoed): only then can a chunk take them.
    wait_for(client, WAIT, "the posts delivered", |s| {
        bodies.iter().all(|b| {
            s.timelines.get(&channel).is_some_and(|t| {
                t.items
                    .iter()
                    .any(|i| i.sender_user == Some(UserId(me)) && i.body == *b && i.seq.is_some())
            })
        })
    })
    .await;
}

/// The manifest `core` holds: each listed chunk's `(device_id, chunk_seq)`.
fn held_chunks(core: &CoreHandle) -> Vec<([u8; 16], u64)> {
    let raw = core
        .lock()
        .unwrap()
        .archive_manifest_held()
        .unwrap()
        .expect("a manifest is held");
    decode_strict(&raw, |d| {
        d.array(2)?;
        d.uint()?;
        let n = d.array_len()?;
        let mut out = Vec::new();
        for _ in 0..n {
            d.array(3)?;
            let device: [u8; 16] = d.bytes_exact()?;
            let seq = d.uint()?;
            let _: [u8; 32] = d.bytes_exact()?;
            out.push((device, seq));
        }
        Ok(out)
    })
    .unwrap()
}

async fn restored(client: &Client) -> Vec<(DeviceId, u64)> {
    let s = wait_for(client, WAIT, "the restore to finish", |s| {
        matches!(s.restore, RestoreState::Done { .. })
    })
    .await;
    match &s.restore {
        RestoreState::Done { gaps } => gaps.clone(),
        other => unreachable!("{other:?}"),
    }
}

/// Waits until `client`'s restore has finished on an account without an archive: it says so (`NoArchive`), and is not
/// `Done` with nothing restored.
async fn finds_no_archive(client: &Client) {
    wait_for(client, WAIT, "the restore to find no archive", |s| {
        s.restore == RestoreState::NoArchive
    })
    .await;
}

/// The spec's goal: Ada posts and reads in two channels on her only device, whose tick uploads the archive, and that
/// device is switched off for good. Her new device, signed in with the recovery key, restores the history: once it
/// joins the channels, its timelines hold her messages from the archive (it joined after they were sent, so its own
/// catch-up never carried them), and none of them counts as unread.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_new_device_restores_history_while_the_old_one_is_off() {
    let tag = "archive-restore";
    let (host, mut ada, c) = ada_alone(host(tag).await, tag).await;
    let a = start(&ada).await;
    syncing(&a).await;
    let general = channel(&a, c, "general").await;
    let random = channel(&a, c, "random").await;
    post(
        &a,
        ada.user_id,
        general,
        &["first in general", "second in general"],
    )
    .await;
    post(&a, ada.user_id, random, &["first in random"]).await;
    let report = tick(&a).await;
    assert_eq!(
        report.chunks, 1,
        "the history went up in one chunk: {report:?}"
    );
    assert_eq!(report.failed, None);
    a.halt();
    drop(a);

    let b = second_device(&host, &mut ada, tag).await;
    assert_eq!(restored(&b).await, Vec::new(), "no gap");
    for ch in [general, random] {
        b.open_channel(ch)
            .await
            .unwrap()
            .expect("the new device joins the channel");
    }
    let s = wait_for(&b, WAIT, "the restored history on the new device", |s| {
        shows(s, general, ada.user_id, "first in general")
            && shows(s, general, ada.user_id, "second in general")
            && shows(s, random, ada.user_id, "first in random")
    })
    .await;
    assert_eq!(s.unread_of(general), 0, "restored history is not news");
    assert_eq!(s.unread_of(random), 0);
    b.halt();
    drop(b);
}

/// The version of the own device list `core` accepted.
fn accepted_list_version(core: &CoreHandle) -> u64 {
    let raw = core.lock().unwrap().own_device_list().unwrap();
    decode_strict(&raw, |d| {
        let n = d.array_len()?;
        let version = d.uint()?;
        for _ in 1..n {
            d.skip()?;
        }
        Ok(version)
    })
    .unwrap()
}

/// protocol/06 § Archive, "A new own device": Ada's desktop A stays online with the real cadence. Some of her history
/// went up in a chunk; three later messages wait for A's daily slot, a day away. She signs in on a new device B with the
/// recovery key. The instance tells A that her own list changed (op 13 kind 1), A reads it, and its next tick uploads
/// what waits, at once; B, following the manifest, restores A's newest message from before it came, far within the
/// daily slot, and none of it is news.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_device_added_after_messages_sees_them_from_the_archive_within_minutes() {
    let tag = "archive-new-device";
    let (host, mut ada, c) = ada_alone(host(tag).await, tag).await;
    let a = start(&ada).await;
    syncing(&a).await;
    let general = channel(&a, c, "general").await;
    let random = channel(&a, c, "random").await;
    post(&a, ada.user_id, general, &["older in general"]).await;
    post(&a, ada.user_id, random, &["older in random"]).await;
    assert_eq!(tick(&a).await.chunks, 1, "the older history went up");
    // From here the real cadence: a few new entries wait for A's slot, at least a day away.
    a.archive_flush_every_tick(false);
    post(
        &a,
        ada.user_id,
        general,
        &["newer in general", "newest in general"],
    )
    .await;
    post(&a, ada.user_id, random, &["newer in random"]).await;
    let waits = tick(&a).await;
    assert_eq!(
        (waits.chunks, waits.failed.clone()),
        (1, None),
        "the newer entries wait for the slot: {waits:?}"
    );
    let before = accepted_list_version(&a.core_handle());

    let started = std::time::Instant::now();
    let b = second_device(&host, &mut ada, "archive-new-device-b").await;
    assert_eq!(restored(&b).await, Vec::new(), "b takes the first chunk");
    // A, online all along, accepts the list that adds B (op 13 kind 1, or B's leaf in a shared group) ...
    let deadline = tokio::time::Instant::now() + WAIT;
    while accepted_list_version(&a.core_handle()) <= before {
        assert!(
            tokio::time::Instant::now() < deadline,
            "A never accepted the own list that adds B"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    // ... and answers at its next tick (two at most), with no slot due.
    let mut answered = tick(&a).await;
    if answered.chunks < 2 {
        answered = tick(&a).await;
    }
    assert_eq!(
        (answered.chunks, answered.failed.clone()),
        (2, None),
        "A uploaded what waited: {answered:?}"
    );
    // B's writer opens the manifest that lists it (op 13 kind 3 told B's engine it moved).
    tokio::time::timeout(WAIT, b.sync_reports().wait_for(|r| r.passes >= 1))
        .await
        .expect("b's sync engine started")
        .unwrap();
    let deadline = tokio::time::Instant::now() + WAIT;
    while held_chunks(&b.core_handle()).len() < 2 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "B never opened the manifest with A's answer"
        );
        tick(&b).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    for ch in [general, random] {
        b.open_channel(ch)
            .await
            .unwrap()
            .expect("the new device joins the channel");
    }
    let s = wait_for(&b, WAIT, "A's history on the new device", |s| {
        [
            (general, "older in general"),
            (general, "newer in general"),
            (general, "newest in general"),
            (random, "older in random"),
            (random, "newer in random"),
        ]
        .iter()
        .all(|(ch, body)| shows(s, *ch, ada.user_id, body))
    })
    .await;
    assert_eq!(s.unread_of(general), 0, "restored history is not news");
    assert_eq!(s.unread_of(random), 0);
    assert!(
        started.elapsed() < Duration::from_secs(5 * 60),
        "within minutes, not at A's slot: {:?}",
        started.elapsed()
    );
    a.halt();
    b.halt();
    drop((a, b));
}

/// protocol/06 § Restore, "Joining for waiting entries": Ada's only device wrote a DM with Bob and #general to the
/// archive, and then everyone went offline, so nobody proposes her new device into either group. B signs in with the
/// recovery key and, without opening anything, joins the DM and the channel its waiting entries name, and shows their
/// restored messages as history. The count still to join ends at nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_new_device_joins_the_conversations_its_archive_names() {
    let tag = "archive-join";
    let host = host(tag).await;
    let invite = host.invites.last().unwrap().clone();
    let ada = sign_up(&host, &invite, "ada", "ada", tag).await;
    let bob = sign_up(&host, &invite, "bob", "bob", tag).await;
    let (host, mut ada, bob, c) = tokio::task::spawn_blocking(move || {
        let c = community_with(&host, &ada, "archive", &[&bob], &[]);
        clear_session(&ada);
        clear_session(&bob);
        (host, ada, bob, c)
    })
    .await
    .unwrap();
    let a = start(&ada).await;
    syncing(&a).await;
    let general = channel(&a, c, "general").await;
    post(&a, ada.user_id, general, &["history in general"]).await;
    let dm = a
        .dms()
        .open_dm(UserId(bob.user_id))
        .await
        .unwrap()
        .expect("the DM opens");
    a.dms()
        .open(dm)
        .await
        .unwrap()
        .expect("a registers the DM's group");
    a.dms()
        .send_text(dm, "history in the dm".into())
        .await
        .unwrap()
        .expect("queued");
    wait_for(&a, WAIT, "the DM post delivered", |s| {
        s.timelines.get(&dm).is_some_and(|t| {
            t.items
                .iter()
                .any(|i| i.body == "history in the dm" && i.seq.is_some())
        })
    })
    .await;
    let report = tick(&a).await;
    assert_eq!(
        (report.chunks, report.failed.clone()),
        (1, None),
        "{report:?}"
    );
    a.halt();
    drop(a);

    let b = second_device(&host, &mut ada, "archive-join-b").await;
    assert_eq!(restored(&b).await, Vec::new(), "no gap");
    let s = wait_for(
        &b,
        WAIT,
        "the DM and the channel joined, with their history",
        |s| {
            shows(s, general, ada.user_id, "history in general")
                && shows(s, dm, ada.user_id, "history in the dm")
        },
    )
    .await;
    assert_eq!(s.unread_of(general), 0, "restored history is not news");
    assert_eq!(s.unread_of(dm), 0);
    wait_for(&b, WAIT, "nothing left to join", |s| s.restore_joining == 0).await;
    b.halt();
    drop(b);
}

/// PR #338 review: the restore's join pass reads the DM list without opening anything. Ada has five DMs, each with a
/// group, and her archive names one of them (the only one she wrote in). Everyone is offline, so nobody proposes her
/// new device into any. B joins the DM the archive names, through the pass, and none of the other four.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn the_join_pass_joins_only_the_dms_its_archive_names() {
    let tag = "archive-dms";
    let host = host(tag).await;
    let invite = host.invites.last().unwrap().clone();
    let ada = sign_up(&host, &invite, "ada", "ada", tag).await;
    let mut peers = Vec::new();
    for name in ["bob", "carl", "dora", "erin", "finn"] {
        peers.push(sign_up(&host, &invite, name, name, tag).await);
    }
    let (host, mut ada, peers) = tokio::task::spawn_blocking(move || {
        let members: Vec<&Person> = peers.iter().collect();
        community_with(&host, &ada, "archive", &members, &[]);
        clear_session(&ada);
        for p in &peers {
            clear_session(p);
        }
        (host, ada, peers)
    })
    .await
    .unwrap();
    let a = start(&ada).await;
    syncing(&a).await;
    let mut dms = Vec::new();
    for p in &peers {
        let dm = a
            .dms()
            .open_dm(UserId(p.user_id))
            .await
            .unwrap()
            .expect("the DM opens");
        a.dms()
            .open(dm)
            .await
            .unwrap()
            .expect("a registers the DM's group");
        dms.push(dm);
    }
    a.dms()
        .send_text(dms[0], "history with bob".into())
        .await
        .unwrap()
        .expect("queued");
    wait_for(&a, WAIT, "the DM post delivered", |s| {
        s.timelines.get(&dms[0]).is_some_and(|t| {
            t.items
                .iter()
                .any(|i| i.body == "history with bob" && i.seq.is_some())
        })
    })
    .await;
    let report = tick(&a).await;
    assert_eq!(
        (report.chunks, report.failed.clone()),
        (1, None),
        "{report:?}"
    );
    a.halt();
    drop(a);

    let b = second_device(&host, &mut ada, "archive-dms-b").await;
    assert_eq!(restored(&b).await, Vec::new(), "no gap");
    wait_for(&b, WAIT, "the named DM joined, with its history", |s| {
        shows(s, dms[0], ada.user_id, "history with bob")
    })
    .await;
    // Time for any other join to land.
    tokio::time::sleep(Duration::from_secs(3)).await;
    let s = b.state().borrow().clone();
    for dm in &dms[1..] {
        assert!(s.dms.get(*dm).is_some(), "B lists every DM");
        assert!(
            !s.dms
                .get(*dm)
                .is_some_and(|d| d.group == dilla_client::state::ChannelGroupState::Active),
            "a DM the archive does not name is not joined"
        );
    }
    b.halt();
    drop(b);
}

/// Two devices of one account write a chunk each at once: the second, which had not seen the first's manifest (its
/// nudges held), loses the compare-and-swap, fetches and opens the newer manifest, and writes it again with its own
/// chunk added. Both chunks are listed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn two_devices_appending_chunks_at_once_both_land_in_the_manifest() {
    let tag = "archive-race";
    let (host, mut ada, c) = ada_alone(host(tag).await, tag).await;
    let a2 = second_device(&host, &mut ada, tag).await;
    // No archive yet: the restore finishes by saying so.
    finds_no_archive(&a2).await;
    let a = start(&ada).await;
    syncing(&a).await;
    syncing(&a2).await;
    // The second device's first pass reads the (absent) manifest; then it stops hearing of later writes.
    let first = tick(&a2).await;
    assert_eq!(first.failed, None, "{first:?}");
    a2.sync_hold_nudges(true);

    let general = channel(&a, c, "general").await;
    channel(&a2, c, "general").await;
    post(&a, ada.user_id, general, &["from the first device"]).await;
    post(&a2, ada.user_id, general, &["from the second device"]).await;

    let one = tick(&a).await;
    assert_eq!(
        (one.chunks, one.conflicts, one.failed.clone()),
        (1, 0, None),
        "{one:?}"
    );
    let two = tick(&a2).await;
    assert_eq!(two.chunks, 1, "{two:?}");
    assert!(
        two.conflicts >= 1,
        "the second write met the first: {two:?}"
    );
    assert_eq!(two.failed, None);

    let a_device = a.state().borrow().account.device_id.unwrap().0;
    let a2_device = a2.state().borrow().account.device_id.unwrap().0;
    let listed = held_chunks(&a2.core_handle());
    assert!(listed.iter().any(|c| c.0 == a_device), "{listed:?}");
    assert!(listed.iter().any(|c| c.0 == a2_device), "{listed:?}");
    a.halt();
    a2.halt();
    drop((a, a2));
}

/// The archive quota: two chunks fit, the third is refused `507 E_STORAGE_FULL` with the account's `[used, quota]`,
/// which the app state shows. The device drops its oldest chunk from the manifest (and deletes it), and the next tick
/// uploads the refused chunk: the manifest lists the second and the third.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn an_over_quota_archive_drops_this_devices_oldest_chunk() {
    let tag = "archive-quota";
    // A chunk is a 64 KiB bucket sealed (about 65.6 KB): two fit, a third does not.
    const QUOTA: u64 = 150_000;
    let quota_host = tokio::task::spawn_blocking(move || start_host_with_archive_quota(tag, QUOTA))
        .await
        .unwrap();
    let (_host, ada, c) = ada_alone(quota_host, tag).await;
    let a = start(&ada).await;
    syncing(&a).await;
    let general = channel(&a, c, "general").await;
    for (round, body) in ["one", "two"].into_iter().enumerate() {
        post(&a, ada.user_id, general, &[body]).await;
        let report = tick(&a).await;
        assert_eq!(report.chunks, round as u64 + 1, "{report:?}");
    }
    post(&a, ada.user_id, general, &["three"]).await;
    let full = tick(&a).await;
    assert_eq!(full.failed.as_deref(), Some("E_STORAGE_FULL"), "{full:?}");
    assert_eq!(full.dropped, 1, "{full:?}");
    let usage = full.usage.expect("the instance told the usage");
    assert_eq!(usage.quota, Some(QUOTA));
    assert!(usage.used > 0 && usage.used <= QUOTA, "{usage:?}");
    wait_for(&a, WAIT, "the usage in the app state", |s| {
        s.archive_usage
            .is_some_and(|u: ArchiveUsage| u.quota == Some(QUOTA))
    })
    .await;

    let retried = tick(&a).await;
    assert_eq!(retried.chunks, 3, "{retried:?}");
    assert_eq!(retried.failed, None);
    let me = a.state().borrow().account.device_id.unwrap().0;
    let mut own: Vec<u64> = held_chunks(&a.core_handle())
        .into_iter()
        .filter(|c| c.0 == me)
        .map(|c| c.1)
        .collect();
    own.sort_unstable();
    assert_eq!(own, vec![2, 3], "the oldest chunk was dropped");
    a.halt();
}

/// A chunk the manifest lists but the instance no longer stores is reported as a gap, by its writing device and
/// `chunk_seq`; the restore still finishes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_missing_chunk_is_reported_as_a_gap() {
    let tag = "archive-gap";
    let (host, mut ada, c) = ada_alone(host(tag).await, tag).await;
    let a = start(&ada).await;
    syncing(&a).await;
    let general = channel(&a, c, "general").await;
    for (round, body) in ["kept", "lost"].into_iter().enumerate() {
        post(&a, ada.user_id, general, &[body]).await;
        assert_eq!(tick(&a).await.chunks, round as u64 + 1);
    }
    let a_device = a.state().borrow().account.device_id.unwrap().0;
    a.halt();
    drop(a);
    let http = ReqwestHttp::new(
        url::Url::parse(&host.public).unwrap(),
        AuthToken::new(ada.token.as_str()),
    )
    .unwrap();
    http.call::<r::DeleteArchiveChunk>(&["1", &hex(&a_device)], NoBody)
        .await
        .expect("the first chunk is deleted");

    let b = second_device(&host, &mut ada, tag).await;
    assert_eq!(restored(&b).await, vec![(DeviceId(a_device), 1)]);
    b.halt();
    drop(b);
}

/// A device that owes no restore removes the copied edits without a message at its first ready, and at no later one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_ready_with_no_restore_owed_settles_the_edits_once() {
    let tag = "archive-edits";
    let (_host, ada, _c) = ada_alone(host(tag).await, tag).await;
    let a = start(&ada).await;
    let mut archive = a.archive_reports();
    tokio::time::timeout(WAIT, archive.wait_for(|r| r.edit_passes >= 1))
        .await
        .expect("the first ready settles the edits")
        .unwrap();
    tokio::time::timeout(WAIT, a.sync_reports().wait_for(|r| r.readies >= 1))
        .await
        .expect("the first ready ended")
        .unwrap();
    a.disconnect();
    a.reconnect();
    tokio::time::timeout(WAIT, a.sync_reports().wait_for(|r| r.readies >= 2))
        .await
        .expect("the second ready ended")
        .unwrap();
    assert_eq!(a.archive_reports().borrow().edit_passes, 1);
    a.halt();
}

/// Fix round 1 (2): a restore fails closed. The archive's manifest was written by a device the account has since
/// revoked (and the revoking device never wrote its rewrite): a new device signed in with the recovery key cannot take
/// it, so its restore ends the attempt as `Idle`, never `Done`, and still owes the restore.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_restore_against_a_revoked_writer_s_manifest_does_not_finish() {
    let tag = "archive-revoked";
    let (host, mut ada, c) = ada_alone(host(tag).await, tag).await;
    let a = start(&ada).await;
    syncing(&a).await;
    let general = channel(&a, c, "general").await;
    post(&a, ada.user_id, general, &["before the revocation"]).await;
    assert_eq!(tick(&a).await.chunks, 1);
    let a_id = a.state().borrow().account.device_id.unwrap();
    a.halt();
    drop(a);

    let b = second_device(&host, &mut ada, "archive-revoked-b").await;
    assert_eq!(restored(&b).await, Vec::new(), "b takes a's manifest");
    b.devices()
        .revoke(
            a_id,
            Some(zeroize::Zeroizing::new(ada.recovery_key.clone())),
        )
        .await
        .expect("the client answers")
        .expect("b revokes a");
    // B goes before its writer uploads the rewrite the revocation staged: the served manifest stays a's.
    b.halt();
    drop(b);

    let d = second_device(&host, &mut ada, "archive-revoked-d").await;
    tokio::time::timeout(WAIT, d.restore_runs().wait_for(|n| *n >= 1))
        .await
        .expect("an attempt ended")
        .unwrap();
    assert_eq!(d.state().borrow().restore, RestoreState::Idle, "never Done");
    assert!(d.restore_owed(), "the restore is still owed");
    d.halt();
    drop(d);
}

/// Ruling R60: a chunk past the quota drops, in one manifest write, as many of this device's oldest chunks as make
/// room for it (two small ones here for one larger one), and the next tick uploads it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn an_upload_past_the_quota_drops_the_room_it_needs_at_once() {
    let tag = "archive-room";
    // Two 64 KiB chunks (about 65.6 KB sealed each) fit; a 256 KiB one (about 262 KB) needs both gone.
    const QUOTA: u64 = 300_000;
    let quota_host = tokio::task::spawn_blocking(move || start_host_with_archive_quota(tag, QUOTA))
        .await
        .unwrap();
    let (_host, ada, c) = ada_alone(quota_host, tag).await;
    let a = start(&ada).await;
    syncing(&a).await;
    let general = channel(&a, c, "general").await;
    for (round, body) in ["one", "two"].into_iter().enumerate() {
        post(&a, ada.user_id, general, &[body]).await;
        assert_eq!(tick(&a).await.chunks, round as u64 + 1);
    }
    let bodies: Vec<String> = (0..30)
        .map(|i| format!("{i:02} {}", "x".repeat(3_000)))
        .collect();
    let refs: Vec<&str> = bodies.iter().map(String::as_str).collect();
    post(&a, ada.user_id, general, &refs).await;
    let full = tick(&a).await;
    assert_eq!(
        (full.failed.as_deref(), full.dropped, full.stopped.clone()),
        (Some("E_STORAGE_FULL"), 2, None),
        "both old chunks at once: {full:?}"
    );
    let retried = tick(&a).await;
    assert_eq!(
        (retried.chunks, retried.failed.clone()),
        (3, None),
        "{retried:?}"
    );
    let me = a.state().borrow().account.device_id.unwrap().0;
    let own: Vec<u64> = held_chunks(&a.core_handle())
        .into_iter()
        .filter(|c| c.0 == me)
        .map(|c| c.1)
        .collect();
    assert_eq!(own, vec![3]);
    a.halt();
}

/// Fix round 1 (5): a chunk of this device that no manifest lists (here put straight on the instance, as a crash
/// between a chunk's upload and its manifest leaves one) is deleted by the next start's sweep; the listed one stays.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn an_orphaned_chunk_is_swept_at_the_next_start() {
    let tag = "archive-orphan";
    let (host, ada, c) = ada_alone(host(tag).await, tag).await;
    let a = start(&ada).await;
    syncing(&a).await;
    let general = channel(&a, c, "general").await;
    post(&a, ada.user_id, general, &["listed"]).await;
    assert_eq!(tick(&a).await.chunks, 1);
    let me = a.state().borrow().account.device_id.unwrap().0;
    a.halt();
    drop(a);
    let http = ReqwestHttp::new(
        url::Url::parse(&host.public).unwrap(),
        AuthToken::new(ada.token.as_str()),
    )
    .unwrap();
    // The listed chunk's object again under another chunk_seq: a well-formed chunk no manifest lists.
    let listed = http
        .call::<r::GetArchiveChunk>(&["1", &hex(&me)], NoBody)
        .await
        .expect("the listed chunk");
    let object = dilla_core::cbor::decode_strict(&listed.body, |d| {
        let n = d.array_len()?;
        let object = d.bytes()?.to_vec();
        for _ in 1..n {
            d.skip()?;
        }
        Ok(object)
    })
    .expect("[object, …]");
    let body = dilla_client::gateway::frames::Value::Array(vec![
        dilla_client::gateway::frames::Value::Bytes(object),
    ])
    .encode();
    http.call::<r::PutArchiveChunk>(&["50"], r::Raw(body))
        .await
        .expect("an orphan is stored");

    let a = start(&ada).await;
    syncing(&a).await;
    let report = tick(&a).await;
    assert_eq!(
        (report.swept, report.failed.clone()),
        (1, None),
        "{report:?}"
    );
    let status = |seq: &'static str| {
        let http = &http;
        let me = hex(&me);
        async move {
            http.call::<r::GetArchiveChunk>(&[seq, &me], NoBody)
                .await
                .expect("the chunk route")
                .status
        }
    };
    assert_eq!(status("50").await, 404, "the orphan is gone");
    assert_eq!(status("1").await, 200, "the listed chunk stays");
    a.halt();
}
