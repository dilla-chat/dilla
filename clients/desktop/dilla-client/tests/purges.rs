//! A deleted message's files leave the server (`features::purge`), against a real dillad: Alice owns the community, Bob
//! writes a message with a file and it is deleted by him, by Alice's signed removal, or through the instance while he is
//! timed out. Each test ends with what another member gets for the file.
//!
//! `#[ignore]`d as every test on a real dillad is: a plain `cargo test` needs no Go toolchain.

#[path = "support/world.rs"]
mod world;

use std::time::Duration;

use dilla_client::Client;
use dilla_client::client::read_faults;
use dilla_client::features::attachments::NewFile;
use dilla_client::features::moderation::TimeoutLength;
use dilla_client::features::purge::{self, PurgeReport, faults};
use dilla_client::features::roles::perm::VIEW_CHANNEL;

use dilla_client::http::routes::{self as r, NoBody};
use dilla_client::seams::{Http, HttpError, Keychain};
use dilla_client::state::attachments::TrayPhase;
use dilla_client::state::{ChannelId, CommunityId, MessageId, TimelineItemState, UserId};
use dilla_client::store::{DB_FILE, open_store, store_keychain_account};
use dilla_client::sync::GroupRow;
use dilla_client::sync::api::with_core;
use dilla_core::cbor::decode_strict;
use dilla_core::client::ClientCore;
use dilla_core::native_store::open_keyed;
use world::*;

const BODY: &str = "a message with a file";
const WAIT: Duration = Duration::from_secs(60);

/// A stored message with one file.
#[derive(Clone, Copy)]
struct Sent {
    group: [u8; 16],
    seq: u64,
    msg: MessageId,
    blob: [u8; 32],
}

struct World {
    host: Host,
    alice: Person,
    bob: Person,
    community: CommunityId,
    channel: ChannelId,
    a: Client,
    b: Client,
}

async fn world(tag: &str) -> World {
    let (host, alice, bob, c) = two_people(tag).await;
    let (a, b) = (start(&alice).await, start(&bob).await);
    let channel = general(&a, c).await;
    general(&b, c).await;
    both_in(&a, &b, channel).await;
    World {
        host,
        alice,
        bob,
        community: CommunityId(c),
        channel,
        a,
        b,
    }
}

fn group_of(core: &ClientCore, channel: ChannelId) -> [u8; 16] {
    GroupRow::decode_all(&core.groups().unwrap())
        .unwrap()
        .iter()
        .find(|r| r.kind == 0 && r.target_id == channel.0)
        .expect("the channel's group")
        .group_id
}

/// The message `body` as `client` holds it, once stored, with its first file's blob id.
async fn stored(client: &Client, channel: ChannelId, body: &str) -> Sent {
    let find = |s: &dilla_client::state::AppState| {
        s.timelines.get(&channel).and_then(|t| {
            t.items
                .iter()
                .find(|i| i.body == body && i.state == TimelineItemState::Ok && i.seq.is_some())
                .and_then(|i| Some((i.seq?, i.msg_id?)))
        })
    };
    let s = wait_for(client, WAIT, "the stored message", |s| find(s).is_some()).await;
    let (seq, msg) = find(&s).unwrap();
    with_core(&client.core_handle(), move |c| {
        let group = group_of(c, channel);
        let file = c.attachment_get(&group, seq, 0).expect("its file");
        let blob = decode_strict(&file, |d| {
            let n = d.array_len()?;
            let id = d.bytes_exact::<32>()?;
            for _ in 1..n {
                d.skip()?;
            }
            Ok(id)
        })
        .unwrap();
        Sent {
            group,
            seq,
            msg,
            blob,
        }
    })
    .await
}

