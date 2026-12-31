//! The feed of files that moderators removed (protocol/10 § Removing files of a message), against a real dillad. Alice
//! owns the community and signs the removals; Bob writes the messages.
//!
//! `#[ignore]`d as every test on a real dillad is: a plain `cargo test` needs no Go toolchain.

#[path = "support/world.rs"]
mod world;

use std::time::{Duration, Instant};

use dilla_client::client::{older_host, read_faults};
use dilla_client::features::attachments::{BlobRoutes, Descriptor, NewFile};
use dilla_client::features::moderation::files::{faults as files_faults, run_once};
use dilla_client::features::moderation::{Evidence, Moderation, Refusal, Removal, may_remove_file};
use dilla_client::features::roles::{perm, viewer_channel_bits};
use dilla_client::state::attachments::TrayPhase;
use dilla_client::state::messages::{Attachment, FileState};
use dilla_client::state::{
    AppState, ChannelId, CommunityId, MessageId, TimelineItem, TimelineItemState, UserId,
};
use dilla_client::sync::GroupRow;
use dilla_client::sync::api::{ApiError, with_core};
use dilla_client::sync::file_removals::E_FILES_UNCHECKED;
use dilla_client::sync::removals::{Feed, faults};
use dilla_client::sync::trust::faults as trust_faults;
use dilla_client::{Client, client::ClientError};
use dilla_core::cbor::decode_strict;
use dilla_core::client::ClientCore;
use world::*;

const WAIT: Duration = Duration::from_secs(60);
const BODY: &str = "two files";
const GONE: &str = "gone.bin";
const STAYS: &str = "stays.bin";

/// The people, whose apps the test holds.
struct World {
    host: Host,
    alice: Person,
    bob: Person,
    community: CommunityId,
    channel: ChannelId,
}

/// Bob and Alice are in #general, and Bob sent a message with two files, which both hold.
async fn world(tag: &str) -> (World, Client, Client, Sent) {
    let (host, alice, bob, c) = two_people(tag).await;
    follow_wall_clock(&host).await;
    let (a, b) = (start(&alice).await, start(&bob).await);
    let channel = general(&a, c).await;
    general(&b, c).await;
    both_in(&a, &b, channel).await;
    let sent = send(&b, channel, BODY, &[GONE, STAYS]).await;
    stored(&a, channel, BODY).await;
    let w = World {
        host,
        alice,
        bob,
        community: CommunityId(c),
        channel,
    };
    (w, a, b, sent)
}

/// A stored message with files.
#[derive(Clone)]
struct Sent {
    group: [u8; 16],
    msg: MessageId,
    seq: u64,
    blobs: Vec<[u8; 32]>,
}

fn group_of(core: &ClientCore, channel: ChannelId) -> [u8; 16] {
    GroupRow::decode_all(&core.groups().unwrap())
        .unwrap()
        .iter()
        .find(|r| r.kind == 0 && r.target_id == channel.0)
        .expect("the channel's group")
        .group_id
}

fn message<'a>(s: &'a AppState, channel: ChannelId, body: &str) -> Option<&'a TimelineItem> {
    s.timelines
        .get(&channel)?
        .items
        .iter()
        .find(|i| i.body == body && i.state == TimelineItemState::Ok && i.seq.is_some())
}

/// The files of the message `body` as they are shown.
fn files(s: &AppState, channel: ChannelId, body: &str) -> Vec<Attachment> {
    message(s, channel, body).map_or_else(Vec::new, |i| i.attachments.clone())
}

fn states(s: &AppState, channel: ChannelId, body: &str) -> Vec<FileState> {
    files(s, channel, body).iter().map(|f| f.state).collect()
}

async fn stored(client: &Client, channel: ChannelId, body: &str) -> Sent {
    let s = wait_for(client, WAIT, "the stored message", |s| {
        message(s, channel, body).is_some()
    })
    .await;
    let item = message(&s, channel, body).unwrap();
    let (msg, seq) = (item.msg_id.unwrap(), item.seq.unwrap());
    let n = item.attachments.len() as u32;
    with_core(&client.core_handle(), move |c| {
        let group = group_of(c, channel);
        let blobs = (0..n)
            .filter_map(|i| c.attachment_get(&group, seq, i).ok())
            .map(|file| {
                decode_strict(&file, |d| {
                    let n = d.array_len()?;
                    let id = d.bytes_exact::<32>()?;
                    for _ in 1..n {
                        d.skip()?;
                    }
                    Ok(id)
                })
                .unwrap()
            })
            .collect();
        Sent {
            group,
            msg,
            seq,
            blobs,
        }
    })
    .await
}

fn contents(name: &str) -> Vec<u8> {
    name.repeat(50).into_bytes()
}

/// The files that `client` uploaded for a message in `channel`, one for each of `names`.
async fn uploaded(client: &Client, channel: ChannelId, names: &[&str]) -> Vec<Descriptor> {
    let tray = client.attachments().tray(channel);
    let new = |name: &&str| NewFile::from_bytes(name, "application/octet-stream", contents(name));
    tray.add(names.iter().map(new).collect())
        .await
        .expect("the tray takes the files");
    let n = names.len();
    wait_for(client, WAIT, "the uploaded files", |s| {
        let t = s.attachments.tray(channel);
        t.len() == n && t.iter().all(|f| f.phase == TrayPhase::Ready)
    })
    .await;
    tray.take_all().expect("the files are ready")
}

/// `client` sends `body` with a file for each of `names`.
async fn send(client: &Client, channel: ChannelId, body: &str, names: &[&str]) -> Sent {
    let files = uploaded(client, channel, names).await;
    send_these(client, channel, body, files).await
}

async fn send_these(
    client: &Client,
    channel: ChannelId,
    body: &str,
    files: Vec<Descriptor>,
) -> Sent {
    let n = files.len();
    client
        .attachments()
        .send(channel, body.to_owned(), files, None)
        .await
        .unwrap()
        .expect("queued");
    let sent = stored(client, channel, body).await;
    assert_eq!(sent.blobs.len(), n);
    sent
}

