//! Part C wave 4, Task 25: the sharer answers a newcomer's history request when every check passes, against a real
//! dillad (dilla-testhost). Task 26: the newcomer verifies, downloads and imports what was shared (its counts are read
//! from its own diagnostics slice, its rows from its timeline).
//!
//! The sharer is a Rust [`Client`]; a newcomer is another client or the testkit's native peer (`dilla-testkit
//! web-driver`, for what an app never does: publishing a device list without its own device, rotating its identity key).
//! Every verdict is read from the sharer's diagnostics slice (outcome codes and counts only) and from what the newcomer's
//! core holds (the type-7 offer it received).
//!
//! Needs `target/dilla-testhost`, the WASI core and `dilla-testkit` (`DILLA_TESTKIT`, else `target/{release,debug}`);
//! the tests are `#[ignore]`d like the other real-server suites
//! (`cargo test -p dilla-client --test history -- --include-ignored`).

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use dilla_client::Client;
use dilla_client::gateway::frames::Value as Cbor;
use dilla_client::state::messages::SharedImport;
use dilla_client::state::{
    AppState, ChannelGroupState, ChannelId, CommunityId, TimelineItemState, UserId,
};
use dilla_client::sync::GroupRow;
use dilla_client::testing::host::{
    Host, Person, advance_clock, clear_session, community_with, hex, repo_root, second_device,
    sign_up, start, start_host, wait_for,
};
use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(60);

async fn host(tag: &str) -> Host {
    let tag = tag.to_owned();
    tokio::task::spawn_blocking(move || start_host(&tag, "127.0.0.1:0", None))
        .await
        .unwrap()
}

async fn person(host: &Host, name: &str, tag: &str) -> Person {
    let invite = host.invites.last().unwrap().clone();
    sign_up(host, &invite, name, name, tag).await
}

/// A community of `owner` with #general (and `more` channels) that `members` joined at once.
async fn made(
    host: &Host,
    owner: &Person,
    members: &[&Person],
    more: &'static [(u64, &'static str, Option<&'static str>)],
) -> CommunityId {
    CommunityId(community_with(host, owner, "history", members, more))
}

/// Joins `person` to `community` by a fresh invite of `owner`'s, after the channels' groups exist (a request is raised
/// only for a membership newer than the group).
async fn join_later(host: &Host, owner: &Person, person: &Person, community: CommunityId) {
    let public = host.public.clone();
    let (owner_dev, owner_token) = (owner.device_id, owner.token.clone());
    let (dev, token) = (person.device_id, person.token.clone());
    tokio::task::spawn_blocking(move || {
        use dilla_core::ids::DeviceId;
        let mut ds = dilla_testkit::HttpDs::with_session(
            &public,
            DeviceId::from_bytes(owner_dev),
            owner_token,
        )
        .unwrap();
        let code = ds.create_invite(&community.0, 8, 3600).unwrap();
        let mut ds =
            dilla_testkit::HttpDs::with_session(&public, DeviceId::from_bytes(dev), token).unwrap();
        ds.join_community(&community.0, &code).unwrap();
    })
    .await
    .unwrap();
}

/// A fresh invite code of `owner`'s for `community`.
async fn invite(host: &Host, owner: &Person, community: CommunityId) -> String {
    let public = host.public.clone();
    let (dev, token) = (owner.device_id, owner.token.clone());
    tokio::task::spawn_blocking(move || {
        use dilla_core::ids::DeviceId;
        let mut ds =
            dilla_testkit::HttpDs::with_session(&public, DeviceId::from_bytes(dev), token).unwrap();
        ds.create_invite(&community.0, 8, 3600).unwrap()
    })
    .await
    .unwrap()
}

async fn channel_named(client: &Client, c: CommunityId, name: &str) -> ChannelId {
    let s = wait_for(client, WAIT, "the channel list", |s| {
        s.channel_named(c, name).is_some()
    })
    .await;
    s.channel_named(c, name).unwrap().id
}

fn shows(s: &AppState, channel: ChannelId, body: &str) -> bool {
    s.timelines.get(&channel).is_some_and(|t| {
        t.items
            .iter()
            .any(|i| i.state == TimelineItemState::Ok && i.body == body)
    })
}

async fn post(client: &Client, channel: ChannelId, body: &str) {
    client
        .send_text(channel, body.to_owned())
        .await
        .unwrap()
        .expect("the post is queued");
    wait_for(client, WAIT, "the post stored", |s| shows(s, channel, body)).await;
}

async fn open(client: &Client, channel: ChannelId) {
    client
        .open_channel(channel)
        .await
        .unwrap()
        .expect("the channel opens");
}

/// Bea was away for longer than the instance keeps what she has not read, so her device has to join the channel's group
/// again, and her core refuses the group at first (the refusal is made here). Once that is over she reads on, without a
/// restart.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_device_refused_after_a_month_away_joins_again_by_itself() {
    use dilla_client::client::read_faults;
    let tag = "month-away";
    let host = host(tag).await;
    let pa = person(&host, "ada", tag).await;
    let pb = person(&host, "bea", tag).await;
    let c = made(&host, &pa, &[&pb], &[]).await;
    clear_session(&pa);
    clear_session(&pb);
    let a = start(&pa).await;
    let b = start(&pb).await;
    let general = channel_named(&a, c, "general").await;
    channel_named(&b, c, "general").await;
    open(&b, general).await;
    post(&a, general, "before").await;
    wait_for(&b, WAIT, "the first post", |s| shows(s, general, "before")).await;
    let group = group_of(&b, general).await;
    b.stop();
    post(&a, general, "while Bea is away").await;
    a.stop();
    // Both sessions end in that time.
    tokio::task::block_in_place(|| advance_clock(&host, 31 * 24 * 60 * 60));
    clear_session(&pa);
    clear_session(&pb);
    let a = start(&pa).await;
    channel_named(&a, c, "general").await;

    read_faults::refuse_next_join(pb.device_id, group, 2);
    let b = start(&pb).await;
    channel_named(&b, c, "general").await;
    open(&b, general).await;
    wait_for(&b, WAIT, "the refusal", |s| {
        s.channel(general)
            .is_some_and(|ch| ch.group == ChannelGroupState::NotMember)
    })
    .await;
    wait_for(&b, WAIT, "Bea back in the group", |s| {
        s.channel(general)
            .is_some_and(|ch| ch.group == ChannelGroupState::Active)
    })
    .await;
    post(&a, general, "after").await;
    wait_for(&b, WAIT, "the post after her return", |s| {
        shows(s, general, "after")
    })
    .await;
}

/// The sharer's outcome counts.
fn shares(client: &Client) -> BTreeMap<String, u32> {
    client.state().borrow().diagnostics.history_shares.clone()
}

/// Waits until the sharer counted `code` at least once, answering every count then.
async fn outcome(client: &Client, code: &str) -> BTreeMap<String, u32> {
    let mut rx = client.state();
    let seen = tokio::time::timeout(
        WAIT,
        rx.wait_for(|s| s.diagnostics.history_shares.contains_key(code)),
    )
    .await;
    match seen {
        Ok(Ok(s)) => s.diagnostics.history_shares.clone(),
        _ => panic!("no {code} counted: {:?}", shares(client)),
    }
}

/// Whether a code says the request got as far as a claim.
fn claimed(counts: &BTreeMap<String, u32>) -> bool {
    counts.keys().any(|k| {
        k == "SHARED" || k.starts_with("CLAIM_") || k.starts_with("UPLOAD_") || k == "SEND_FAILED"
    })
}

/// A held type 7: `[request_id, joiner_device, lo, hi, total_size, parts, sender_user, sender_device]`.
#[derive(Debug)]
struct Offer {
    joiner_device: [u8; 16],
    lo: u64,
    hi: u64,
    parts: usize,
    sender_user: [u8; 16],
    sender_device: [u8; 16],
}

fn b16(v: &Cbor) -> [u8; 16] {
    match v {
        Cbor::Bytes(b) => b.as_slice().try_into().unwrap(),
        other => panic!("not 16 bytes: {other:?}"),
    }
}