/// `client` sends `body` with a file of its own.
async fn send_file(client: &Client, channel: ChannelId, body: &str) -> Sent {
    let tray = client.attachments().tray(channel);
    let bytes = body.as_bytes().repeat(100);
    tray.add(vec![NewFile::from_bytes(
        "notes.bin",
        "application/octet-stream",
        bytes,
    )])
    .await
    .expect("the tray takes the file");
    wait_for(client, WAIT, "the uploaded file", |s| {
        let t = s.attachments.tray(channel);
        t.len() == 1 && t[0].phase == TrayPhase::Ready
    })
    .await;
    let files = tray.take_all().expect("the file is ready");
    client
        .attachments()
        .send(channel, body.to_owned(), files, None)
        .await
        .unwrap()
        .expect("queued");
    stored(client, channel, body).await
}

/// What the instance answers `who` for the file.
async fn fetch(host: &Host, who: &Person, channel: ChannelId, blob: [u8; 32]) -> u16 {
    authed(host, who)
        .call::<r::GetBlob>(&[&channel.hex(), &hex(&blob)], NoBody)
        .await
        .expect("an answer for the file")
        .status
}

async fn gone(host: &Host, who: &Person, channel: ChannelId, blob: [u8; 32]) {
    poll(WAIT, "the file gone from the server", || async {
        (fetch(host, who, channel, blob).await == 404).then_some(())
    })
    .await;
}

fn count(raw: &[u8]) -> usize {
    decode_strict(raw, |d| {
        let n = d.array_len()?;
        for _ in 0..n {
            d.skip()?;
        }
        Ok(n)
    })
    .unwrap()
}

async fn queued(client: &Client) -> usize {
    count(
        &with_core(&client.core_handle(), |c| c.purges())
            .await
            .unwrap(),
    )
}

async fn queue_empty(client: &Client) {
    poll(WAIT, "an empty purge queue", || async {
        (queued(client).await == 0).then_some(())
    })
    .await;
}

async fn delete(client: &Client, channel: ChannelId, msg: MessageId) {
    client
        .messages()
        .delete(channel, msg)
        .await
        .unwrap()
        .expect("the delete is taken");
}

/// Alice's signed removal of `sent`: her client stops, since the proof is signed from her store.
async fn remove(host: &Host, alice: &Person, a: Client, sent: Sent) {
    stop(a).await;
    let now = host_now(host).await;
    let body = {
        let mut core = open_store(&alice.cfg, alice.kc.as_ref()).unwrap();
        core.sign_removal(&[7; 16], &sent.group, sent.seq, now + 30, now)
            .expect("signed removal")
    };
    let socket = Socket::open(host, alice).await;
    let path = format!("/v1/groups/{}/moderation/removals", hex(&sent.group));
    let (status, _) = socket.request("POST", path, body).await;
    assert_eq!(status, 200, "the removal is accepted");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn an_authors_delete_removes_the_files_from_the_server() {
    let w = world("purge-author").await;
    let sent = send_file(&w.b, w.channel, BODY).await;
    stored(&w.a, w.channel, BODY).await;
    assert_eq!(fetch(&w.host, &w.alice, w.channel, sent.blob).await, 200);
    delete(&w.b, w.channel, sent.msg).await;
    gone(&w.host, &w.alice, w.channel, sent.blob).await;
    queue_empty(&w.b).await;
}

/// Bob is away when Alice removes his message: his device learns it from the signed feed on its next ready.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_moderators_removal_is_cleaned_up_by_the_authors_device() {
    let w = world("purge-mod-away").await;
    let sent = send_file(&w.b, w.channel, BODY).await;
    stored(&w.a, w.channel, BODY).await;
    stop(w.b).await;
    remove(&w.host, &w.alice, w.a, sent).await;
    // Past the instance's resume window: no parked frame reaches Bob, only the feed.
    advance_clock(&w.host, 150).await;
    assert_eq!(fetch(&w.host, &w.alice, w.channel, sent.blob).await, 200);
    let b = start(&w.bob).await;
    gone(&w.host, &w.alice, w.channel, sent.blob).await;
    queue_empty(&b).await;
}