/// Alice's signed removal of the first file of `sent`, as her client would post it.
async fn signed(w: &World, a: &Client, sent: &Sent) -> Vec<u8> {
    let (now, sent) = (host_now(&w.host).await, sent.clone());
    let mut request = [0u8; 16];
    getrandom::fill(&mut request).unwrap();
    with_core(&a.core_handle(), move |c| {
        let (seq, one) = (sent.seq, &sent.blobs[..1]);
        c.sign_file_removal(&request, &sent.group, seq, one, now + 29, now)
            .expect("signed")
    })
    .await
}

async fn remove_first(w: &World, a: &Client, sent: &Sent) {
    let body = signed(w, a, sent).await;
    let path = format!("/v1/groups/{}/moderation/file-removals", hex(&sent.group));
    let socket = Socket::open(&w.host, &w.alice).await;
    let (status, _) = socket.request("POST", path, body).await;
    assert_eq!(status, 200, "the removal is accepted");
}

async fn open(
    client: &Client,
    channel: ChannelId,
    seq: u64,
    index: u32,
) -> Result<Vec<u8>, String> {
    match client
        .attachments()
        .open(channel, seq, index, false)
        .await
        .unwrap()
    {
        Ok(opened) => Ok(opened.bytes.to_vec()),
        Err(ClientError::Sync(code)) => Err(code),
        Err(e) => panic!("{e}"),
    }
}

const REMOVED: [FileState; 2] = [FileState::Removed, FileState::Present];

fn nothing_of_it(s: &AppState, channel: ChannelId, body: &str) {
    let gone = &files(s, channel, body)[0];
    assert_eq!(
        (gone.size, gone.name.as_str(), gone.mime.as_str()),
        (0, "", "")
    );
}

/// `client` shows the message's first file as removed and its second as it was.
async fn first_is_removed(client: &Client, channel: ChannelId, sent: &Sent) {
    let s = wait_for(client, WAIT, "the placeholder", |s| {
        states(s, channel, BODY) == REMOVED
    })
    .await;
    nothing_of_it(&s, channel, BODY);
    assert_eq!(files(&s, channel, BODY)[1].name, STAYS);
    let refused = open(client, channel, sent.seq, 0).await;
    assert_eq!(refused, Err("E_FILE_REMOVED".into()));
    let other = open(client, channel, sent.seq, 1).await;
    assert_eq!(other, Ok(contents(STAYS)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_removed_file_disappears_at_once_for_a_connected_member() {
    let (w, a, b, sent) = world("fr-live").await;
    remove_first(&w, &a, &sent).await;
    first_is_removed(&a, w.channel, &sent).await;
    first_is_removed(&b, w.channel, &sent).await;
}

/// The files of the open thread's root.
fn root_files(s: &AppState, root: MessageId) -> Vec<FileState> {
    let root = s.threads.threads.get(&root).and_then(|t| t.root.as_ref());
    root.map_or_else(Vec::new, |r| {
        r.attachments.iter().map(|f| f.state).collect()
    })
}

/// Bob wrote the message, and has it in an open thread, too.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn the_author_sees_it_too() {
    let (w, a, b, sent) = world("fr-author").await;
    let root = message(&b.state().borrow(), w.channel, BODY)
        .unwrap()
        .msg_id
        .unwrap();
    b.threads().open(w.channel, root).await.unwrap().unwrap();
    let in_thread = |s: &AppState| root_files(s, root);
    let present = |s: &AppState| in_thread(s) == [FileState::Present; 2];
    wait_for(&b, WAIT, "the thread", present).await;
    remove_first(&w, &a, &sent).await;
    first_is_removed(&b, w.channel, &sent).await;
    wait_for(&b, WAIT, "the thread's placeholder", |s| {
        in_thread(s) == REMOVED
    })
    .await;
}

/// The stored objects that an open fetched go with the file, unless another message still shows it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn the_opened_copy_is_dropped() {
    let (w, a, b, sent) = world("fr-copy").await;
    for index in 0..2 {
        open(&a, w.channel, sent.seq, index).await.unwrap();
    }
    assert_eq!(a.kept_files(), 2);
    remove_first(&w, &a, &sent).await;
    first_is_removed(&a, w.channel, &sent).await;
    poll(WAIT, "the copy gone", async || {
        (a.kept_files() == 1).then_some(())
    })
    .await;

    // One stored object in two messages: it goes from the message that the removal names, and the other still shows it.
    let file = uploaded(&b, w.channel, &["both.bin"]).await;
    let first = send_these(&b, w.channel, "first", file.clone()).await;
    let second = send_these(&b, w.channel, "second", file).await;
    assert_eq!(first.blobs, second.blobs);
    stored(&a, w.channel, "second").await;
    open(&a, w.channel, second.seq, 0).await.unwrap();
    remove_first(&w, &a, &first).await;
    wait_for(&a, WAIT, "the other placeholder", |s| {
        states(s, w.channel, "first") == [FileState::Removed]
    })
    .await;
    let still = open(&a, w.channel, second.seq, 0).await;
    assert_eq!(still, Ok(contents("both.bin")));
    assert_eq!(a.kept_files(), 2, "another message shows it");
}

/// Every snapshot from the restart on: the removed file's name is in none.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_removed_file_disappears_at_the_next_connect_for_one_who_was_away() {
    let (w, a, b, sent) = world("fr-away").await;
    stop(b).await;
    remove_first(&w, &a, &sent).await;
    // Past the instance's resume window, so nothing it parked for Bob reaches his next connection.
    advance_clock(&w.host, 150).await;
    let (b, mut snapshots) = start_observed(&w.bob).await;
    first_is_removed(&b, w.channel, &sent).await;
    let mut seen = 0;
    while let Ok(s) = snapshots.try_recv() {
        let shown = files(&s, w.channel, BODY);
        seen += usize::from(!shown.is_empty());
        assert!(shown.iter().all(|f| f.name != GONE), "{shown:?}");
    }
    assert!(seen > 0);
}

