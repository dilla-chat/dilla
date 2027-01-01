//! The phone's voice gates (phone voice plan, section 4): G1-G8 and G10 through the engine's own surface, against a real
//! dillad (dilla-testhost with its in-process LiveKit) and the desktop's client on the other side, the phone's devices a
//! fake audio host that counts its open streams. G9 is tests/hook_enforced.rs; G7 also has the driver's own unit tests
//! (dilla-call-session `a_follower_that_panics_closes_the_microphone`).
//!
//! Needs `dilla-testhost` and the WASI core (`DILLA_TESTHOST`, `DILLA_CORE_WASI`), so it runs only when asked, one at a
//! time (the frame hook takes one call per process): `cargo test --features voice --test voice_live -- --ignored
//! --test-threads=1`.

#![cfg(feature = "voice")]

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use dilla_client::Client;
use dilla_client::calls::CallPhase;
use dilla_client::state::{AppState, ChannelId, DeviceId};
use dilla_client::testing::host::{
    Host, PASSWORD, Person, community_with, second_device, sign_up, start, start_sfu_host,
};
use dilla_media::MediaError;
use dilla_media::devices::{
    AudioHost, Device, DeviceId as AudioId, DeviceList, InputSink, OnLost, OutputSource, Running,
};
use phone_engine::{
    ChannelKind, Engine, Enrolled, KeyStore, KeyStoreError, Owed, Phase, PhoneClient, RoomBanner,
    RoomEnd,
};

const WAIT: Duration = Duration::from_secs(45);
/// How long the others may take to see a phone's media go (the engine's leave bound and the room's close, with slack).
const GONE_WITHIN: Duration = Duration::from_secs(15);

/// One call's media per process: the gates run one after the other.
static MEDIA: Mutex<()> = Mutex::new(());

// ---- the fake audio host ----

#[derive(Default)]
struct Counts {
    inputs: AtomicUsize,
    outputs: AtomicUsize,
}

/// A microphone that plays a steady tone into the call every 10 ms and a speaker that takes nothing; both counted while
/// open.
#[derive(Clone, Default)]
struct FakeHost(Arc<Counts>);

struct Open {
    counts: Arc<Counts>,
    input: bool,
    stop: Arc<AtomicBool>,
}

impl Running for Open {}

impl Drop for Open {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let n = if self.input {
            &self.counts.inputs
        } else {
            &self.counts.outputs
        };
        n.fetch_sub(1, Ordering::AcqRel);
    }
}

fn dev(id: &str) -> Device {
    Device {
        id: id.to_owned(),
        name: id.to_owned(),
    }
}

impl AudioHost for FakeHost {
    fn list(&self) -> DeviceList {
        DeviceList {
            inputs: vec![dev("mic")],
            outputs: vec![dev("speaker")],
            default_input: Some(dev("mic")),
            default_output: Some(dev("speaker")),
            ..DeviceList::default()
        }
    }

    fn open_input(
        &self,
        _: Option<&AudioId>,
        mut sink: InputSink,
        _: OnLost,
    ) -> Result<Box<dyn Running>, MediaError> {
        self.0.inputs.fetch_add(1, Ordering::AcqRel);
        let stop = Arc::new(AtomicBool::new(false));
        let done = stop.clone();
        std::thread::spawn(move || {
            let tone: Vec<i16> = (0..480)
                .map(|i| ((i as f32 * 0.13).sin() * 8_000.0) as i16)
                .collect();
            while !done.load(Ordering::Acquire) {
                sink(&tone);
                std::thread::sleep(Duration::from_millis(10));
            }
        });
        Ok(Box::new(Open {
            counts: self.0.clone(),
            input: true,
            stop,
        }))
    }

    fn open_output(
        &self,
        _: Option<&AudioId>,
        _: OutputSource,
        _: OnLost,
    ) -> Result<Box<dyn Running>, MediaError> {
        self.0.outputs.fetch_add(1, Ordering::AcqRel);
        Ok(Box::new(Open {
            counts: self.0.clone(),
            input: false,
            stop: Arc::new(AtomicBool::new(false)),
        }))
    }
}

impl FakeHost {
    fn inputs(&self) -> usize {
        self.0.inputs.load(Ordering::Acquire)
    }
}

// ---- the phone's key store ----