/// Bob is online: `message.deleted` reaches his device before the feed is read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_moderators_removal_is_cleaned_up_while_the_author_is_online() {
    let w = world("purge-mod-live").await;
    let sent = send_file(&w.b, w.channel, BODY).await;
    stored(&w.a, w.channel, BODY).await;
    remove(&w.host, &w.alice, w.a, sent).await;
    gone(&w.host, &w.alice, w.channel, sent.blob).await;
    queue_empty(&w.b).await;
}

/// The instance refuses a timed-out member's fold, so the delete goes through its own route and comes back as
/// `message.deleted`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_timed_out_authors_delete_removes_the_files_too() {
    let w = world("purge-timeout").await;
    let sent = send_file(&w.b, w.channel, BODY).await;
    stored(&w.a, w.channel, BODY).await;
    let bob = UserId(w.bob.user_id);
    w.a.moderation()
        .timeout(w.community, bob, TimeoutLength::Hour)
        .await
        .expect("bob is timed out");
    delete(&w.b, w.channel, sent.msg).await;
    gone(&w.host, &w.alice, w.channel, sent.blob).await;
    queue_empty(&w.b).await;
}

/// The row an earlier version recorded and never acted on: made by the core as that version made it (the delete's own
/// purge is refused every time), and still in the store when the client starts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_purge_queued_before_this_version_is_drained_on_the_first_ready() {
    let w = world("purge-old").await;
    let sent = send_file(&w.b, w.channel, BODY).await;
    faults::fail_next(sent.group, faults::Step::Message, u32::MAX);
    delete(&w.b, w.channel, sent.msg).await;
    poll(WAIT, "the recorded purge", || async {
        (queued(&w.b).await == 1).then_some(())
    })
    .await;
    stop(w.b).await;
    {
        let core = open_store(&w.bob.cfg, w.bob.kc.as_ref()).unwrap();
        assert_eq!(count(&core.purges().unwrap()), 1, "the row is in the store");
    }
    assert_eq!(fetch(&w.host, &w.alice, w.channel, sent.blob).await, 200);
    faults::fail_next(sent.group, faults::Step::Message, 0);
    let b = start(&w.bob).await;
    gone(&w.host, &w.alice, w.channel, sent.blob).await;
    queue_empty(&b).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_purge_that_fails_stays_queued() {
    use faults::Step::{Blob, Message};
    let w = world("purge-503").await;
    let sent = send_file(&w.b, w.channel, BODY).await;
    faults::fail_next(sent.group, Message, u32::MAX);
    delete(&w.b, w.channel, sent.msg).await;
    poll(WAIT, "the first refusal", || async {
        (faults::failed(sent.group, None, Message) == 1).then_some(())
    })
    .await;
    // Life goes on in the channel: the refused row is not asked for again on every message.
    for i in 0..3 {
        let text = format!("message {i}");
        w.b.send_text(w.channel, text.clone())
            .await
            .unwrap()
            .expect("queued");
        wait_for(&w.b, WAIT, "the next message", |s| {
            bodies_from(s, w.channel, w.bob.user_id).contains(&text)
        })
        .await;
    }
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(faults::failed(sent.group, None, Message), 1, "no spinning");

    let left = PurgeReport { done: 0, left: 1 };
    assert_eq!(purge::run_once(&w.b).await, left);
    assert_eq!(queued(&w.b).await, 1);

    // The message is deleted and the file is not: the row still waits.
    faults::fail_next(sent.group, Message, 0);
    faults::fail_next(sent.group, Blob, 1);
    assert_eq!(purge::run_once(&w.b).await, left);
    assert_eq!(fetch(&w.host, &w.alice, w.channel, sent.blob).await, 200);

    let done = PurgeReport { done: 1, left: 0 };
    assert_eq!(purge::run_once(&w.b).await, done);
    assert_eq!(queued(&w.b).await, 0);
    assert_eq!(fetch(&w.host, &w.alice, w.channel, sent.blob).await, 404);
}