/// Every type 7 the client's core holds in `channel`'s text groups.
async fn offers(client: &Client, channel: ChannelId) -> Vec<Offer> {
    let core = client.core_handle();
    tokio::task::spawn_blocking(move || {
        let core = core.lock().unwrap();
        let groups = GroupRow::decode_all(&core.groups().unwrap()).unwrap();
        let mut out = Vec::new();
        for g in groups
            .iter()
            .filter(|g| g.kind == 0 && g.target_id == channel.0)
        {
            for seq in 1..=g.next_seq {
                let Ok(raw) = core.history_offer(&g.group_id, seq) else {
                    continue;
                };
                let v = Cbor::decode(&raw).unwrap();
                let a = v.as_array().unwrap();
                out.push(Offer {
                    joiner_device: b16(&a[1]),
                    lo: a[2].as_uint().unwrap(),
                    hi: a[3].as_uint().unwrap(),
                    parts: a[5].as_array().unwrap().len(),
                    sender_user: b16(&a[6]),
                    sender_device: b16(&a[7]),
                });
            }
        }
        out
    })
    .await
    .unwrap()
}

/// The type 7s the client's core holds in `channel` once there are `n`, waiting on its state: a type 7 that came before
/// the sender's signed list was read is held, and the trust pass that reads the list recovers it (publishing as it
/// does), so a later post can show before the offer does.
async fn offers_once(client: &Client, channel: ChannelId, n: usize) -> Vec<Offer> {
    let mut rx = client.state();
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        rx.borrow_and_update();
        let held = offers(client, channel).await;
        if held.len() >= n {
            return held;
        }
        if tokio::time::timeout_at(deadline, rx.changed())
            .await
            .is_err()
        {
            panic!("the newcomer never held {n} type 7s: {held:?}");
        }
    }
}

/// The type 7s naming `joiner` that the client's core holds in `channel`, once there are `n`. Another member who joined
/// in the same second as the group was registered raises a request of their own, so the unfiltered count can be 2.
async fn offers_for(client: &Client, channel: ChannelId, joiner: [u8; 16], n: usize) -> Vec<Offer> {
    let mut rx = client.state();
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        rx.borrow_and_update();
        let mut held = offers(client, channel).await;
        held.retain(|o| o.joiner_device == joiner);
        if held.len() >= n {
            return held;
        }
        if tokio::time::timeout_at(deadline, rx.changed())
            .await
            .is_err()
        {
            panic!("the newcomer never held {n} type 7s naming it: {held:?}");
        }
    }
}

/// The `dilla-testkit` binary (`DILLA_TESTKIT`, else `target/{release,debug}/dilla-testkit`).
fn testkit_binary() -> PathBuf {
    if let Some(bin) = std::env::var_os("DILLA_TESTKIT") {
        return PathBuf::from(bin);
    }
    let root = repo_root();
    let release = root.join("target/release/dilla-testkit");
    if release.exists() {
        return release;
    }
    root.join("target/debug/dilla-testkit")
}

/// The testkit's native peer, one JSON request per line (as tests/dms.rs drives it).
struct Peer {
    tx: mpsc::Sender<(Value, tokio::sync::oneshot::Sender<Value>)>,
}

impl Peer {
    fn start(host: &Host, seed: u64) -> Peer {
        let mut child = Command::new(testkit_binary())
            .args([
                "web-driver",
                "--ds",
                &host.public,
                "--seed",
                &seed.to_string(),
            ])
            .env("DILLA_TESTKIT_INVITE", host.invites.join(","))
            .env("DILLA_TESTKIT_CONTROL", &host.control)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("the web driver starts");
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let (tx, rx) = mpsc::channel::<(Value, tokio::sync::oneshot::Sender<Value>)>();
        std::thread::spawn(move || {
            for (req, answer) in rx {
                if writeln!(stdin, "{req}")
                    .and_then(|()| stdin.flush())
                    .is_err()
                {
                    break;
                }
                let mut line = String::new();
                if stdout.read_line(&mut line).unwrap_or(0) == 0 {
                    break;
                }
                let _ = answer.send(serde_json::from_str(&line).unwrap_or(Value::Null));
            }
            let _ = child.kill();
            let _ = child.wait();
        });
        Peer { tx }
    }

    async fn call(&self, op: &str, mut args: Value) -> Value {
        args["op"] = json!(op);
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.tx.send((args, tx)).expect("the peer thread runs");
        let v = rx.await.expect("the peer answers");
        assert_eq!(v["ok"], json!(true), "peer {op}: {v}");
        v
    }
}

fn hex16(s: &str) -> [u8; 16] {
    let mut out = [0u8; 16];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap();
    }
    out
}

/// The active text group the client holds for `channel`.
async fn group_of(client: &Client, channel: ChannelId) -> [u8; 16] {
    let core = client.core_handle();
    tokio::task::spawn_blocking(move || {
        let core = core.lock().unwrap();
        GroupRow::decode_all(&core.groups().unwrap())
            .unwrap()
            .into_iter()
            .find(|g| g.kind == 0 && g.target_id == channel.0 && g.state == 2)
            .expect("the channel's group")
            .group_id
    })
    .await
    .unwrap()
}

/// The sharer (owner A, online, #general opened and empty) and a peer that joined #general after its group existed: A
/// was signalled, pinned the peer and found no rows to share (`NO_ROWS`). A then posts, so only the peer's own state can
/// stop the next pass. Answers A, its person, #general and the peer's setup answer.
async fn sharer_and_peer(tag: &str, seed: u64) -> (Host, Person, Client, ChannelId, Peer, Value) {
    let host = host(tag).await;
    let pa = person(&host, "ada", tag).await;
    let c = made(&host, &pa, &[], &[]).await;
    clear_session(&pa);
    let a = start(&pa).await;
    a.trust().start();
    let general = channel_named(&a, c, "general").await;
    open(&a, general).await;
    let group = group_of(&a, general).await;
    let code = invite(&host, &pa, c).await;

    let peer = Peer::start(&host, seed);
    let setup = peer
        .call("setup", json!({ "community": "own", "channel": "own" }))
        .await;
    peer.call(
        "join",
        json!({
            "community_id": hex(&c.0),
            "channel_id": hex(&general.0),
            "group_id": hex(&group),
            "invite_code": code,
        }),
    )
    .await;
    // Every check up to the rows passed: the peer is listed, pinned and unchanged, the policy is 30 days.
    let counts = outcome(&a, "NO_ROWS").await;
    assert_eq!(counts.len(), 1, "{counts:?}");
    post(&a, general, "held before the next pass").await;
    (host, pa, a, general, peer, setup)
}

/// A new ready: the sharer reads the open requests again (`GET /v1/history/requests`).
fn ready_again(client: &Client) {
    client.disconnect();
    client.reconnect();
}

/// The owner (every right, `share_history` included) holds two posts in #general; a newcomer joins and opens it. The
/// owner's device claims, builds, uploads and sends one type 7 naming the newcomer's device, then reports it done.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_moderator_shares_thirty_days_with_a_newcomer() {
    let tag = "t25-share";
    let host = host(tag).await;
    let pa = person(&host, "ada", tag).await;
    let pb = person(&host, "bea", tag).await;
    let c = made(&host, &pa, &[], &[]).await;
    clear_session(&pa);
    clear_session(&pb);
    let a = start(&pa).await;
    let general = channel_named(&a, c, "general").await;
    post(&a, general, "first").await;
    post(&a, general, "second").await;

    join_later(&host, &pa, &pb, c).await;
    let b = start(&pb).await;
    channel_named(&b, c, "general").await;
    open(&b, general).await;

    let counts = outcome(&a, "SHARED").await;
    assert_eq!(counts, BTreeMap::from([("SHARED".to_owned(), 1)]));
    // Something after the type 7 in the group's order: once the newcomer shows it, it holds the type 7 too.
    post(&a, general, "after the share").await;
    wait_for(&b, WAIT, "the post after the share", |s| {
        shows(s, general, "after the share")
    })
    .await;
    let held = offers_once(&b, general, 1).await;
    assert_eq!(held.len(), 1, "{held:?}");
    let offer = &held[0];
    assert_eq!(offer.joiner_device, pb.device_id);
    assert_eq!(offer.sender_user, pa.user_id);
    assert_eq!(offer.sender_device, pa.device_id);
    assert!(
        offer.parts >= 1 && offer.lo >= 1 && offer.hi > offer.lo,
        "{offer:?}"
    );
}

