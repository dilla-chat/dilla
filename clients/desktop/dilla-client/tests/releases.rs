//! Task 21 (releases channel plan): the releases channel end to end, against a real dillad that runs dilla's Bot and
//! serves a signed releases feed of its own (`dilla-testhost` built with `-tags dilla_testhost`: the feed, its throwaway
//! key, `-version` and the `/debug/releases/…` control routes; no test reaches the network).
//!
//! Needs `target/dilla-testhost` (`go build -tags dilla_testhost -o target/dilla-testhost ./cmd/dilla-testhost`),
//! `target/dillabot`, `dilla-bot-core` and the WASI core, like the Bot tests in `tests/bot.rs`.
//!
//! "Nothing more" is never waited out: each such test has the feed publish a later release (a sentinel) and waits for
//! its post. The Bot posts in the order dillad queues, so once the sentinel shows, a post queued before it would have.

use std::path::PathBuf;
use std::time::Duration;

use dilla_client::Client;
use dilla_client::state::channels::ChannelGroupState;
use dilla_client::state::{
    AppState, ChannelId, CommunityId, ConnectionStatus, TimelineItem, TimelineItemState, UserId,
};
use dilla_client::sync::GroupRow;
use dilla_client::sync::trust::faults::fail_device_list_reads;
use dilla_client::testing::host::bot::{cap, enable_bot};
use dilla_client::testing::host::{
    Host, Person, advance_clock, clear_session, community, hex, second_device, sign_up, start,
    start_bot_host_with, wait_for,
};
use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(120);
const NOTES: &str = "## Fixes\n\n- Calls reconnect after a network change.\n\nRead [the upgrade notes](https://dilla.example/docs/upgrade) first.";
const RUNNING: &str = "This server now runs";
const PAGE: &str = "[Release page](https://github.com/dilla-chat/dilla/releases/tag/";

/// A host on `version`, the owner Alice (started, the Bot enabled) and a member Bob, in one community.
struct World {
    host: Host,
    alice: Person,
    bob: Person,
    a: Client,
    c: CommunityId,
    tag: String,
}

async fn world(tag: &str, version: &str) -> World {
    let host = tokio::task::spawn_blocking({
        let (tag, version) = (tag.to_owned(), version.to_owned());
        move || start_bot_host_with(&tag, "127.0.0.1:0", &["-version".to_owned(), version])
    })
    .await
    .unwrap();
    let invite = host.invites.last().unwrap().clone();
    let alice = sign_up(&host, &invite, "alice", "alice", tag).await;
    let bob = sign_up(&host, &invite, "bob", "bob", tag).await;
    let (host, alice, bob, c) = tokio::task::spawn_blocking(move || {
        let c = community(&host, &alice, "Midgard", &[&bob]);
        clear_session(&alice);
        clear_session(&bob);
        (host, alice, bob, c)
    })
    .await
    .unwrap();
    let a = start(&alice).await;
    enable_bot(&a, c, cap::ANNOUNCEMENTS).await;
    World {
        host,
        alice,
        bob,
        a,
        c: CommunityId(c),
        tag: tag.to_owned(),
    }
}

/// POST `path` on the host's control listener with a JSON `body`.
async fn control(host: &Host, path: &str, body: Value) {
    let r = reqwest::Client::new()
        .post(format!("{}{path}", host.control))
        .header("content-type", "application/json")
        .body(body.to_string())
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success(), "{path}: {}", r.status());
}

/// The host's clock, in unix seconds.
async fn now(host: &Host) -> i64 {
    let body = reqwest::get(format!("{}/debug/clock", host.control))
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    serde_json::from_slice::<Value>(&body).unwrap()["now"]
        .as_i64()
        .unwrap()
}

/// A server release's tag: v up to 0.1.x, server-v from 0.2.0 on. It mirrors `ServerTag` in
/// internal/releasefeed/tags.go, which names the running post's tag, and the feed's server tag rules in feed.go.
fn server_tag(version: &str) -> String {
    if version.starts_with("0.0.") || version.starts_with("0.1.") {
        format!("v{version}")
    } else {
        format!("server-v{version}")
    }
}

fn server(version: &str, at: i64, body: &str) -> Value {
    json!({"tag": server_tag(version), "kind": "server", "version": version,
        "title": format!("dilla {version}"), "published_at": at, "body": body})
}

fn desktop(version: &str, at: i64) -> Value {
    json!({"tag": format!("desktop-gpui-v{version}"), "kind": "desktop", "version": version,
        "title": format!("dilla desktop {version}"), "published_at": at, "body": NOTES})
}

/// Signs and serves `releases` as the host's feed.
async fn publish(host: &Host, releases: &[Value]) {
    control(
        host,
        "/debug/releases/feed",
        json!({ "releases": releases }),
    )
    .await;
}

