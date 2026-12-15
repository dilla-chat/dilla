//! Avatars plan Task 8: profile pictures and server icons (wire 9) between real clients and a real dillad (dilla-testhost).
//! A picture set on one client reaches a server's member and a DM's contact; a member who starts later asks for it (op 4) and
//! a device answers (op 5); a removal empties every cache; a stranger gets nothing, and a blob that does not open is marked
//! bad and never fetched again; a new device shows its own picture from the synced record; a server's icon reaches its
//! members and is refused without Manage server; a client that crashed between the confirm and the sends resends on start.
//!
//! Which hook of the client each test covers (the hooks have no unit tests of their own, these are their coverage):
//! - own record delivered when a DM's post is stored (`avatars::runtime::on_posted`):
//!   [`a_picture_reaches_a_server_member_and_a_dm_contact`], [`a_dm_the_owner_never_posted_in_does_not_share_the_picture`];
//! - record delivered when a member is added to a group DM (`dm_members_added`, `dms::reload`):
//!   [`a_member_added_to_a_group_dm_gets_the_picture`];
//! - the late joiner's request (op 4) and the answer (op 5): [`a_late_joiner_gets_it_by_request`];
//! - resend on start (`on_ready`, `recover`): [`a_crash_after_confirm_is_resent_on_start`];
//! - op 54 re-reads and the soundboard's `icon_changed`: the set, remove and icon tests.
//!
//! Needs `target/dilla-testhost` and the WASI core; the tests are `#[ignore]`d:
//! `DILLA_E2E_HOST_DATA_ROOT=/home/thim/.cache/dg/dw cargo test -p dilla-client --test avatars --locked -- --ignored`.
//!
//! Log check: with `DILLA_AVATARS_E2E_IDS=<file>` set, every user, device, community, DM and blob id these tests meet is
//! appended to that file (hex, one per line), never printed, so a `grep` of the run's captured output (`--nocapture`) for
//! each of them must find nothing. The client's and the instance's own log lines reach that output.

use std::sync::Arc;
use std::time::Duration;

use dilla_client::Client;
use dilla_client::features::avatars::{
    AvatarError, AvatarTarget, Cached, Crop, FetchPriority, Picture,
};
use dilla_client::gateway::frames::Value;
use dilla_client::state::avatars::{OwnPicture, PictureRef};
use dilla_client::state::{AppState, ChannelId, CommunityId, ConnectionStatus, UserId};
use dilla_client::testing::host::{
    Host, Person, add_channel_member, advance_clock, clear_session, community_with, get_avatar_as,
    list_avatar_as, second_device, sign_up, start, start_host_logging, wait_for,
};
use dilla_core::assets::{Part, PictureMeta, PictureMime};

const WAIT: Duration = Duration::from_secs(30);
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

/// Appends `ids` (hex) to the file `DILLA_AVATARS_E2E_IDS` names, if any. Never printed.
fn note_ids(ids: impl IntoIterator<Item = String>) {
    let Some(path) = std::env::var_os("DILLA_AVATARS_E2E_IDS") else {
        return;
    };
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .expect("the id file opens");
    for id in ids {
        writeln!(f, "{id}").expect("the id file takes a line");
    }
}

fn note_person(p: &Person) {
    note_ids([hex(&p.user_id), hex(&p.device_id)]);
}

// ---------------------------------------------------------------------------------------------------------------------
// The world.

/// The host (logging at debug, its stderr the test's) with `names` signed up; the first owns a community with a text
/// channel, and `members` of the others join it. The host's clock is moved past the sign-ups: a record is judged by its
/// reference's instance time, which must not be earlier than the uploader's device-list entry.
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
        let c = community_with(&host, owner, "avatars", &joined, &[]);
        advance_clock(&host, 300);
        for p in &people {
            clear_session(p);
        }
        note_ids([hex(&c)]);
        (host, people, CommunityId(c))
    })
    .await
    .unwrap()
}