/// Task 12 (alpha.30): Bea has been a member since before #general's group existed, and her old app kept no archive
/// (here her sign-up device never ran). She signs in on a fresh install: the new device holds the only leaf of hers,
/// so the instance raises a request though her membership predates both the device and the group, and Ada shares
/// the channel's thirty days with it. The rows show as history Ada shared, and the type 7 names the new device.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_returning_member_on_a_new_device_gets_thirty_days() {
    let tag = "t12-returning";
    let host = host(tag).await;
    let pa = person(&host, "ada", tag).await;
    let mut pb = person(&host, "bea", tag).await;
    let c = made(&host, &pa, &[&pb], &[]).await;
    // The host's clock stands still unless moved: Bea's membership is a minute older than #general's group, and the
    // group a minute older than her new device.
    tokio::task::block_in_place(|| advance_clock(&host, 60));
    clear_session(&pa);
    let a = start(&pa).await;
    let general = channel_named(&a, c, "general").await;
    post(&a, general, "first").await;
    post(&a, general, "second").await;

    tokio::task::block_in_place(|| advance_clock(&host, 60));
    let b = second_device(&host, &mut pb, tag).await;
    let device = b
        .state()
        .borrow()
        .account
        .device_id
        .expect("the new device")
        .0;
    assert_ne!(device, pb.device_id, "a device of its own");
    channel_named(&b, c, "general").await;
    open(&b, general).await;

    outcome(&a, "SHARED").await;
    let ada = UserId(pa.user_id);
    wait_for(&b, WAIT, "the history Ada shared", |s| {
        ["first", "second"]
            .iter()
            .all(|body| shared_by(s, general, body) == Some(ada))
    })
    .await;
    let held = offers_once(&b, general, 1).await;
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(held[0].joiner_device, device);
    assert_eq!(held[0].sender_user, pa.user_id);
    b.halt();
    drop(b);
}

/// CI on #338: the sharer could not read the joiner's device list when the request came (here every read of Bea's list
/// by Ada's device is refused until it is lifted), so the request was refused as `JOINER_LIST_UNTRUSTED`. It is not
/// forgotten until the next ready: once a trust pass takes Bea's list (the failed leaf is read again on its backoff),
/// Ada answers the same request again, with no new request or ready, and shares the channel's thirty days.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_request_waits_for_the_joiners_list_instead_of_being_dropped() {
    use dilla_client::sync::trust::faults::fail_device_list_reads;
    let tag = "t12-list-late";
    let host = host(tag).await;
    let pa = person(&host, "ada", tag).await;
    let mut pb = person(&host, "bea", tag).await;
    let c = made(&host, &pa, &[&pb], &[]).await;
    tokio::task::block_in_place(|| advance_clock(&host, 60));
    clear_session(&pa);
    let a = start(&pa).await;
    let general = channel_named(&a, c, "general").await;
    post(&a, general, "first").await;
    post(&a, general, "second").await;
    let lists = fail_device_list_reads(pa.device_id, pb.user_id);

    tokio::task::block_in_place(|| advance_clock(&host, 60));
    let b = second_device(&host, &mut pb, tag).await;
    channel_named(&b, c, "general").await;
    open(&b, general).await;
    let refused = outcome(&a, "JOINER_LIST_UNTRUSTED").await;
    assert!(!claimed(&refused), "{refused:?}");
    lists.lift();

    outcome(&a, "SHARED").await;
    let ada = UserId(pa.user_id);
    wait_for(&b, WAIT, "the history Ada shared", |s| {
        ["first", "second"]
            .iter()
            .all(|body| shared_by(s, general, body) == Some(ada))
    })
    .await;
    b.halt();
    drop(b);
}

/// The peer publishes a device list without its own device: the sharer reads the list again and answers nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_device_missing_from_the_signed_list_gets_nothing() {
    let (_host, _pa, a, _general, peer, _setup) = sharer_and_peer("t25-unlisted", 0x2501).await;
    peer.call("unlist", json!({})).await;
    ready_again(&a);
    let counts = outcome(&a, "JOINER_DEVICE_UNLISTED").await;
    assert!(!claimed(&counts), "{counts:?}");
}

/// The peer rotates its identity key after the sharer pinned it: the sharer answers nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_changed_key_joiner_gets_nothing() {
    let (_host, _pa, a, _general, peer, setup) = sharer_and_peer("t25-changed", 0x2502).await;
    let user = UserId(hex16(setup["user_id"].as_str().unwrap()));
    peer.call("rotate_umk", json!({})).await;
    peer.call("send", json!({ "body": "under a new key" }))
        .await;
    wait_for(&a, WAIT, "the peer's key changed", |s| {
        s.trust.contact(user).is_some_and(|c| c.is_changed())
    })
    .await;
    ready_again(&a);
    let counts = outcome(&a, "JOINER_KEY_CHANGED").await;
    assert!(!claimed(&counts), "{counts:?}");
}

/// A group DM of Ada (the sharer), Bea and Dag holding a post of Ada's, every opt-in on but Bea's when `bea_on` is
/// false; Bea and Dag then go offline, and Eir (a community member outside the DM) is online. The host's clock is moved
/// a minute on: a participant added in the group DM's own second counts as a founding one, who raises nothing.
struct GroupDm {
    _host: Host,
    pa: Person,
    pb: Person,
    pd: Person,
    pe: Person,
    a: Client,
    e: Client,
    dm: ChannelId,
}

async fn group_dm(tag: &str, bea_on: bool) -> GroupDm {
    group_dm_with(tag, bea_on, |_, _| ()).await.0
}

/// [`group_dm`], in which Dag has written too; `before` is called with Eir and Dag before Eir's device starts.
async fn group_dm_with<T>(
    tag: &str,
    bea_on: bool,
    before: impl FnOnce(&Person, &Person) -> T,
) -> (GroupDm, T) {
    let host = host(tag).await;
    let pa = person(&host, "ada", tag).await;
    let pb = person(&host, "bea", tag).await;
    let pd = person(&host, "dag", tag).await;
    let pe = person(&host, "eir", tag).await;
    made(&host, &pa, &[&pb, &pd, &pe], &[]).await;
    for p in [&pa, &pb, &pd, &pe] {
        clear_session(p);
    }
    let a = start(&pa).await;
    let b = start(&pb).await;
    let d = start(&pd).await;
    for x in [&a, &b, &d] {
        x.dms().start();
    }
    let dm = a
        .dms()
        .open_group_dm(vec![UserId(pb.user_id), UserId(pd.user_id)])
        .await
        .unwrap()
        .expect("the group DM");
    a.dms().open(dm).await.unwrap().expect("a opens");
    for x in [&b, &d] {
        x.dms().reload().await.unwrap().expect("the DM list");
        x.dms().open(dm).await.unwrap().expect("the DM opens");
    }
    a.dms()
        .send_text(dm, "said in the group".into())
        .await
        .unwrap()
        .expect("the DM post");
    wait_for(&a, WAIT, "the DM post stored", |s| {
        shows(s, dm, "said in the group")
    })
    .await;
    let on: Vec<(&Client, &Person)> = if bea_on {
        vec![(&a, &pa), (&b, &pb), (&d, &pd)]
    } else {
        vec![(&a, &pa), (&d, &pd)]
    };
    for (x, _) in &on {
        x.dms()
            .set_history_opt_in(dm, true)
            .await
            .unwrap()
            .expect("opted in");
    }
    if !bea_on {
        b.dms()
            .set_history_opt_in(dm, false)
            .await
            .unwrap()
            .expect("opted out");
    }
    let everyone: Vec<UserId> = on.iter().map(|(_, p)| UserId(p.user_id)).collect();
    let bea = UserId(pb.user_id);
    wait_for(&a, WAIT, "every opt-in as set", |s| {
        let rows = s.dms.opt_ins.get(&dm);
        everyone
            .iter()
            .all(|u| rows.is_some_and(|r| r.iter().any(|o| o.user == *u && o.on)))
            && (bea_on || rows.is_some_and(|r| r.iter().any(|o| o.user == bea && !o.on)))
    })
    .await;
    d.dms()
        .send_text(dm, "said by dag".into())
        .await
        .unwrap()
        .expect("the DM post");
    wait_for(&a, WAIT, "dag's DM post", |s| shows(s, dm, "said by dag")).await;
    // Only the sharer answers: the other participants are gone.
    drop(b);
    drop(d);
    // The newcomer is online first: its key packages are published before the instance proposes its Add.
    let kept = before(&pe, &pd);
    let e = start(&pe).await;
    e.dms().start();
    tokio::task::block_in_place(|| advance_clock(&host, 60));
    let group = GroupDm {
        _host: host,
        pa,
        pb,
        pd,
        pe,
        a,
        e,
        dm,
    };
    (group, kept)
}

/// Adds Eir to the group DM (as Ada) and has her device enter its group: that commit raises the request.
async fn add_eir(g: &GroupDm) {
    let added =
        g.a.history()
            .socket_request(
                "PUT",
                format!(
                    "/v1/channels/{}/members/{}",
                    hex(&g.dm.0),
                    hex(&g.pe.user_id)
                ),
                None,
            )
            .await
            .unwrap()
            .expect("the add answers");
    assert_eq!(added.0, 204, "the add");
    g.e.dms()
        .reload()
        .await
        .unwrap()
        .expect("the newcomer's DM list");
    g.e.dms()
        .open(g.dm)
        .await
        .unwrap()
        .expect("the newcomer opens the DM");
}