/// Somebody new in the community, with the channel open.
async fn joined(w: &World, name: &str, tag: &str) -> Client {
    let invite = w.host.invites.last().unwrap().clone();
    let person = sign_up(&w.host, &invite, name, tag).await;
    let owner = (w.alice.device_id, w.alice.token.clone());
    let joins = (person.device_id, person.token.clone());
    let (public, community) = (w.host.public.clone(), w.community.0);
    tokio::task::spawn_blocking(move || {
        let session = |(device, token)| {
            let device = dilla_core::ids::DeviceId::from_bytes(device);
            dilla_testkit::HttpDs::with_session(&public, device, token).unwrap()
        };
        let code = session(owner).create_invite(&community, 8, 3600).unwrap();
        session(joins).join_community(&community, &code).unwrap();
    })
    .await
    .unwrap();
    clear_session(&person);
    let c = start(&person).await;
    general(&c, w.community.0).await;
    c.open_channel(w.channel).await.unwrap().expect("joined");
    c
}

/// Cleo joins after the removal, and a member shares the channel's history with her.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_new_member_with_shared_history_sees_the_placeholder() {
    let (w, a, _b, sent) = world("fr-joins").await;
    remove_first(&w, &a, &sent).await;
    first_is_removed(&a, w.channel, &sent).await;
    let c = joined(&w, "cleo", "fr-joins").await;
    first_is_removed(&c, w.channel, &sent).await;
}

/// The host has the feed and its frame; Bob's app is told that it does not. It asks for nothing and holds nothing back.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_host_without_the_feature_is_never_asked() {
    let (w, a, b, sent) = world("fr-older").await;
    stop(b).await;
    older_host::set(w.bob.device_id, true);
    let b = start(&w.bob).await;
    let present = |s: &AppState| states(s, w.channel, BODY) == [FileState::Present; 2];
    wait_for(&b, WAIT, "the files", present).await;
    assert_eq!(open(&b, w.channel, sent.seq, 0).await, Ok(contents(GONE)));
    let body = signed(&w, &a, &sent).await;
    let alice = w.alice.token.clone();
    // From here on, only Bob's app could ask.
    stop(a).await;
    let before = faults::file_reads(sent.group);
    let path = format!("/v1/groups/{}/moderation/file-removals", hex(&sent.group));
    let socket = Socket::connect(&w.host.public, &alice).await;
    assert_eq!(socket.request("POST", path, body).await.0, 200);
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(faults::file_reads(sent.group), before);
    assert!(present(&b.state().borrow()));

    // The host is updated: the next connection reads the feed.
    stop(b).await;
    older_host::set(w.bob.device_id, false);
    let b = start(&w.bob).await;
    first_is_removed(&b, w.channel, &sent).await;

    // It is set back, and what the app read keeps its effect.
    stop(b).await;
    older_host::set(w.bob.device_id, true);
    let b = start(&w.bob).await;
    first_is_removed(&b, w.channel, &sent).await;
}

/// While the feed cannot be read, Bob reads and writes messages, and each file is one that could not be checked. The
/// app tries again by itself.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_feed_that_cannot_be_read_withholds_only_the_files() {
    let (w, a, b, sent) = world("fr-fault").await;
    open(&b, w.channel, sent.seq, 1).await.unwrap();
    stop(b).await;
    // A refusal for good closes a channel for messages; here it is asked again.
    faults::fail_next_reads_of(Feed::Files, sent.group, 1, 403, "E_FORBIDDEN");
    let b = start(&w.bob).await;
    let s = wait_for(&b, WAIT, "withheld files", |s| {
        states(s, w.channel, BODY) == [FileState::Unchecked; 2]
    })
    .await;
    nothing_of_it(&s, w.channel, BODY);
    let root = message(&s, w.channel, BODY).unwrap().msg_id.unwrap();
    b.threads().open(w.channel, root).await.unwrap().unwrap();
    wait_for(&b, WAIT, "the thread's withheld files", |s| {
        root_files(s, root) == [FileState::Unchecked; 2]
    })
    .await;
    for index in 0..2 {
        let refused = open(&b, w.channel, sent.seq, index).await;
        assert_eq!(refused, Err(E_FILES_UNCHECKED.into()));
    }
    b.send_text(w.channel, "still here".into())
        .await
        .unwrap()
        .expect("queued");
    stored(&b, w.channel, "still here").await;
    wait_for(&b, Duration::from_secs(20), "the retry", |s| {
        states(s, w.channel, BODY) == [FileState::Present; 2]
            && root_files(s, root) == [FileState::Present; 2]
    })
    .await;
    assert_eq!(open(&b, w.channel, sent.seq, 0).await, Ok(contents(GONE)));
    remove_first(&w, &a, &sent).await;
    first_is_removed(&b, w.channel, &sent).await;
}