async fn online(c: &Client) {
    wait_for(c, WAIT, "online", |s| {
        s.connection.status == ConnectionStatus::Online
    })
    .await;
}

/// A started client, online.
async fn up(p: &Person) -> Client {
    let c = start(p).await;
    online(&c).await;
    c
}

/// A started client of a member of `community`, online and in its assets group (the soundboard publishes the community's
/// catalog once the group is held and its list read), so a record sent now is sent into a group everyone holds: a join racing
/// a send is the instance's `E_COMMIT_INVALID`, and a record not sent is owed until the next start.
async fn member(p: &Person, community: CommunityId) -> Client {
    let c = up(p).await;
    // The community's assets group is joined and its catalog read before a test goes on, so a slow or failed join fails
    // here, by name, instead of as a picture that never arrived later.
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while !state(&c).soundboard.catalogs.contains_key(&community) {
        assert!(
            std::time::Instant::now() < deadline,
            "member(): the client never read the server's assets catalog in 30 s (its assets group join did not finish)"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    c
}

fn user(p: &Person) -> UserId {
    UserId(p.user_id)
}

/// A 480 x 360 PNG of gradients, so a crop of it is a picture.
fn png() -> Vec<u8> {
    let img = image::RgbaImage::from_fn(480, 360, |x, y| {
        image::Rgba([(x / 2) as u8, (y / 2) as u8, ((x + y) / 4) as u8, 255])
    });
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png)
        .expect("the PNG encodes");
    out.into_inner()
}

fn crop() -> Crop {
    Crop {
        x: 60,
        y: 0,
        side: 360,
    }
}

/// `c` sets its own picture; answers its blob.
async fn set_own(c: &Client) -> [u8; 32] {
    c.avatars()
        .set_own(png(), crop())
        .await
        .unwrap()
        .expect("the picture is set");
    // The save's answer is the flow's; the snapshot catches up as the publisher runs.
    let s = wait_for(c, WAIT, "the own picture is set", |s| {
        matches!(s.avatars.own, OwnPicture::Set(_))
    })
    .await;
    let OwnPicture::Set(r) = s.avatars.own else {
        panic!("the own picture is set: {:?}", s.avatars.own);
    };
    assert!(r.ready, "the uploader holds its own picture");
    note_ids([hex(&r.blob)]);
    r.blob
}

fn state(c: &Client) -> Arc<AppState> {
    c.state().borrow().clone()
}

fn ready(s: &AppState, who: UserId) -> bool {
    s.avatars.users.get(&who).is_some_and(|r| r.ready)
}

/// `c` wants `who`'s picture as a list row would, and waits until it holds it; answers its record.
async fn sees(c: &Client, who: UserId) -> PictureRef {
    c.avatars()
        .want(AvatarTarget::User(who), FetchPriority::Visible);
    let s = wait_for(c, WAIT, "the picture is held", |s| ready(s, who)).await;
    s.avatars.users[&who]
}

/// The decoded picture of `blob` on `c`, once its decode lands.
async fn decoded(c: &Client, blob: [u8; 32]) -> Arc<Picture> {
    let deadline = std::time::Instant::now() + WAIT;
    loop {
        if let Some(p) = c.avatars().picture(&blob) {
            return p;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the picture never decoded"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn assert_still_256(p: &Arc<Picture>) {
    assert_eq!(
        (p.still.w, p.still.h),
        (256, 256),
        "the decoded still is 256 x 256"
    );
}

/// Waits `QUIET` for `pred` to stay false: a thing that must not happen.
async fn stays_false(c: &Client, what: &str, pred: impl Fn(&AppState) -> bool) {
    let deadline = std::time::Instant::now() + QUIET;
    while std::time::Instant::now() < deadline {
        assert!(!pred(&state(c)), "{what}");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// A DM of `a` with `b`, both clients' DM areas running; answers its channel.
async fn dm_between(a: &Client, b: &Client, with: &Person) -> ChannelId {
    a.dms().start();
    b.dms().start();
    let dm = a
        .dms()
        .open_dm(user(with))
        .await
        .unwrap()
        .expect("the DM opens");
    note_ids([hex(&dm.0)]);
    dm
}

/// Waits until `c` holds a message `body` in `dm`.
async fn has_message(c: &Client, dm: ChannelId, body: &str) {
    wait_for(c, WAIT, "the message", |s| {
        s.timelines
            .get(&dm)
            .is_some_and(|t| t.items.iter().any(|i| i.body == body))
    })
    .await;
}

// ---------------------------------------------------------------------------------------------------------------------
// The tests.

/// Alice sets her picture. Bob (her server) holds it. Carol, who shares only a DM with her, holds none until Alice posts in
/// the DM (Jonas, 2026-12-15: a DM counts only once its owner has posted), and holds it once she does: the own record goes
/// into the DM when her post is stored (`on_posted`). Every holder decodes a 256 x 256 still.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_picture_reaches_a_server_member_and_a_dm_contact() {
    let (_host, people, community) = world("av-reach", &["alice", "bob", "carol"], &["bob"]).await;
    let [alice, bob, carol] = &people[..] else {
        unreachable!()
    };
    let (a, b, c) = (
        member(alice, community).await,
        member(bob, community).await,
        up(carol).await,
    );
    let dm = dm_between(&a, &c, carol).await;
    // Carol's DM list shows Alice before any post: she is wanted, and nothing is held yet.
    c.avatars()
        .want(AvatarTarget::User(user(alice)), FetchPriority::Visible);

    let blob = set_own(&a).await;
    let r = sees(&b, user(alice)).await;
    assert_eq!(r.blob, blob, "the record names the uploaded picture");
    assert_still_256(&decoded(&b, blob).await);

    // Alice has not posted in the DM: it shares nothing with her picture.
    assert!(
        get_avatar_as(&c, alice.user_id, blob).await.is_none(),
        "the instance refuses a DM the owner never posted in"
    );
    assert!(!ready(&state(&c), user(alice)));

    a.dms()
        .send_text(dm, "hello carol".into())
        .await
        .unwrap()
        .expect("the post is queued");
    has_message(&c, dm, "hello carol").await;
    let r = sees(&c, user(alice)).await;
    assert_eq!(r.blob, blob, "the DM contact holds the same picture");
    assert_still_256(&decoded(&c, blob).await);
    assert!(get_avatar_as(&c, alice.user_id, blob).await.is_some());
}

/// Erin opens a DM with Alice and Alice never posts in it: the instance answers Erin's read with its one 404, and Alice's
/// record is not sent to Erin. Once Alice does post, Erin holds the picture (the control: the test could pass).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_dm_the_owner_never_posted_in_does_not_share_the_picture() {
    let (_host, people, _c) = world("av-dm-quiet", &["alice", "erin"], &[]).await;
    let [alice, erin] = &people[..] else {
        unreachable!()
    };
    let (a, e) = (up(alice).await, up(erin).await);
    let blob = set_own(&a).await;
    // Erin opens the DM; Alice's client lists it and opens its group, and sends nothing of class 0.
    let dm = e
        .dms()
        .open_dm(user(alice))
        .await
        .unwrap()
        .expect("the DM opens");
    note_ids([hex(&dm.0)]);
    a.dms().start();
    e.dms().start();
    e.avatars()
        .want(AvatarTarget::User(user(alice)), FetchPriority::Visible);

    assert!(
        get_avatar_as(&e, alice.user_id, blob).await.is_none(),
        "the picture's read is the one 404"
    );
    assert_eq!(
        list_avatar_as(&e, alice.user_id).await,
        Value::Array(Vec::new()).encode(),
        "and her reference list is empty to Erin"
    );
    stays_false(&e, "Alice's record was sent to Erin", |s| {
        s.avatars.users.contains_key(&user(alice))
    })
    .await;

    // The control: Alice posts, and the DM counts.
    a.dms()
        .send_text(dm, "hello erin".into())
        .await
        .unwrap()
        .expect("the post is queued");
    let r = sees(&e, user(alice)).await;
    assert_eq!(r.blob, blob);
}

/// A member whose client starts after the picture was sent never saw the record (the assets group's history is unreadable
/// to a late joiner): it asks for it (op 4) and Alice's own device answers (op 5).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_late_joiner_gets_it_by_request() {
    let (_host, people, community) =
        world("av-late", &["alice", "bob", "dave"], &["bob", "dave"]).await;
    let [alice, bob, dave] = &people[..] else {
        unreachable!()
    };
    let (a, b) = (member(alice, community).await, member(bob, community).await);
    let blob = set_own(&a).await;
    sees(&b, user(alice)).await;

    // Dave joins the assets group only now.
    let d = member(dave, community).await;
    let r = sees(&d, user(alice)).await;
    assert_eq!(r.blob, blob);
    assert_still_256(&decoded(&d, blob).await);
}

/// Alice removes her picture: Bob (server) and Carol (DM) drop the entry, and Bob's cache row for the blob goes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn removal_falls_back_to_initials_everywhere() {
    let (_host, people, community) = world("av-remove", &["alice", "bob", "carol"], &["bob"]).await;
    let [alice, bob, carol] = &people[..] else {
        unreachable!()
    };
    let (a, b, c) = (
        member(alice, community).await,
        member(bob, community).await,
        up(carol).await,
    );
    let dm = dm_between(&a, &c, carol).await;
    a.dms()
        .send_text(dm, "hello".into())
        .await
        .unwrap()
        .expect("queued");
    let blob = set_own(&a).await;
    sees(&b, user(alice)).await;
    sees(&c, user(alice)).await;
    assert!(matches!(b.avatars().cached(&blob), Cached::Plain(_)));

    a.avatars()
        .remove_own()
        .await
        .unwrap()
        .expect("the picture is removed");
    for (who, client) in [("bob", &b), ("carol", &c)] {
        wait_for(client, WAIT, &format!("{who} drops the entry"), |s| {
            !s.avatars.users.contains_key(&user(alice))
        })
        .await;
    }
    wait_for(&a, WAIT, "the own picture is gone", |s| {
        s.avatars.own == OwnPicture::None
    })
    .await;
    // The disk cache is bounded and evicted by use, not by a removal: the row may stay, and nothing shows it.
    assert!(
        get_avatar_as(&b, alice.user_id, blob).await.is_none(),
        "the instance holds no picture any more"
    );
}

/// Erin shares nothing with Alice: her read of the picture is the one 404. And a record that points at a blob that does not
/// open (random bytes where an image should be) is marked bad on Bob's side: the state is not ready (initials), the cache holds
/// the bad mark, and the blob is not fetched again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_stranger_gets_404_and_a_corrupt_blob_falls_back() {
    let (_host, people, community) = world("av-bad", &["alice", "bob", "erin"], &["bob"]).await;
    let [alice, bob, erin] = &people[..] else {
        unreachable!()
    };
    let (a, b, e) = (
        member(alice, community).await,
        member(bob, community).await,
        up(erin).await,
    );

    let blob = set_own(&a).await;
    assert!(
        get_avatar_as(&e, alice.user_id, blob).await.is_none(),
        "a stranger gets 404"
    );
    e.avatars()
        .want(AvatarTarget::User(user(alice)), FetchPriority::Visible);
    stays_false(&e, "a stranger holds a record", |s| {
        s.avatars.users.contains_key(&user(alice))
    })
    .await;
    sees(&b, user(alice)).await;

    // Alice now sets a picture whose bytes are not an image, as a broken or hostile client would.
    let junk: Vec<u8> = (0..400u32).map(|i| (i * 37 + 11) as u8).collect();
    let meta = PictureMeta {
        mime: PictureMime::Png,
        animated: false,
        width: 256,
        height: 256,
        main: Part {
            offset: 0,
            len: junk.len() as u32,
        },
        still: None,
    };
    a.avatars()
        .set_own_made(junk, meta)
        .await
        .unwrap()
        .expect("the instance stores any sealed blob");
    let own = wait_for(
        &a,
        WAIT,
        "the junk picture is Alice's own",
        |s| matches!(s.avatars.own, OwnPicture::Set(r) if r.blob != blob),
    )
    .await;
    let OwnPicture::Set(own) = own.avatars.own else {
        unreachable!()
    };
    assert_ne!(own.blob, blob);
    note_ids([hex(&own.blob)]);
    wait_for(&b, WAIT, "Bob's record names the junk blob", |s| {
        s.avatars
            .users
            .get(&user(alice))
            .is_some_and(|r| r.blob == own.blob)
    })
    .await;
    // Bob fetches it, finds it does not open and marks it bad.
    let deadline = std::time::Instant::now() + WAIT;
    while !b.avatars().is_bad(&own.blob) {
        assert!(
            std::time::Instant::now() < deadline,
            "the blob was never marked bad"
        );
        b.avatars()
            .want(AvatarTarget::User(user(alice)), FetchPriority::Visible);
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert!(
        !ready(&state(&b), user(alice)),
        "the bad picture is not ready: initials"
    );
    assert!(matches!(b.avatars().cached(&own.blob), Cached::Bad));
    // Wanted again and again, it is never fetched (and so never turns ready) until a record names another blob.
    for _ in 0..3 {
        b.avatars()
            .want(AvatarTarget::User(user(alice)), FetchPriority::Own);
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    assert!(b.avatars().is_bad(&own.blob));
    assert!(matches!(b.avatars().cached(&own.blob), Cached::Bad));
    assert!(!ready(&state(&b), user(alice)));
}

/// With sync on, a new device of Alice's account restores `avatar.record` and shows its own picture.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_new_device_shows_its_own_picture_from_the_backup() {
    let (host, mut people, community) = world("av-device", &["alice", "bob"], &["bob"]).await;
    let bob = people.pop().unwrap();
    let mut alice = people.pop().unwrap();
    drop(bob);
    let a = member(&alice, community).await;
    let blob = set_own(&a).await;
    // The settings section carries `avatar.record`: an upload pass runs now.
    let mut reports = a.sync_reports();
    let started = reports.borrow_and_update().uploads_started;
    a.sync_tick_now();
    tokio::time::timeout(WAIT, reports.wait_for(|r| r.uploads > started))
        .await
        .expect("the upload pass ended")
        .unwrap();

    let (d, root) = second_device(&host, &mut alice, "av-device-second").await;
    online(&d).await;
    d.avatars()
        .want(AvatarTarget::User(user(&alice)), FetchPriority::Own);
    let s = wait_for(
        &d,
        WAIT,
        "the new device shows the own picture",
        |s| matches!(s.avatars.own, OwnPicture::Set(r) if r.ready),
    )
    .await;
    let OwnPicture::Set(r) = s.avatars.own else {
        unreachable!()
    };
    assert_eq!(r.blob, blob, "the restored record names the same picture");
    assert_still_256(&decoded(&d, blob).await);
    d.halt();
    drop(d);
    let _ = std::fs::remove_dir_all(root);
}

/// A server's owner sets its icon; a member sees it, and the member's own try is refused (Manage server).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_server_icon_reaches_members_and_is_refused_without_manage_server() {
    let (_host, people, community) = world("av-icon", &["alice", "bob"], &["bob"]).await;
    let [alice, bob] = &people[..] else {
        unreachable!()
    };
    let (a, b) = (member(alice, community).await, member(bob, community).await);
    b.avatars()
        .want(AvatarTarget::Community(community), FetchPriority::Visible);

    a.avatars()
        .set_icon(community, png(), crop())
        .await
        .unwrap()
        .expect("the owner sets the icon");
    let s = wait_for(&b, WAIT, "the member holds the icon", |s| {
        s.avatars.icons.get(&community).is_some_and(|r| r.ready)
    })
    .await;
    let r = s.avatars.icons[&community];
    note_ids([hex(&r.blob)]);
    assert_still_256(&decoded(&b, r.blob).await);

    let refused = b
        .avatars()
        .set_icon(community, png(), crop())
        .await
        .unwrap();
    assert_eq!(
        refused,
        Err(AvatarError::Forbidden),
        "a member may not set the icon"
    );
    let refused = b.avatars().remove_icon(community).await.unwrap();
    assert_eq!(refused, Err(AvatarError::Forbidden), "nor remove it");
    assert!(
        state(&b)
            .avatars
            .icons
            .get(&community)
            .is_some_and(|i| i.blob == r.blob)
    );
}