/// `PUT` (add) or `DELETE` (remove) a group DM participant, as Ada.
async fn participant(g: &GroupDm, method: &'static str, user: [u8; 16]) {
    let answer =
        g.a.history()
            .socket_request(
                method,
                format!("/v1/channels/{}/members/{}", hex(&g.dm.0), hex(&user)),
                None,
            )
            .await
            .unwrap()
            .expect("the change answers");
    assert_eq!(answer.0, 204, "{method} a participant");
}

/// Waits until the sharer's DM group moved past `epoch` (a commit it applied), answering the new epoch.
async fn epoch_past(client: &Client, channel: ChannelId, epoch: u64) -> u64 {
    let mut rx = client.state();
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        rx.borrow_and_update();
        let now = epoch_of(client, channel).await;
        if now > epoch {
            return now;
        }
        if tokio::time::timeout_at(deadline, rx.changed())
            .await
            .is_err()
        {
            panic!("the group never moved past epoch {epoch}");
        }
    }
}

/// Waits until `client`, restarted while removed from `channel`'s group, has met that removal: its ready's job ran to
/// its end and its catch-up of the group ended (the instance serves a removed device nothing of the group, so its row
/// stays as it was until the device is a member again). The restart's own reads of the group are then over before a
/// re-add, and never race it.
async fn removal_met(client: &Client, channel: ChannelId) {
    use dilla_client::client::read_faults;
    let deadline = tokio::time::Instant::now() + WAIT;
    while !read_faults::ready_job_done(client)
        || read_faults::backlog_pending(client, channel).await
    {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the restarted client never caught up the group it was removed from"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Waits until the sharer counted `n` outcomes in all, answering the counts.
async fn outcomes(client: &Client, n: u32) -> BTreeMap<String, u32> {
    let mut rx = client.state();
    let seen = tokio::time::timeout(
        WAIT,
        rx.wait_for(|s| s.diagnostics.history_shares.values().sum::<u32>() >= n),
    )
    .await;
    match seen {
        Ok(Ok(s)) => s.diagnostics.history_shares.clone(),
        _ => panic!("fewer than {n} outcomes: {:?}", shares(client)),
    }
}

/// The sharer's view of the DM group's epoch.
async fn epoch_of(client: &Client, channel: ChannelId) -> u64 {
    let core = client.core_handle();
    tokio::task::spawn_blocking(move || {
        let core = core.lock().unwrap();
        GroupRow::decode_all(&core.groups().unwrap())
            .unwrap()
            .into_iter()
            .find(|g| g.kind == 0 && g.target_id == channel.0 && g.state == 2)
            .expect("the channel's group")
            .epoch
    })
    .await
    .unwrap()
}

/// A group DM of three who all opted in gains a fourth participant, who never opted in herself: the core saw the commit
/// add her, so she is exempt from the opt-in check, and she gets the share.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn an_honest_newcomer_to_a_group_dm_gets_the_share() {
    let g = group_dm("t25-dm-honest", true).await;
    add_eir(&g).await;
    let counts = outcome(&g.a, "SHARED").await;
    assert_eq!(counts, BTreeMap::from([("SHARED".to_owned(), 1)]));
    g.a.dms()
        .send_text(g.dm, "after the share".into())
        .await
        .unwrap()
        .expect("the DM post");
    wait_for(&g.e, WAIT, "the post after the share", |s| {
        shows(s, g.dm, "after the share")
    })
    .await;
    let held = offers_once(&g.e, g.dm, 1).await;
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(held[0].joiner_device, g.pe.device_id);
    assert_eq!(held[0].sender_device, g.pa.device_id);
}

/// Bea opted out, so Eir (added later) honestly gets nothing. A server then names Bea, a member since the DM began, as
/// a joiner at the epoch she was added: she would be left out of the members whose opt-in is needed, and Ada's type 7
/// would hand the DM's history, Bea's included, to Eir against Bea's opt-out. The core saw Eir join after Bea, so Bea is
/// no newcomer: she stays required, and the request is dropped before any claim.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_server_naming_an_old_member_as_joiner_gets_nothing() {
    let g = group_dm("t25-dm-forged", false).await;
    let founding = epoch_of(&g.a, g.dm).await;
    add_eir(&g).await;
    outcome(&g.a, "OPT_IN_MISSING").await;
    g.a.history()
        .inject_wanted(dilla_client::gateway::frames::HistoryWantedFrame {
            request_id: [0x77; 16],
            channel_id: g.dm.0,
            joiner_user: g.pb.user_id,
            joiner_device: g.pb.device_id,
            join_epoch: founding,
        });
    let counts = outcome(&g.a, "JOINER_NOT_NEW").await;
    assert_eq!(
        counts,
        BTreeMap::from([
            ("OPT_IN_MISSING".to_owned(), 1),
            ("JOINER_NOT_NEW".to_owned(), 1)
        ]),
        "dropped before any claim"
    );
    assert!(offers(&g.e, g.dm).await.is_empty());
}

/// Bea opted out. Ada's one commit added Bea and Dag together. A server names Bea as a joiner at that epoch: Bea was
/// added there and held nothing before, but Dag was added with her, so a type 7 would hand Ada's history to Dag against
/// Bea's opt-out (Dag's own request needs Bea's opt-in). Bea is no lone newcomer: she stays required, and nothing is
/// claimed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_co_added_old_member_named_as_joiner_gets_nothing() {
    let g = group_dm("t25-dm-coadd", false).await;
    let founding = epoch_of(&g.a, g.dm).await;
    g.a.history()
        .inject_wanted(dilla_client::gateway::frames::HistoryWantedFrame {
            request_id: [0x78; 16],
            channel_id: g.dm.0,
            joiner_user: g.pb.user_id,
            joiner_device: g.pb.device_id,
            join_epoch: founding,
        });
    let counts = outcomes(&g.a, 1).await;
    assert_eq!(
        counts,
        BTreeMap::from([("JOINER_NOT_NEW".to_owned(), 1)]),
        "dropped before any claim"
    );
}

/// Dag leaves the group DM; Eir is added (and gets the share honestly), then opts out; Dag is added back. A server
/// names Eir as the joiner at her own epoch: she was added there and held nothing before, but Dag was re-added after
/// her, so a type 7 would hand Dag the history of his absence, Eir's own posts included, against her opt-out. The re-add
/// is an add event the core records: Eir is no lone newcomer, and nothing is claimed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_re_added_member_named_as_joiner_gets_nothing() {
    let g = group_dm("t25-dm-readd", true).await;
    let start_epoch = epoch_of(&g.a, g.dm).await;
    participant(&g, "DELETE", g.pd.user_id).await;
    let without_dag = epoch_past(&g.a, g.dm, start_epoch).await;
    add_eir(&g).await;
    let eir_epoch = epoch_past(&g.a, g.dm, without_dag).await;
    // Eir's honest request: Dag is gone, Ada and Bea opted in, Eir is new.
    outcome(&g.a, "SHARED").await;
    g.e.dms()
        .set_history_opt_in(g.dm, false)
        .await
        .unwrap()
        .expect("Eir opts out");
    let eir = UserId(g.pe.user_id);
    wait_for(&g.a, WAIT, "Eir's opt-out", |s| {
        s.dms
            .opt_ins
            .get(&g.dm)
            .is_some_and(|r| r.iter().any(|o| o.user == eir && !o.on))
    })
    .await;
    // Dag comes back: his honest request needs Eir's opt-in (and Dag is no newcomer either). His client was offline
    // through his removal; it restarts and meets that first, so the re-add below is never raced by the restart's own
    // reads of the DM group (run 48794135767: Dag's row needed a resync and his open's one join met the frozen re-add).
    let d = start(&g.pd).await;
    d.dms().start();
    removal_met(&d, g.dm).await;
    participant(&g, "PUT", g.pd.user_id).await;
    d.dms().reload().await.unwrap().expect("Dag's DM list");
    // Ada's commit of the re-add lands before Dag opens: his open meets the group as a re-added member (its Welcome).
    epoch_past(&g.a, g.dm, eir_epoch).await;
    d.dms()
        .open(g.dm)
        .await
        .unwrap()
        .expect("Dag reopens the DM");
    outcome(&g.a, "JOINER_NOT_NEW").await;

    g.a.history()
        .inject_wanted(dilla_client::gateway::frames::HistoryWantedFrame {
            request_id: [0x79; 16],
            channel_id: g.dm.0,
            joiner_user: g.pe.user_id,
            joiner_device: g.pe.device_id,
            join_epoch: eir_epoch,
        });
    let counts = outcomes(&g.a, 3).await;
    assert_eq!(
        counts,
        BTreeMap::from([("SHARED".to_owned(), 1), ("JOINER_NOT_NEW".to_owned(), 2)]),
        "the forged request was dropped before any claim"
    );
}

