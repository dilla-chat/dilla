//! Emoji and link previews (wire 10) between real clients and a real dillad (dilla-testhost): a server's custom emoji
//! added by a holder of Manage server reaches its members, inline and as a reaction; a member without it is refused; a
//! removal leaves the name; a member who starts after the adds reads the catalog; a DM holds no server's catalog; the
//! default skin tone and the recent emoji follow the account to its second device; and a sender's link preview reaches
//! the receiver in the message, the receiver fetching nothing.
//!
//! Needs `target/dilla-testhost` and the WASI core; the tests are `#[ignore]`d:
//! `DILLA_E2E_HOST_DATA_ROOT=<a scratch directory> cargo test -p dilla-client --test emoji --locked -- --ignored`.
//!
//! Log check: with `DILLA_EMOJI_E2E_IDS=<file>` set, every user, device, community, channel, emoji and blob id these tests
//! meet (hex), and every emoji name and link they use, is appended to that file, one per line, never printed; a `grep` of
//! the run's captured output (`--nocapture`) for each of them must find nothing. The client's and the instance's own log
//! lines reach that output.
//!
//! What the client cannot show is drawn by the desktop: which fallback a token reads as (`screens::emoji_images`) and
//! which cards a row draws (`screens::messages::previews::shown_previews`). These tests check what reaches the client's
//! state, which is everything those screens read.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use dilla_client::Client;
use dilla_client::features::emoji::EmojiError;
use dilla_client::features::preview::{LinkPreview, LoopbackDouble};
use dilla_client::gateway::frames::Value;
use dilla_client::state::emoji::{CustomEmoji, RecentEntry};
use dilla_client::state::{AppState, ChannelId, CommunityId, ConnectionStatus, MessageId, UserId};
use dilla_client::testing::host::{
    Host, Person, advance_clock, clear_session, community_with, second_device, sign_up, start,
    start_host_logging, wait_for,
};
use dilla_emoji::Tone;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const WAIT: Duration = Duration::from_secs(30);
/// How long an emoji added on one client may take to be ready on another (the spec's bound).
const READY: Duration = Duration::from_secs(10);
/// How long a thing that must not happen is given to happen.
const QUIET: Duration = Duration::from_secs(6);

// ---------------------------------------------------------------------------------------------------------------------
// Logging and the id file.

/// Every log line of this process at info and above (debug for dilla's own crates) on stderr, where the run's captured
/// output keeps it for the log check.
struct StderrLog;

impl log::Log for StderrLog {
    fn enabled(&self, m: &log::Metadata<'_>) -> bool {
        m.level() <= log::Level::Info || m.target().starts_with("dilla")
    }

    fn log(&self, r: &log::Record<'_>) {
        if self.enabled(r.metadata()) {
            eprintln!("[{} {}] {}", r.level(), r.target(), r.args());
        }
    }

    fn flush(&self) {}
}

static LOGGER: StderrLog = StderrLog;