/// A client crashes after the instance confirmed the picture and before it sent the record anywhere (sends held, as a crash
/// leaves them unsent), then is started again: it sends what it owes on start (`on_ready`, `recover`), and Bob holds the picture.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_crash_after_confirm_is_resent_on_start() {
    let (_host, people, community) = world("av-crash", &["alice", "bob"], &["bob"]).await;
    let [alice, bob] = &people[..] else {
        unreachable!()
    };
    let (a, b) = (member(alice, community).await, member(bob, community).await);
    b.avatars()
        .want(AvatarTarget::User(user(alice)), FetchPriority::Visible);

    a.avatars().hold_sends(true);
    let blob = set_own(&a).await;
    stays_false(&b, "the record left a client that held its sends", |s| {
        ready(s, user(alice))
    })
    .await;
    a.halt();
    drop(a);

    let a = member(alice, community).await;
    let r = sees(&b, user(alice)).await;
    assert_eq!(r.blob, blob, "the restarted client sent the record it owed");
    assert!(matches!(state(&a).avatars.own, OwnPicture::Set(r) if r.blob == blob));
}

/// A group DM that gains a member sends the newcomer the own record again (`dm_members_added`, ruling F5): Alice posts in a
/// group DM with Bob and Carol and her picture reaches them; Erin is added, Alice's DM list reads the change, and Erin holds the
/// picture.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_member_added_to_a_group_dm_gets_the_picture() {
    let (_host, people, _c) = world("av-group", &["alice", "bob", "carol", "erin"], &[]).await;
    let [alice, bob, carol, erin] = &people[..] else {
        unreachable!()
    };
    let (a, b, c, e) = (
        up(alice).await,
        up(bob).await,
        up(carol).await,
        up(erin).await,
    );
    for client in [&a, &b, &c, &e] {
        client.dms().start();
    }
    let dm = a
        .dms()
        .open_group_dm(vec![user(bob), user(carol)])
        .await
        .unwrap()
        .expect("the group DM opens");
    note_ids([hex(&dm.0)]);
    let blob = set_own(&a).await;
    a.dms()
        .send_text(dm, "welcome".into())
        .await
        .unwrap()
        .expect("queued");
    has_message(&b, dm, "welcome").await;
    assert_eq!(sees(&b, user(alice)).await.blob, blob);
    assert_eq!(sees(&c, user(alice)).await.blob, blob);
    e.avatars()
        .want(AvatarTarget::User(user(alice)), FetchPriority::Visible);

    // Erin is added; Alice's DM list reads the grown membership and sends the record again.
    add_channel_member(&a, dm, erin.user_id).await;
    a.dms().reload().await.unwrap().expect("the list reloads");
    let r = sees(&e, user(alice)).await;
    assert_eq!(r.blob, blob, "the newcomer holds the picture");
}