/// No request gets Alice's device list, and Bob's app holds an older one that would vouch for her. First the files wait,
/// and nothing says that they could not be checked. Then the entry hides only its file, unchecked, and neither a good
/// read of the feed nor the older list settles more, nor an answer that brings no list. The list answered on the next
/// connection does.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn an_older_list_does_not_vouch_for_a_removal() {
    let (w, a, b, sent) = world("fr-list").await;
    // Bob's app took her list: she wrote to him.
    a.send_text(w.channel, "hello".into())
        .await
        .unwrap()
        .expect("queued");
    stored(&b, w.channel, "hello").await;
    open(&b, w.channel, sent.seq, 0).await.unwrap();
    let list =
        trust_faults::fail_device_list_reads_with(w.bob.device_id, w.alice.user_id, 0, "E_NETWORK");
    remove_first(&w, &a, &sent).await;
    let s = wait_for(&b, WAIT, "files that wait", |s| {
        states(s, w.channel, BODY) == [FileState::Waiting; 2]
    })
    .await;
    assert!(message(&s, w.channel, "hello").is_some());
    let group = sent.group;
    let waiting = b.attachments().open(w.channel, sent.seq, 1, false);
    let hidden = [FileState::RemovalUnchecked, FileState::Present];
    // Aged until it ends: a trust pass that read the list just before the fault may end the first wait, and then the feed
    // waits anew.
    let deadline = std::time::Instant::now() + WAIT;
    while states(&b.state().borrow(), w.channel, BODY) != hidden {
        assert!(std::time::Instant::now() < deadline, "no unchecked removal");
        read_faults::age_list_waits(&b, Duration::from_secs(11 * 60)).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // The open that waited goes on.
    assert_eq!(
        waiting.await.unwrap().ok().unwrap().bytes.to_vec(),
        contents(STAYS)
    );
    assert_eq!(
        open(&b, w.channel, sent.seq, 0).await,
        Err("E_FILE_REMOVED".into())
    );
    // The app can check the entry with what it holds, and has not.
    with_core(&b.core_handle(), move |c| {
        let owed = c.unverified_file_removals(&group, 0, 9).unwrap();
        assert_eq!(owed.len(), 1);
        assert!(c.file_removal_verifies(&group, &owed[0]).unwrap());
    })
    .await;
    let other = send(&b, w.channel, "another", &["other.bin"]).await;
    remove_first(&w, &a, &other).await;
    // Its read is good, too: she has waited long enough in this group.
    wait_for(&b, WAIT, "the second removal", |s| {
        states(s, w.channel, "another") == [FileState::RemovalUnchecked]
    })
    .await;
    assert_eq!(states(&b.state().borrow(), w.channel, BODY), hidden);
    assert_eq!(b.kept_files(), 2, "an unchecked entry wipes nothing");

    // An answer without a list ends the wait, and the first look goes by the older list (protocol/10). The entries that met
    // no answer stay as they are: each of these reads ends with a look at them, before the next one starts.
    drop(list);
    let (bob, alice) = (w.bob.device_id, w.alice.user_id);
    let list = trust_faults::fail_device_list_reads_with(bob, alice, 404, "E_NOT_FOUND");
    for body in ["third", "fourth"] {
        let sent = send(&b, w.channel, body, &["other.bin"]).await;
        remove_first(&w, &a, &sent).await;
        wait_for(&b, WAIT, "a removal by the older list", |s| {
            states(s, w.channel, body) == [FileState::Removed]
        })
        .await;
    }
    assert_eq!(states(&b.state().borrow(), w.channel, BODY), hidden);

    list.lift();
    stop(b).await;
    let b = start(&w.bob).await;
    first_is_removed(&b, w.channel, &sent).await;
    wait_for(&b, WAIT, "both checked", |s| {
        states(s, w.channel, "another") == [FileState::Removed]
    })
    .await;
}

/// A second look waits, as for a list that nobody answers: the feed of removed files is read, and the files open.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn files_open_while_a_second_look_waits() {
    let (w, a, b, sent) = world("fr-look").await;
    stop(b).await;
    let mut look = read_faults::hold_second_look(w.bob.device_id);
    let b = start(&w.bob).await;
    let engaged = tokio::time::timeout(WAIT, look.engaged());
    engaged.await.expect("a second look");
    wait_for(&b, Duration::from_secs(20), "files that open", |s| {
        states(s, w.channel, BODY) == [FileState::Present; 2]
    })
    .await;
    assert_eq!(open(&b, w.channel, sent.seq, 0).await, Ok(contents(GONE)));
    // Its feed goes on, too.
    remove_first(&w, &a, &sent).await;
    first_is_removed(&b, w.channel, &sent).await;
    drop(look);
    stop(b).await;
    stop(a).await;
}

/// An instance that answers a fetch when the test says so.
#[derive(Default)]
struct Slow {
    asked: tokio::sync::Notify,
    answers: tokio::sync::Notify,
}

#[async_trait::async_trait]
impl BlobRoutes for Slow {
    async fn put(&self, _: ChannelId, _: [u8; 32], _: Vec<u8>) -> Result<(), ApiError> {
        unreachable!()
    }
    async fn get(&self, _: ChannelId, _: [u8; 32], _: u64) -> Result<Option<Vec<u8>>, ApiError> {
        self.asked.notify_one();
        self.answers.notified().await;
        Ok(Some(vec![1]))
    }
    async fn delete(&self, _: ChannelId, _: [u8; 32]) -> Result<(), ApiError> {
        unreachable!()
    }
    async fn confirm(&self, _: ChannelId, _: [u8; 32]) -> Result<(), ApiError> {
        unreachable!()
    }
}

/// The removal arrives between the check and the fetched bytes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_file_removed_while_it_is_fetched_is_not_handed_on() {
    let (w, a, _b, sent) = world("fr-race").await;
    let slow = std::sync::Arc::new(Slow::default());
    let fetch = |index| a.fetch_guarded(slow.clone(), (w.channel, sent.seq, index), sent.blobs[0]);
    slow.answers.notify_one();
    assert_eq!(fetch(0).await, Ok(true));
    slow.asked.notified().await;
    let removed = async {
        slow.asked.notified().await;
        remove_first(&w, &a, &sent).await;
        first_is_removed(&a, w.channel, &sent).await;
        slow.answers.notify_one();
    };
    let (fetched, ()) = tokio::join!(fetch(0), removed);
    assert_eq!(fetched, Err("E_FILE_REMOVED".into()));
}

// ---- a moderator's own removals (features::moderation::files) ----

const REASON: &str = "not here";

/// Whether the instance hands `blob` out in the channel, asked as Alice.
async fn on_host(w: &World, blob: [u8; 32]) -> bool {
    let path = format!("/v1/channels/{}/blobs/{}", hex(&w.channel.0), hex(&blob));
    let answer = reqwest::Client::new()
        .get(format!("{}{path}", w.host.public))
        .bearer_auth(w.alice.token.as_str())
        .send()
        .await
        .unwrap();
    match answer.status().as_u16() {
        200 => true,
        404 => false,
        other => panic!("a file answered {other}"),
    }
}