/// The bodies `author` posted that `client` shows in `channel`.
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

/// Run 48794135767 (the alpha.31 release gate), pinned: Dag, removed from the group DM while offline, restarts, is
/// re-added, and opens the DM while the instance's Add of him is still uncommitted. Ada's commit of the re-add is held
/// (`sync::faults::hold_commits`) until Dag's open has met the frozen group (`sync::probes::wait_frozen`), so the race
/// window is controlled, not timed. His open waits the freeze out, rejoins by the re-add's Welcome, is never refused,
/// and reads what Ada posts after.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_re_added_member_opening_during_the_frozen_re_add_rejoins_by_its_welcome() {
    use dilla_client::state::ChannelGroupState;
    use dilla_client::sync::{faults, probes};

    let g = group_dm("t25-dm-rejoin", true).await;
    let start_epoch = epoch_of(&g.a, g.dm).await;
    participant(&g, "DELETE", g.pd.user_id).await;
    epoch_past(&g.a, g.dm, start_epoch).await;
    let d = start(&g.pd).await;
    d.dms().start();
    removal_met(&d, g.dm).await;
    let group = group_of(&g.a, g.dm).await;
    // The restart's own resync while Dag is out is refused (404: the instance serves a removed device nothing), inside
    // the catch-up `removal_met` waits for. Only a refusal from the re-add on would be the race's.
    let refused_while_out = probes::resyncs_refused(group);
    // Bea's and Dag's first opens in `group_dm` met the group frozen on their founding Adds: count from here.
    let frozen_before = probes::frozen_waits(group);

    let hold = faults::hold_commits(group);
    participant(&g, "PUT", g.pd.user_id).await;
    assert!(
        hold.reached(WAIT).await,
        "Ada's commit of the re-add waits at the hold"
    );
    d.dms().reload().await.unwrap().expect("Dag's DM list");
    let (opened, ()) = tokio::join!(d.dms().open(g.dm), async {
        assert!(
            probes::wait_frozen(group, frozen_before + 1, WAIT).await,
            "Dag's open met the frozen re-add"
        );
        hold.release();
    });
    assert!(matches!(opened, Ok(Ok(_))), "Dag's open: {opened:?}");
    assert_eq!(
        probes::resyncs_refused(group),
        refused_while_out,
        "no resync was refused from the re-add on"
    );
    wait_for(&d, WAIT, "Dag's DM group active again", |s| {
        s.dms
            .get(g.dm)
            .is_some_and(|x| x.group == ChannelGroupState::Active)
    })
    .await;

    g.a.dms()
        .send_text(g.dm, "after the re-add".into())
        .await
        .unwrap()
        .expect("the DM post");
    let ada = g.pa.user_id;
    wait_for(&d, WAIT, "Ada's post after the re-add", |s| {
        bodies_from(s, g.dm, ada)
            .iter()
            .any(|b| b == "after the re-add")
    })
    .await;
}

/// Ada's commit that removes a participant (it has a path) lands and its answer is lost: she takes it from the log and
/// needs no rejoin. So she does when her app is closed before the answer; and one that never left the device is dropped
/// and made again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_commit_whose_answer_is_lost_needs_no_rejoin() {
    use dilla_client::sync::faults::{Lost, commit_lost, lose_commit};

    let mut g = group_dm("t25-lost-answer", true).await;
    let group = group_of(&g.a, g.dm).await;
    for (method, how) in [
        ("DELETE", Lost::Answer),
        ("PUT", Lost::Answer),
        ("DELETE", Lost::Closed),
        ("PUT", Lost::Unsent),
    ] {
        let before = epoch_of(&g.a, g.dm).await;
        lose_commit(group, how);
        participant(&g, method, g.pd.user_id).await;
        assert!(commit_lost(group, WAIT).await, "Ada commits");
        if how != Lost::Answer {
            let old = g.a;
            tokio::task::spawn_blocking(move || old.stop())
                .await
                .unwrap();
            g.a = start(&g.pa).await;
            g.a.dms().start();
        }
        assert_eq!(epoch_past(&g.a, g.dm, before).await, before + 1, "{method}");
        g.a.dms().open(g.dm).await.unwrap().expect("the DM opens");
        let body = format!("after epoch {before}");
        g.a.dms()
            .send_text(g.dm, body.clone())
            .await
            .unwrap()
            .expect("the DM post");
        wait_for(&g.a, WAIT, "the post stored", |s| shows(s, g.dm, &body)).await;
    }
}

/// A group DM of three who all opted in gains a fourth participant. The sharer claims and uploads, then (held before
/// its last opt-in read) withdraws its own opt-in: the type 7 is never sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_withdrawn_opt_in_stops_an_unsent_share() {
    let g = group_dm("t25-optin", true).await;
    let (a, e, dm, pa) = (&g.a, &g.e, g.dm, &g.pa);
    let hold = a.history().hold_before_send();
    add_eir(&g).await;
    if tokio::time::timeout(WAIT, hold.reached()).await.is_err() {
        let open = a
            .history()
            .socket_request("GET", "/v1/history/requests".into(), None)
            .await
            .unwrap()
            .unwrap();
        panic!(
            "the share never reached the hold: {:?}; open list {} {}",
            shares(a),
            open.0,
            hex(&open.1)
        );
    }
    // Claimed and uploaded, nothing counted yet.
    assert!(shares(a).is_empty(), "{:?}", shares(a));

    a.dms()
        .set_history_opt_in(dm, false)
        .await
        .unwrap()
        .expect("opted out");
    let me = UserId(pa.user_id);
    wait_for(a, WAIT, "the sharer's opt-in off", |s| {
        s.dms
            .opt_ins
            .get(&dm)
            .is_some_and(|r| r.iter().any(|o| o.user == me && !o.on))
    })
    .await;
    hold.release();
    let counts = outcome(a, "OPT_IN_WITHDRAWN").await;
    assert_eq!(
        counts,
        BTreeMap::from([("OPT_IN_WITHDRAWN".to_owned(), 1)]),
        "nothing was sent"
    );
    assert!(
        offers(e, dm).await.is_empty(),
        "no type 7 reached the newcomer"
    );
}

/// `[(type, state, error)]` of every row in `group`'s outbox on `client`'s device.
async fn outbox_rows(client: &Client, group: [u8; 16]) -> Vec<(u64, u64, String)> {
    let core = client.core_handle();
    tokio::task::spawn_blocking(move || {
        let core = core.lock().unwrap();
        let v = Cbor::decode(&core.outbox(&group).unwrap()).unwrap();
        v.as_array()
            .unwrap()
            .iter()
            .map(|r| {
                let a = r.as_array().unwrap();
                (
                    a[5].as_uint().unwrap(),
                    a[1].as_uint().unwrap(),
                    a[2].as_text().unwrap().to_owned(),
                )
            })
            .collect()
    })
    .await
    .unwrap()
}

/// Waits until `group`'s outbox on `client`'s device holds no row of type `kind`, on its state changes.
async fn outbox_without_kind(client: &Client, group: [u8; 16], kind: u64) {
    let mut rx = client.state();
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        rx.borrow_and_update();
        let rows = outbox_rows(client, group).await;
        if rows.iter().all(|r| r.0 != kind) {
            return;
        }
        if tokio::time::timeout_at(deadline, rx.changed())
            .await
            .is_err()
        {
            panic!("a type {kind} never left the outbox: {rows:?}");
        }
    }
}

