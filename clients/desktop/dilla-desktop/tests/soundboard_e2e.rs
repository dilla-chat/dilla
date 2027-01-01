//! Soundboard plan Task 11: two clients end to end against a real dillad (dilla-testhost with its in-process LiveKit).
//! A sound added on one device reaches the other; a press on one plays on the other's call mix; a member who joins
//! later gets the catalog by snapshot; a moderator's remove empties both caches; a server mute mid-sound and a leave
//! mid-sound stop it. One person's window renames a sound, and the other's window shows and plays it.
//!
//! The listener's media is the desktop's own: a [`MediaSession`] in the real call (LiveKit room and all), with its
//! soundboard sounds played into a recording sink ([`MediaSession::start_with_sink`], the `testing` feature) and its
//! sound events followed by the desktop's [`Player`]. Only the listener runs call media: `dilla_media` routes one live
//! call per process, so every other person here is in the call through its client alone (its plays are messages in
//! the call's group, never media), and the tests hold the process's media slot one at a time. The sink is the session's
//! own, so what it records is the listener's alone.
//!
//! Needs `target/dilla-testhost` and the WASI core; the tests are `#[ignore]`d:
//! `DILLA_E2E_HOST_DATA_ROOT=/var/tmp/dci-1000/dw cargo test -p dilla-desktop --test soundboard_e2e --features testing
//! --locked -- --ignored`.
//!
//! Log check: with `DILLA_SOUNDBOARD_E2E_IDS=<file>` set, every user, device, asset, blob and play id these tests meet
//! is appended to that file (hex, one per line), never printed, so a `grep` of the run's captured output for each of
//! them must find nothing. The desktop's and the client's own log lines reach that output through [`StderrLog`].

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dilla_client::Client;
use dilla_client::calls::CallPhase;
use dilla_client::features::soundboard::clip::canonical_wav;
use dilla_client::features::soundboard::{AssetId, NewSound};
use dilla_client::state::{AppState, ChannelId, CommunityId, UserId};
use dilla_client::testing::host::{
    Host, Person, advance_clock, asset_blobs, clear_session, community_with, second_device,
    sign_up, start, start_sfu_host_logging, wait_for,
};
use dilla_desktop::screens::soundboard;
use dilla_desktop::screens::soundboard::player::{Player, source_of};
use dilla_desktop::screens::voice::session::{
    MediaSession, SOUND_LEAD, THEME_SOURCE, default_sources,
};
use dilla_desktop::screens::voice::{self, TestSoundSink};
use dilla_desktop::screens::voice_settings::sounds;
use dilla_media::playout::{PlayoutSink, Recorder, SinkCall};
use gpui::{TestAppContext, VisualTestContext, WindowId};

#[path = "support/media.rs"]
mod media_slot;
use media_slot::media_slot;
#[path = "support/panel.rs"]
mod panel;

const WAIT: Duration = Duration::from_secs(60);

/// The test clips' sample rate (the canonical clip's).
const RATE: usize = 48_000;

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