/// Puts a purge in `p`'s store, whose client is stopped. The core records one only for a message it holds, so a row the
/// instance knows nothing of is written straight into this test's own database.
fn insert_purge(p: &Person, group: [u8; 16], seq: u64, channel: ChannelId, blobs: &[[u8; 32]]) {
    let account = store_keychain_account(&p.cfg).unwrap();
    let key = p.kc.get(&account).unwrap().expect("the store's key");
    let key: [u8; 32] = key.as_slice().try_into().unwrap();
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE;
    let store = open_keyed(&p.cfg.data_dir.join(DB_FILE), flags, &key, |_| Ok(())).unwrap();
    let ids = cbor(|e| {
        e.array(blobs.len());
        for blob in blobs {
            e.bytes(blob);
        }
    });
    store
        .conn
        .execute(
            "INSERT INTO app_purges (group_id, seq, channel_id, blob_ids) VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![group.as_slice(), seq as i64, channel.0.as_slice(), ids],
        )
        .unwrap();
}

/// The instance has no message at that number and no such file, one file is Alice's upload (403), and the last is Bob's
/// own: his goes, nothing else of the row is his to delete, so the row is done, and Alice's file stays.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_missing_message_or_blob_counts_as_done() {
    const NEVER: u64 = 1_000_000;
    let w = world("purge-missing").await;
    let theirs = send_file(&w.a, w.channel, BODY).await;
    let own = send_file(&w.b, w.channel, "a file of bob's").await;
    let socket = Socket::open(&w.host, &w.bob).await;
    let path = format!("/v1/groups/{}/messages/{NEVER}", hex(&theirs.group));
    let (status, _) = socket.request("DELETE", path, Vec::new()).await;
    assert_eq!(status, 404, "no such message");
    drop(socket);
    let refused = delete_file(&w.host, &w.bob, w.channel, theirs.blob).await;
    assert_eq!(refused, (403, Some("E_NOT_UPLOADER".to_owned())));

    stop(w.b).await;
    let blobs = [theirs.blob, [9; 32], own.blob];
    insert_purge(&w.bob, theirs.group, NEVER, w.channel, &blobs);
    let b = start(&w.bob).await;
    queue_empty(&b).await;
    let asked = faults::answers(theirs.group, NEVER, faults::Step::Message);
    assert_eq!(asked, [404], "one read settles what one refusal meant");
    assert_eq!(fetch(&w.host, &w.alice, w.channel, own.blob).await, 404);
    assert_eq!(fetch(&w.host, &w.alice, w.channel, theirs.blob).await, 200);
}

/// What the instance answers `who` for the delete of a file it refuses.
async fn delete_file(
    host: &Host,
    who: &Person,
    channel: ChannelId,
    blob: [u8; 32],
) -> (u16, Option<String>) {
    let refused = authed(host, who)
        .call::<r::DeleteBlob>(&[&channel.hex(), &hex(&blob)], NoBody)
        .await
        .expect_err("the delete is refused");
    match refused {
        HttpError::Status { status, code, .. } => (status, code),
        other => panic!("no answer: {other}"),
    }
}

/// The status of a member-only read of `group` by `who`'s device.
async fn member_read(host: &Host, who: &Person, group: [u8; 16]) -> u16 {
    let socket = Socket::open(host, who).await;
    let path = format!("/v1/groups/{}/heal-state", hex(&group));
    socket.request("GET", path, Vec::new()).await.0
}

/// The row is left alone until the next ready. The ready's own run may come after the test's: it takes the mark off, asks
/// again and is refused again, so the mark is waited for.
async fn marked_in_the_end(client: &Client, group: [u8; 16], seq: u64) {
    poll(WAIT, "the refused row marked", || async {
        faults::marked(client, group, seq).then_some(())
    })
    .await;
}