async fn off_host(w: &World, blobs: &[[u8; 32]]) {
    poll(WAIT, "the files off the host", async || {
        for blob in blobs {
            if on_host(w, *blob).await {
                return None;
            }
        }
        Some(())
    })
    .await;
}

/// The removed messages of which a file stays, as `client` tells: the place, and whether another message shows it or somebody
/// else uploaded it.
fn kept(client: &Client) -> Vec<(u64, bool, bool)> {
    let s = client.state().borrow().clone();
    let told = s.messages.files_kept.iter();
    told.map(|k| (k.seq, k.shown_elsewhere, k.anothers))
        .collect()
}

/// How many files the queue of `client` still has.
async fn queued(w: &World, client: &Client) -> usize {
    let now = host_now(&w.host).await;
    with_core(&client.core_handle(), move |c| {
        let due = c.files_to_remove(now).expect("the queue");
        due.iter().map(|row| row.files.len()).sum()
    })
    .await
}

/// `client` may moderate in the channel, and knows it.
async fn moderates(client: &Client, w: &World) {
    poll(WAIT, "the rights", async || {
        let _ = client.roles().load_access(w.community).await;
        let bits = viewer_channel_bits(&client.state().borrow(), w.channel)?;
        (bits & u64::from(perm::MANAGE_MESSAGES) != 0).then_some(())
    })
    .await;
}

/// Alice removes the whole message `body`.
async fn remove_message(w: &World, a: &Client, body: &str) {
    moderates(a, w).await;
    let (msg, seq) = {
        let s = a.state().borrow().clone();
        let item = message(&s, w.channel, body).expect("the message");
        (item.msg_id.unwrap(), item.seq.unwrap())
    };
    let outcome = a
        .moderation()
        .remove_message(w.channel, msg, seq, REASON)
        .await;
    assert_eq!(outcome.expect("an answer").removal, Removal::Accepted);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_moderator_removes_one_file_of_two() {
    let (w, a, b, sent) = world("fr-one").await;
    moderates(&a, &w).await;
    let offered = |client: &Client| {
        let s = client.state().borrow().clone();
        may_remove_file(&s, w.channel, message(&s, w.channel, BODY).unwrap())
    };
    assert!(offered(&a));
    assert!(!offered(&b), "the author deletes the message");
    let mo = a.moderation();
    let outcome = mo
        .remove_file(w.channel, sent.msg, (sent.seq, 0), REASON, true)
        .await;
    let outcome = outcome.unwrap();
    assert_eq!(outcome.removal, Removal::Accepted);
    assert_eq!(outcome.evidence, Evidence::NoBot, "no Bot is installed");
    first_is_removed(&a, w.channel, &sent).await;
    first_is_removed(&b, w.channel, &sent).await;
    assert!(!on_host(&w, sent.blobs[0]).await);
    assert!(on_host(&w, sent.blobs[1]).await);

    // It is gone, and nothing is asked for it again.
    let before = files_faults::asked(sent.group).len();
    let again = mo
        .remove_file(w.channel, sent.msg, (sent.seq, 0), REASON, true)
        .await;
    let gone = Removal::Rejected(Refusal::Gone);
    assert_eq!(again.unwrap().removal, gone);
    let none = mo
        .remove_file(w.channel, sent.msg, (sent.seq, 2), REASON, true)
        .await;
    assert_eq!(none.unwrap().removal, gone, "no such file");
    assert!(
        mo.remove_file(w.channel, sent.msg, (sent.seq, 1), " ", true)
            .await
            .is_err()
    );
    assert_eq!(files_faults::asked(sent.group).len(), before);
}

/// The place of a file is that of one message: under another's id, of this channel or of another, nothing of it goes, also
/// when a removal of the same file waits.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_file_goes_only_with_its_own_message() {
    let (w, a, b, sent) = world("fr-whose").await;
    moderates(&a, &w).await;
    let other = send(&b, w.channel, "another", &[STAYS]).await;
    stored(&a, w.channel, "another").await;
    let mo = a.moderation();
    let gone = Removal::Rejected(Refusal::Gone);
    let remove = async |msg| {
        let outcome = mo.remove_file(w.channel, msg, (sent.seq, 0), REASON, true);
        outcome.await.unwrap().removal
    };
    for whose in [other.msg, MessageId([0x5a; 16])] {
        assert_eq!(remove(whose).await, gone);
    }
    assert_eq!(files_faults::asked(sent.group), Vec::<bool>::new());
    // One of it waits: the wrong id does not send it either.
    files_faults::refuse_next(sent.group, 1, (0, "E_OUTCOME_UNKNOWN"));
    assert_eq!(remove(sent.msg).await, Removal::Unknown);
    let before = files_faults::asked(sent.group).len();
    assert_eq!(remove(other.msg).await, gone);
    assert_eq!(files_faults::asked(sent.group).len(), before);
    assert_eq!(remove(sent.msg).await, Removal::Accepted);
    first_is_removed(&a, w.channel, &sent).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn each_refusal_of_a_file_has_its_outcome() {
    let (w, a, b, sent) = world("fr-refused").await;
    moderates(&a, &w).await;
    let (group, mo) = (sent.group, a.moderation());
    let remove = async |mo: &Moderation, index| {
        let outcome = mo
            .remove_file(w.channel, sent.msg, (sent.seq, index), REASON, true)
            .await;
        outcome.map(|o| (o.removal, o.proof_request_id))
    };
    // Bob has not the right, and Alice's clock was ahead when she signed in: both are refused before anything is sent.
    poll(WAIT, "Bob's rights", async || {
        let _ = b.roles().load_access(w.community).await;
        viewer_channel_bits(&b.state().borrow(), w.channel)
    })
    .await;
    let refused = |why| (Removal::Rejected(why), [0; 16]);
    let answer = remove(&b.moderation(), 0).await.unwrap();
    assert_eq!(answer, refused(Refusal::NotAllowed));
    mo.pin_server_ahead_s(-1_000_000_000);
    assert_eq!(remove(&mo, 0).await.unwrap(), refused(Refusal::Clock));
    assert_eq!(files_faults::asked(group), Vec::<bool>::new());
    let ahead = i64::try_from(host_now(&w.host).await).unwrap() - wall_clock();
    mo.pin_server_ahead_s(ahead);

    for (answer, why) in [
        ((403, "E_FORBIDDEN"), Refusal::NotAllowed),
        ((404, "E_NOT_FOUND"), Refusal::Gone),
        ((403, "E_NOT_UPLOADER"), Refusal::NotTheAuthors),
        ((400, "E_REMOVAL_PROOF_EXPIRED"), Refusal::Other),
    ] {
        files_faults::refuse_next(group, 1, answer);
        let (removal, _) = remove(&mo, 0).await.unwrap();
        assert_eq!(removal, Removal::Rejected(why), "{answer:?}");
    }
    files_faults::refuse_next(group, 1, (0, "E_NETWORK"));
    assert_eq!(remove(&mo, 0).await.unwrap_err().code, "E_NETWORK");
    assert_eq!(
        states(&b.state().borrow(), w.channel, BODY),
        [FileState::Present; 2]
    );

    // The request never came through, and the proof ended meanwhile: it did not land, and says so from then on.
    files_faults::refuse_next(group, 1, (0, "E_OUTCOME_UNKNOWN"));
    let (removal, proof) = remove(&mo, 0).await.unwrap();
    assert_eq!(removal, Removal::Unknown);
    advance_clock(&w.host, 60).await;
    mo.pin_server_ahead_s(ahead + 60);
    for _ in 0..2 {
        let settled = mo.resolve_removal(proof).await.unwrap();
        assert_eq!(settled.removal, Removal::Rejected(Refusal::Other));
    }

    // It came through, and the answer was lost. The receipt settles it, and nothing is sent twice.
    let asked = || files_faults::asked(group).split_off(8);
    assert_eq!(asked().len(), 0, "{:?}", files_faults::asked(group));
    files_faults::lose_next(group, 1);
    let (removal, proof) = remove(&mo, 0).await.unwrap();
    assert_eq!(removal, Removal::Unknown);
    let settled = mo.resolve_removal(proof).await.unwrap();
    assert_eq!(settled.removal, Removal::Accepted);
    assert_eq!(asked(), [false, true]);
    first_is_removed(&b, w.channel, &sent).await;

    // It did not come through, and the proof still counts: asking again for the same file sends the same one.
    files_faults::refuse_next(group, 1, (0, "E_OUTCOME_UNKNOWN"));
    let (_, proof) = remove(&mo, 1).await.unwrap();
    assert_eq!(remove(&mo, 1).await.unwrap(), (Removal::Accepted, proof));
    assert_eq!(asked(), [false, true, false, true, false]);
    off_host(&w, &sent.blobs).await;
}

/// The author's app is off, so nobody but the moderator can take the files off the host.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn removing_a_message_removes_its_files_from_the_host() {
    let (w, a, b, sent) = world("fr-whole").await;
    stop(b).await;
    assert!(on_host(&w, sent.blobs[0]).await && on_host(&w, sent.blobs[1]).await);
    remove_message(&w, &a, BODY).await;
    off_host(&w, &sent.blobs).await;
    // The second one finds nothing left: no file was somebody else's. Only its answer takes the row off the queue, so
    // the files leave the host before the queue empties.
    poll(WAIT, "the second request and the empty queue", async || {
        let both = files_faults::asked(sent.group) == [false; 2];
        (both && queued(&w, &a).await == 0).then_some(())
    })
    .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(files_faults::asked(sent.group).len(), 2);
    assert_eq!(kept(&a), []);
}