fn init_log() {
    if log::set_logger(&LOGGER).is_ok() {
        log::set_max_level(log::LevelFilter::Debug);
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Appends `items` to the file `DILLA_EMOJI_E2E_IDS` names, if any. Never printed.
fn note(items: impl IntoIterator<Item = String>) {
    let Some(path) = std::env::var_os("DILLA_EMOJI_E2E_IDS") else {
        return;
    };
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .expect("the id file opens");
    for item in items {
        writeln!(f, "{item}").expect("the id file takes a line");
    }
}

fn note_person(p: &Person) {
    note([hex(&p.user_id), hex(&p.device_id)]);
}

// ---------------------------------------------------------------------------------------------------------------------
// The world.

/// The host with `names` signed up; the first owns a community with #general, and `members` of the others join it.
async fn world(
    tag: &'static str,
    names: &[&str],
    members: &[&str],
) -> (Host, Vec<Person>, CommunityId) {
    init_log();
    let host = tokio::task::spawn_blocking(move || start_host_logging(tag, "debug"))
        .await
        .unwrap();
    let invite = host.invites.last().unwrap().clone();
    let mut people = Vec::new();
    for n in names {
        people.push(sign_up(&host, &invite, n, n, tag).await);
    }
    for p in &people {
        note_person(p);
    }
    let members: Vec<String> = members.iter().map(|m| (*m).to_owned()).collect();
    tokio::task::spawn_blocking(move || {
        let (owner, rest) = people.split_first().unwrap();
        let joined: Vec<&Person> = rest
            .iter()
            .filter(|p| members.contains(&p.username))
            .collect();
        let c = community_with(&host, owner, "emoji", &joined, &[]);
        // A record is judged by its reference's instance time, which must not be earlier than the uploader's device entry.
        advance_clock(&host, 300);
        for p in &people {
            clear_session(p);
        }
        note([hex(&c)]);
        (host, people, CommunityId(c))
    })
    .await
    .unwrap()
}

fn state(c: &Client) -> Arc<AppState> {
    c.state().borrow().clone()
}

async fn up(p: &Person) -> Client {
    let c = start(p).await;
    wait_for(&c, WAIT, "online", |s| {
        s.connection.status == ConnectionStatus::Online
    })
    .await;
    c
}

/// A started member of `community`, online and in its assets group (its catalog read): an add sent now reaches it.
async fn member(p: &Person, community: CommunityId) -> Client {
    let c = up(p).await;
    wait_for(&c, WAIT, "the server's assets catalog", |s| {
        s.soundboard.catalogs.contains_key(&community)
    })
    .await;
    c
}

/// #general of `community`, opened on `c`.
async fn general(c: &Client, community: CommunityId) -> ChannelId {
    let s = wait_for(c, WAIT, "#general", |s| {
        s.channel_named(community, "general").is_some()
    })
    .await;
    let ch = s.channel_named(community, "general").unwrap().id;
    c.open_channel(ch).await.unwrap().expect("#general opens");
    note([hex(&ch.0)]);
    ch
}

/// A 96 x 96 PNG of gradients under a disc: an emoji picture the pipeline takes.
fn png() -> Vec<u8> {
    let img = image::RgbaImage::from_fn(96, 96, |x, y| {
        let (dx, dy) = (x as i32 - 48, y as i32 - 48);
        if dx * dx + dy * dy < 30 * 30 {
            image::Rgba([250, 210, 90, 255])
        } else {
            image::Rgba([(x * 2) as u8, (y * 2) as u8, 120, 255])
        }
    });
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png)
        .expect("the PNG encodes");
    out.into_inner()
}

fn catalog(s: &AppState, community: CommunityId) -> &[CustomEmoji] {
    s.emoji
        .catalogs
        .get(&community)
        .map_or(&[][..], Vec::as_slice)
}

fn named<'a>(s: &'a AppState, community: CommunityId, name: &str) -> Option<&'a CustomEmoji> {
    catalog(s, community).iter().find(|e| e.name == name)
}

/// `c` (a holder of Manage server) adds `name`; answers its id once `c`'s own catalog lists it.
async fn add(c: &Client, community: CommunityId, name: &str) -> [u8; 16] {
    note([name.to_owned()]);
    c.emoji()
        .add(community, png(), name.to_owned())
        .await
        .unwrap()
        .expect("the emoji is added");
    let s = wait_for(c, WAIT, "the adder's catalog", |s| {
        named(s, community, name).is_some()
    })
    .await;
    let e = named(&s, community, name).unwrap();
    note([hex(&e.id)]);
    if let Some(blob) = e.ready {
        note([hex(&blob)]);
    }
    e.id
}

/// `c` wants emoji `id` as a drawn row would, and waits until its picture is held; answers its blob.
async fn ready(c: &Client, community: CommunityId, id: [u8; 16], within: Duration) -> [u8; 32] {
    wait_for(c, within, "the catalog lists the emoji", |s| {
        s.emoji.resolve(Some(community), &id).is_some()
    })
    .await;
    c.emoji().want(community, id);
    let s = wait_for(c, within, "the emoji is ready", |s| {
        s.emoji
            .resolve(Some(community), &id)
            .is_some_and(|e| e.ready.is_some())
    })
    .await;
    let blob = s
        .emoji
        .resolve(Some(community), &id)
        .unwrap()
        .ready
        .unwrap();
    note([hex(&blob)]);
    blob
}