/// The poller fetches the feed now.
async fn wake(host: &Host) {
    control(host, "/debug/releases/wake", json!({})).await;
}

/// The instance stops and starts again on `version`.
async fn restart(host: &Host, version: &str) {
    control(
        host,
        "/debug/releases/restart",
        json!({ "version": version }),
    )
    .await;
}

/// The feed every test starts from: the newest server release 1.2.0 (an older 1.1.0 under it) and desktop 0.9.0.
async fn first_feed(host: &Host) -> Vec<Value> {
    let t = now(host).await;
    let feed = vec![
        server("1.1.0", t - 3 * 86_400, NOTES),
        desktop("0.9.0", t - 2 * 86_400),
        server("1.2.0", t - 86_400, NOTES),
    ];
    publish(host, &feed).await;
    feed
}

/// The owner turns the releases channel on (Server settings → Channels), as the desktop does: one call, which also names
/// the channel as typed. Answers the channel.
async fn turn_on(a: &Client, c: CommunityId, name: &str) -> ChannelId {
    let admin = a.server_admin();
    admin.set_releases(c, true, name).wait().await.expect("on");
    admin
        .load_releases(c)
        .wait()
        .await
        .expect("read")
        .channel
        .expect("the channel")
}

/// The Bot's posts `client` shows in `channel`, oldest first.
fn bot_posts(s: &AppState, channel: ChannelId) -> Vec<TimelineItem> {
    s.timelines
        .get(&channel)
        .map(|t| {
            t.items
                .iter()
                .filter(|i| i.bot && i.state == TimelineItemState::Ok)
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

fn heading(s: &AppState, channel: ChannelId, title: &str) -> Vec<TimelineItem> {
    let head = format!("# {title}\n");
    bot_posts(s, channel)
        .into_iter()
        .filter(|i| i.body.starts_with(&head) || i.body == format!("# {title}"))
        .collect()
}

/// Waits until `client` shows a Bot post headed `title` in `channel`, answering it.
async fn post_titled(client: &Client, channel: ChannelId, title: &str) -> TimelineItem {
    let mut rx = client.state();
    let found = tokio::time::timeout(
        WAIT,
        rx.wait_for(|s| !heading(s, channel, title).is_empty()),
    )
    .await;
    match found {
        Ok(Ok(s)) => heading(&s, channel, title).remove(0),
        _ => panic!(
            "no post of {title}; the channel shows {:?}",
            rows(&client.state().borrow(), channel)
        ),
    }
}

/// What `channel` shows, for a failure: each row's author kind, state, reason and length.
fn rows(s: &AppState, channel: ChannelId) -> Vec<(bool, TimelineItemState, String, usize)> {
    s.timelines
        .get(&channel)
        .map(|t| {
            t.items
                .iter()
                .map(|i| (i.bot, i.state, i.reason.clone(), i.body.len()))
                .collect()
        })
        .unwrap_or_default()
}

/// Joins `person` to `c` by a fresh invite of the owner's.
async fn join(host: &Host, owner: &Person, person: &Person, c: CommunityId) {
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
        let code = ds.create_invite(&c.0, 8, 3600).unwrap();
        let mut ds =
            dilla_testkit::HttpDs::with_session(&public, DeviceId::from_bytes(dev), token).unwrap();
        ds.join_community(&c.0, &code).unwrap();
    })
    .await
    .unwrap();
}

/// A newcomer, Carol, who joins after the channel was turned on; started, with the community listed.
async fn newcomer(w: &World) -> (Person, Client) {
    let invite = w.host.invites.last().unwrap().clone();
    let carol = sign_up(&w.host, &invite, "carol", "carol", &w.tag).await;
    join(&w.host, &w.alice, &carol, w.c).await;
    clear_session(&carol);
    let client = start(&carol).await;
    (carol, client)
}

/// Opens `channel` on `client` once it is listed there, and waits for its group to be active.
async fn opened(client: &Client, channel: ChannelId) {
    wait_for(client, WAIT, "the channel listed", |s| {
        s.channel(channel).is_some()
    })
    .await;
    client
        .open_channel(channel)
        .await
        .unwrap()
        .expect("the channel opens");
    wait_for(client, WAIT, "the group active", |s| {
        s.channel(channel)
            .is_some_and(|ch| ch.group == ChannelGroupState::Active)
    })
    .await;
}

/// The instance's own record of `channel`'s text group (POST /debug/group-state).
struct GroupState {
    epoch: u64,
    /// The head of the group's one sequence of handshakes and messages.
    seq: u64,
    /// The application messages the instance still stores.
    messages: u64,
}

async fn group_state(host: &Host, channel: ChannelId) -> GroupState {
    let r = reqwest::Client::new()
        .post(format!("{}/debug/group-state", host.control))
        .header("content-type", "application/json")
        .body(json!({ "target": hex(&channel.0) }).to_string())
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success(), "group-state: {}", r.status());
    let v: Value = serde_json::from_slice(&r.bytes().await.unwrap()).unwrap();
    let groups = v["groups"].as_array().expect("the groups");
    assert_eq!(groups.len(), 1, "the channel has one open text group");
    let n = |k: &str| groups[0][k].as_u64().unwrap();
    GroupState {
        epoch: n("epoch"),
        seq: n("seq"),
        messages: n("messages"),
    }
}