/// The device's clock was wrong: the refusal says so, and the files are asked for once more by the right one. Not a third time.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn an_expired_proof_of_the_queue_is_signed_once_more() {
    let (w, a, b, sent) = world("fr-clock").await;
    let other = send(&b, w.channel, "another", &["other.bin"]).await;
    stored(&a, w.channel, "another").await;
    stop(b).await;
    let expired = (400, "E_REMOVAL_PROOF_EXPIRED");
    files_faults::refuse_next(sent.group, 1, expired);
    remove_message(&w, &a, BODY).await;
    off_host(&w, &sent.blobs).await;
    poll(WAIT, "all three requests", async || {
        (files_faults::asked(sent.group) == [false; 3]).then_some(())
    })
    .await;
    files_faults::refuse_next(sent.group, 2, expired);
    remove_message(&w, &a, "another").await;
    poll(WAIT, "both tries", async || {
        (files_faults::asked(sent.group).len() == 5).then_some(())
    })
    .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(files_faults::asked(sent.group).len(), 5);
    assert!(on_host(&w, other.blobs[0]).await);
}

/// The app is closed after the message was removed and before its files are: the next start does it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn the_files_go_after_a_restart() {
    let (w, a, b, sent) = world("fr-restart").await;
    stop(b).await;
    files_faults::refuse_next(sent.group, 1, (0, "E_NETWORK"));
    remove_message(&w, &a, BODY).await;
    poll(WAIT, "the first try", async || {
        (files_faults::asked(sent.group).len() == 1).then_some(())
    })
    .await;
    assert_eq!(queued(&w, &a).await, 2);
    stop(a).await;
    assert!(on_host(&w, sent.blobs[0]).await);
    let a = start(&w.alice).await;
    off_host(&w, &sent.blobs).await;
    poll(WAIT, "the empty queue", async || {
        (queued(&w, &a).await == 0).then_some(())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_404_ends_the_queue_row() {
    let (w, a, b, sent) = world("fr-404").await;
    stop(b).await;
    // Alice took both off the host before: the instance says 404 by itself.
    let mo = a.moderation();
    moderates(&a, &w).await;
    for index in 0..2 {
        let outcome = mo
            .remove_file(w.channel, sent.msg, (sent.seq, index), REASON, true)
            .await;
        assert_eq!(outcome.unwrap().removal, Removal::Accepted);
    }
    remove_message(&w, &a, BODY).await;
    poll(WAIT, "the empty queue", async || {
        (files_faults::asked(sent.group).len() == 3 && queued(&w, &a).await == 0).then_some(())
    })
    .await;
}

/// 403 is about the right or the author, so about both files: nothing more is asked until the next ready, also when another message is removed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_refusal_is_tried_at_the_next_ready() {
    let (w, a, b, sent) = world("fr-later").await;
    let other = send(&b, w.channel, "another", &["other.bin"]).await;
    stored(&a, w.channel, "another").await;
    stop(b).await;
    let asked = || files_faults::asked(sent.group).len();
    files_faults::refuse_next(sent.group, 1, (403, "E_FORBIDDEN"));
    remove_message(&w, &a, BODY).await;
    poll(WAIT, "the refusal", async || (asked() == 1).then_some(())).await;
    remove_message(&w, &a, "another").await;
    off_host(&w, &other.blobs).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!((asked(), queued(&w, &a).await), (2, 2));
    assert!(on_host(&w, sent.blobs[0]).await);
    stop(a).await;
    let a = start(&w.alice).await;
    off_host(&w, &sent.blobs).await;
    stop(a).await;
}

/// A role with the right to remove messages, for Bob.
async fn bob_is_moderator(w: &World, a: &Client) {
    let rights = perm::VIEW_CHANNEL | perm::SEND_MESSAGES | perm::MANAGE_MESSAGES;
    let roles = a.roles();
    let role = roles.create_role(w.community, "mods", 0, false, false, rights);
    let role = role.await.expect("the role");
    let bob = UserId(w.bob.user_id);
    let granted = roles.grant_role(w.community, bob, role).await;
    granted.expect("the grant");
}

/// The channel is closed to Bob before the files are gone. The instance answers 404 for it, as for files that are gone, so it
/// is not asked. Once Bob is back in the channel, they go.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_channel_out_of_sight_says_nothing_of_its_files() {
    let (w, a, b, _) = world("fr-hidden").await;
    let c = joined(&w, "cleo", "fr-hidden").await;
    bob_is_moderator(&w, &a).await;
    let sent = send(&c, w.channel, "cleo's", &["one.bin"]).await;
    stored(&b, w.channel, "cleo's").await;
    stop(c).await;
    // The channel closes while the first run waits for its answer, which is then no word on the files either.
    let late = Duration::from_secs(8);
    files_faults::refuse_late(sent.group, late, (404, "E_NOT_FOUND"));
    remove_message(&w, &b, "cleo's").await;
    let asked = || files_faults::asked(sent.group).len();
    poll(WAIT, "the first try", async || (asked() == 1).then_some(())).await;
    let first_try = Instant::now();

    // Bob's device does not learn that it is out of the group: only the list tells that the channel is closed.
    let holds = (
        read_faults::hold_catch_up(w.bob.device_id),
        read_faults::hold_resync(w.bob.device_id),
    );
    // Nobody's app takes Bob's device out either.
    stop(a).await;
    let socket = Socket::open(&w.host, &w.alice).await;
    let path = format!(
        "/v1/channels/{}/overwrites/1/{}",
        hex(&w.channel.0),
        hex(&w.bob.user_id)
    );
    let closed = cbor(|e| {
        e.array(2);
        e.uint(0);
        e.uint(u64::from(perm::VIEW_CHANNEL));
    });
    assert_eq!(socket.request("PUT", path.clone(), closed).await.0, 204);
    wait_for(&b, WAIT, "the list", |s| s.channel(w.channel).is_none()).await;
    assert!(first_try.elapsed() < late, "too slow to show anything");
    let group = sent.group;
    let state = with_core(&b.core_handle(), move |c| {
        let row = GroupRow::decode_one(&c.group_row(&group)?).unwrap();
        Ok::<_, dilla_core::client::ClientError>(row.expect("the group").state)
    })
    .await;
    assert_eq!(state.unwrap(), 2, "active as far as this device knows");
    files_faults::refuse_next(group, 9, (404, "E_NOT_FOUND"));
    run_once(&b).await;
    assert_eq!((asked(), queued(&w, &b).await), (1, 1));
    files_faults::refuse_next(group, 0, (404, "E_NOT_FOUND"));
    stop(b).await;
    drop(holds);

    assert_eq!(socket.request("DELETE", path, Vec::new()).await.0, 204);
    let b = start(&w.bob).await;
    off_host(&w, &sent.blobs).await;
    stop(b).await;
}

