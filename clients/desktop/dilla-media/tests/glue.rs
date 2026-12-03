//! The transform behind the real C++ `DillaFrameTransformer` (synthetic frames, no PeerConnection
//! needed for the FIFO), with this crate's router installed as the process hook: the binding
//! requirements of Task 11.
//!
//! - a receiver is bound per transformer handle, never by its track id; a second bind is refused;
//! - the hold drains when a key is installed, when a track is bound, and on the hook's own timer
//!   (an expired hold is dropped without a later frame), never released unauthenticated;
//! - a frame ending in the room's server-injected-frame trailer is dropped before any parse;
//! - a dropped video frame asks for a key frame, at most every 500 ms, until a decrypted key frame;
//! - a sender's transformer is never replaced: `set_track` to another track is refused;
//! - a cancelled join ends its media and frees the router; its key registration goes.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use dilla_core::sframe::{Codec, KeyRing, NK, SframeSender, Slot};
use dilla_media::MediaError;
use dilla_media::transform::{CallMedia, Router};
use webrtc_sys::dilla_transform_testing as testing;

const EPOCH: u64 = 4;
const BASE: [u8; NK] = [7; NK];
const BASE2: [u8; NK] = [9; NK];
const ME: [u8; 16] = [0xaa; 16];
const PEER: [u8; 16] = [0xbb; 16];
const ROSTER: [(u16, [u8; 16]); 2] = [(0, ME), (1, PEER)];
const OPUS: &[u8] = &[0xfc, 0xff, 0xfe, 0x01, 0x02, 0x03, 0x04];
const VP8_KEY: &[u8] = &[
    0x50, 0x02, 0x00, 0x9d, 0x01, 0x2a, 0x80, 0x02, 0xe0, 0x01, 0xaa, 0xbb, 0xcc,
];
const VP8_DELTA: &[u8] = &[0x31, 0x02, 0x00, 0x11, 0x22, 0x33, 0x44];

static SERIAL: Mutex<()> = Mutex::new(());

/// One call at a time: the router has one current call.
struct Fixture {
    _serial: MutexGuard<'static, ()>,
    router: Arc<Router>,
    media: Arc<CallMedia>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.router.end(&self.media);
    }
}

fn call() -> Fixture {
    let serial = SERIAL.lock().unwrap_or_else(|p| p.into_inner());
    let router = Router::get().expect("hook");
    let media = CallMedia::new();
    router.begin(media.clone()).expect("no other call");
    media.install_epoch(EPOCH, &BASE, &ROSTER, 0).expect("keys");
    Fixture {
        _serial: serial,
        router,
        media,
    }
}

/// The peer's own sender (leaf 1): what the web client's MediaSender produces.
/// The sequence part of a sealed Opus frame's SFrame CTR (no codec prefix).
fn seq_of(frame: &[u8]) -> u64 {
    dilla_core::sframe::peek_kid_ctr(0, frame)
        .expect("an SFrame header")
        .1
        .seq()
}

fn peer_sender(epoch: u64, base: &[u8; NK]) -> SframeSender {
    SframeSender::new(base, 1, epoch, epoch).unwrap()
}