/// Appends `ids` (hex) to the file `DILLA_SOUNDBOARD_E2E_IDS` names, if any. Never printed.
fn note_ids(ids: impl IntoIterator<Item = String>) {
    let Some(path) = std::env::var_os("DILLA_SOUNDBOARD_E2E_IDS") else {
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

/// Notes the community's blob ids, read from its reference list (`GET …/assets?kind=0`, a socket route) as `client`.
async fn note_blobs(client: &Client, community: CommunityId) {
    let blobs = asset_blobs(client, community).await;
    assert!(!blobs.is_empty(), "the reference list names a blob");
    note_ids(blobs.iter().map(|b| hex(b)));
}

// ---------------------------------------------------------------------------------------------------------------------
// The world.

/// A machine with no audio device: the listener's call runs listen-only, and its sounds go to the recording sink.
struct NoAudio;

impl dilla_media::devices::AudioHost for NoAudio {
    fn list(&self) -> dilla_media::devices::DeviceList {
        dilla_media::devices::DeviceList::default()
    }

    fn open_input(
        &self,
        _: Option<&dilla_media::devices::DeviceId>,
        _: dilla_media::devices::InputSink,
        _: dilla_media::devices::OnLost,
    ) -> Result<Box<dyn dilla_media::devices::Running>, dilla_media::MediaError> {
        Err(dilla_media::MediaError::Audio("no microphone".into()))
    }

    fn open_output(
        &self,
        _: Option<&dilla_media::devices::DeviceId>,
        _: dilla_media::devices::OutputSource,
        _: dilla_media::devices::OnLost,
    ) -> Result<Box<dyn dilla_media::devices::Running>, dilla_media::MediaError> {
        Err(dilla_media::MediaError::Audio("no speaker".into()))
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap()
}

/// A sound of `ms` milliseconds: a steady tone, already canonical.
fn sound(name: &str, ms: usize) -> NewSound {
    let samples: Vec<i16> = (0..ms * RATE / 1000)
        .map(|i| if (i / 50) % 2 == 0 { 4000 } else { -4000 })
        .collect();
    NewSound {
        clip: canonical_wav(&samples),
        name: name.to_owned(),
        icon: "🔔".to_owned(),
        duration_ms: u32::try_from(ms).unwrap(),
    }
}

/// The host, with `names` signed up; the first owns the community `sounds` (a voice channel `room`), every other one
/// is a member. The instance logs at debug level (its stderr is the test's), so the log check reads all it says. The
/// host is `start_sfu_host`'s, whose call starts name its own listener as the LiveKit URL, so the listener's media
/// reaches the SFU. The host's clock is moved past the sign-ups: an add is judged by its reference's instance time, which
/// must not be earlier than the uploader's device-list entry (the strict rule, no skew window).
async fn world(tag: &'static str, names: &[&str]) -> (Host, Vec<Person>, CommunityId) {
    let host = tokio::task::spawn_blocking(move || start_sfu_host_logging(tag, "debug"))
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
    tokio::task::spawn_blocking(move || {
        let (owner, members) = people.split_first().unwrap();
        let members: Vec<&Person> = members.iter().collect();
        let c = community_with(&host, owner, "sounds", &members, &[(1, "room", None)]);
        advance_clock(&host, 300);
        for p in &people {
            clear_session(p);
        }
        (host, people, CommunityId(c))
    })
    .await
    .unwrap()
}

/// Waits until `c` publishes `community`'s catalog (its assets group held and its list read).
async fn catalog_read(c: &Client, community: CommunityId) {
    wait_for(c, WAIT, "the catalog is read", |s| {
        s.soundboard.catalogs.contains_key(&community)
    })
    .await;
}

/// Waits until `c` lists `asset` in `community` with its clip cached.
async fn cached(c: &Client, community: CommunityId, asset: AssetId) {
    wait_for(c, WAIT, "the sound is listed and cached", |s| {
        s.soundboard
            .catalogs
            .get(&community)
            .is_some_and(|k| k.entries.iter().any(|e| e.asset == asset && e.cached))
    })
    .await;
    assert!(c.soundboard().clip(asset).is_some(), "the clip is held");
}

async fn room(c: &Client, community: CommunityId) -> ChannelId {
    let s = wait_for(c, WAIT, "the room is listed", |s| {
        s.channel_named(community, "room").is_some()
    })
    .await;
    s.channel_named(community, "room").unwrap().id
}

async fn join(c: &Client, voice: ChannelId) {
    c.voice()
        .join(voice)
        .await
        .unwrap()
        .expect("the join lands");
    wait_for(c, WAIT, "in the call", |s| {
        s.voice.call.phase == CallPhase::In
    })
    .await;
}

/// Waits until `c` sees `user` in its call's roster (it holds their keys).
async fn sees(c: &Client, user: UserId) {
    wait_for(c, WAIT, "the other is keyed in the call", |s| {
        s.voice.call.roster.iter().any(|r| r.0 == user)
    })
    .await;
}

/// The listener's media: a session in `client`'s calls whose sounds play into a recording sink, and the desktop's
/// player following `client`'s sound events into it.
struct Listener {
    player: Option<Player>,
    session: Option<MediaSession>,
    rec: Recorder,
}

impl Listener {
    fn start(client: &Client) -> Listener {
        let (sink, rec) = PlayoutSink::recording();
        let session =
            MediaSession::start_with_sink(client, default_sources(), Arc::new(NoAudio), sink)
                .expect("the media session starts");
        let player = Player::start(client, &session);
        Listener {
            player: Some(player),
            session: Some(session),
            rec,
        }
    }

    /// Samples pushed for `source` so far.
    fn pushed(&self, source: &str) -> usize {
        self.rec
            .calls()
            .iter()
            .map(|c| match c {
                SinkCall::Push { source: s, samples } if s == source => *samples,
                _ => 0,
            })
            .sum()
    }

    fn removed(&self, source: &str) -> bool {
        self.rec
            .calls()
            .iter()
            .any(|c| matches!(c, SinkCall::Remove(s) if s == source))
    }

    fn grouped(&self, source: &str) -> bool {
        self.rec.calls().iter().any(
            |c| matches!(c, SinkCall::Group { source: s, group } if s == source && group == "soundboard"),
        )
    }

    /// Polls until `pred` holds, or fails naming `what`.
    fn until(&self, what: &str, within: Duration, pred: impl Fn(&Listener) -> bool) {
        let deadline = Instant::now() + within;
        while !pred(self) {
            assert!(Instant::now() < deadline, "{what}: never");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        // The player stops following before its session goes, as the voice area drops them.
        self.player = None;
        self.session = None;
    }
}

/// Waits until the listener's media has taken up its call and its sound feeder runs, so a play that arrives finds it:
/// the soundboard slider is nudged until its gain reaches the sink (a sound command outside a call is dropped).
fn media_up(listener: &Listener, c: &Client) {
    let deadline = Instant::now() + WAIT;
    let mut low = true;
    loop {
        c.soundboard().set_volume(if low { 99 } else { 100 });
        low = !low;
        std::thread::sleep(Duration::from_millis(200));
        if listener
            .rec
            .calls()
            .iter()
            .any(|x| matches!(x, SinkCall::Gain { group, .. } if group == "soundboard"))
        {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the listener's media never took up the call"
        );
    }
}

fn state(c: &Client) -> Arc<AppState> {
    c.state().borrow().clone()
}

// ---------------------------------------------------------------------------------------------------------------------
// The tests.

/// A adds a sound; B, online, has it in its catalog with its clip; A's press plays on B's call mix as `sound:<A>`, in
/// the soundboard gain group, every sample of the clip, and the source is freed when it has played out.
#[test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
fn a_adds_b_online_sees_it_and_hears_a_press() {
    init_log();
    let _slot = media_slot();
    let rt = runtime();
    let (_host, people, c) = rt.block_on(world("sbe-press", &["alice", "bob"]));
    let (alice, bob) = (&people[0], &people[1]);
    let (a, b) = rt.block_on(async { tokio::join!(start(alice), start(bob)) });
    a.voice().start();
    b.voice().start();
    rt.block_on(async { tokio::join!(catalog_read(&a, c), catalog_read(&b, c)) });
    let listener = Listener::start(&b);

    const MS: usize = 1_500;
    let asset = rt
        .block_on(a.soundboard().add(c, sound("bell", MS)))
        .expect("the add lands");
    note_ids([hex(&asset.0)]);
    rt.block_on(cached(&b, c, asset));
    rt.block_on(note_blobs(&a, c));
    let entry = state(&b).soundboard.catalogs[&c]
        .entries
        .iter()
        .find(|e| e.asset == asset)
        .cloned()
        .unwrap();
    assert_eq!(
        (entry.name.as_str(), entry.uploader),
        ("bell", UserId(alice.user_id))
    );

    rt.block_on(async {
        let voice = room(&a, c).await;
        room(&b, c).await;
        join(&a, voice).await;
        join(&b, voice).await;
        // Both ways: alice's play is built under her call's gate, which holds bob's leaf pending until his device list
        // is read (and seals for the epoch of his join only once she has applied it); her roster names him after both.
        sees(&b, UserId(alice.user_id)).await;
        sees(&a, UserId(bob.user_id)).await;
    });
    media_up(&listener, &b);
    let play = rt
        .block_on(a.soundboard().play(asset))
        .expect("the play lands");
    note_ids([hex(&play.0)]);

    let source = source_of(UserId(alice.user_id));
    let samples = MS * RATE / 1000;
    listener.until("B plays the whole clip as sound:<A>", WAIT, |l| {
        l.pushed(&source) >= samples
    });
    assert!(
        listener.grouped(&source),
        "the sound is in the soundboard gain group"
    );
    assert_eq!(
        listener.pushed(&source),
        samples,
        "every sample once, none more"
    );
    listener.until("the played-out source is freed", WAIT, |l| {
        l.removed(&source)
    });
    // Only A's sound: the listener's own user never played anything.
    assert_eq!(listener.pushed(&source_of(UserId(bob.user_id))), 0);

    drop(listener);
    drop(rt);
    drop((a, b));
}

/// B joins the community after A added a sound: B's device gets no Add from the instance, joins the assets group by
/// external commit and gets the catalog from A's device's snapshot, entry and clip; a second device of B's, enrolled
/// after that, gets it the same way.
#[test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
fn b_joins_later_and_gets_the_snapshot() {
    init_log();
    let rt = runtime();
    let tag = "sbe-join";
    let (host, people, c) = rt.block_on(world(tag, &["alice"]));
    let alice = &people[0];
    let invite = host.invites.last().unwrap().clone();
    let mut bob = rt.block_on(sign_up(&host, &invite, "bob", "bob", tag));
    note_person(&bob);
    let a = rt.block_on(start(alice));
    rt.block_on(catalog_read(&a, c));
    let asset = rt
        .block_on(a.soundboard().add(c, sound("chime", 400)))
        .expect("the add lands");
    note_ids([hex(&asset.0)]);
    rt.block_on(note_blobs(&a, c));

    // Bob joins the community now, after the add, with an invite of alice's.
    {
        use dilla_core::ids::DeviceId;
        let mut owner = dilla_testkit::HttpDs::with_session(
            &host.public,
            DeviceId::from_bytes(alice.device_id),
            alice.token.clone(),
        )
        .unwrap();
        let code = owner.create_invite(&c.0, 8, 3600).unwrap();
        let mut ds = dilla_testkit::HttpDs::with_session(
            &host.public,
            DeviceId::from_bytes(bob.device_id),
            bob.token.clone(),
        )
        .unwrap();
        ds.join_community(&c.0, &code).unwrap();
        // His device list's entry is dated by the wall clock: the host's clock passes it before anything is added.
        advance_clock(&host, 300);
    }
    clear_session(&bob);
    let b = rt.block_on(start(&bob));
    rt.block_on(cached(&b, c, asset));
    let s = state(&b);
    let k = &s.soundboard.catalogs[&c];
    assert!(k.complete, "the snapshot completes the catalog");
    assert_eq!(k.entries.len(), 1);
    assert_eq!(k.entries[0].name, "chime");

    drop(b);
    clear_session(&bob);
    let d = rt.block_on(second_device(&host, &mut bob, tag));
    // Bob's second device is a device of this run too: the log check looks for its id.
    let s = rt.block_on(wait_for(&d, WAIT, "the second device's id", |s| {
        s.account.device_id.is_some()
    }));
    note_ids([hex(&s.account.device_id.expect("a device id").0)]);
    rt.block_on(cached(&d, c, asset));
    drop(rt);
    drop((a, d));
}

/// B adds a sound; A, holding Manage sounds, removes it: the entry and the cached clip are gone on both devices, the
/// favourite A had set with it, and the reference count is 0.
#[test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
fn a_moderator_removes_it_and_both_caches_are_gone() {
    init_log();
    let rt = runtime();
    let (_host, people, c) = rt.block_on(world("sbe-remove", &["alice", "bob"]));
    let (alice, bob) = (&people[0], &people[1]);
    let (a, b) = rt.block_on(async { tokio::join!(start(alice), start(bob)) });
    rt.block_on(async { tokio::join!(catalog_read(&a, c), catalog_read(&b, c)) });
    let asset = rt
        .block_on(b.soundboard().add(c, sound("gong", 400)))
        .expect("the add lands");
    note_ids([hex(&asset.0)]);
    rt.block_on(note_blobs(&b, c));
    rt.block_on(async { tokio::join!(cached(&a, c, asset), cached(&b, c, asset)) });
    a.soundboard().set_favourite(c, asset, true);
    rt.block_on(wait_for(&a, WAIT, "the favourite is set", |s| {
        s.soundboard.catalogs[&c]
            .entries
            .iter()
            .any(|e| e.asset == asset && e.favourite)
    }));
    rt.block_on(a.soundboard().remove(c, asset))
        .expect("the remove lands");
    for (who, client) in [("alice", &a), ("bob", &b)] {
        rt.block_on(wait_for(
            client,
            WAIT,
            &format!("{who} drops the entry"),
            |s| {
                s.soundboard
                    .catalogs
                    .get(&c)
                    .is_some_and(|k| k.entries.iter().all(|e| e.asset != asset) && k.live_refs == 0)
            },
        ));
        assert!(
            client.soundboard().clip(asset).is_none(),
            "{who}'s clip store has it no more"
        );
    }
    drop(rt);
    drop((a, b));
}

/// Carol plays a long sound in the call; alice (a moderator) server-mutes her mid-sound: bob's call mix drops carol's
/// sound at once, long before it would have played out.
#[test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
fn a_server_mute_mid_sound_stops_it_on_b() {
    init_log();
    let _slot = media_slot();
    let rt = runtime();
    let (_host, people, c) = rt.block_on(world("sbe-mute", &["alice", "bob", "carol"]));
    let (alice, bob, carol) = (&people[0], &people[1], &people[2]);
    let (a, b, k) = rt.block_on(async { tokio::join!(start(alice), start(bob), start(carol)) });
    for x in [&a, &b, &k] {
        x.voice().start();
    }
    rt.block_on(async {
        tokio::join!(
            catalog_read(&a, c),
            catalog_read(&b, c),
            catalog_read(&k, c)
        )
    });
    let listener = Listener::start(&b);
    const MS: usize = 9_000;
    let asset = rt
        .block_on(a.soundboard().add(c, sound("drone", MS)))
        .expect("the add lands");
    note_ids([hex(&asset.0)]);
    rt.block_on(note_blobs(&a, c));
    rt.block_on(async { tokio::join!(cached(&b, c, asset), cached(&k, c, asset)) });
    rt.block_on(async {
        let voice = room(&b, c).await;
        room(&k, c).await;
        join(&k, voice).await;
        join(&b, voice).await;
        // Both ways: carol's play is built under her call's gate, and her roster names bob once it has keyed his leaf.
        sees(&b, UserId(carol.user_id)).await;
        sees(&k, UserId(bob.user_id)).await;
    });
    media_up(&listener, &b);
    let play = rt
        .block_on(k.soundboard().play(asset))
        .expect("the play lands");
    note_ids([hex(&play.0)]);
    let source = source_of(UserId(carol.user_id));
    listener.until("B starts carol's sound", WAIT, |l| l.pushed(&source) > 0);
    let started = Instant::now();

    rt.block_on(
        a.voice_moderation()
            .set(c, UserId(carol.user_id), true, false),
    )
    .unwrap()
    .expect("the server mute lands");
    listener.until("the mute stops carol's sound on B", WAIT, |l| {
        l.removed(&source)
    });
    let pushed = listener.pushed(&source);
    assert!(
        pushed < MS * RATE / 1000,
        "stopped mid-sound: {pushed} of {} samples went out",
        MS * RATE / 1000
    );
    assert!(
        started.elapsed() < Duration::from_millis(MS as u64),
        "stopped before it would have played out"
    );
    // Nothing more of it is fed after the stop.
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(listener.pushed(&source), pushed, "no frame after the stop");

    drop(listener);
    drop(rt);
    drop((a, b, k));
}

/// Task 9's carry, through a real call: bob leaves the call while alice's sound plays; his call mix drops the sound
/// as the call ends, and no frame of it is fed afterwards.
#[test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
fn leaving_the_call_stops_a_playing_sound() {
    init_log();
    let _slot = media_slot();
    let rt = runtime();
    let (_host, people, c) = rt.block_on(world("sbe-leave", &["alice", "bob"]));
    let (alice, bob) = (&people[0], &people[1]);
    let (a, b) = rt.block_on(async { tokio::join!(start(alice), start(bob)) });
    a.voice().start();
    b.voice().start();
    rt.block_on(async { tokio::join!(catalog_read(&a, c), catalog_read(&b, c)) });
    let listener = Listener::start(&b);
    const MS: usize = 9_000;
    let asset = rt
        .block_on(a.soundboard().add(c, sound("hum", MS)))
        .expect("the add lands");
    note_ids([hex(&asset.0)]);
    rt.block_on(note_blobs(&a, c));
    rt.block_on(cached(&b, c, asset));
    rt.block_on(async {
        let voice = room(&a, c).await;
        room(&b, c).await;
        join(&a, voice).await;
        join(&b, voice).await;
        // Both ways: alice's play is built under her call's gate, which holds bob's leaf pending until his device list
        // is read (and seals for the epoch of his join only once she has applied it); her roster names him after both.
        sees(&b, UserId(alice.user_id)).await;
        sees(&a, UserId(bob.user_id)).await;
    });
    media_up(&listener, &b);
    let play = rt
        .block_on(a.soundboard().play(asset))
        .expect("the play lands");
    note_ids([hex(&play.0)]);
    let source = source_of(UserId(alice.user_id));
    listener.until("B starts alice's sound", WAIT, |l| l.pushed(&source) > 0);
    let started = Instant::now();

    rt.block_on(b.voice().leave())
        .unwrap()
        .expect("the leave lands");
    listener.until("the leave stops the sound on B", WAIT, |l| {
        l.removed(&source)
    });
    let pushed = listener.pushed(&source);
    assert!(
        pushed < MS * RATE / 1000,
        "stopped mid-sound: {pushed} of {} samples went out",
        MS * RATE / 1000
    );
    assert!(started.elapsed() < Duration::from_millis(MS as u64));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(listener.pushed(&source), pushed, "no frame after the leave");

    drop(listener);
    drop(rt);
    drop((a, b));
}

/// Alice's sound plays on bob's call mix; carol joins, and alice stops it the moment she does. Alice's call gate may
/// still hold carol's leaf pending, or the stop be sealed for the epoch before her join: the stop is built again once
/// per cause, so it lands and bob's mix drops the sound long before it would have played out.
#[test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
fn a_stop_just_after_a_join_stops_the_sound() {
    init_log();
    let _slot = media_slot();
    let rt = runtime();
    let (_host, people, c) = rt.block_on(world("sbe-stop", &["alice", "bob", "carol"]));
    let (alice, bob, carol) = (&people[0], &people[1], &people[2]);
    let (a, b, k) = rt.block_on(async { tokio::join!(start(alice), start(bob), start(carol)) });
    for x in [&a, &b, &k] {
        x.voice().start();
    }
    rt.block_on(async {
        tokio::join!(
            catalog_read(&a, c),
            catalog_read(&b, c),
            catalog_read(&k, c)
        )
    });
    let listener = Listener::start(&b);
    const MS: usize = 9_000;
    let asset = rt
        .block_on(a.soundboard().add(c, sound("drone", MS)))
        .expect("the add lands");
    note_ids([hex(&asset.0)]);
    rt.block_on(note_blobs(&a, c));
    rt.block_on(cached(&b, c, asset));
    let voice = rt.block_on(async {
        let voice = room(&a, c).await;
        room(&b, c).await;
        room(&k, c).await;
        join(&a, voice).await;
        join(&b, voice).await;
        sees(&b, UserId(alice.user_id)).await;
        sees(&a, UserId(bob.user_id)).await;
        voice
    });
    media_up(&listener, &b);
    let play = rt
        .block_on(a.soundboard().play(asset))
        .expect("the play lands");
    note_ids([hex(&play.0)]);
    let source = source_of(UserId(alice.user_id));
    listener.until("B starts alice's sound", WAIT, |l| l.pushed(&source) > 0);
    let started = Instant::now();

    rt.block_on(join(&k, voice));
    rt.block_on(a.soundboard().stop()).expect("the stop lands");
    listener.until("the stop ends the sound on B", WAIT, |l| l.removed(&source));
    assert!(
        started.elapsed() < Duration::from_millis(MS as u64),
        "stopped before it would have played out"
    );

    drop(listener);
    drop(rt);
    drop((a, b, k));
}

/// About theme A4 (2026-12-20), through the session's real wiring: the call's loop watches the app's loop and moves
/// it into bob's call mix as `about-theme` (the echo canceller's render reference) at the same position; the leave
/// gives it back to the sounds player, still the same loop, and nothing more of it reaches the call's mix.
#[test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
fn the_about_theme_moves_into_the_call_mix_and_back() {
    init_log();
    let _slot = media_slot();
    let rt = runtime();
    let (_host, people, c) = rt.block_on(world("sbe-theme", &["alice", "bob"]));
    let (alice, bob) = (&people[0], &people[1]);
    let (a, b) = rt.block_on(async { tokio::join!(start(alice), start(bob)) });
    a.voice().start();
    b.voice().start();
    rt.block_on(async { tokio::join!(catalog_read(&a, c), catalog_read(&b, c)) });
    let listener = Listener::start(&b);

    // The sounds player on a machine with no speaker: it still takes its frames every 10 ms.
    sounds::set_host(Arc::new(NoAudio));
    let id = sounds::start_loop(Arc::from(vec![1_000i16; RATE]), 0.5);
    let tune = sounds::current_loop()
        .borrow()
        .clone()
        .expect("the app's loop");
    assert_eq!(tune.id(), id);
    let until_seen = |what: &str, pred: &dyn Fn(sounds::LoopSeen) -> bool| {
        let deadline = Instant::now() + WAIT;
        while !pred(tune.seen()) {
            assert!(
                Instant::now() < deadline,
                "{what}: never ({:?})",
                tune.seen()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        tune.seen()
    };
    let before = until_seen("the player plays it", &|s| s.played > 0 && !s.in_call);

    rt.block_on(async {
        let voice = room(&a, c).await;
        room(&b, c).await;
        join(&a, voice).await;
        join(&b, voice).await;
        sees(&b, UserId(alice.user_id)).await;
    });
    listener.until("the theme plays in B's call mix", WAIT, |l| {
        l.pushed(THEME_SOURCE) > 0
    });
    let joined = until_seen("in the call", &|s| s.in_call);
    assert_eq!(joined.id, id, "not restarted");
    assert!(
        joined.played >= before.played,
        "{joined:?} after {before:?}"
    );
    assert!(
        !listener.grouped(THEME_SOURCE),
        "outside the soundboard's gain group"
    );
    std::thread::sleep(Duration::from_millis(300));
    let fed = listener.pushed(THEME_SOURCE);
    // The recording sink is no speaker: nothing is consumed, so the feeder keeps exactly the lead queued, no more.
    assert_eq!(fed, SOUND_LEAD, "kept the lead ahead of what is played");

    rt.block_on(b.voice().leave())
        .unwrap()
        .expect("the leave lands");
    listener.until("the leave takes it out of B's call mix", WAIT, |l| {
        l.removed(THEME_SOURCE)
    });
    let back = until_seen("back on the player", &|s| !s.in_call);
    assert_eq!(back.id, id, "not restarted");
    assert!(back.played >= joined.played - SOUND_LEAD as u64);
    let pushed = listener.pushed(THEME_SOURCE);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        listener.pushed(THEME_SOURCE),
        pushed,
        "no frame after the leave"
    );
    assert!(
        tune.seen().played > back.played,
        "the player plays it again"
    );

    sounds::stop_loop(id);
    drop(listener);
    drop(rt);
    drop((a, b));
}

// ---------------------------------------------------------------------------------------------------------------------
// Two windows.

/// One person's window over their own client, kept current as the shell keeps it: each state the client publishes.
struct Pane {
    vcx: VisualTestContext,
    w: WindowId,
    client: Rc<Client>,
}

impl Pane {
    /// `media`: the window runs the call's media, as the app does. One window of the process can.
    fn open(cx: &mut TestAppContext, client: Client, media: bool) -> Pane {
        let window = cx.add_window(|_, _| panel::Host::default());
        let mut vcx = VisualTestContext::from_window(window.into(), cx);
        let w = vcx.update(|window, _| voice::wid(window));
        let client = Rc::new(client);
        if !media {
            vcx.update(|_, cx| voice::set_test_client(w, client.clone(), cx));
        }
        let mut pane = Pane { vcx, w, client };
        pane.follow();
        pane
    }

    fn follow(&mut self) {
        let (w, client) = (self.w, self.client.clone());
        self.vcx.update(|window, cx| {
            voice::sync(w, state(&client), Some(&client), cx);
            window.refresh();
        });
        self.vcx.run_until_parked();
    }

    /// Follows the client, whose answers come from its own threads, until `done`.
    fn until(&mut self, what: &str, done: impl Fn(&mut Pane) -> bool) {
        let deadline = Instant::now() + WAIT;
        while !done(self) {
            assert!(Instant::now() < deadline, "{what}: never");
            std::thread::sleep(Duration::from_millis(20));
            self.follow();
        }
    }

    fn has(&mut self, id: &'static str) -> bool {
        panel::has(&mut self.vcx, id)
    }

    fn click(&mut self, id: &'static str) {
        panel::click(&mut self.vcx, id);
    }

    /// Opens the picker, once the window shows the call.
    fn open_picker(&mut self) {
        self.until("the panel's soundboard button", |p| {
            p.has("voice-dock-soundboard")
        });
        self.click("voice-dock-soundboard");
        assert!(self.has("soundboard-picker"));
    }

    /// The window has a control or a line called `name`, as a screen reader finds it.
    fn named(&mut self, name: &str) -> bool {
        let tree = panel::a11y(&mut self.vcx);
        tree.nodes.iter().any(|(_, n)| n.label() == Some(name))
    }
}

/// Alice and bob are in a call, each with a window. Alice renames a sound with F2 in hers; bob's tile shows the new name
/// without a press, and pressing it plays the clip that was added, whole, on alice's call mix.
#[gpui::test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
fn a_rename_shows_in_the_other_window(cx: &mut TestAppContext) {
    init_log();
    let _slot = media_slot();
    // The clients answer from their own threads.
    cx.executor().allow_parking();
    let rt = runtime();
    let (host, people, c) = rt.block_on(world("sbe-edit", &["alice", "bob"]));
    let (alice, bob) = (&people[0], &people[1]);
    let (a, b) = rt.block_on(async { tokio::join!(start(alice), start(bob)) });
    b.voice().start();
    let (sink, rec) = PlayoutSink::recording();
    cx.update(|cx| {
        dilla_desktop::install(cx);
        cx.set_reduce_motion(true);
        voice::use_audio_host(Arc::new(NoAudio), cx);
        cx.set_global(TestSoundSink(sink));
    });
    let mut hers = Pane::open(cx, a, true);
    let mut his = Pane::open(cx, b, false);
    let (a, b) = (hers.client.clone(), his.client.clone());
    let heard = Listener {
        player: None,
        session: None,
        rec,
    };

    const MS: usize = 1_500;
    rt.block_on(async { tokio::join!(catalog_read(&a, c), catalog_read(&b, c)) });
    let asset = rt
        .block_on(a.soundboard().add(c, sound("bell", MS)))
        .expect("the add lands");
    // The test host's clock stands still between `advance_clock`s, and alice's estimate of it runs from her uploads: the
    // add's, then the rename's. Before the press, the host's clock is moved on by the time since the add, as a real one
    // would have moved, or every play would read as older than the five seconds a receiver takes (FRESHNESS) on a slow
    // machine.
    let added = Instant::now();
    note_ids([hex(&asset.0)]);
    rt.block_on(async {
        note_blobs(&a, c).await;
        cached(&b, c, asset).await;
        let voice = room(&a, c).await;
        room(&b, c).await;
        join(&a, voice).await;
        join(&b, voice).await;
        sees(&a, UserId(bob.user_id)).await;
    });
    media_up(&heard, &a);
    let clip = b.soundboard().clip(asset).expect("bob holds the clip");

    his.open_picker();
    assert!(his.named("play bell"));
    hers.open_picker();
    hers.vcx.update(|window, cx| {
        let grid = soundboard::handles(voice::wid(window), cx).grid;
        grid.expect("the tiles").focus(window, cx);
    });
    hers.vcx.simulate_keystrokes("f2");
    hers.vcx.run_until_parked();
    assert!(hers.has("edit-sound-dialog"));
    hers.vcx.simulate_input("gong");
    hers.vcx.simulate_keystrokes("enter");
    hers.until("the save lands and the dialog closes", |p| {
        !p.has("edit-sound-dialog")
    });
    hers.until("alice's tile has the new name", |p| p.named("play gong"));

    his.until("bob's tile has the new name", |p| p.named("play gong"));
    assert!(!his.named("play bell"));
    let entry = state(&b).soundboard.catalogs[&c].entries[0].clone();
    assert_eq!(entry.asset, asset, "the same sound");
    assert_eq!(entry.icon, "🔔", "its icon was not touched");
    let held = b.soundboard().clip(asset).expect("bob still holds it");
    assert!(held[..] == clip[..], "the same clip");

    advance_clock(&host, added.elapsed().as_secs());
    his.click("soundboard-tile-0");
    let source = source_of(UserId(bob.user_id));
    let samples = MS * RATE / 1000;
    // Its end is waited for: a second copy after the first would still come before it.
    his.until("alice heard the clip to its end", |_| {
        heard.removed(&source)
    });
    assert_eq!(heard.pushed(&source), samples, "every sample once");

    // Alice signs out with an edit that is not saved: it is gone before the window draws again.
    hers.vcx.update(|window, cx| {
        let grid = soundboard::handles(voice::wid(window), cx).grid;
        grid.expect("the tiles").focus(window, cx);
    });
    hers.vcx.simulate_keystrokes("f2");
    hers.vcx.run_until_parked();
    hers.vcx.simulate_input("cowbell");
    let edits = |p: &mut Pane| {
        p.vcx.update(|window, cx| {
            soundboard::ui_of(voice::wid(window), cx).is_some_and(|u| u.edit.is_some())
        })
    };
    assert!(edits(&mut hers));
    hers.vcx
        .update(|_, cx| dilla_desktop::release::release_client(&a, cx));
    assert!(!edits(&mut hers));
    hers.vcx.run_until_parked();
    assert!(!hers.has("edit-sound-dialog"));

    // The windows go before their clients' runtime.
    for pane in [&mut hers, &mut his] {
        pane.vcx.update(|window, _| window.remove_window());
        pane.vcx.run_until_parked();
    }
    drop((hers, his, a, b));
    drop(rt);
}