fn token(name: &str, id: &[u8; 16]) -> String {
    format!("<:{name}:{}>", hex(id))
}

fn item_of(
    s: &AppState,
    channel: ChannelId,
    id: MessageId,
) -> Option<&dilla_client::state::TimelineItem> {
    s.timelines
        .get(&channel)?
        .items
        .iter()
        .find(|i| i.msg_id == Some(id))
}

/// The custom emoji the core's catalog of `community` holds on `c` (`Core::custom_emoji`'s rows).
fn core_catalog_len(c: &Client, community: CommunityId) -> usize {
    let core = c.core_handle();
    let rows = core
        .lock()
        .unwrap()
        .custom_emoji(&community.0)
        .expect("the catalog reads");
    match Value::decode(&rows) {
        Ok(Value::Array(rows)) => rows.len(),
        _ => panic!("the catalog is an array"),
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Emoji.

/// Alice (the owner) adds an emoji; Bob's catalog has it, its picture ready within 10 s. Bob writes it into a message and
/// reacts with it, and Alice holds both: the token in the body, and one chip of the token with a count of 1.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn an_emoji_added_by_a_manager_shows_inline_and_as_a_reaction() {
    let (_host, people, community) = world("emoji-add", &["alice", "bob"], &["bob"]).await;
    let [alice, bob] = &people[..] else {
        unreachable!()
    };
    let (a, b) = (member(alice, community).await, member(bob, community).await);
    let (ch_a, ch) = (general(&a, community).await, general(&b, community).await);
    assert_eq!(ch_a, ch);

    let id = add(&a, community, "zqparty").await;
    ready(&b, community, id, READY).await;
    let s = state(&b);
    let e = s
        .emoji
        .resolve(Some(community), &id)
        .expect("bob's catalog has it");
    assert_eq!(e.name, "zqparty");
    assert_eq!(e.uploader, UserId(alice.user_id), "the uploader is named");
    assert!(!e.bad);

    let body = format!("we did it {}", token("zqparty", &id));
    let msg = b
        .send_text(ch, body.clone())
        .await
        .unwrap()
        .expect("the post is queued");
    b.reactions()
        .react(ch, msg, &token("zqparty", &id), true)
        .await
        .unwrap()
        .expect("the reaction is queued");
    let s = wait_for(&a, WAIT, "alice holds the message and the chip", |s| {
        item_of(s, ch, msg).is_some_and(|i| i.body == body && !i.reactions.is_empty())
    })
    .await;
    let reactions = &item_of(&s, ch, msg).unwrap().reactions;
    assert_eq!(reactions.len(), 1, "one chip");
    assert_eq!(reactions[0].emoji, token("zqparty", &id));
    assert_eq!(reactions[0].count, 1);
    assert!(!reactions[0].mine);
}

/// Bob, a member without Manage server, cannot add an emoji: Forbidden, and neither client lists one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_member_without_manage_server_is_refused() {
    let (_host, people, community) = world("emoji-refused", &["alice", "bob"], &["bob"]).await;
    let [alice, bob] = &people[..] else {
        unreachable!()
    };
    let (a, b) = (member(alice, community).await, member(bob, community).await);
    note(["zqrefused".to_owned()]);
    let answer = b
        .emoji()
        .add(community, png(), "zqrefused".to_owned())
        .await
        .unwrap();
    assert_eq!(answer, Err(EmojiError::Forbidden));
    tokio::time::sleep(QUIET).await;
    assert!(
        catalog(&state(&a), community).is_empty(),
        "alice lists none"
    );
    assert!(catalog(&state(&b), community).is_empty(), "bob lists none");
    assert_eq!(core_catalog_len(&a, community), 0);
}