/// Bob may not see the channel any more and his device is not yet out of its group: the message's delete is taken, the
/// file's is answered 404. That is no proof that the file is gone, so the row stays.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_row_of_a_channel_the_author_may_not_see_stays() {
    let w = world("purge-unseen").await;
    let sent = send_file(&w.b, w.channel, BODY).await;
    queue_refused(&w, &[sent]).await;
    let path = overwrite_path(w.channel, &w.bob);
    // Alice's client is stopped, so nobody commits Bob's device out of the group.
    stop(w.a).await;
    stop(w.b).await;
    let socket = Socket::open(&w.host, &w.alice).await;
    let deny = cbor(|e| {
        e.array(2).uint(0).uint(VIEW_CHANNEL.into());
    });
    let (status, _) = socket.request("PUT", path, deny).await;
    assert!((200..300).contains(&status), "the channel is closed to bob");
    let unseen = delete_file(&w.host, &w.bob, w.channel, sent.blob).await;
    assert_eq!(unseen, (404, Some("E_NOT_FOUND".to_owned())));
    assert_eq!(member_read(&w.host, &w.bob, sent.group).await, 200);

    let _catch_up = read_faults::hold_catch_up(w.bob.device_id);
    let b = start(&w.bob).await;
    wait_for(&b, WAIT, "the ready", |s| s.connection.readies >= 1).await;
    faults::fail_next(sent.group, faults::Step::Message, 0);
    let asked = |step| faults::answers(sent.group, sent.seq, step);
    let left = PurgeReport { done: 0, left: 1 };
    assert_eq!(purge::run_once(&b).await, left);
    // The ready's own run asked too, or not.
    assert!(asked(faults::Step::Message).iter().all(|s| *s == 204));
    let files = asked(faults::Step::Blob);
    assert!(!files.is_empty(), "the file's delete was sent");
    assert!(files.iter().all(|s| *s == 404), "{files:?}");
    marked_in_the_end(&b, sent.group, sent.seq).await;
    assert_eq!(queued(&b).await, 1);
    assert_eq!(fetch(&w.host, &w.alice, w.channel, sent.blob).await, 200);
}

/// Where Bob's own exception in the channel is written.
fn overwrite_path(channel: ChannelId, bob: &Person) -> String {
    let bob = hex(&bob.user_id);
    format!("/v1/channels/{}/overwrites/1/{bob}", channel.hex())
}

/// Bob's device is out of the group and does not know it yet: the instance answers 404 for the message, as for one that
/// is gone. A member-only read tells them apart, so the row stays, also one without files, which no file's
/// answer would hold back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_row_of_a_group_the_device_was_removed_from_stays() {
    let w = world("purge-outside").await;
    let sent = send_file(&w.b, w.channel, BODY).await;
    stop(w.b).await;
    insert_purge(&w.bob, sent.group, 1_000_000, w.channel, &[]);
    w.a.server_admin()
        .set_overwrite(w.community, w.channel, 1, w.bob.user_id, 0, VIEW_CHANNEL)
        .wait()
        .await
        .expect("the channel is closed to bob");
    poll(WAIT, "bob's device out of the group", || async {
        (member_read(&w.host, &w.bob, sent.group).await == 404).then_some(())
    })
    .await;

    let _not_told = not_told(&w.bob);
    let b = start(&w.bob).await;
    wait_for(&b, WAIT, "the ready", |s| s.connection.readies >= 1).await;
    let (group, channel) = (sent.group, w.channel);
    let state = with_core(&b.core_handle(), move |c| {
        assert_eq!(group_of(c, channel), group);
        let row = GroupRow::decode_one(&c.group_row(&group)?).unwrap();
        Ok::<_, dilla_core::client::ClientError>(row.expect("the group").state)
    })
    .await
    .unwrap();
    assert_eq!(state, 2, "active as far as this device knows");
    let left = PurgeReport { done: 0, left: 1 };
    assert_eq!(purge::run_once(&b).await, left);
    assert_eq!(queued(&b).await, 1);
    let asked = faults::answers(group, 1_000_000, faults::Step::Message);
    assert!(!asked.is_empty() && asked.iter().all(|s| *s == 404));
    marked_in_the_end(&b, group, 1_000_000).await;
}