/// In memory; each delete records how many microphone streams were open at that moment (G6: none before the erase).
#[derive(Default)]
struct Keys {
    map: Mutex<HashMap<String, Vec<u8>>>,
    host: Mutex<Option<FakeHost>>,
    open_at_delete: Mutex<Vec<usize>>,
}

impl KeyStore for Keys {
    fn get(&self, account: String) -> Result<Option<Vec<u8>>, KeyStoreError> {
        Ok(self.map.lock().unwrap().get(&account).cloned())
    }
    fn set(&self, account: String, secret: Vec<u8>) -> Result<(), KeyStoreError> {
        self.map.lock().unwrap().insert(account, secret);
        Ok(())
    }
    fn delete(&self, account: String) -> Result<(), KeyStoreError> {
        if let Some(host) = self.host.lock().unwrap().as_ref() {
            self.open_at_delete.lock().unwrap().push(host.inputs());
        }
        self.map.lock().unwrap().remove(&account);
        Ok(())
    }
}

// ---- the world ----

struct World {
    rt: tokio::runtime::Runtime,
    host: Host,
    ada: Person,
    bob: Person,
    _media: MutexGuard<'static, ()>,
}

fn world(tag: &'static str) -> World {
    let media = MEDIA.lock().unwrap_or_else(|p| p.into_inner());
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let host = start_sfu_host(tag);
    let ada = rt.block_on(sign_up(&host, &host.invites[0], "ada", "Ada", tag));
    let bob = rt.block_on(sign_up(&host, &host.invites[0], "bob", "Bo", tag));
    community_with(&host, &ada, "Call", &[&bob], &[(1, "room", None)]);
    World {
        rt,
        host,
        ada,
        bob,
        _media: media,
    }
}

/// A phone of the account: a new device, added with the recovery key, its engine over a folder of its own.
struct Phone {
    _engine: Arc<Engine>,
    client: Arc<PhoneClient>,
    keys: Arc<Keys>,
    host: FakeHost,
    room: String,
}

fn phone(w: &mut World, bob: bool, tag: &str) -> Phone {
    let person = if bob { &mut w.bob } else { &mut w.ada };
    let root = std::env::temp_dir()
        .join(format!("{tag}-{}-{}", person.username, std::process::id()))
        .join("phone");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let keys = Arc::new(Keys::default());
    let engine = Engine::open(root.to_str().unwrap().to_owned(), keys.clone(), true).unwrap();
    let flow = engine.sign_in(w.host.public.clone()).unwrap();
    assert_eq!(
        flow.login(person.username.clone(), PASSWORD.into())
            .unwrap(),
        Owed::Code
    );
    flow.code(person.next_code(&w.host)).unwrap();
    assert_eq!(
        flow.add_device(person.recovery_key.clone()).unwrap(),
        Enrolled::Ready
    );
    let instance = flow.instance_id();
    flow.end();
    let client = engine.start(instance).unwrap();
    let host = FakeHost::default();
    *keys.host.lock().unwrap() = Some(host.clone());
    client.set_voice_host_for_test(Arc::new(host.clone()));
    until(&client, "ready", |p| {
        (p.status().phase == Phase::Ready).then_some(())
    });
    let room = until(&client, "the voice channel", |p| {
        p.home().servers.iter().find_map(|s| {
            s.channels
                .iter()
                .find(|c| c.kind == ChannelKind::Voice && c.name == "room")
                .map(|c| c.id.clone())
        })
    });
    Phone {
        _engine: engine,
        client,
        keys,
        host,
        room,
    }
}

/// Waits, as a phone's loop does, until `holds` is true of the client.
fn until<T>(
    phone: &PhoneClient,
    what: &str,
    mut holds: impl FnMut(&PhoneClient) -> Option<T>,
) -> T {
    let end = Instant::now() + WAIT;
    loop {
        if let Some(found) = holds(phone) {
            return found;
        }
        assert!(Instant::now() < end, "waited for {what}");
        let _ = phone.next_change(300);
    }
}