/// `client` sends `body` with files that need not be its own.
async fn send_anothers(
    client: &Client,
    channel: ChannelId,
    body: &str,
    files: Vec<Descriptor>,
) -> Sent {
    let attachments = client.attachments();
    let sent = attachments.send_unasked(channel, body, &files).await;
    sent.expect("queued");
    stored(client, channel, body).await
}

/// An app that is not ours can name anybody's file in its message, since everybody in the channel reads the file's id. Bob's
/// device does not hold Alice's message, as a moderator's that joined later: the instance takes Cleo's file, and Alice's
/// stays. Where Cleo's message named only hers, the instance refuses, and nothing is left to ask for.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn anothers_file_in_a_removed_message_stays() {
    let (w, a, b, _) = world("fr-anothers").await;
    let c = joined(&w, "cleo", "fr-anothers").await;
    bob_is_moderator(&w, &a).await;
    let hers = uploaded(&a, w.channel, &["hers.bin", "hers-too.bin"]).await;
    let mut both = uploaded(&c, w.channel, &["mine.bin"]).await;
    both.push(hers[0].clone());
    let below = send_anothers(&c, w.channel, "below", both).await;
    let only = send_anothers(&c, w.channel, "only hers", vec![hers[1].clone()]).await;
    stored(&b, w.channel, "only hers").await;
    stop(c).await;
    let asked = || files_faults::asked(below.group).len();

    remove_message(&w, &b, "below").await;
    off_host(&w, &below.blobs[..1]).await;
    remove_message(&w, &b, "only hers").await;
    poll(WAIT, "the empty queue", async || {
        (asked() == 3 && queued(&w, &b).await == 0).then_some(())
    })
    .await;
    // Told of both, though the instance took Cleo's file and said no word of Alice's.
    let anothers = |sent: &Sent| (sent.seq, false, true);
    poll(WAIT, "what stays", async || {
        (kept(&b) == [anothers(&below), anothers(&only)]).then_some(())
    })
    .await;
    b.moderation().told_of_files(w.channel, below.seq);
    poll(WAIT, "one is told", async || {
        (kept(&b) == [anothers(&only)]).then_some(())
    })
    .await;
    run_once(&b).await;
    assert_eq!(asked(), 3);
    assert_eq!(kept(&b).len(), 1, "told once");
    for file in [below.blobs[1], only.blobs[0]] {
        assert!(on_host(&w, file).await);
    }
}