/// What `client`'s own store holds of `channel`'s text group: its state (2 active, 3 needs a resync), the epoch it is
/// at, and the first sequence number it has not applied.
fn own_group(client: &Client, channel: ChannelId) -> GroupRow {
    let core = client.core_handle();
    let core = core.lock().unwrap();
    GroupRow::decode_all(&core.groups().unwrap())
        .unwrap()
        .into_iter()
        .find(|r| r.kind == 0 && r.target_id == channel.0)
        .expect("the client holds the channel's group")
}

/// Waits until `client` is at the head of `channel`'s group as the instance records it: its row active, at the group's
/// epoch, with every sequence number applied (its own posts' echoes too). Answers the instance's record.
async fn at_head(client: &Client, host: &Host, channel: ChannelId) -> GroupState {
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let head = group_state(host, channel).await;
        let own = own_group(client, channel);
        if own.state == 2 && own.epoch == head.epoch && own.next_seq > head.seq {
            return head;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the client is not at the group's head: state {} at epoch {} with next seq {}; the instance is at epoch {} \
             and seq {}",
            own.state,
            own.epoch,
            own.next_seq,
            head.epoch,
            head.seq
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The fixed `code` of each of the Bot's refused text resyncs, read off its log lines (never the line itself).
fn refusal_codes(lines: &[String]) -> Vec<String> {
    lines
        .iter()
        .map(|l| {
            l.split("\"code\":\"")
                .nth(1)
                .and_then(|rest| rest.split('"').next())
                .unwrap_or("?")
                .to_owned()
        })
        .collect()
}

/// Turning the channel on posts the newest server and the newest desktop release, each a heading, the notes and a
/// named link to its release page, with nobody opening the channel by hand; the older server release is not posted.
/// The name the owner typed is the channel's.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad with its Bot: target/dilla-testhost (-tags dilla_testhost), target/dillabot, dilla-bot-core and the wasi core"]
async fn turning_the_channel_on_posts_the_newest_server_and_desktop_release() {
    let w = world("rel-on", "1.2.0").await;
    first_feed(&w.host).await;
    let channel = turn_on(&w.a, w.c, "release-notes").await;
    let s = wait_for(&w.a, WAIT, "the two release posts", |s| {
        bot_posts(s, channel).len() >= 2
    })
    .await;
    let posts = bot_posts(&s, channel);
    assert_eq!(
        posts.len(),
        2,
        "{:?}",
        posts.iter().map(|p| &p.body).collect::<Vec<_>>()
    );
    for (title, tag) in [
        ("dilla 1.2.0", "server-v1.2.0"),
        ("dilla desktop 0.9.0", "desktop-gpui-v0.9.0"),
    ] {
        let post = posts
            .iter()
            .find(|p| p.body.starts_with(&format!("# {title}\n")))
            .unwrap_or_else(|| panic!("no post headed {title}"));
        assert_eq!(
            post.body,
            format!("# {title}\n\n{NOTES}\n\n{PAGE}{tag})"),
            "the heading, the notes and the named link"
        );
    }
    assert!(
        posts.iter().all(|p| !p.body.contains("1.1.0")),
        "the older release is not posted"
    );
    assert_eq!(
        s.channel(channel).map(|c| c.name.as_str()),
        Some("release-notes"),
        "the typed name is the channel's"
    );
    assert!(
        !s.threads.can_send(channel),
        "the owner's composer is closed"
    );
}

/// A release the feed lists later is posted once, however often the feed is fetched again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad with its Bot: target/dilla-testhost (-tags dilla_testhost), target/dillabot, dilla-bot-core and the wasi core"]
async fn a_new_feed_entry_is_posted_once() {
    let w = world("rel-new", "1.2.0").await;
    let mut feed = first_feed(&w.host).await;
    let channel = turn_on(&w.a, w.c, "releases").await;
    wait_for(&w.a, WAIT, "the two release posts", |s| {
        bot_posts(s, channel).len() >= 2
    })
    .await;

    feed.push(server("1.3.0", now(&w.host).await, NOTES));
    publish(&w.host, &feed).await;
    wake(&w.host).await;
    post_titled(&w.a, channel, "dilla 1.3.0").await;
    // Fetched again, twice: nothing new is queued.
    wake(&w.host).await;
    wake(&w.host).await;

    feed.push(desktop("0.9.1", now(&w.host).await));
    publish(&w.host, &feed).await;
    wake(&w.host).await;
    post_titled(&w.a, channel, "dilla desktop 0.9.1").await;
    let s = w.a.state().borrow().clone();
    assert_eq!(heading(&s, channel, "dilla 1.3.0").len(), 1, "posted once");
    assert_eq!(bot_posts(&s, channel).len(), 4);
}

/// A start on a new version posts "now runs" as a reply to that release's post.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad with its Bot: target/dilla-testhost (-tags dilla_testhost), target/dillabot, dilla-bot-core and the wasi core"]
async fn starting_a_new_version_posts_a_reply_to_its_release() {
    let w = world("rel-upgrade", "1.2.0").await;
    let mut feed = first_feed(&w.host).await;
    let channel = turn_on(&w.a, w.c, "releases").await;
    wait_for(&w.a, WAIT, "the two release posts", |s| {
        bot_posts(s, channel).len() >= 2
    })
    .await;
    feed.push(server("1.3.0", now(&w.host).await, NOTES));
    publish(&w.host, &feed).await;
    wake(&w.host).await;
    let release = post_titled(&w.a, channel, "dilla 1.3.0").await;
    let release_id = release.msg_id.expect("the release post's id");

    restart(&w.host, "1.3.0").await;
    let s = wait_for(&w.a, WAIT, "the running post", |s| {
        bot_posts(s, channel)
            .iter()
            .any(|p| p.body.starts_with(RUNNING))
    })
    .await;
    let running: Vec<_> = bot_posts(&s, channel)
        .into_iter()
        .filter(|p| p.body.starts_with(RUNNING))
        .collect();
    assert_eq!(running.len(), 1);
    assert_eq!(running[0].body, format!("{RUNNING} server-v1.3.0"));
    assert_eq!(
        running[0].reply.as_ref().map(|r| r.msg_id),
        Some(release_id),
        "it answers the release's post"
    );
}

/// A restart on the version already announced posts nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad with its Bot: target/dilla-testhost (-tags dilla_testhost), target/dillabot, dilla-bot-core and the wasi core"]
async fn a_restart_on_the_same_version_posts_nothing() {
    let w = world("rel-same", "1.2.0").await;
    let mut feed = first_feed(&w.host).await;
    let channel = turn_on(&w.a, w.c, "releases").await;
    wait_for(&w.a, WAIT, "the two release posts", |s| {
        bot_posts(s, channel).len() >= 2
    })
    .await;

    restart(&w.host, "1.2.0").await;
    feed.push(desktop("0.9.1", now(&w.host).await));
    publish(&w.host, &feed).await;
    wake(&w.host).await;
    post_titled(&w.a, channel, "dilla desktop 0.9.1").await;
    let s = w.a.state().borrow().clone();
    let bodies: Vec<_> = bot_posts(&s, channel).into_iter().map(|p| p.body).collect();
    assert!(bodies.iter().all(|b| !b.starts_with(RUNNING)), "{bodies:?}");
    assert_eq!(bodies.len(), 3, "{bodies:?}");
}

/// Off and on again: nothing already posted is posted again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad with its Bot: target/dilla-testhost (-tags dilla_testhost), target/dillabot, dilla-bot-core and the wasi core"]
async fn turning_the_channel_off_and_on_posts_nothing_new() {
    let w = world("rel-offon", "1.2.0").await;
    let mut feed = first_feed(&w.host).await;
    let channel = turn_on(&w.a, w.c, "releases").await;
    wait_for(&w.a, WAIT, "the two release posts", |s| {
        bot_posts(s, channel).len() >= 2
    })
    .await;

    let admin = w.a.server_admin();
    admin
        .set_releases(w.c, false, "releases")
        .wait()
        .await
        .expect("off");
    assert_eq!(
        turn_on(&w.a, w.c, "releases").await,
        channel,
        "the same channel"
    );
    feed.push(desktop("0.9.1", now(&w.host).await));
    publish(&w.host, &feed).await;
    wake(&w.host).await;
    post_titled(&w.a, channel, "dilla desktop 0.9.1").await;
    let s = w.a.state().borrow().clone();
    let bodies: Vec<_> = bot_posts(&s, channel).into_iter().map(|p| p.body).collect();
    assert_eq!(bodies.len(), 3, "{bodies:?}");
}

/// A member who joins later gets the posts made before they came, shared by the owner's device (the channel's history
/// depth is All).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad with its Bot: target/dilla-testhost (-tags dilla_testhost), target/dillabot, dilla-bot-core and the wasi core"]
async fn a_newcomer_gets_past_posts_from_an_admins_device() {
    let w = world("rel-newcomer", "1.2.0").await;
    first_feed(&w.host).await;
    let channel = turn_on(&w.a, w.c, "releases").await;
    let s = wait_for(&w.a, WAIT, "the two release posts", |s| {
        bot_posts(s, channel).len() >= 2
    })
    .await;
    let posted: Vec<String> = bot_posts(&s, channel).into_iter().map(|p| p.body).collect();

    let (_carol, c) = newcomer(&w).await;
    opened(&c, channel).await;
    let alice = UserId(w.alice.user_id);
    let mut rx = c.state();
    let shared = tokio::time::timeout(
        WAIT,
        rx.wait_for(|s| {
            let shown = bot_posts(s, channel);
            posted.iter().all(|b| {
                shown
                    .iter()
                    .any(|p| &p.body == b && p.shared_by() == Some(alice))
            })
        }),
    )
    .await;
    if !matches!(shared, Ok(Ok(_))) {
        let s = c.state().borrow().clone();
        panic!(
            "the newcomer shows {:?}; import {:?}; the owner's shares {:?}",
            rows(&s, channel),
            s.shared_imports.get(&channel),
            w.a.state().borrow().diagnostics.history_shares
        );
    }
}

/// Neither a member nor the owner can post there: the composer is closed, and a post sent anyway is refused and never
/// reaches anyone.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad with its Bot: target/dilla-testhost (-tags dilla_testhost), target/dillabot, dilla-bot-core and the wasi core"]
async fn a_member_and_the_owner_cannot_send_there() {
    let w = world("rel-send", "1.2.0").await;
    let mut feed = first_feed(&w.host).await;
    let channel = turn_on(&w.a, w.c, "releases").await;
    wait_for(&w.a, WAIT, "the two release posts", |s| {
        bot_posts(s, channel).len() >= 2
    })
    .await;
    let b = start(&w.bob).await;
    opened(&b, channel).await;
    wait_for(&b, WAIT, "the member knows the channel", |s| {
        s.threads.releases_channels.contains(&channel)
    })
    .await;
    for (who, client) in [("owner", &w.a), ("member", &b)] {
        let s = client.state().borrow().clone();
        assert!(
            !s.threads.can_send(channel),
            "{who}: the composer is closed"
        );
        let text = format!("from the {who}");
        // Sent anyway (a client that ignored the closed composer): the instance refuses it.
        let _ = client.send_text(channel, text.clone()).await.unwrap();
        wait_for(client, WAIT, "the refusal", |s| {
            s.timelines.get(&channel).is_some_and(|t| {
                t.items
                    .iter()
                    .any(|i| i.body == text && i.state == TimelineItemState::Failed)
            })
        })
        .await;
    }
    feed.push(desktop("0.9.1", now(&w.host).await));
    publish(&w.host, &feed).await;
    wake(&w.host).await;
    for client in [&w.a, &b] {
        post_titled(client, channel, "dilla desktop 0.9.1").await;
        let s = client.state().borrow().clone();
        let stored: Vec<_> = s.timelines[&channel]
            .items
            .iter()
            .filter(|i| i.state == TimelineItemState::Ok && !i.bot)
            .map(|i| i.body.clone())
            .collect();
        assert!(stored.is_empty(), "nobody's post was stored: {stored:?}");
    }
}

/// Release notes cut to the Bot's 16 000 bytes show on every device: the owner's, the owner's second device and a
/// newcomer's (each holds the Bot's attestation, so none waits on it); a member's 4 001 bytes are not sent and never
/// shown.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad with its Bot: target/dilla-testhost (-tags dilla_testhost), target/dillabot, dilla-bot-core and the wasi core"]
async fn a_16000_byte_post_is_shown_and_a_members_4001_is_not() {
    let mut w = world("rel-long", "1.2.0").await;
    let mut feed = first_feed(&w.host).await;
    let channel = turn_on(&w.a, w.c, "releases").await;
    wait_for(&w.a, WAIT, "the two release posts", |s| {
        bot_posts(s, channel).len() >= 2
    })
    .await;

    let (a2, root2) = second_device(&w.host, &mut w.alice, &w.tag).await;
    opened(&a2, channel).await;
    let (_carol, c) = newcomer(&w).await;
    opened(&c, channel).await;

    let long: String = (0..1200)
        .map(|i| format!("- change number {i:04} is in this release\n"))
        .collect();
    assert!(long.len() > 20_000);
    feed.push(server("1.3.0", now(&w.host).await, &long));
    publish(&w.host, &feed).await;
    wake(&w.host).await;
    for (who, client) in [("owner", &w.a), ("second device", &a2), ("newcomer", &c)] {
        let post = post_titled(client, channel, "dilla 1.3.0").await;
        assert!(
            post.body.len() > 15_000 && post.body.len() <= 16_000,
            "{who}: {} bytes",
            post.body.len()
        );
        assert!(
            post.body.ends_with(&format!("{PAGE}server-v1.3.0)")),
            "{who}: the link stays"
        );
        assert!(
            post.body
                .contains("The full notes are on the release page."),
            "{who}: the cut is said"
        );
    }

    // A member's 4 001 bytes in #general: refused before anything is sent; their next post shows and it never does.
    let general =
        w.a.state()
            .borrow()
            .channel_named(w.c, "general")
            .map(|c| c.id)
            .expect("general");
    let b = start(&w.bob).await;
    opened(&b, general).await;
    opened(&w.a, general).await;
    let over = "x".repeat(4_001);
    let refused = b
        .send_text(general, over.clone())
        .await
        .unwrap()
        .expect_err("a member's 4 001 bytes are refused before they are sent");
    assert!(
        format!("{refused:?}").contains("E_ENVELOPE_LIMIT"),
        "{refused:?}"
    );
    b.send_text(general, "short".to_owned())
        .await
        .unwrap()
        .expect("a short post is queued");
    let s = wait_for(&w.a, WAIT, "the member's short post", |s| {
        s.timelines
            .get(&general)
            .is_some_and(|t| t.items.iter().any(|i| i.body == "short"))
    })
    .await;
    assert!(
        s.timelines[&general]
            .items
            .iter()
            .all(|i| i.body.len() <= 4_000),
        "the 4 001 bytes never show"
    );
    drop(a2);
    let _ = std::fs::remove_dir_all::<PathBuf>(root2);
}

/// Task 12 (alpha.30): Bob, a member since the community began, signs in on a fresh install after #releases posted
/// notes over 4 000 bytes (cut to the Bot's 16 000). His sign-up device never ran, so the new device holds the only
/// leaf of his: the instance raises a request, Alice shares the channel's history, and the long post shows there as
/// history she shared.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad with its Bot: target/dilla-testhost (-tags dilla_testhost), target/dillabot, dilla-bot-core and the wasi core"]
async fn a_returning_member_on_a_new_device_gets_the_long_release_notes() {
    let mut w = world("rel-returning", "1.2.0").await;
    let long: String = (0..1200)
        .map(|i| format!("- change number {i:04} is in this release\n"))
        .collect();
    assert!(long.len() > 4_000);
    let t = now(&w.host).await;
    publish(
        &w.host,
        &[
            server("1.2.0", t - 86_400, &long),
            desktop("0.9.0", t - 2 * 86_400),
        ],
    )
    .await;
    let channel = turn_on(&w.a, w.c, "releases").await;
    opened(&w.a, channel).await;
    let posted = post_titled(&w.a, channel, "dilla 1.2.0").await;
    assert!(posted.body.len() > 4_000, "{} bytes", posted.body.len());

    let (b, root) = second_device(&w.host, &mut w.bob, &w.tag).await;
    opened(&b, channel).await;
    let post = post_titled(&b, channel, "dilla 1.2.0").await;
    assert_eq!(post.body, posted.body, "the whole post");
    assert_eq!(
        post.shared_by(),
        Some(UserId(w.alice.user_id)),
        "history Alice shared"
    );
    b.halt();
    drop(b);
    let _ = std::fs::remove_dir_all::<PathBuf>(root);
}

/// The owner's #releases looked empty until an unrelated commit (fix/releases-bot-channel-sync): a member device's read
/// of the Bot's signed device list failed (a cold start's rate limit), the trust pass kept the Bot's leaf as read anyway,
/// and the long posts it held stayed unreadable until an epoch change made the pass read it again.
///
/// Here every read of the Bot's list by a member is refused from before its start, and its trust pass's read waits held,
/// so the posts are stored held. Then that one read fails and the refusals end at once, as a rate-limit window ending
/// right after it refused the pass. The posts must show with nothing else done (no toggle, no send, no reconnect), by the
/// first retry of the failed leaf: one minimum backoff step after the only failure, whenever the test gets there.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad with its Bot: target/dilla-testhost (-tags dilla_testhost), target/dillabot, dilla-bot-core and the wasi core"]
async fn a_held_bot_post_shows_once_the_bot_list_reads_again() {
    let w = world("rel-held", "1.2.0").await;
    let bot =
        w.a.state()
            .borrow()
            .bot
            .catalogs
            .get(&w.c)
            .and_then(|c| c.bot_user)
            .expect("the Bot user the owner pinned")
            .0;
    let fault = fail_device_list_reads(w.bob.device_id, bot);
    fault.hold_trust_reads();
    let b = start(&w.bob).await;
    // Notes over 4 000 bytes, as the incident's were: only an attested Bot may send them.
    let long: String = (0..150)
        .map(|i| format!("- change number {i:04} is in this release\n"))
        .collect();
    assert!(long.len() > 4_000);
    let t = now(&w.host).await;
    publish(
        &w.host,
        &[
            server("1.2.0", t - 86_400, &long),
            desktop("0.9.0", t - 2 * 86_400),
        ],
    )
    .await;
    let channel = turn_on(&w.a, w.c, "releases").await;
    wait_for(&w.a, WAIT, "the owner's two release posts", |s| {
        bot_posts(s, channel).len() >= 2
    })
    .await;
    opened(&b, channel).await;
    let held = |s: &AppState| {
        s.timelines.get(&channel).map_or(0, |t| {
            t.items
                .iter()
                .filter(|i| i.state == TimelineItemState::CannotRead)
                .count()
        })
    };
    wait_for(&b, WAIT, "the two release posts held", |s| held(s) >= 2).await;
    assert!(
        bot_posts(&b.state().borrow(), channel).is_empty(),
        "nothing shows while the Bot's list cannot be read"
    );
    assert!(
        fault.trust_read_waiting(WAIT).await,
        "a trust pass of the member waits on the Bot's list"
    );
    assert_eq!(fault.trust_failures(), 0, "no trust read failed yet");

    fault.fail_held_then_lift();
    assert!(
        fault.trust_pass_failed(WAIT).await,
        "the member's trust read of the Bot's list failed"
    );
    let s = wait_for(&b, WAIT, "the two release posts", |s| {
        bot_posts(s, channel).len() >= 2
    })
    .await;
    assert_eq!(held(&s), 0, "{:?}", rows(&s, channel));
    assert_eq!(
        fault.trust_failures(),
        1,
        "released by the first retry after the only failed read"
    );
}

/// Winter follow-ups Task 11 (review finding I5): a Bot pruned past its cursor comes back by itself, through a real
/// instance. Nothing here is faked: the Bot is dillad's supervised Bot with its helper, the delivery service checks the
/// Bot's external commit in its own MLS guest, and the member is a desktop client.
///
///   1. The Bot is a member of the releases channel's group (a Bot channel) and posts there.
///   2. It is stopped, a newcomer joins the group (a commit the Bot never reads), and 31 days pass on the instance's
///      clock. Delivery retention is 30 days whatever the cursors say, so the sweep deletes the log behind the Bot. Its
///      leaf stays. (The 90-day inactivity horizon is no way to get here: its sweep also proposes the Bot's leaf out,
///      and the delivery service then answers a resync E_REMOVE_PENDING, which ends in a re-add.)
///   3. The Bot starts again and its catch-up is answered 410 E_PRUNED,
///   4. so it resyncs its own leaf by external commit,
///   5. which the instance accepts: the group's epoch moves by one.
///   6. The owner's client applies that commit: it is active at the new epoch, and the group gains no second one.
///   7. The Bot posts a release at that epoch, and the owner's client reads it.
///
/// Step 6 is counted, because step 7 does not show it. A client that refuses a commit heals itself: it marks the group
/// as needing a resync and rejoins by an external commit of its own, the Bot follows that, and the post is read all the
/// same. That rejoin is a second epoch, on the instance and in the client's own store. So the owner makes no commit of
/// its own here: it goes offline at the group's head, sequence included (the echo of its own share applied), so its
/// catch-up after the 31 days starts above everything the sweep deleted and it is not pruned itself.
///
/// Step 4 is read off the Bot's log (`Host::bot_text_resyncs`): "bot text group resynced after prune" ends a resync
/// that landed. Step 3 is not asserted by itself. The Bot logs nothing on the 410, and the same line also ends the
/// recovery of a row its helper holds as needing a resync, which needs no 410; the Bot's row is active when it starts
/// here, so the 410 is the only way to the line in its first pass.
///
/// The Bot's clock is the wall clock, so from step 2 on it is 31 days behind the instance's. Nothing on this path
/// compares the two: a session the instance no longer takes is renewed, and the Bot's 90-day KeyPackages are still
/// valid. The Bot's command-key publication is refused meanwhile (its `not_after` has passed on the instance's clock);
/// that is this host's clock, not the resync, and release posts do not need it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad with its Bot: target/dilla-testhost (-tags dilla_testhost), target/dillabot, dilla-bot-core and the wasi core"]
async fn a_pruned_bot_resyncs_its_leaf_and_posts_again() {
    const DAY: u64 = 86_400;
    let w = world("rel-resync", "1.2.0").await;
    let mut feed = first_feed(&w.host).await;
    let channel = turn_on(&w.a, w.c, "releases").await;
    let s = wait_for(&w.a, WAIT, "the two release posts", |s| {
        bot_posts(s, channel).len() >= 2
    })
    .await;
    let posted: Vec<String> = bot_posts(&s, channel).into_iter().map(|p| p.body).collect();
    let joined = group_state(&w.host, channel).await;
    assert!(joined.messages >= 2, "the Bot's posts are stored");

    // The Bot is away. A newcomer joins the channel's group meanwhile: a commit above the Bot's cursor.
    tokio::task::block_in_place(|| w.host.stop_bot());
    let (_carol, c) = newcomer(&w).await;
    opened(&c, channel).await;
    // The owner's device shares the earlier posts with the newcomer, so it has applied the newcomer's commit.
    let alice = UserId(w.alice.user_id);
    wait_for(&c, WAIT, "the owner's share of the earlier posts", |s| {
        let shown = bot_posts(s, channel);
        posted.iter().all(|b| {
            shown
                .iter()
                .any(|p| &p.body == b && p.shared_by() == Some(alice))
        })
    })
    .await;
    c.stop();
    // The owner goes offline for the 31 days at the group's head, the echo of its own share applied. A catch-up reads
    // from the first sequence number not applied, so its own will start above everything the sweep deletes.
    at_head(&w.a, &w.host, channel).await;
    let readies = w.a.state().borrow().connection.readies;
    w.a.disconnect();
    // Nobody is connected now, so the group stays as it is until the Bot returns.
    let away = group_state(&w.host, channel).await;
    assert!(
        away.epoch > joined.epoch && away.seq > joined.seq,
        "the newcomer's join is a commit the Bot has not read: epoch {} to {}, seq {} to {}",
        joined.epoch,
        away.epoch,
        joined.seq,
        away.seq
    );

    // 31 days on the instance's clock, and its sweep: everything stored so far is older than delivery retention.
    tokio::task::block_in_place(|| advance_clock(&w.host, 31 * DAY));
    let pruned = group_state(&w.host, channel).await;
    assert_eq!(
        pruned.messages, 0,
        "the sweep deleted the group's ciphertext"
    );
    assert_eq!(
        (pruned.epoch, pruned.seq),
        (away.epoch, away.seq),
        "no commit landed and nothing was sent: the Bot still holds its leaf at the newcomer's epoch"
    );
    assert_eq!(w.host.bot_text_resyncs().0, 0, "no resync before the prune");

    w.a.reconnect();
    wait_for(&w.a, WAIT, "the owner online again", |s| {
        s.connection.readies > readies && s.connection.status == ConnectionStatus::Online
    })
    .await;
    // The owner is back where it left, which is still the head: it has nothing to catch up and is not pruned itself.
    // Every epoch from here on is somebody's commit after the prune.
    let before = at_head(&w.a, &w.host, channel).await;
    assert_eq!(
        before.epoch, pruned.epoch,
        "the owner came back without a commit of its own"
    );

    // The Bot comes back, meets E_PRUNED in its first pass and resyncs its own leaf.
    tokio::task::block_in_place(|| w.host.start_bot());
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let (landed, refused) = w.host.bot_text_resyncs();
        assert!(
            refused.is_empty(),
            "the Bot's resync was refused: {:?}",
            refusal_codes(&refused)
        );
        if landed > 0 {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the Bot did not resync its pruned group within {WAIT:?}; the group is at epoch {}",
            group_state(&w.host, channel).await.epoch
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    // The owner's client follows the Bot's commit: it comes to rest one epoch on, where the instance is. Had it refused
    // the commit, it would have rejoined by an external commit of its own, which is a second epoch on both sides.
    let deadline = tokio::time::Instant::now() + WAIT;
    let own = loop {
        let own = own_group(&w.a, channel);
        if own.state == 2 && own.epoch > before.epoch {
            break own;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the owner's client did not come to rest after the Bot's resync within {WAIT:?}: state {} at epoch {}; the \
             instance went from epoch {} to {}",
            own.state,
            own.epoch,
            before.epoch,
            group_state(&w.host, channel).await.epoch
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    let resynced = group_state(&w.host, channel).await;
    assert_eq!(
        (own.epoch, resynced.epoch),
        (before.epoch + 1, before.epoch + 1),
        "one commit since the Bot started, the Bot's, and the owner's client applied it (its epoch, then the \
         instance's): a client that refuses the commit resyncs its own leaf, which is one more"
    );

    // The Bot posts again, at the new epoch, and the owner's client reads it.
    feed.push(server("1.3.0", now(&w.host).await, NOTES));
    publish(&w.host, &feed).await;
    wake(&w.host).await;
    let post = post_titled(&w.a, channel, "dilla 1.3.0").await;
    assert_eq!(
        post.body,
        format!("# dilla 1.3.0\n\n{NOTES}\n\n{PAGE}server-v1.3.0)")
    );
    let after = group_state(&w.host, channel).await;
    let own = own_group(&w.a, channel);
    assert_eq!(
        (after.epoch, own.state, own.epoch),
        (resynced.epoch, 2, resynced.epoch),
        "the post was stored and read at the epoch of the Bot's resync: still no second commit"
    );
    assert!(after.messages >= 1, "the instance stored the post");
    // One, because the releases channel's group is the only Bot channel group this world has.
    let (landed, refused) = w.host.bot_text_resyncs();
    assert_eq!(
        (landed, refusal_codes(&refused)),
        (1, vec![]),
        "one resync, none refused"
    );
}