/// Alice removes an emoji Bob used: Bob's catalog no longer has it (so his message's token reads as its name, the
/// removed fallback), and his core's catalog row is gone.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn removal_falls_back_to_the_name() {
    let (_host, people, community) = world("emoji-removal", &["alice", "bob"], &["bob"]).await;
    let [alice, bob] = &people[..] else {
        unreachable!()
    };
    let (a, b) = (member(alice, community).await, member(bob, community).await);
    let ch = general(&b, community).await;
    general(&a, community).await;
    let id = add(&a, community, "zqgone").await;
    ready(&b, community, id, READY).await;
    let body = token("zqgone", &id);
    let msg = b
        .send_text(ch, body.clone())
        .await
        .unwrap()
        .expect("the post is queued");

    a.emoji()
        .remove(community, id)
        .await
        .unwrap()
        .expect("the emoji is removed");
    let s = wait_for(&b, WAIT, "bob's catalog drops it", |s| {
        s.emoji.resolve(Some(community), &id).is_none()
    })
    .await;
    assert_eq!(
        item_of(&s, ch, msg).map(|i| i.body.as_str()),
        Some(body.as_str()),
        "the message keeps its token, now unresolved"
    );
    let core = b.core_handle();
    assert!(
        core.lock()
            .unwrap()
            .custom_emoji_of(&community.0, &id)
            .expect("the catalog reads")
            .is_none(),
        "bob's core holds no row of it"
    );
    assert_eq!(core_catalog_len(&b, community), 0);
}

/// Alice adds three emoji before Carol, a member, first starts: Carol's catalog holds all three, from the assets group's
/// state as she joins it, and their pictures are fetched on want.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_late_joiner_gets_the_catalog_from_a_snapshot() {
    let (_host, people, community) =
        world("emoji-late", &["alice", "bob", "carol"], &["bob", "carol"]).await;
    let [alice, bob, carol] = &people[..] else {
        unreachable!()
    };
    let (a, _b) = (member(alice, community).await, member(bob, community).await);
    let mut ids = Vec::new();
    for name in ["zqone", "zqtwo", "zqthree"] {
        ids.push(add(&a, community, name).await);
    }
    let c = member(carol, community).await;
    let s = wait_for(&c, WAIT, "carol's catalog", |s| {
        catalog(s, community).len() == 3
    })
    .await;
    for id in &ids {
        assert!(s.emoji.resolve(Some(community), id).is_some());
    }
    assert_eq!(core_catalog_len(&c, community), 3);
    ready(&c, community, ids[0], WAIT).await;
}

/// Alice writes a server's emoji to Carol in a DM: the token reaches Carol, and no catalog resolves it there (a DM has
/// no community, so the desktop reads it as "custom emoji from another server").
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_dm_shows_a_custom_token_as_its_name() {
    let (_host, people, community) = world("emoji-dm", &["alice", "carol"], &[]).await;
    let [alice, carol] = &people[..] else {
        unreachable!()
    };
    let (a, c) = (member(alice, community).await, up(carol).await);
    let id = add(&a, community, "zqdm").await;
    a.dms().start();
    c.dms().start();
    let dm = a
        .dms()
        .open_dm(UserId(carol.user_id))
        .await
        .unwrap()
        .expect("the DM opens");
    note([hex(&dm.0)]);
    let body = format!("look {}", token("zqdm", &id));
    a.dms()
        .send_text(dm, body.clone())
        .await
        .unwrap()
        .expect("the post is queued");
    let s = wait_for(&c, WAIT, "carol holds the message", |s| {
        s.timelines
            .get(&dm)
            .is_some_and(|t| t.items.iter().any(|i| i.body == body))
    })
    .await;
    assert!(
        s.emoji.catalogs.values().flatten().all(|e| e.id != id),
        "carol holds no catalog with it"
    );
    assert!(
        s.emoji.resolve(None, &id).is_none(),
        "a DM resolves nothing"
    );
}