/// R1: the type 7 is queued and a drain already picked it (held before it seals it) when the sharer withdraws its
/// opt-in. The "off" fails the queued share in the same core call, so the drain never sends it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_withdrawal_fails_a_queued_unsent_share() {
    let g = group_dm("t25-queued", true).await;
    let (a, e, dm, pa) = (&g.a, &g.e, g.dm, &g.pa);
    let before = a.history().hold_before_send();
    add_eir(&g).await;
    if tokio::time::timeout(WAIT, before.reached()).await.is_err() {
        let open = a
            .history()
            .socket_request("GET", "/v1/history/requests".into(), None)
            .await
            .unwrap()
            .unwrap();
        panic!(
            "the share never reached the hold: {:?}; open list {} {}",
            shares(a),
            open.0,
            hex(&open.1)
        );
    }
    let group = group_of(a, dm).await;
    let mut drain = dilla_client::client::read_faults::hold_drain(pa.device_id, group);
    before.release();
    tokio::time::timeout(WAIT, drain.engaged())
        .await
        .expect("a drain picked the type 7");
    let queued: Vec<_> = outbox_rows(a, group)
        .await
        .into_iter()
        .filter(|r| r.0 == 7)
        .collect();
    assert_eq!(queued.len(), 1, "{queued:?}");
    assert_eq!(queued[0].1, 0, "the type 7 is queued, not in flight");
    let queued_kinds: Vec<u64> = outbox_rows(a, group)
        .await
        .iter()
        .filter(|r| r.1 == 0)
        .map(|r| r.0)
        .collect();
    assert_eq!(
        queued_kinds,
        vec![7],
        "the type 7 is the only queued row, so it is the one the drain holds"
    );

    a.dms()
        .set_history_opt_in(dm, false)
        .await
        .unwrap()
        .expect("opted out");
    let shares_left: Vec<_> = outbox_rows(a, group)
        .await
        .into_iter()
        .filter(|r| r.0 == 7)
        .collect();
    assert!(
        shares_left.iter().all(|r| r.1 == 2 && r.2 == "withdrawn"),
        "the queued type 7 failed as withdrawn (or was discarded): {shares_left:?}"
    );

    drop(drain);
    let counts = outcome(a, "OPT_IN_WITHDRAWN").await;
    assert_eq!(
        counts,
        BTreeMap::from([("OPT_IN_WITHDRAWN".to_owned(), 1)]),
        "nothing was sent"
    );
    outbox_without_kind(a, group, 8).await;
    a.dms()
        .send_text(dm, "after the withdrawal".into())
        .await
        .unwrap()
        .expect("the DM post");
    wait_for(e, WAIT, "the post after the withdrawal", |s| {
        shows(s, dm, "after the withdrawal")
    })
    .await;
    assert!(
        offers(e, dm).await.is_empty(),
        "no type 7 reached the newcomer"
    );
}

/// A plain member holds the channel's history too, but no `share_history`: the owner's device answers, and the member's
/// never looks at the request.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_member_without_share_history_never_claims() {
    let tag = "t25-perm";
    let host = host(tag).await;
    let pa = person(&host, "ada", tag).await;
    let pm = person(&host, "mia", tag).await;
    let pb = person(&host, "bea", tag).await;
    let c = made(&host, &pa, &[&pm], &[]).await;
    for p in [&pa, &pm, &pb] {
        clear_session(p);
    }
    let a = start(&pa).await;
    let m = start(&pm).await;
    let general = channel_named(&a, c, "general").await;
    channel_named(&m, c, "general").await;
    open(&a, general).await;
    open(&m, general).await;
    post(&m, general, "the member's own").await;
    post(&a, general, "the owner's own").await;

    join_later(&host, &pa, &pb, c).await;
    let b = start(&pb).await;
    channel_named(&b, c, "general").await;
    open(&b, general).await;

    outcome(&a, "SHARED").await;
    post(&a, general, "after the share").await;
    for x in [&b, &m] {
        wait_for(x, WAIT, "the post after the share", |s| {
            shows(s, general, "after the share")
        })
        .await;
    }
    let held = offers_for(&b, general, pb.device_id, 1).await;
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(held[0].sender_device, pa.device_id);
    assert!(shares(&m).is_empty(), "{:?}", shares(&m));
}

/// #general's policy is off and #later's is the default: a newcomer who opens both gets #later's history only.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_policy_of_off_shares_nothing() {
    let tag = "t25-off";
    let host = host(tag).await;
    let pa = person(&host, "ada", tag).await;
    let pb = person(&host, "bea", tag).await;
    let c = made(&host, &pa, &[], &[(0, "later", None)]).await;
    clear_session(&pa);
    clear_session(&pb);
    let a = start(&pa).await;
    let general = channel_named(&a, c, "general").await;
    let later = channel_named(&a, c, "later").await;
    post(&a, general, "kept to ourselves").await;
    post(&a, later, "shared with newcomers").await;
    a.server_admin()
        .set_history_policy(general, 0)
        .wait()
        .await
        .expect("the policy");

    join_later(&host, &pa, &pb, c).await;
    let b = start(&pb).await;
    channel_named(&b, c, "general").await;
    open(&b, general).await;
    open(&b, later).await;

    outcome(&a, "SHARED").await;
    for ch in [general, later] {
        post(&a, ch, "after").await;
        wait_for(&b, WAIT, "the post after", |s| shows(s, ch, "after")).await;
    }
    assert_eq!(offers_for(&b, later, pb.device_id, 1).await.len(), 1);
    assert_eq!(offers(&b, general).await.len(), 0);
    assert_eq!(
        shares(&a),
        BTreeMap::from([("SHARED".to_owned(), 1)]),
        "#general raised nothing to answer"
    );
}

// ---- Task 26: the joiner receives, verifies and imports ----

/// How long a claim lasts on the instance (`history.claim_seconds`, default 600).
const CLAIM_SECONDS: u64 = 600;

/// The newcomer's import outcome counts.
fn imports(client: &Client) -> BTreeMap<String, u32> {
    client.state().borrow().diagnostics.history_imports.clone()
}

/// Waits until the newcomer counted `code` at least once, answering every count then.
async fn import_outcome(client: &Client, code: &str) -> BTreeMap<String, u32> {
    let mut rx = client.state();
    let seen = tokio::time::timeout(
        WAIT,
        rx.wait_for(|s| s.diagnostics.history_imports.contains_key(code)),
    )
    .await;
    match seen {
        Ok(Ok(s)) => s.diagnostics.history_imports.clone(),
        _ => panic!("no {code} counted: {:?}", imports(client)),
    }
}

/// Who shared the readable row `body` in `channel`, if it shows and was shared.
fn shared_by(s: &AppState, channel: ChannelId, body: &str) -> Option<UserId> {
    s.timelines
        .get(&channel)?
        .items
        .iter()
        .find(|i| i.state == TimelineItemState::Ok && i.body == body)?
        .shared_by()
}

/// No row of `channel` was shared with this device.
fn nothing_shared(client: &Client, channel: ChannelId) -> bool {
    client
        .state()
        .borrow()
        .timelines
        .get(&channel)
        .is_none_or(|t| t.items.iter().all(|i| i.shared_by().is_none()))
}

/// Waits until `hold` was reached, failing with `what`.
async fn reached(hold: &dilla_client::features::history::share::Hold, what: &str) {
    if tokio::time::timeout(WAIT, hold.reached()).await.is_err() {
        panic!("{what} never reached its hold");
    }
}

/// The owner posts twice in #general; a newcomer joins later and opens it. The owner shares, and the newcomer's
/// timeline shows both posts as history the owner shared, with nothing left as a gap.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_newcomer_sees_history_labelled_with_its_sharer() {
    let tag = "t26-labelled";
    let host = host(tag).await;
    let pa = person(&host, "ada", tag).await;
    let pb = person(&host, "bea", tag).await;
    let c = made(&host, &pa, &[], &[]).await;
    clear_session(&pa);
    clear_session(&pb);
    let a = start(&pa).await;
    let general = channel_named(&a, c, "general").await;
    post(&a, general, "first").await;
    post(&a, general, "second").await;

    join_later(&host, &pa, &pb, c).await;
    let b = start(&pb).await;
    // The import's rows show as soon as the core holds them; its outcome is published after (the release run of
    // desktop-gpui-v0.2.0-alpha.16 read the count between the two). Held there, the rows show first every time.
    let counted = b.history().hold_before_outcome();
    channel_named(&b, c, "general").await;
    open(&b, general).await;

    outcome(&a, "SHARED").await;
    let ada = UserId(pa.user_id);
    wait_for(&b, WAIT, "the history Ada shared", |s| {
        ["first", "second"]
            .iter()
            .all(|body| shared_by(s, general, body) == Some(ada))
    })
    .await;
    counted.reached().await;
    counted.release();
    assert_eq!(
        import_outcome(&b, "IMPORTED").await,
        BTreeMap::from([("IMPORTED".to_owned(), 1)]),
        "one envelope, imported once"
    );
    let s = b.state().borrow().clone();
    assert!(
        matches!(
            s.shared_imports.get(&general),
            Some(SharedImport::Done { gaps: 0, .. })
        ),
        "{:?}",
        s.shared_imports.get(&general)
    );
    assert!(
        s.timelines[&general]
            .items
            .iter()
            .all(|i| !i.is_history_gap()),
        "every fingerprinted row came"
    );
}