fn wait_until(what: &str, timeout: Duration, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + timeout;
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_held_frame_drains_when_its_track_is_bound_and_when_its_key_is_installed() {
    let f = call();
    let rx = testing::attach(false, false, "TR_audio");
    let mut peer = peer_sender(EPOCH, &BASE);
    let sealed = peer
        .encrypt(Codec::Opus, Slot::Microphone, 0, OPUS)
        .unwrap();
    testing::frame(rx, "audio/opus", &sealed, false);
    assert_eq!(testing::held(rx), 1, "unbound: held");
    assert!(testing::take_emitted(rx).is_empty());

    f.media.bind_remote(rx, PEER, Slot::Microphone).unwrap();
    assert_eq!(testing::held(rx), 0, "binding drains at once");
    assert_eq!(testing::take_emitted(rx), vec![OPUS.to_vec()]);

    // The peer moves to the next epoch before this device has its key: held, then released by
    // the install itself, without any later frame.
    peer.rekey(&BASE2, 1, EPOCH + 1);
    let next = peer
        .encrypt(Codec::Opus, Slot::Microphone, 0, OPUS)
        .unwrap();
    testing::frame(rx, "audio/opus", &next, false);
    assert_eq!(testing::held(rx), 1);
    f.media
        .install_epoch(EPOCH + 1, &BASE2, &ROSTER, 0)
        .unwrap();
    assert_eq!(testing::held(rx), 0);
    assert_eq!(testing::take_emitted(rx), vec![OPUS.to_vec()]);
    assert_eq!(f.media.stats().opened.get("105"), Some(&1));
    testing::release(rx);
}

#[test]
fn a_held_frame_expires_on_the_timer_without_a_later_frame_and_is_never_released() {
    let f = call();
    let rx = testing::attach(false, false, "TR_quiet");
    f.media.bind_remote(rx, PEER, Slot::Microphone).unwrap();
    // A key this device will never get.
    let mut peer = peer_sender(EPOCH + 2, &BASE2);
    let sealed = peer
        .encrypt(Codec::Opus, Slot::Microphone, 0, OPUS)
        .unwrap();
    testing::frame(rx, "audio/opus", &sealed, false);
    assert_eq!(testing::held(rx), 1);
    // RED (Task 2's glue): the FIFO only ran on the next frame, so this stayed held for ever.
    wait_until(
        "the timer to expire the hold",
        Duration::from_secs(4),
        || testing::held(rx) == 0,
    );
    assert!(
        testing::take_emitted(rx).is_empty(),
        "never released unauthenticated"
    );
    assert_eq!(f.media.stats().failed.get("holdExpired"), Some(&1));
    testing::release(rx);
}

#[test]
fn a_receiver_is_bound_by_its_handle_never_by_its_track_id_and_only_once() {
    let f = call();
    // Two receivers whose SFU-chosen track ids collide.
    let a = testing::attach(false, false, "TR_same");
    let b = testing::attach(false, false, "TR_same");
    assert_ne!(a, b);
    f.media.bind_remote(a, PEER, Slot::Microphone).unwrap();
    assert!(matches!(
        f.media.bind_remote(a, ME, Slot::Microphone),
        Err(MediaError::AlreadyBound(h)) if h == a
    ));
    let mut peer = peer_sender(EPOCH, &BASE);
    let one = peer
        .encrypt(Codec::Opus, Slot::Microphone, 0, OPUS)
        .unwrap();
    let two = peer
        .encrypt(Codec::Opus, Slot::Microphone, 0, OPUS)
        .unwrap();
    testing::frame(a, "audio/opus", &one, false);
    testing::frame(b, "audio/opus", &two, false);
    assert_eq!(testing::take_emitted(a), vec![OPUS.to_vec()]);
    assert!(
        testing::take_emitted(b).is_empty(),
        "the other handle inherits nothing"
    );
    assert_eq!(testing::held(b), 1);
    testing::release(a);
    testing::release(b);
}

#[test]
fn a_frame_ending_in_the_sif_trailer_is_dropped_before_any_header_is_parsed() {
    let f = call();
    let trailer = b"LKROOM-SIF-TRAILER-0123456789abcdef0123456789".to_vec();
    f.media.set_sif_trailer(&trailer);
    let rx = testing::attach(false, false, "TR_sif");
    // Unbound on purpose: a SIF frame is dropped even before the binding is known.
    // LiveKit's injected Opus silence: f8 ff fe, zeros, then the trailer.
    let mut injected = vec![0xf8, 0xff, 0xfe];
    injected.extend([0u8; 77]);
    injected.extend(&trailer);
    testing::frame(rx, "audio/opus", &injected, false);
    assert_eq!(testing::held(rx), 0, "not held");
    assert!(testing::take_emitted(rx).is_empty());
    let stats = f.media.stats();
    assert_eq!(stats.failed.get("sif"), Some(&1));
    assert_eq!(stats.failed.len(), 1, "no parse failure counted: {stats:?}");
    assert_eq!(stats.key_frame_requests, 0);
    testing::release(rx);
}

#[test]
fn a_dropped_video_frame_asks_for_key_frames_until_a_decrypted_key_frame_passes() {
    let f = call();
    let rx = testing::attach(false, true, "TR_cam");
    f.media.bind_remote(rx, PEER, Slot::Camera).unwrap();
    let mut peer = peer_sender(EPOCH, &BASE);
    let mut forged = SframeSender::new(&[3; NK], 1, EPOCH, EPOCH).unwrap();
    let bad = forged
        .encrypt(Codec::Vp8, Slot::Camera, 0, VP8_DELTA)
        .unwrap();
    testing::frame(rx, "video/VP8", &bad, false);
    assert!(testing::take_emitted(rx).is_empty());
    assert_eq!(f.media.stats().failed.get("E_SFRAME_AUTH"), Some(&1));
    // The hook's timer sends the first request at once and repeats it at most every 500 ms.
    wait_until("a key-frame request", Duration::from_secs(2), || {
        f.media.stats().key_frame_requests >= 1
    });
    std::thread::sleep(Duration::from_millis(1_200));
    let repeated = f.media.stats().key_frame_requests;
    assert!((2..=4).contains(&repeated), "{repeated} requests in ~1.2 s");
    // A decrypted delta frame does not end the episode; a decrypted key frame does.
    let delta = peer
        .encrypt(Codec::Vp8, Slot::Camera, 0, VP8_DELTA)
        .unwrap();
    testing::frame(rx, "video/VP8", &delta, false);
    let key = peer.encrypt(Codec::Vp8, Slot::Camera, 0, VP8_KEY).unwrap();
    testing::frame(rx, "video/VP8", &key, true);
    assert_eq!(testing::take_emitted(rx).len(), 2);
    let after = f.media.stats().key_frame_requests;
    std::thread::sleep(Duration::from_millis(1_100));
    assert_eq!(
        f.media.stats().key_frame_requests,
        after,
        "no request after the key frame"
    );
    // A replay of a frame is refused without asking for a key frame.
    testing::frame(rx, "video/VP8", &key, true);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(f.media.stats().failed.get("E_SFRAME_REPLAY"), Some(&1));
    assert_eq!(f.media.stats().key_frame_requests, after);
    testing::release(rx);
}

#[test]
fn the_microphone_sender_is_bound_as_it_attaches_and_an_unbound_sender_sends_nothing() {
    let f = call();
    f.media.expect_local("mic-track", Slot::Microphone);
    let tx = testing::attach(true, false, "mic-track");
    let other = testing::attach(true, false, "someone-elses-track");
    testing::frame(tx, "audio/opus", OPUS, false);
    testing::frame(other, "audio/opus", OPUS, false);
    let sealed = testing::take_emitted(tx);
    assert_eq!(sealed.len(), 1);
    assert!(
        testing::take_emitted(other).is_empty(),
        "unbound: dropped, never sent"
    );
    // What the web client's MediaReceiver (KeyRing) makes of it, as the peer at leaf 1.
    let mut ring = KeyRing::new();
    ring.install_epoch(EPOCH, &BASE, &ROSTER, Some(1), 0);
    let opened = ring
        .decrypt(Codec::Opus, &sealed[0], Some(&ME), Slot::Microphone, 0)
        .unwrap();
    assert_eq!(opened.frame, OPUS);
    assert_eq!(f.media.stats().failed.get("unbound"), Some(&1));
    testing::release(tx);
    testing::release(other);
}

/// Final wave (T12): a microphone publish that failed forgets the track it expected, so failed republish tries do not
/// pile up expectations, and a sender that attaches under that id later is not bound to the microphone slot.
#[test]
fn a_forgotten_local_track_is_not_bound_when_it_attaches() {
    let f = call();
    f.media.expect_local("mic-failed", Slot::Microphone);
    f.media.forget_local("mic-failed");
    let tx = testing::attach(true, false, "mic-failed");
    testing::frame(tx, "audio/opus", OPUS, false);
    assert!(
        testing::take_emitted(tx).is_empty(),
        "forgotten: unbound, never sent"
    );
    testing::release(tx);
}

/// Task 17 fix (WB security I1, session.ts `dropKeys`): an epoch the core's gate refused drops every media key: nothing
/// is sealed under the old epoch (a removed member must not keep hearing this device), and a received frame is not
/// opened, until the next epoch is installed.
#[test]
fn dropped_keys_seal_and_open_nothing_until_the_next_epoch() {
    let f = call();
    f.media.expect_local("mic-drop", Slot::Microphone);
    let tx = testing::attach(true, false, "mic-drop");
    testing::frame(tx, "audio/opus", OPUS, false);
    let first = testing::take_emitted(tx);
    assert_eq!(first.len(), 1);
    let sealed_before: u64 = f.media.stats().encrypted.values().sum();
    f.media.drop_keys();
    assert_eq!(f.media.sending_epoch(), None);
    for _ in 0..3 {
        testing::frame(tx, "audio/opus", OPUS, false);
    }
    assert!(
        testing::take_emitted(tx).is_empty(),
        "nothing sent without a key"
    );
    assert_eq!(
        f.media.stats().encrypted.values().sum::<u64>(),
        sealed_before,
        "frames_encrypted stays flat"
    );
    // A peer's frame under the dropped epoch is not opened.
    let rx = testing::attach(false, false, "TR_drop");
    f.media.bind_remote(rx, PEER, Slot::Microphone).unwrap();
    let frame = peer_sender(EPOCH, &BASE)
        .encrypt(Codec::Opus, Slot::Microphone, 0, OPUS)
        .unwrap();
    testing::frame(rx, "audio/opus", &frame, false);
    assert!(testing::take_emitted(rx).is_empty());
    // Ruling R24: the refused epoch passing again resumes the suspended sender, its counter continued: the same
    // plaintext seals to new bytes (no nonce repeat), and the peer opens it.
    f.media.install_epoch(EPOCH, &BASE, &ROSTER, 0).unwrap();
    assert_eq!(f.media.sending_epoch(), Some(EPOCH));
    testing::frame(tx, "audio/opus", OPUS, false);
    let resumed = testing::take_emitted(tx);
    assert_eq!(resumed.len(), 1);
    assert!(
        f.media.stats().encrypted.values().sum::<u64>() > sealed_before,
        "frames_encrypted rises again"
    );
    assert_ne!(resumed[0], first[0], "a new nonce: the counter went on");
    assert_eq!(
        seq_of(&resumed[0]),
        seq_of(&first[0]) + 1,
        "the resumed frame's CTR is the one after the last sealed before the suspend"
    );
    let mut peer_ring = KeyRing::new();
    peer_ring.install_epoch(EPOCH, &BASE, &ROSTER, Some(1), 0);
    for frame in [&first[0], &resumed[0]] {
        let opened = peer_ring
            .decrypt(Codec::Opus, frame, Some(&ME), Slot::Microphone, 0)
            .unwrap();
        assert_eq!(opened.frame, OPUS);
    }
    // Suspended again, then a newer epoch: the same sender (no second one) is rekeyed. Its counter starts over under
    // the new epoch's own key (SframeSender keeps counters per epoch), so no nonce repeats either.
    f.media.drop_keys();
    f.media
        .install_epoch(EPOCH + 1, &BASE2, &ROSTER, 0)
        .unwrap();
    assert_eq!(f.media.sending_epoch(), Some(EPOCH + 1));
    testing::frame(tx, "audio/opus", OPUS, false);
    let newer = testing::take_emitted(tx);
    assert_eq!(newer.len(), 1);
    assert_eq!(seq_of(&newer[0]), 0, "a fresh counter under a fresh key");
    let mut next_ring = KeyRing::new();
    next_ring.install_epoch(EPOCH + 1, &BASE2, &ROSTER, Some(1), 0);
    let opened = next_ring
        .decrypt(Codec::Opus, &newer[0], Some(&ME), Slot::Microphone, 0)
        .unwrap();
    assert_eq!(opened.frame, OPUS);
    testing::release(tx);
    testing::release(rx);
}

/// A call that ends while suspended drops the suspended key too: nothing holds a key after `close`.
#[test]
fn closing_a_suspended_call_drops_the_suspended_key() {
    let f = call();
    f.media.drop_keys();
    assert!(f.media.holds_keys(), "suspended: the sender is kept aside");
    f.media.close();
    assert!(!f.media.holds_keys());
    assert!(matches!(
        f.media.install_epoch(EPOCH, &BASE, &ROSTER, 0),
        Err(MediaError::Closed)
    ));
}

#[test]
fn after_the_call_ends_no_frame_is_sent_or_decoded() {
    let f = call();
    f.media.expect_local("mic-after", Slot::Microphone);
    let tx = testing::attach(true, false, "mic-after");
    let rx = testing::attach(false, false, "TR_after");
    f.media.bind_remote(rx, PEER, Slot::Microphone).unwrap();
    f.router.end(&f.media);
    testing::frame(tx, "audio/opus", OPUS, false);
    let sealed = peer_sender(EPOCH, &BASE)
        .encrypt(Codec::Opus, Slot::Microphone, 0, OPUS)
        .unwrap();
    testing::frame(rx, "audio/opus", &sealed, false);
    assert!(testing::take_emitted(tx).is_empty());
    assert!(testing::take_emitted(rx).is_empty());
    assert!(matches!(
        f.media.install_epoch(EPOCH + 1, &BASE2, &ROSTER, 0),
        Err(MediaError::Closed)
    ));
    testing::release(tx);
    testing::release(rx);
}

#[test]
fn a_sender_keeps_its_transformer_and_refuses_a_track_it_was_not_attached_for() {
    use livekit::webrtc::audio_source::AudioSourceOptions;
    use livekit::webrtc::audio_source::native::NativeAudioSource;
    use livekit::webrtc::media_stream_track::MediaStreamTrack;
    use livekit::webrtc::peer_connection_factory::native::PeerConnectionFactoryExt;
    use livekit::webrtc::peer_connection_factory::{PeerConnectionFactory, RtcConfiguration};

    let _f = call();
    let factory = PeerConnectionFactory::default();
    let pc = factory
        .create_peer_connection(RtcConfiguration::default())
        .expect("the hook is installed");
    let source = || NativeAudioSource::new(AudioSourceOptions::default(), 48_000, 1, 100);
    let first = factory.create_audio_track("first", source());
    let second = factory.create_audio_track("second", source());
    let sender = pc
        .add_track(MediaStreamTrack::Audio(first.clone()), &["s"])
        .expect("add_track");
    // RED (Task 2's glue): set_track attached a second transformer, which libwebrtc's ChannelSend
    // takes as a second delegate.
    assert!(
        sender
            .set_track(Some(MediaStreamTrack::Audio(second)))
            .is_err(),
        "another track would need another transformer"
    );
    assert!(sender.set_track(None).is_ok(), "stopping sends nothing");
    assert!(
        sender
            .set_track(Some(MediaStreamTrack::Audio(first)))
            .is_ok(),
        "its own track comes back under the same transformer"
    );
    pc.close();
}

#[test]
fn a_join_dropped_while_it_waits_for_its_key_ends_its_media_and_frees_the_router() {
    use dilla_media::{Call, CallOptions, EpochFeed, EpochKeys, LiveKitToken, MediaEpoch, Mic};

    let _serial = SERIAL.lock().unwrap_or_else(|p| p.into_inner());
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let token = || LiveKitToken {
        url: "ws://127.0.0.1:9".into(),
        token: zeroize::Zeroizing::new("unused".into()),
        ice_servers: Vec::new(),
    };
    let options = |secs| CallOptions {
        mic: Mic::None,
        playout: false,
        key_timeout: Duration::from_secs(secs),
        ..CallOptions::default()
    };
    let feed = EpochFeed::new();
    rt.block_on(async {
        // The join waits for its first key; the caller gives up and drops the future.
        let join = Call::join_with(token(), feed.clone() as Arc<dyn EpochKeys>, options(30));
        assert!(
            tokio::time::timeout(Duration::from_millis(200), join)
                .await
                .is_err(),
            "still waiting for the key"
        );
    });
    // RED (review I1): the router stayed busy with the dropped join's media for the process life.
    let media = CallMedia::new();
    let router = Router::get().unwrap();
    router
        .begin(media.clone())
        .expect("the dropped join's call has ended");
    router.end(&media);
    // The dropped call's registration goes at the next epoch: its keys are never installed.
    assert_eq!(feed.registrations(), 1);
    feed.publish(MediaEpoch {
        epoch: 1,
        base_key: zeroize::Zeroizing::new([7; 16]),
        roster: ROSTER.to_vec(),
        own_leaf: 0,
    });
    assert_eq!(
        feed.registrations(),
        0,
        "an ended call's registration is dropped"
    );
    // A later join is not refused as busy (it fails on its own key timeout instead).
    let again = rt.block_on(Call::join_with(
        token(),
        EpochFeed::new() as Arc<dyn EpochKeys>,
        options(0),
    ));
    assert!(
        matches!(again, Err(MediaError::NoEpoch)),
        "{:?}",
        again.err().map(|e| e.to_string())
    );
}