/// The default skin tone and the recent emoji are the account's: set on one device, they reach the other.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn recents_and_tone_follow_to_a_second_device() {
    let (host, mut people, _community) = world("emoji-sync", &["alice"], &[]).await;
    let alice = &mut people[0];
    let (d2, root) = second_device(&host, alice, "emoji-sync").await;
    let d1 = up(alice).await;
    for client in [&d1, &d2] {
        tokio::time::timeout(WAIT, client.sync_reports().wait_for(|r| r.passes >= 1))
            .await
            .expect("the first fetch ran")
            .unwrap();
    }
    d1.emoji().set_tone(Some(Tone::MediumDark));
    d1.emoji().picked(RecentEntry::Unicode("\u{1F389}".into()));
    d1.emoji().picked(RecentEntry::Unicode("\u{1F44D}".into()));
    d1.sync().settled().await.unwrap();
    let mut reports = d1.sync_reports();
    let started = reports.borrow_and_update().uploads_started;
    d1.sync_tick_now();
    tokio::time::timeout(WAIT, reports.wait_for(|r| r.uploads > started))
        .await
        .expect("the upload pass ended")
        .unwrap();
    let s = wait_for(&d2, WAIT, "the second device follows", |s| {
        s.emoji.tone == Some(Tone::MediumDark) && s.emoji.recent.len() >= 2
    })
    .await;
    assert_eq!(
        s.emoji.recent[..2],
        [
            RecentEntry::Unicode("\u{1F44D}".into()),
            RecentEntry::Unicode("\u{1F389}".into())
        ],
        "newest first"
    );
    drop(d2);
    let _ = std::fs::remove_dir_all(root);
}

// ---------------------------------------------------------------------------------------------------------------------
// Link previews.

/// A loopback HTTPS double for `*.example.com` (the preview tests' certificate): `/story` is a page with a title, a
/// description and an `og:image` of `/picture.png`; `/picture.png` is a PNG. It writes down the path of every request.
struct Double {
    port: u16,
    seen: Arc<Mutex<Vec<String>>>,
}

fn tls_fixture(name: &str) -> Vec<u8> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/preview-tls");
    std::fs::read(dir.join(name)).unwrap()
}

async fn double() -> Double {
    let leaf = rustls::pki_types::CertificateDer::from(tls_fixture("server.der"));
    let key = rustls::pki_types::PrivateKeyDer::Pkcs8(tls_fixture("server.key.der").into());
    let server = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(vec![leaf], key)
    .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(server));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let (acceptor, log) = (acceptor.clone(), log.clone());
            tokio::spawn(async move {
                let Ok(mut tls) = acceptor.accept(tcp).await else {
                    return;
                };
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") && buf.len() < 65_536 {
                    match tls.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    }
                }
                let text = String::from_utf8_lossy(&buf).into_owned();
                let path = text
                    .split("\r\n")
                    .next()
                    .and_then(|l| l.split(' ').nth(1))
                    .unwrap_or("")
                    .to_owned();
                log.lock().unwrap().push(path.clone());
                let (mime, body) = match path.as_str() {
                    "/story" => (
                        "text/html; charset=utf-8",
                        b"<html><head><title>Zq harbour story</title>\
                          <meta name=\"description\" content=\"Zq boats came back at dawn.\">\
                          <meta property=\"og:image\" content=\"/picture.png\"></head><body></body></html>"
                            .to_vec(),
                    ),
                    "/picture.png" => ("image/png", png()),
                    _ => ("text/plain", b"no".to_vec()),
                };
                let status = if mime == "text/plain" {
                    "404 Not Found"
                } else {
                    "200 OK"
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\ncontent-type: {mime}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                );
                let _ = tls.write_all(head.as_bytes()).await;
                let _ = tls.write_all(&body).await;
                let _ = tls.shutdown().await;
            });
        }
    });
    Double { port, seen }
}