/// Review of step 3a (I2): Dag wrote in the group DM and left it, and Eir, who is in a server with Dag, comes afterwards.
/// Her device could not read Dag's device list until the history arrives. The import reads it then, though Dag has no leaf
/// in the DM's group, and shows what Dag wrote.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn history_shows_what_somebody_who_left_the_group_wrote() {
    use dilla_client::sync::trust::faults::fail_device_list_reads;
    let (g, lists) = group_dm_with("t3a-left", true, |eir, dag| {
        fail_device_list_reads(eir.device_id, dag.user_id)
    })
    .await;
    let failed = lists.trust_pass_failed(WAIT).await;
    assert!(failed, "eir's device meets dag in the server's channel");
    let epoch = epoch_of(&g.a, g.dm).await;
    participant(&g, "DELETE", g.pd.user_id).await;
    epoch_past(&g.a, g.dm, epoch).await;
    let receives = g.e.history().hold_before_receive();
    add_eir(&g).await;
    outcome(&g.a, "SHARED").await;
    reached(&receives, "the import").await;
    lists.lift();
    receives.release();
    import_outcome(&g.e, "IMPORTED").await;
    let ada = UserId(g.pa.user_id);
    for body in ["said in the group", "said by dag"] {
        let shown = |s: &AppState| shared_by(s, g.dm, body) == Some(ada);
        wait_for(&g.e, WAIT, body, shown).await;
    }
}

/// Review of 11f72b57d (N3): Dag's device list cannot be read when the history comes, nor right after. What Ada wrote shows
/// at once; one line stands for what Dag wrote, also after a restart, for as long as the instance does not answer. The
/// device asks again by itself, and once it has the list the history is whole and in order, though nothing is downloaded
/// again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn history_of_a_sender_whose_list_cannot_be_read_shows_later() {
    use dilla_client::sync::trust::faults::{
        fail_device_list_reads, lose_next_release, release_still_to_lose,
    };
    let (g, lists) = group_dm_with("t3b-unread", true, |eir, dag| {
        fail_device_list_reads(eir.device_id, dag.user_id)
    })
    .await;
    add_eir(&g).await;
    outcome(&g.a, "SHARED").await;
    import_outcome(&g.e, "IMPORTED").await;
    let ada = UserId(g.pa.user_id);
    let of_ada = |s: &AppState| shared_by(s, g.dm, "said in the group") == Some(ada);
    wait_for(&g.e, WAIT, "what Ada wrote", of_ada).await;
    // The opt-ins between the two posts are a gap of their own, before and after.
    assert!(nothing_of(&g.e, g.dm, "said by dag"));
    let gaps_before = gap_seqs(&g.e.state().borrow(), g.dm);
    let waits = |s: &AppState, dm| {
        s.timelines[&dm]
            .items
            .iter()
            .filter(|i| i.is_unchecked_history())
            .count()
    };
    assert_eq!(waits(&g.e.state().borrow(), g.dm), 1, "a line tells of it");
    let GroupDm {
        _host,
        pd,
        pe,
        e,
        dm,
        ..
    } = g;
    drop(e);
    let e = start(&pe).await;
    e.dms().start();
    e.dms().reload().await.unwrap().expect("the DM list");
    e.dms().open(dm).await.unwrap().expect("the DM opens");
    wait_for(&e, WAIT, "what Ada wrote, after the restart", |s| {
        shared_by(s, dm, "said in the group") == Some(ada)
    })
    .await;
    assert!(nothing_of(&e, dm, "said by dag"));
    assert_eq!(waits(&e.state().borrow(), dm), 1);
    // The release after the list is lost as well: the pass pays it at its end.
    lose_next_release(pe.device_id, pd.user_id);
    lists.lift();
    wait_for(&e, WAIT, "what Dag wrote", |s| {
        shared_by(s, dm, "said by dag") == Some(ada)
    })
    .await;
    let s = e.state().borrow().clone();
    let bodies: Vec<&str> = s.timelines[&dm]
        .items
        .iter()
        .map(|i| i.body.as_str())
        .filter(|b| b.starts_with("said"))
        .collect();
    assert_eq!(bodies, ["said in the group", "said by dag"], "in order");
    assert_eq!(gaps_before, gap_seqs(&s, dm), "no gap told of the wait");
    assert_eq!(waits(&s, dm), 0, "the line is gone");
    assert!(
        !release_still_to_lose(pe.device_id, pd.user_id),
        "one was lost"
    );
    assert!(imports(&e).is_empty(), "the bundle was not fetched again");
}

/// Dag wrote in #general between two posts of Ada's and is gone before Bea comes: left the server, or deleted the account.
/// Answers what Bea's timeline then tells, the bodies and the reasons in order.
async fn told_to_a_newcomer(tag: &str, deleted: bool) -> Vec<String> {
    let host = host(tag).await;
    let pa = person(&host, "ada", tag).await;
    let pb = person(&host, "bea", tag).await;
    let pd = person(&host, "dag", tag).await;
    let c = made(&host, &pa, &[&pd], &[]).await;
    for p in [&pa, &pb, &pd] {
        clear_session(p);
    }
    let a = start(&pa).await;
    let d = start(&pd).await;
    let general = channel_named(&a, c, "general").await;
    channel_named(&d, c, "general").await;
    open(&d, general).await;
    post(&a, general, "said by ada").await;
    post(&d, general, "said by dag").await;
    wait_for(&a, WAIT, "what Dag wrote", |s| {
        let items = &s.timelines[&general].items;
        items.iter().any(|i| i.body == "said by dag")
    })
    .await;
    post(&a, general, "said after").await;
    let epoch = epoch_of(&a, general).await;
    let (method, path) = if deleted {
        ("DELETE", "/v1/accounts/me".to_owned())
    } else {
        ("POST", format!("/v1/communities/{}/leave", hex(&c.0)))
    };
    let body = if deleted {
        Some(deletion_proofs(&d, &pd).await)
    } else {
        None
    };
    let gone = d.history().socket_request(method, path, body).await;
    assert_eq!(gone.unwrap().expect("an answer").0, 204, "Dag goes");
    // A leave and, from server 0.7.0, a deletion both have the instance propose the Remove of Dag's device: Bea comes after
    // it is committed.
    epoch_past(&a, general, epoch).await;

    join_later(&host, &pa, &pb, c).await;
    let b = start(&pb).await;
    channel_named(&b, c, "general").await;
    open(&b, general).await;
    outcome(&a, "SHARED").await;
    import_outcome(&b, "IMPORTED").await;
    wait_for(&b, WAIT, "what Ada wrote", |s| {
        shared_by(s, general, "said after") == Some(UserId(pa.user_id))
    })
    .await;
    let s = b.state().borrow().clone();
    s.timelines[&general]
        .items
        .iter()
        .map(|i| {
            if i.is_history_gap() {
                i.reason.clone()
            } else {
                i.body.clone()
            }
        })
        .filter(|told| !told.is_empty())
        .collect()
}

/// Review of 545e3171b (I1): Bea's device meets Dag nowhere, so it can ask for no list of theirs. Where Dag's message was,
/// the timeline says that something was not shared.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_newcomer_is_told_of_what_somebody_who_left_the_server_wrote() {
    let told = told_to_a_newcomer("n3-left", false).await;
    assert_eq!(told, ["said by ada", "E_HISTORY_GAP", "said after"]);
}

/// The same with an account that was deleted. From server 0.7.0 a deletion proposes the Remove of each of its devices, as a
/// leave does (protocol/09 § Accounts and devices): Bea meets Dag nowhere either, and is told of what was not shared. Before,
/// Dag's device stayed in the group until a member removed it, and Bea read its list there.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_newcomer_is_told_of_what_a_deleted_account_wrote() {
    let told = told_to_a_newcomer("n3-deleted", true).await;
    assert_eq!(told, ["said by ada", "E_HISTORY_GAP", "said after"]);
}

/// Where `channel` tells of messages that were not shared.
fn gap_seqs(s: &AppState, channel: ChannelId) -> Vec<Option<u64>> {
    let items = s.timelines[&channel].items.iter();
    items
        .filter(|i| i.is_history_gap() && !i.is_unchecked_history())
        .map(|i| i.seq)
        .collect()
}

/// No row of `channel` with `body` shows, readable or not.
fn nothing_of(client: &Client, channel: ChannelId, body: &str) -> bool {
    let state = client.state();
    let s = state.borrow();
    s.timelines
        .get(&channel)
        .is_none_or(|t| t.items.iter().all(|i| i.body != body))
}