/// Until this is dropped, `who`'s device learns from neither a catch-up nor a refused rejoin that it is out of a group:
/// a row of a group it knows it is out of is left alone unasked, and without a mark.
fn not_told(who: &Person) -> [read_faults::Hold; 2] {
    [
        read_faults::hold_catch_up(who.device_id),
        read_faults::hold_resync(who.device_id),
    ]
}

/// Bob's message with a file is deleted by him and his purge of it refused; while his app is closed his device is taken
/// out of the group. The channel is closed to him until [`let_back`]; then nobody takes his device back in (Alice's
/// client is stopped): his own does.
async fn removed(tag: &str) -> (Host, Person, Person, ChannelId, Sent) {
    let w = world(tag).await;
    let sent = send_file(&w.b, w.channel, BODY).await;
    queue_refused(&w, &[sent]).await;
    stop(w.b).await;
    w.a.server_admin()
        .set_overwrite(w.community, w.channel, 1, w.bob.user_id, 0, VIEW_CHANNEL)
        .wait()
        .await
        .expect("the channel is closed to bob");
    poll(WAIT, "bob's device out of the group", || async {
        (member_read(&w.host, &w.bob, sent.group).await == 404).then_some(())
    })
    .await;
    stop(w.a).await;
    faults::fail_next(sent.group, faults::Step::Message, 0);
    (w.host, w.alice, w.bob, w.channel, sent)
}

/// The channel is open to Bob again.
async fn let_back(host: &Host, alice: &Person, bob: &Person, channel: ChannelId) {
    let socket = Socket::open(host, alice).await;
    let path = overwrite_path(channel, bob);
    let (status, _) = socket.request("DELETE", path, Vec::new()).await;
    assert_eq!(status, 204, "the channel is open to bob again");
}

/// Whether the instance still holds the ciphertext of `sent`.
async fn message_held(host: &Host, who: &Person, sent: Sent) -> bool {
    let socket = Socket::open(host, who).await;
    let (group, seq) = (hex(&sent.group), sent.seq);
    let path = format!("/v1/groups/{group}/messages?from={seq}&limit=1");
    let (status, rows) = socket.request("GET", path, Vec::new()).await;
    assert_eq!(status, 200);
    decode_strict(&rows, |d| {
        d.array_len()?;
        let n = d.array_len()?;
        assert_eq!(d.uint()?, seq);
        d.skip()?;
        d.skip()?;
        let held = d.opt_bytes()?.is_some();
        for _ in 4..n {
            d.skip()?;
        }
        Ok(held)
    })
    .unwrap()
}

/// Bob's device comes back into the group between the refusal of a message's delete and the read that tells what the
/// refusal meant. The read is then answered, and says nothing about the message: it is still on the server.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_rejoin_after_a_refused_delete_does_not_drop_the_message() {
    let (host, alice, bob, channel, sent) = removed("purge-rejoin").await;
    let mut hold = faults::hold_after_404(sent.group);
    let not_told = not_told(&bob);
    let b = start(&bob).await;
    hold.engaged().await;
    let_back(&host, &alice, &bob, channel).await;
    drop(not_told);
    poll(WAIT, "bob's device back in the group", || async {
        (member_read(&host, &bob, sent.group).await == 200).then_some(())
    })
    .await;
    assert!(message_held(&host, &alice, sent).await);
    drop(hold);
    queue_empty(&b).await;
    assert!(
        !message_held(&host, &alice, sent).await,
        "the row went and the message stayed"
    );
    assert_eq!(fetch(&host, &alice, channel, sent.blob).await, 404);
}