/// The same for one file, on Bob's word. Bob's device holds Alice's message with the first file, which holds nothing back:
/// the instance is asked, and refuses. Cleo's own file that a second message of theirs shows is not asked for.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn anothers_file_is_not_removed_by_itself() {
    let (w, a, b, _) = world("fr-one-other").await;
    let c = joined(&w, "cleo", "fr-one-other").await;
    bob_is_moderator(&w, &a).await;
    moderates(&b, &w).await;
    let hers = uploaded(&a, w.channel, &["hers.bin", "hers-too.bin"]).await;
    send_these(&a, w.channel, "above", vec![hers[0].clone()]).await;
    stored(&b, w.channel, "above").await;
    let mine = uploaded(&c, w.channel, &["mine.bin", "mine-twice.bin"]).await;
    send_these(&c, w.channel, "again", vec![mine[1].clone()]).await;
    stored(&b, w.channel, "again").await;
    let named = [hers, mine].concat();
    let below = send_anothers(&c, w.channel, "below", named).await;
    stored(&b, w.channel, "below").await;
    let mo = b.moderation();
    let remove = async |index| {
        let outcome = mo
            .remove_file(w.channel, below.msg, (below.seq, index), REASON, true)
            .await;
        (
            outcome.unwrap().removal,
            files_faults::asked(below.group).len(),
        )
    };
    let refused = Removal::Rejected;
    assert_eq!(remove(3).await, (refused(Refusal::ShownElsewhere), 0));
    assert_eq!(remove(0).await, (refused(Refusal::NotTheAuthors), 1));
    assert_eq!(remove(1).await, (refused(Refusal::NotTheAuthors), 2));
    assert_eq!(remove(2).await, (Removal::Accepted, 3));
    off_host(&w, &below.blobs[2..3]).await;
    for file in [0, 1, 3].map(|n| &below.blobs[n]) {
        assert!(on_host(&w, *file).await);
    }
}

/// One person sent the file twice. It stays while one of the messages shows it, and goes with the second.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_file_in_two_messages_goes_with_the_second() {
    let (w, a, b, _) = world("fr-twice").await;
    let files = uploaded(&b, w.channel, &["twice.bin"]).await;
    let one = send_these(&b, w.channel, "one", files.clone()).await;
    send_these(&b, w.channel, "two", files).await;
    stored(&a, w.channel, "two").await;
    stop(b).await;
    remove_message(&w, &a, "one").await;
    run_once(&a).await;
    assert_eq!(files_faults::asked(one.group), Vec::<bool>::new());
    assert!(on_host(&w, one.blobs[0]).await);
    poll(WAIT, "what stays", async || {
        (kept(&a) == [(one.seq, true, false)]).then_some(())
    })
    .await;
    remove_message(&w, &a, "two").await;
    off_host(&w, &one.blobs).await;
    // It is gone now, so nobody is told any more that it stays.
    poll(WAIT, "nothing stays", async || {
        kept(&a).is_empty().then_some(())
    })
    .await;
}

/// The second message is removed while the files of another are still asked for: that run does not know its files yet, and
/// takes no word of them along.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_file_that_stays_is_told_past_another_messages_run() {
    let (w, a, b, sent) = world("fr-meanwhile").await;
    let files = uploaded(&b, w.channel, &["twice.bin"]).await;
    let one = send_these(&b, w.channel, "one", files.clone()).await;
    send_these(&b, w.channel, "two", files).await;
    stored(&a, w.channel, "two").await;
    stop(b).await;
    let late = Duration::from_secs(5);
    files_faults::refuse_late(sent.group, late, (404, "E_NOT_FOUND"));
    remove_message(&w, &a, BODY).await;
    let asked = || files_faults::asked(sent.group).len();
    poll(WAIT, "the first request", async || {
        (asked() == 1).then_some(())
    })
    .await;
    let since = Instant::now();
    remove_message(&w, &a, "one").await;
    assert!(since.elapsed() < late, "too slow to show anything");
    poll(WAIT, "what stays", async || {
        (kept(&a) == [(one.seq, true, false)]).then_some(())
    })
    .await;
    stop(a).await;
}

/// A host that cannot do it is asked for nothing. The files go once the author's app is on, as before.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn an_older_host_leaves_the_files_to_the_author() {
    let (w, a, b, sent) = world("fr-old-mod").await;
    stop(a).await;
    older_host::set(w.alice.device_id, true);
    let a = start(&w.alice).await;
    wait_for(&a, WAIT, "the message", |s| {
        message(s, w.channel, BODY).is_some()
    })
    .await;
    moderates(&a, &w).await;
    {
        let s = a.state().borrow().clone();
        assert!(!may_remove_file(
            &s,
            w.channel,
            message(&s, w.channel, BODY).unwrap()
        ));
    }
    let mo = a.moderation();
    let refused = mo
        .remove_file(w.channel, sent.msg, (sent.seq, 0), REASON, true)
        .await;
    assert_eq!(refused.unwrap_err().code, "E_NOT_READY");
    stop(b).await;
    remove_message(&w, &a, BODY).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(files_faults::asked(sent.group), Vec::<bool>::new());
    assert!(on_host(&w, sent.blobs[0]).await);
    let _b = start(&w.bob).await;
    off_host(&w, &sent.blobs).await;
}