/// Waits until `pred` holds, polled.
fn wait(what: &str, within: Duration, pred: impl Fn() -> bool) {
    let end = Instant::now() + within;
    while !pred() {
        assert!(Instant::now() < end, "waited {within:?} for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A desktop client of `p`, its voice area following the instance.
fn desk(w: &World, p: &Person) -> Client {
    let c = w.rt.block_on(start(p));
    c.voice().start();
    c
}

fn channel(hex: &str) -> ChannelId {
    let mut b = [0u8; 16];
    for (i, x) in b.iter_mut().enumerate() {
        *x = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap();
    }
    ChannelId(b)
}

fn state_holds(c: &Client, pred: impl Fn(&AppState) -> bool) -> bool {
    pred(&c.state().borrow())
}

/// `desk` joins `room` (signalling only: its media is not needed) and waits until it is in.
fn desk_joins(w: &World, c: &Client, room: ChannelId) {
    wait("the desk lists the room", WAIT, || {
        state_holds(c, |s| s.channel(room).is_some())
    });
    w.rt.block_on(c.voice().join(room))
        .unwrap()
        .expect("the desk joins");
}

/// Whether `device` is among `room`'s people as `c` sees them.
fn sees(c: &Client, room: ChannelId, device: DeviceId) -> bool {
    state_holds(c, |s| {
        s.voice
            .participants(room)
            .iter()
            .any(|p| p.device_id == device)
    })
}

fn phone_device(p: &PhoneClient) -> DeviceId {
    p.with_client_for_test(|c| c.state().borrow().account.device_id)
        .flatten()
        .expect("the phone's device")
}

/// The phone joins its room and its media is in.
fn joins(p: &Phone) {
    p.client
        .voice_join(p.room.clone(), true)
        .expect("the phone joins");
    let room = p.client.voice_room().expect("a room");
    assert!(room.connected, "the media is in when voiceJoin answers");
    assert!(p.host.inputs() >= 1, "the microphone is open");
}

/// The frames sealed so far, by key id (the process's one call).
fn sealed() -> BTreeMap<String, u64> {
    dilla_media::transform::Router::get()
        .unwrap()
        .live_stats()
        .map(|s| s.encrypted)
        .unwrap_or_default()
}

/// No call holds the process's media router, and no frame transformer is left: the keys went with the call.
fn key_slot_empty() -> bool {
    let router = dilla_media::transform::Router::get().unwrap();
    let probe = dilla_media::transform::CallMedia::new();
    let free = router.begin(probe.clone()).is_ok();
    if free {
        router.end(&probe);
    }
    free && dilla_media::ffi::live_transformers() == 0
}

// ---- G1-G10 ----

/// G1: the gate refuses the group's newest epoch for a pause (a changed identity): from then on nothing is sealed under
/// the old key (the media's keys are dropped), the room says it is paused, and the call resumes only once an epoch passes.
#[test]
#[ignore = "needs dilla-testhost and the WASI core: see the top of this file"]
fn g1_a_paused_epoch_seals_nothing_until_an_epoch_passes() {
    let mut w = world("g1-pause");
    let p = phone(&mut w, false, "g1");
    joins(&p);
    wait("frames are sealed", WAIT, || {
        sealed().values().sum::<u64>() > 0
    });
    let device = phone_device(&p.client);
    dilla_client::calls::faults::refuse_media_epochs(device.0, Some("E_UMK_CHANGED"));
    until(&p.client, "the room is paused", |c| {
        c.voice_room().filter(|r| r.paused).map(drop)
    });
    std::thread::sleep(Duration::from_millis(300));
    let before = sealed();
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(
        sealed(),
        before,
        "nothing is sealed while the epoch is refused"
    );
    let room = p.client.voice_room().unwrap();
    assert!(room.end.is_none(), "a pause stays in the call");
    dilla_client::calls::faults::refuse_media_epochs(device.0, None);
    until(&p.client, "the room resumes", |c| {
        c.voice_room().filter(|r| !r.paused).map(drop)
    });
    wait("frames are sealed again", WAIT, || {
        sealed().values().sum::<u64>() > before.values().sum::<u64>()
    });
    p.client.voice_leave().unwrap();
}

/// G2: a refusal of the leave class (an unlisted device) leaves the call, and the room says why it ended.
#[test]
#[ignore = "needs dilla-testhost and the WASI core: see the top of this file"]
fn g2_a_trust_block_leaves_and_the_room_says_it_ended() {
    let mut w = world("g2-leave");
    let p = phone(&mut w, false, "g2");
    joins(&p);
    let device = phone_device(&p.client);
    dilla_client::calls::faults::refuse_media_epochs(device.0, Some("E_DEVICE_UNLISTED"));
    let end = until(&p.client, "the call ends", |c| {
        c.voice_room().and_then(|r| r.end)
    });
    dilla_client::calls::faults::refuse_media_epochs(device.0, None);
    assert_ne!(end, RoomEnd::Lost, "a trust block offers no rejoin");
    wait("the microphone closes", WAIT, || p.host.inputs() == 0);
}

/// G3: another member commits this phone's Remove: the phone's call ends as removed, and it posts no self-Remove of its
/// own (its leaf is gone already). The commit is the client's testing fault (`calls::faults::remove_own_leaf`): the
/// instance's own removals (a takeover, a moderator's disconnect) end the room first, and the client then leaves as a
/// leave does, by design (`Voice::lost`).
#[test]
#[ignore = "needs dilla-testhost and the WASI core: see the top of this file"]
fn g3_a_remove_by_another_member_ends_the_call_as_removed() {
    let mut w = world("g3-removed");
    let p = phone(&mut w, false, "g3");
    joins(&p);
    let (reached, _release) = p
        .client
        .with_client_for_test(|c| c.voice().hold_next_leave())
        .unwrap();
    let device = phone_device(&p.client);
    dilla_client::calls::faults::remove_own_leaf(device.0, true);
    let end = until(&p.client, "the call ends", |c| {
        c.voice_room().and_then(|r| r.end)
    });
    dilla_client::calls::faults::remove_own_leaf(device.0, false);
    assert_eq!(end, RoomEnd::Removed);
    wait("the microphone closes", WAIT, || p.host.inputs() == 0);
    let left =
        w.rt.block_on(async { tokio::time::timeout(Duration::from_secs(3), reached).await });
    assert!(
        left.is_err(),
        "no self-Remove: the leaf was removed by the other member"
    );
}

/// The phone in a call with the account's other member, for G4-G6.
fn in_a_call(w: &mut World, tag: &str) -> (Phone, Client, DeviceId) {
    let p = phone(w, false, tag);
    let bob = desk(w, &w.bob);
    desk_joins(w, &bob, channel(&p.room));
    joins(&p);
    let device = phone_device(&p.client);
    wait("bob sees the phone", WAIT, || {
        sees(&bob, channel(&p.room), device)
    });
    (p, bob, device)
}

/// G4: `stop` in a call: the others see the phone go within the bound, no microphone stream is open, the key slot is
/// empty.
#[test]
#[ignore = "needs dilla-testhost and the WASI core: see the top of this file"]
fn g4_stop_ends_the_call_first() {
    let mut w = world("g4-stop");
    let (p, bob, device) = in_a_call(&mut w, "g4");
    p.client.stop().unwrap();
    assert_eq!(
        p.host.inputs(),
        0,
        "the microphone is closed when stop answers"
    );
    wait("bob sees the phone go", GONE_WITHIN, || {
        !sees(&bob, channel(&p.room), device)
    });
    wait("the key slot empties", GONE_WITHIN, key_slot_empty);
    bob.stop();
}

/// G5: the same when the app lets go of the last handle.
#[test]
#[ignore = "needs dilla-testhost and the WASI core: see the top of this file"]
fn g5_dropping_the_last_handle_ends_the_call_first() {
    let mut w = world("g5-drop");
    let (p, bob, device) = in_a_call(&mut w, "g5");
    let (host, room) = (p.host.clone(), p.room.clone());
    drop(p);
    assert_eq!(
        host.inputs(),
        0,
        "the microphone is closed when the drop returns"
    );
    wait("bob sees the phone go", GONE_WITHIN, || {
        !sees(&bob, channel(&room), device)
    });
    wait("the key slot empties", GONE_WITHIN, key_slot_empty);
    bob.stop();
}

/// G6: the device is removed while in a call: the call ends as at `stop`, and the microphone is closed before the store's
/// erase begins (its key's delete).
#[test]
#[ignore = "needs dilla-testhost and the WASI core: see the top of this file"]
fn g6_a_revoked_phone_closes_its_microphone_before_the_erase() {
    let mut w = world("g6-revoked");
    let (p, bob, device) = in_a_call(&mut w, "g6");
    let other =
        w.rt.block_on(second_device(&w.host, &mut w.ada, "g6-revoked"));
    let key = zeroize::Zeroizing::new(w.ada.recovery_key.clone());
    w.rt.block_on(other.devices().revoke(device, Some(key)))
        .unwrap()
        .expect("the phone is removed");
    until(&p.client, "revoked", |c| {
        (c.status().phase == Phase::Revoked).then_some(())
    });
    let at_delete = p.keys.open_at_delete.lock().unwrap().clone();
    assert!(!at_delete.is_empty(), "the store's key was deleted");
    assert!(
        at_delete.iter().all(|n| *n == 0),
        "the microphone closed before the erase: {at_delete:?}"
    );
    wait("bob sees the phone go", GONE_WITHIN, || {
        !sees(&bob, channel(&p.room), device)
    });
    wait("the key slot empties", GONE_WITHIN, key_slot_empty);
    other.stop();
    bob.stop();
}

/// G7: a panic inside the microphone's follower closes the microphone, and nothing opens it again in that call.
#[test]
#[ignore = "needs dilla-testhost and the WASI core: see the top of this file"]
fn g7_a_panicking_follower_closes_the_microphone() {
    let mut w = world("g7-panic");
    let p = phone(&mut w, false, "g7");
    joins(&p);
    assert_eq!(p.client.voice_mic_muted_for_test(), Some(false));
    p.client.panic_voice_follower_for_test();
    p.client.voice_mute(true).unwrap();
    wait("the microphone closes", WAIT, || {
        p.client.voice_mic_muted_for_test() == Some(true)
    });
    p.client.voice_mute(false).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(
        p.client.voice_mic_muted_for_test(),
        Some(true),
        "it stays closed"
    );
    p.client.voice_leave().unwrap();
}

/// G8: a second phone client of this process joining while the first is in a call is refused (`E_CALL_BUSY`), and the
/// first call goes on.
#[test]
#[ignore = "needs dilla-testhost and the WASI core: see the top of this file"]
fn g8_a_second_call_in_the_process_is_busy() {
    let mut w = world("g8-busy");
    let first = phone(&mut w, false, "g8");
    joins(&first);
    let second = phone(&mut w, true, "g8");
    let refused = second
        .client
        .voice_join(second.room.clone(), true)
        .unwrap_err();
    assert_eq!(refused.to_string(), "E_CALL_BUSY");
    assert_eq!(
        second.host.inputs(),
        0,
        "the second phone opened no microphone"
    );
    let room = first.client.voice_room().unwrap();
    assert!(
        room.connected && room.end.is_none(),
        "the first call goes on"
    );
    assert!(first.host.inputs() >= 1);
    let bob_in = second
        .client
        .with_client_for_test(|c| c.state().borrow().voice.call.phase)
        .unwrap();
    assert_eq!(bob_in, CallPhase::Idle, "the second one is in no call");
    first.client.voice_leave().unwrap();
}

/// G10: a push-to-talk mode synced from a desktop never mutes a phone's join, and a phone never reports itself away.
#[test]
#[ignore = "needs dilla-testhost and the WASI core: see the top of this file"]
fn g10_push_to_talk_never_mutes_a_phone() {
    let mut w = world("g10-ptt");
    let p = phone(&mut w, false, "g10");
    p.client
        .with_client_for_test(|c| c.prefs().set("voice.mode", &"ptt").unwrap())
        .unwrap();
    joins(&p);
    wait("the microphone is open without a key", WAIT, || {
        p.client.voice_mic_muted_for_test() == Some(false)
    });
    let room = p.client.voice_room().unwrap();
    assert!(room.people.iter().any(|v| v.is_you && !v.idle));
    // Never AFK: the engine has no call that reports this device away (the desktop's idle watch is the desktop's), and
    // its own entry is not idle.
    p.client.voice_leave().unwrap();
}

/// The platform's hold (S2's open item): the others see the phone muted and deafened, the person's own switches stay as
/// they were, the room says it is on hold; the release gives back what the person chose.
#[test]
#[ignore = "needs dilla-testhost and the WASI core: see the top of this file"]
fn a_platform_hold_is_published_and_leaves_the_switches() {
    let mut w = world("hold-published");
    let (p, bob, device) = in_a_call(&mut w, "hold");
    let room = channel(&p.room);
    let flags_of = |bob: &Client| {
        bob.state()
            .borrow()
            .voice
            .participants(room)
            .iter()
            .find(|v| v.device_id == device)
            .map(|v| (v.muted(), v.deafened()))
    };
    p.client.voice_interrupted(true).unwrap();
    wait("bob sees the hold", WAIT, || {
        flags_of(&bob) == Some((true, true))
    });
    let view = p.client.voice_room().unwrap();
    assert!(view.paused);
    assert_eq!(view.banner, Some(RoomBanner::OnHoldForPhoneCall));
    assert_eq!(p.client.voice_mic_muted_for_test(), Some(true));
    let own = p
        .client
        .with_client_for_test(|c| {
            let s = c.state().borrow().clone();
            (s.voice.self_mute, s.voice.self_deaf)
        })
        .unwrap();
    assert_eq!(
        own,
        (false, false),
        "the person's own switches are untouched"
    );
    p.client.voice_interrupted(false).unwrap();
    wait("bob sees the release", WAIT, || {
        flags_of(&bob) == Some((false, false))
    });
    wait("the microphone opens again", WAIT, || {
        p.client.voice_mic_muted_for_test() == Some(false)
    });
    p.client.voice_leave().unwrap();
    bob.stop();
}

/// Security review of E2 (1): a join that fails after it was issued (here its media wait answers `E_TIMEOUT` once the
/// media is in) is cancelled before the error is answered: no microphone stream stays open, the others see the phone
/// go, and no room is drawn.
#[test]
#[ignore = "needs dilla-testhost and the WASI core: see the top of this file"]
fn a_join_that_fails_after_it_was_issued_is_cancelled() {
    let mut w = world("join-fails");
    let p = phone(&mut w, false, "join-fails");
    let bob = desk(&w, &w.bob);
    desk_joins(&w, &bob, channel(&p.room));
    p.client.fail_voice_media_in_for_test(true);
    let refused = p.client.voice_join(p.room.clone(), true).unwrap_err();
    assert_eq!(refused.to_string(), "E_TIMEOUT");
    assert_eq!(
        p.host.inputs(),
        0,
        "no microphone stream is open when the error is answered"
    );
    let device = phone_device(&p.client);
    wait("bob sees no phone", GONE_WITHIN, || {
        !sees(&bob, channel(&p.room), device)
    });
    assert!(p.client.voice_room().is_none(), "no room is drawn");
    bob.stop();
}

/// Security review of E2 (2): a hold that lands while the call session starts is not lost: the call starts held.
#[test]
#[ignore = "needs dilla-testhost and the WASI core: see the top of this file"]
fn a_hold_during_the_session_start_holds_the_call() {
    let mut w = world("hold-start");
    let p = phone(&mut w, false, "hold-start");
    let client = p.client.clone();
    p.client
        .after_voice_start_for_test(Box::new(move || client.voice_interrupted(true).unwrap()));
    joins(&p);
    wait("the call is held at the media", WAIT, || {
        p.client.voice_mic_muted_for_test() == Some(true)
            && p.client.voice_speaker_deafened_for_test() == Some(true)
    });
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        p.client.voice_mic_muted_for_test(),
        Some(true),
        "it stays held"
    );
    p.client.voice_interrupted(false).unwrap();
    wait("the release opens it", WAIT, || {
        p.client.voice_mic_muted_for_test() == Some(false)
    });
    p.client.voice_leave().unwrap();
}

/// Security review of E2 (3): listen-only is enforced, not only drawn: a `voiceJoin(false)` in a running call with the
/// microphone closes it, and the call goes on listen-only with no microphone stream open.
#[test]
#[ignore = "needs dilla-testhost and the WASI core: see the top of this file"]
fn listen_only_in_a_running_call_closes_the_microphone() {
    let mut w = world("listen-only");
    let p = phone(&mut w, false, "listen-only");
    joins(&p);
    assert_eq!(p.client.voice_mic_muted_for_test(), Some(false));
    p.client
        .voice_join(p.room.clone(), false)
        .expect("listen-only");
    assert_eq!(p.host.inputs(), 0, "no microphone stream is open");
    let room = p.client.voice_room().unwrap();
    assert!(room.connected, "the call goes on");
    assert_eq!(room.dock.mic, phone_engine::MicView::Off);
    assert_eq!(room.banner, Some(RoomBanner::MicrophoneBlocked));
    assert_eq!(p.client.voice_mic_muted_for_test(), Some(true));
    p.client.voice_leave().unwrap();
}