/// Alice (previews on) makes the card of a link through the double and sends it with the message; Bob's row carries the
/// card, picture and all. The double saw Alice's two requests (the page, the picture) and nothing after: Bob fetched
/// nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_sender_preview_reaches_the_receiver_without_a_fetch() {
    let (_host, people, community) = world("emoji-preview", &["alice", "bob"], &["bob"]).await;
    let [alice, bob] = &people[..] else {
        unreachable!()
    };
    let (a, b) = (up(alice).await, up(bob).await);
    let ch = general(&a, community).await;
    general(&b, community).await;
    let double = double().await;
    let url = "https://zqnews.example.com/story".to_owned();
    note([url.clone(), "zqnews.example.com".to_owned()]);
    let through = LoopbackDouble {
        port: double.port,
        ca_der: tls_fixture("ca.der"),
    };

    // Off by default: nothing is fetched.
    assert!(!a.previews().enabled());
    let off = a.previews().want_through(url.clone(), &through);
    assert_eq!(*off.borrow(), Some(None), "previews are off");
    a.previews().set_enabled(true);
    let mut rx = a.previews().want_through(url.clone(), &through);
    let card: LinkPreview = tokio::time::timeout(WAIT, rx.wait_for(Option::is_some))
        .await
        .expect("the fetch ends")
        .unwrap()
        .clone()
        .flatten()
        .expect("a card is made");
    assert_eq!(card.url, url);
    assert_eq!(card.title, "Zq harbour story");
    assert!(card.image.is_some(), "the card has its picture");
    assert_eq!(
        *double.seen.lock().unwrap(),
        ["/story", "/picture.png"],
        "the sender's two requests"
    );

    let body = format!("read this {url}");
    let msg = a
        .send_text_with_previews(ch, body.clone(), vec![card.clone()])
        .await
        .unwrap()
        .expect("the post is queued");
    let s = wait_for(&b, WAIT, "bob holds the message", |s| {
        item_of(s, ch, msg).is_some_and(|i| i.body == body)
    })
    .await;
    assert_eq!(
        item_of(&s, ch, msg).unwrap().previews,
        [card],
        "the card rode in the message"
    );
    assert!(!b.previews().enabled(), "bob's previews stay off");
    tokio::time::sleep(QUIET).await;
    assert_eq!(
        double.seen.lock().unwrap().len(),
        2,
        "nothing fetched after the send"
    );
    assert_eq!(
        b.previews().counters(),
        Default::default(),
        "bob fetched nothing"
    );
}

/// A crafted message whose card names a link its body does not hold is accepted and relayed: the card reaches Bob as
/// sent (the client and the core do not match a card to its body), the body Bob holds does not hold the card's link, and
/// Bob fetched nothing for it. Whether such a card is drawn is the desktop's rule, not checked here (`shown_previews`:
/// only a bare link of the body gets its card; tests/messages.rs in dilla-desktop draws it).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_card_whose_url_is_not_in_the_body_is_relayed_as_sent() {
    let (_host, people, community) = world("emoji-crafted", &["alice", "bob"], &["bob"]).await;
    let [alice, bob] = &people[..] else {
        unreachable!()
    };
    let (a, b) = (up(alice).await, up(bob).await);
    let ch = general(&a, community).await;
    general(&b, community).await;
    let url = "https://zqelsewhere.example.com/bait".to_owned();
    note([url.clone()]);
    let crafted = LinkPreview {
        url: url.clone(),
        title: "Zq bait".into(),
        description: String::new(),
        image: None,
    };
    let body = "nothing to see https://zqharmless.example.com/".to_owned();
    note(["https://zqharmless.example.com/".to_owned()]);
    let msg = a
        .send_text_with_previews(ch, body.clone(), vec![crafted.clone()])
        .await
        .unwrap()
        .expect("the post is queued");
    let s = wait_for(&b, WAIT, "bob holds the message", |s| {
        item_of(s, ch, msg).is_some_and(|i| i.body == body)
    })
    .await;
    let item = item_of(&s, ch, msg).unwrap();
    assert_eq!(item.previews, [crafted]);
    assert!(
        !item.body.contains(&url),
        "the card's link is not in the body Bob holds"
    );
    assert_eq!(
        b.previews().counters(),
        Default::default(),
        "bob fetched nothing"
    );
}