/// A row refused while Bob's device was out of the group is asked for again when it is back in, on the same connection.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_row_refused_outside_the_group_is_asked_for_once_back_in() {
    let (host, alice, bob, channel, sent) = removed("purge-back").await;
    let not_told = not_told(&bob);
    let b = start(&bob).await;
    let answers = || faults::answers(sent.group, sent.seq, faults::Step::Message);
    poll(WAIT, "the refused row", || async {
        (answers() == [404]).then_some(())
    })
    .await;
    // After the run in flight: the row is refused and still queued.
    let left = PurgeReport { done: 0, left: 1 };
    assert_eq!(purge::run_once(&b).await, left);
    drop(not_told);
    let_back(&host, &alice, &bob, channel).await;
    // Bob opens the channel once his app shows it again, which takes his device back into the group.
    wait_for(&b, WAIT, "the channel", |s| s.channel(channel).is_some()).await;
    poll(WAIT, "the opened channel", || async {
        b.open_channel(channel).await.unwrap().ok()
    })
    .await;
    queue_empty(&b).await;
    assert_eq!(b.state().borrow().connection.readies, 1, "no new ready");
    assert_eq!(answers().last(), Some(&204));
    assert!(!message_held(&host, &alice, sent).await);
    assert_eq!(fetch(&host, &alice, channel, sent.blob).await, 404);
}

/// A 404 for the delete of a message the instance shows on reading it is no end of the work: the delete is sent once
/// more, and after a second 404 the row waits.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_message_the_server_still_holds_keeps_its_row() {
    use faults::Step::Message;
    let w = world("purge-held").await;
    let sent = send_file(&w.b, w.channel, BODY).await;
    queue_refused(&w, &[sent]).await;
    faults::refuse_next(sent.group, None, Message, 2, (404, "E_NOT_FOUND"));
    let left = PurgeReport { done: 0, left: 1 };
    assert_eq!(purge::run_once(&w.b).await, left);
    assert_eq!(faults::failed(sent.group, None, Message), 2);
    assert!(faults::marked(&w.b, sent.group, sent.seq));
    assert!(message_held(&w.host, &w.alice, sent).await);
    assert_eq!(fetch(&w.host, &w.alice, w.channel, sent.blob).await, 200);

    faults::refuse_next(sent.group, None, Message, 1, (404, "E_NOT_FOUND"));
    let done = PurgeReport { done: 1, left: 0 };
    assert_eq!(purge::run_once(&w.b).await, done, "the second delete");
    assert!(!message_held(&w.host, &w.alice, sent).await);
}

/// "Pruned" is not taken at its first word: the delete is sent again, and a member's is answered for a pruned message as
/// for one that is there. Only a second 404 and a second "pruned" end it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_pruned_message_is_asked_for_twice() {
    use faults::Step::{Message, Read};
    let w = world("purge-pruned").await;
    let sent = send_file(&w.b, w.channel, BODY).await;
    let other = send_file(&w.b, w.channel, "another with a file").await;
    queue_refused(&w, &[sent, other]).await;
    let (group, absent, pruned) = (sent.group, (404, "E_NOT_FOUND"), (410, "E_PRUNED"));
    faults::refuse_next(group, Some(sent.seq), Message, 1, absent);
    faults::refuse_next(group, Some(sent.seq), Read, 1, pruned);
    faults::refuse_next(group, Some(other.seq), Message, 2, absent);
    faults::refuse_next(group, Some(other.seq), Read, 2, pruned);
    faults::fail_next(group, Message, 0);
    let done = PurgeReport { done: 2, left: 0 };
    assert_eq!(purge::run_once(&w.b).await, done);
    assert!(
        !message_held(&w.host, &w.alice, sent).await,
        "a second look"
    );
    assert_eq!(faults::failed(group, Some(other.seq), Message), 2);
    assert_eq!(faults::failed(group, Some(other.seq), Read), 2);
}