/// The newcomer holds offers to no plaintext at all (a test bound in place of 64 MiB): the owner's real bundle is then
/// larger than the bound, and the newcomer refuses it without downloading a part.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn an_oversized_offer_is_refused_before_download() {
    let tag = "t26-oversized";
    let host = host(tag).await;
    let pa = person(&host, "ada", tag).await;
    let pb = person(&host, "bea", tag).await;
    let c = made(&host, &pa, &[], &[]).await;
    clear_session(&pa);
    clear_session(&pb);
    let a = start(&pa).await;
    let general = channel_named(&a, c, "general").await;
    post(&a, general, "too much for the newcomer").await;

    join_later(&host, &pa, &pb, c).await;
    let b = start(&pb).await;
    b.history().set_import_limit(0);
    channel_named(&b, c, "general").await;
    open(&b, general).await;

    outcome(&a, "SHARED").await;
    let counts = import_outcome(&b, "OVERSIZED").await;
    assert_eq!(counts, BTreeMap::from([("OVERSIZED".to_owned(), 1)]));
    assert_eq!(b.history().parts_fetched(), 0, "nothing was downloaded");
    assert!(nothing_shared(&b, general));
    assert_eq!(
        b.state().borrow().shared_imports.get(&general),
        Some(&SharedImport::Failed("OVERSIZED"))
    );
}

/// Ada's share of Eir's request is stored but not reported done (held), and Eir's import waits before it reads the
/// request. The host's clock then moves past the claim: the request is open again and names no claimant, so Ada is no
/// longer its claimant. Eir's import goes on and ignores Ada's envelope. Answers the group DM, Ada's done hold (Ada's
/// share is still held there) and Eir's counts. The clock jump also trips the instance's liveness sweep, which closes
/// every socket for good: Eir's next READY may unpark the envelope and check it again (`receive::on_ready`, up to
/// `MAX_ATTEMPTS` checks), so it can be ignored more than once.
async fn lapsed_share(tag: &str) -> (GroupDm, dilla_client::features::history::share::Hold) {
    let g = group_dm(tag, true).await;
    let done = g.a.history().hold_before_done();
    let receive = g.e.history().hold_before_receive();
    add_eir(&g).await;
    reached(&done, "Ada's stored share").await;
    reached(&receive, "Eir's import").await;
    tokio::task::block_in_place(|| advance_clock(&g._host, CLAIM_SECONDS + 1));
    receive.release();
    import_outcome(&g.e, "NOT_CLAIMANT").await;
    (g, done)
}

/// Review Focus 2: an envelope whose MLS sender is not the request's claimant (here, a claim that lapsed after the
/// type 7 was stored) is ignored: nothing is downloaded and nothing imported.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn an_envelope_from_a_non_claimant_is_ignored() {
    let (g, done) = lapsed_share("t26-not-claimant").await;
    // A READY after the clock jump may check the parked envelope again; each check ignores it before any download.
    let counts = imports(&g.e);
    assert!(
        counts.keys().all(|k| k == "NOT_CLAIMANT"),
        "every outcome is NOT_CLAIMANT: {counts:?}"
    );
    let ignored = counts.get("NOT_CLAIMANT").copied().unwrap_or(0);
    assert!(
        (1..=3).contains(&ignored),
        "ignored once, or again on a later READY: {counts:?}"
    );
    assert_eq!(g.e.history().parts_fetched(), 0, "nothing was downloaded");
    assert!(nothing_shared(&g.e, g.dm), "nothing was imported");
    // Ada's claim really lapsed: she can no longer report the request done.
    done.release();
    outcome(&g.a, "DONE_FAILED").await;
}

/// After Ada's claim lapsed (her envelope ignored), Dag comes online, claims the open request and shares: his envelope
/// supersedes Ada's unfinished one, Eir imports it, and the rows show Dag as their sharer.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_replacement_claimants_bundle_completes_the_import() {
    let (g, done, _d) = replaced("t26-replacement").await;
    let counts = import_outcome(&g.e, "IMPORTED").await;
    assert_eq!(counts.get("IMPORTED"), Some(&1), "{counts:?}");
    assert!(
        counts
            .keys()
            .all(|k| k == "IMPORTED" || k == "NOT_CLAIMANT"),
        "{counts:?}"
    );
    assert!(matches!(
        g.e.state().borrow().shared_imports.get(&g.dm),
        Some(SharedImport::Done { .. })
    ));
    done.release();
    outcome(&g.a, "DONE_FAILED").await;
}

/// [`lapsed_share`], then Dag comes online, claims the open request (Ada's lapsed claim is open again) and shares, and
/// Eir imports his bundle. Answers the group DM, Ada's done hold and Dag.
async fn replaced(
    tag: &str,
) -> (
    GroupDm,
    dilla_client::features::history::share::Hold,
    Client,
) {
    let (g, done) = lapsed_share(tag).await;
    let d = start(&g.pd).await;
    d.dms().start();
    let counts = outcome(&d, "SHARED").await;
    // Dag's start: the history requests are read on the ready, and the ready's read of the removal feeds may still be
    // in flight when his device answers the open one. Every stored message waits then (`StoredAccess::Wait`), so that
    // answer is parked as REMOVALS_UNREAD and answered again once the read ends. One share, and no other outcome.
    assert_eq!(counts.get("SHARED"), Some(&1), "{counts:?}");
    assert!(
        counts
            .iter()
            .all(|(k, n)| k == "SHARED" || (k == "REMOVALS_UNREAD" && *n == 1)),
        "{counts:?}"
    );
    let dag = UserId(g.pd.user_id);
    wait_for(&g.e, WAIT, "the history Dag shared", |s| {
        shared_by(s, g.dm, "said in the group") == Some(dag)
    })
    .await;
    (g, done, d)
}

/// Review I1: Eir restarts after Dag's bundle superseded Ada's envelope. The core says Dag's import ran, so Ada's
/// envelope is finished without running: nothing is parked, no request is read (on the start's ready or on another),
/// nothing is counted, and no failure is published over the completed import.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_restart_after_a_superseded_import_reads_nothing_again() {
    let (g, done, _d) = replaced("t26-restart").await;
    done.release();
    let GroupDm { e, pe, dm, .. } = g;
    drop(e);
    let e = start(&pe).await;
    let mut stats = e.history().receiver_stats();
    let settled = tokio::time::timeout(WAIT, stats.wait_for(|s| s.finished + s.parked >= 2))
        .await
        .map(|s| s.map(|s| *s));
    let Ok(Ok(settled)) = settled else {
        panic!("Eir never looked at both envelopes: {:?}", *stats.borrow());
    };
    assert_eq!(
        (settled.parked, settled.requests),
        (0, 0),
        "superseded, not retried: {settled:?}"
    );
    let scans = settled.scans;
    ready_again(&e);
    let after = tokio::time::timeout(WAIT, stats.wait_for(|s| s.scans > scans))
        .await
        .map(|s| s.map(|s| *s));
    let Ok(Ok(after)) = after else {
        panic!("no scan after the ready: {:?}", *stats.borrow());
    };
    assert_eq!((after.parked, after.requests), (0, 0), "{after:?}");
    assert!(imports(&e).is_empty(), "{:?}", imports(&e));
    assert!(
        !matches!(
            e.state().borrow().shared_imports.get(&dm),
            Some(SharedImport::Failed(_))
        ),
        "no failure over the completed import"
    );
}

/// What a deletion of `who`'s account sends (protocol/09 § Accounts, from server 0.7.0): the password and a backup code,
/// each proved for this one act (`act` 1) on the session `client` holds, the one the deletion goes on.
async fn deletion_proofs(client: &Client, who: &Person) -> Vec<u8> {
    use dilla_client::testing::host::PASSWORD;
    use dilla_core::cbor::{Encoder, decode_strict};
    let mut proofs = Vec::new();
    for (method, secret) in [(0, PASSWORD), (2, who.backup_codes[0].as_str())] {
        let mut e = Encoder::new();
        e.array(3).uint(method).text(secret).uint(1);
        let path = "/v1/auth/stepup".to_owned();
        let answer = client
            .history()
            .socket_request("POST", path, Some(e.into_vec()))
            .await;
        let (status, answer) = answer.unwrap().expect("an answer");
        assert_eq!(status, 201, "the step-up by method {method}");
        let proof = decode_strict(&answer, |d| {
            d.array(2)?;
            let proof = d.text()?.to_owned();
            d.uint()?;
            Ok(proof)
        });
        proofs.push(proof.expect("a step-up"));
    }
    let mut e = Encoder::new();
    e.array(1).array(2).text(&proofs[0]).text(&proofs[1]);
    e.into_vec()
}