/// Bob deletes `sent` while every purge of the group is refused, until the caller lifts it: the rows wait in his queue,
/// each asked for already, so only a run over the failed rows asks again.
async fn queue_refused(w: &World, sent: &[Sent]) {
    let group = sent[0].group;
    let step = faults::Step::Message;
    faults::refuse_next(group, None, step, u32::MAX, (403, "E_FORBIDDEN"));
    for s in sent {
        delete(&w.b, w.channel, s.msg).await;
    }
    poll(WAIT, "the refused purges", || async {
        let asked = faults::failed(group, None, step) as usize;
        (queued(&w.b).await == sent.len() && asked >= sent.len()).then_some(())
    })
    .await;
}

/// A row refused for good is asked for once a run and does not keep the next one waiting; the next ready asks again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_refused_row_does_not_stop_the_next_and_is_tried_again_on_ready() {
    use faults::Step::Message;
    let w = world("purge-refused").await;
    let first = send_file(&w.b, w.channel, BODY).await;
    let second = send_file(&w.b, w.channel, "another with a file").await;
    assert!(first.seq < second.seq, "the queue's order");
    queue_refused(&w, &[first, second]).await;
    let (group, seq) = (first.group, Some(first.seq));
    faults::refuse_next(group, seq, Message, u32::MAX, (403, "E_FORBIDDEN"));
    faults::fail_next(group, Message, 0);
    let report = purge::run_once(&w.b).await;
    assert_eq!(report, PurgeReport { done: 1, left: 1 });
    assert_eq!(faults::failed(group, seq, Message), 1, "asked for once");
    gone(&w.host, &w.alice, w.channel, second.blob).await;

    // Other traffic does not ask for it again.
    w.b.send_text(w.channel, "life goes on".to_owned())
        .await
        .unwrap()
        .expect("queued");
    wait_for(&w.b, WAIT, "the next message", |s| {
        bodies_from(s, w.channel, w.bob.user_id).contains(&"life goes on".to_owned())
    })
    .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(faults::failed(group, seq, Message), 1, "no spinning");
    assert_eq!(fetch(&w.host, &w.alice, w.channel, first.blob).await, 200);

    faults::refuse_next(group, seq, Message, 0, (403, "E_FORBIDDEN"));
    w.b.disconnect();
    w.b.reconnect();
    gone(&w.host, &w.alice, w.channel, first.blob).await;
    queue_empty(&w.b).await;
}

/// Only `E_NOT_UPLOADER` says that the file is not this account's: any other 403 leaves the row.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_file_refused_for_another_reason_stays_queued() {
    use faults::Step::{Blob, Message};
    let w = world("purge-403").await;
    let sent = send_file(&w.b, w.channel, BODY).await;
    queue_refused(&w, &[sent]).await;
    faults::refuse_next(sent.group, None, Blob, 1, (403, "E_FORBIDDEN"));
    faults::fail_next(sent.group, Message, 0);
    let left = PurgeReport { done: 0, left: 1 };
    assert_eq!(purge::run_once(&w.b).await, left);
    assert_eq!(fetch(&w.host, &w.alice, w.channel, sent.blob).await, 200);
    let done = PurgeReport { done: 1, left: 0 };
    assert_eq!(purge::run_once(&w.b).await, done);
    assert_eq!(fetch(&w.host, &w.alice, w.channel, sent.blob).await, 404);
}

/// The purge of a timed-out author's delete is recorded once the instance answered, not when its `message.deleted`
/// arrives: an app closed in between, and away past the resume window, never gets that frame.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_timed_out_authors_delete_is_recorded_before_its_frame() {
    let w = world("purge-frame").await;
    let sent = send_file(&w.b, w.channel, BODY).await;
    let bob = UserId(w.bob.user_id);
    w.a.moderation()
        .timeout(w.community, bob, TimeoutLength::Hour)
        .await
        .expect("bob is timed out");
    // Read once, so that his device knows of it and the delete goes through the instance at once.
    let known = w.b.moderation().timeout_of(w.community, bob).await;
    assert!(known.expect("the timeouts").is_some());
    faults::fail_next(sent.group, faults::Step::Message, u32::MAX);
    delete(&w.b, w.channel, sent.msg).await;
    assert_eq!(queued(&w.b).await, 1);
}
