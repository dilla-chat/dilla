//! Live calls through a real LiveKit SFU (dilla-testhost's in-process one, as the e2e media suite
//! runs it), each participant a desktop `dilla_media::Call` in its own process
//! (examples/call-peer.rs; the hook is process-wide), with the keys a real `ClientCore` and a real
//! `DillaGroup` member derive for one call group. Covers what the synthetic-frame tests cannot:
//! LiveKit's publish and subscribe path through the vendored glue, the receiver bound by its own
//! track object in `OnTrack`, the room's SIF trailer arriving from the join response, and an epoch
//! change mid-call.
//!
//! Needs Go (to build `cmd/dilla-testhost`, or `DILLA_TESTHOST`, and for the cross-SDK test `cmd/dilla-mediabot`, or
//! `DILLA_MEDIABOT`) and the WASI core
//! (`internal/mlswasi/testdata/dilla_core_wasi.wasm`, or `DILLA_CORE_WASI`):
//! `cargo test -p dilla-media --test live -- --ignored`.

#[allow(dead_code, unused_imports, clippy::all)]
#[path = "../../../../core/dilla-core/tests/client_support/mod.rs"]
mod client_support;

mod support {
    pub mod live;
}

use std::time::{Duration, Instant};

use client_support::{
    CALL, COMMUNITY, Core, Instance, RawPeer, Relay, VOICE, call_raw_bob, ingest_list_body,
    ready_core,
};
use serde_json::Value;
use support::live::*;

#[test]
#[ignore = "needs dilla-testhost (Go) and the WASI core"]
fn desktop_to_desktop_through_the_sfu_with_client_core_keys_and_an_epoch_change() {
    let host = start_host();
    let (mut call, mut alice, mut bob, _) = call_raw_bob();
    let (a_dev, b_dev) = (hex(&alice.device), hex(&bob.device));
    let room = hex(&CALL);
    let (url, a_token) = token(&host.control, &room, &a_dev);
    let (_, b_token) = token(&host.control, &room, &b_dev);

    let mut a = Peer::start(&url, &a_token, 440);
    let mut b = Peer::start(&url, &b_token, 1000);
    a.epoch(&alice_epoch(&alice));
    b.epoch(&bob_epoch(&bob));
    assert_eq!(
        a.next("connected", Duration::from_secs(30))["identity"],
        a_dev
    );
    assert_eq!(
        b.next("connected", Duration::from_secs(30))["identity"],
        b_dev
    );

    // A PCM microphone cannot be switched like a device one (review M3).
    a.send("mic default");
    let switched = a.next("mic", Duration::from_secs(5));
    assert!(
        switched["error"]
            .as_str()
            .is_some_and(|e| e.starts_with("E_UNSUPPORTED")),
        "{switched}"
    );

    // Each hears the other's tone, from the other's verified device.
    hears(&mut a, &b_dev, 1000.0, Duration::from_secs(20));
    hears(&mut b, &a_dev, 440.0, Duration::from_secs(20));
    // Two more seconds of audio (50 Opus frames a second) before counting.
    std::thread::sleep(Duration::from_secs(2));
    let (sa, sb) = (a.stats(), b.stats());
    let e1 = alice_epoch(&alice);
    let a_kid = format!("{:x}", (e1.own_leaf << 8) | (e1.epoch & 0xff));
    let b_leaf = e1.roster.iter().find(|(_, d)| hex(d) == b_dev).unwrap().0;
    let b_kid = format!("{:x}", (b_leaf << 8) | (e1.epoch & 0xff));
    assert!(opened(&sa, &b_kid) > 50, "{sa}");
    assert!(opened(&sb, &a_kid) > 50, "{sb}");
    // The room's SIF trailer reached the hook from LiveKit's join response (43 to 52 bytes).
    for s in [&sa, &sb] {
        let len = s["media"]["sif_trailer_len"].as_u64().unwrap();
        assert!((43..=52).contains(&len), "{s}");
    }
    assert_eq!(failed(&sa), 0, "{sa}");
    assert_eq!(failed(&sb), 0, "{sb}");
    // The link's ping (the dock's and the call bar's "{ms} ms"): measured on a live link, here a few ms at most.
    let deadline = Instant::now() + Duration::from_secs(15);
    let rtt = loop {
        let s = a.stats();
        if let Some(ms) = s["rtt_ms"].as_u64() {
            break ms;
        }
        assert!(Instant::now() < deadline, "no ping measured: {s}");
        std::thread::sleep(Duration::from_millis(500));
    };
    assert!(rtt < 1000, "a local link's ping: {rtt} ms");

    // An epoch change mid-call: bob commits, both install the new epoch; audio carries on under
    // the new KIDs with no frame accepted under another key.
    bob.self_update(&mut call);
    alice.sync(&call);
    let (ae2, be2) = (alice_epoch(&alice), bob_epoch(&bob));
    assert_eq!(ae2.epoch, be2.epoch);
    assert_eq!(ae2.key, be2.key);
    b.epoch(&be2);
    a.epoch(&ae2);
    let kid2 = |leaf: u64| format!("{:x}", (leaf << 8) | (ae2.epoch & 0xff));
    let deadline = Instant::now() + Duration::from_secs(15);
    let (sa2, sb2) = loop {
        let (sa2, sb2) = (a.stats(), b.stats());
        if opened(&sa2, &kid2(b_leaf)) > 50 && opened(&sb2, &kid2(ae2.own_leaf)) > 50 {
            break (sa2, sb2);
        }
        assert!(
            Instant::now() < deadline,
            "no audio under epoch {}: {sa2} {sb2}",
            ae2.epoch
        );
        std::thread::sleep(Duration::from_millis(250));
    };
    assert_eq!(failed(&sa2), 0, "{sa2}");
    assert_eq!(failed(&sb2), 0, "{sb2}");
    hears(&mut a, &b_dev, 1000.0, Duration::from_secs(5));
    hears(&mut b, &a_dev, 440.0, Duration::from_secs(5));
    println!("LIVE alice {sa2}");
    println!("LIVE bob {sb2}");
}

/// e2e/media/canary.spec.ts, "a canary connected straight to the SFU is decoded by nobody (MD-13, SP-13, DEV-63)": two
/// canaries join the call's room with tokens of their own and publish a tone while the members talk. Neither is in the
/// call group: one seals under a key and leaf nobody holds, the other forges alice's key id under a wrong key. Bob joins
/// after they publish (the first subscription fails closed too). Over five seconds and after, no member opens a canary
/// frame, verifies a canary device or hears a canary tone; the canary frames are refused; the members still hear each
/// other.
#[test]
#[ignore = "needs dilla-testhost (Go) and the WASI core"]
fn a_canary_connected_straight_to_the_sfu_is_decoded_by_nobody() {
    let host = start_host();
    let (_call, alice, bob, _) = call_raw_bob();
    let (a_dev, b_dev) = (hex(&alice.device), hex(&bob.device));
    let room = hex(&CALL);
    let (url, a_token) = token(&host.control, &room, &a_dev);
    let (_, b_token) = token(&host.control, &room, &b_dev);
    let e = alice_epoch(&alice);
    let a_leaf = e.own_leaf;
    let b_leaf = e.roster.iter().find(|(_, d)| hex(d) == b_dev).unwrap().0;
    let kid = |leaf: u64| format!("{:x}", (leaf << 8) | (e.epoch & 0xff));
    let member_kids = [kid(a_leaf), kid(b_leaf)];

    let mut a = Peer::start(&url, &a_token, 440);
    a.epoch(&e);
    a.next("connected", Duration::from_secs(30));
    // The canaries: (device, tone, the leaf its frames claim).
    let canaries = [([0xc1u8; 16], 700u32, 9u64), ([0xc2u8; 16], 1300, a_leaf)];
    let mut canary_peers = Vec::new();
    for (device, tone, leaf) in canaries {
        let (_, t) = token(&host.control, &room, &hex(&device));
        let mut c = Peer::start(&url, &t, tone);
        c.epoch(&Epoch {
            epoch: e.epoch,
            key: [0x5a; 16],
            own_leaf: leaf,
            roster: vec![(leaf, device)],
        });
        c.next("connected", Duration::from_secs(30));
        canary_peers.push(c);
    }
    let mut b = Peer::start(&url, &b_token, 1000);
    b.epoch(&bob_epoch(&bob));
    b.next("connected", Duration::from_secs(30));
    hears(&mut a, &b_dev, 1000.0, Duration::from_secs(20));
    hears(&mut b, &a_dev, 440.0, Duration::from_secs(20));

    let check = |s: &Value| {
        for kid in s["media"]["opened"].as_object().unwrap().keys() {
            assert!(
                member_kids.contains(kid),
                "a canary frame was opened under {kid}: {s}"
            );
        }
        for device in s["media"]["verified"].as_object().unwrap().keys() {
            assert!(
                *device == a_dev || *device == b_dev,
                "a canary device was verified: {s}"
            );
        }
        for (device, tone, _) in canaries {
            let heard = s["peaks"][hex(&device)].as_f64();
            assert!(
                heard.is_none_or(|p| (p - f64::from(tone)).abs() > 20.0),
                "a canary's tone was heard: {s}"
            );
        }
        // A forged frame under alice's key id never decodes as her tone at the canary's pitch.
        assert!(
            s["peaks"][a_dev.as_str()]
                .as_f64()
                .is_none_or(|p| (p - 1300.0).abs() > 20.0),
            "{s}"
        );
    };
    // Twenty 250 ms ticks: at least five seconds of the canaries publishing to both members.
    for _ in 0..20 {
        check(&a.stats());
        check(&b.stats());
        std::thread::sleep(Duration::from_millis(250));
    }
    for m in [&mut a, &mut b] {
        let s = m.stats();
        check(&s);
        let refused: u64 = s["media"]["failed"]
            .as_object()
            .unwrap()
            .iter()
            .filter(|(code, _)| *code != "sif")
            .filter_map(|(_, n)| n.as_u64())
            .sum();
        assert!(refused > 0, "the canary frames were refused: {s}");
    }
    hears(&mut a, &b_dev, 1000.0, Duration::from_secs(5));
    hears(&mut b, &a_dev, 440.0, Duration::from_secs(5));
    drop(canary_peers);
}

/// unsupported-sfu-codec.spec.ts "the real SFU offers AV1 but the client negotiates and sends VP8": dilla-testhost's SFU
/// enables AV1 (`-sfu-av1`). Alice shares her screen; what goes out is VP8 (the publisher's negotiated codec, with bytes
/// sent), and bob opens it as her verified screen with nothing refused.
#[test]
#[ignore = "needs dilla-testhost (Go) and the WASI core"]
fn sfu_offers_av1_client_sends_vp8() {
    let host = start_host_with(&["-sfu-av1"]);
    let (_call, alice, bob, _) = call_raw_bob();
    let (a_dev, b_dev) = (hex(&alice.device), hex(&bob.device));
    let room = hex(&CALL);
    let (url, a_token) = token(&host.control, &room, &a_dev);
    let (_, b_token) = token(&host.control, &room, &b_dev);
    let mut a = Peer::start(&url, &a_token, 440);
    let mut b = Peer::start(&url, &b_token, 1000);
    a.epoch(&alice_epoch(&alice));
    b.epoch(&bob_epoch(&bob));
    a.next("connected", Duration::from_secs(30));
    b.next("connected", Duration::from_secs(30));
    a.send("share screen");
    assert_eq!(
        a.next("share", Duration::from_secs(15))["error"],
        Value::Null
    );
    let key = format!("{a_dev}:Screen");
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        b.send("videos");
        let v = b.next("videos", Duration::from_secs(5));
        if v["videos"][&key]["frames"].as_u64().is_some_and(|n| n > 5) {
            assert_eq!(v["videos"][&key]["bars"], true, "{v}");
            break;
        }
        assert!(
            Instant::now() < deadline,
            "bob never saw alice's screen: {v}"
        );
        std::thread::sleep(Duration::from_millis(250));
    }
    a.send("sent");
    let sent = a.next("sent", Duration::from_secs(5));
    let video = sent["video"].as_array().unwrap();
    assert!(!video.is_empty(), "{sent}");
    for (mime, bytes) in video.iter().map(|v| (&v[0], &v[1])) {
        assert_eq!(mime, "video/VP8", "{sent}");
        assert!(bytes.as_u64().unwrap() > 0, "{sent}");
    }
    let (sa, sb) = (a.stats(), b.stats());
    assert!(
        sa["media"]["failed"]["unsupportedCodec"].is_null(),
        "no AV1 frame reached the sender: {sa}"
    );
    assert_eq!(failed(&sb), 0, "{sb}");
}

/// Task 5 (session.ts `ownMeter`): the call's own microphone level is measured on what it sends. Alice joins in this
/// process with a PCM microphone: a tone reads over the meter's speech level (`SPEECH_RMS`, -34 dBFS), silence under
/// it, and a muted microphone 0.
#[test]
#[ignore = "needs dilla-testhost (Go) and the WASI core"]
fn the_local_level_follows_what_the_microphone_sends() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// A level a tone reads over and silence under (the meter's old speaking threshold).
    const SPEECH_RMS: f32 = 0.02;
    use dilla_media::noise::{FRAME_SAMPLES, NoiseMode, RATE};
    use tokio::sync::watch;

    let host = start_host();
    let (_group, alice, _bob, _) = call_raw_bob();
    let a_dev = hex(&alice.device);
    let (url, a_token) = token(&host.control, &hex(&CALL), &a_dev);
    let e = alice_epoch(&alice);
    let feed = dilla_media::EpochFeed::new();
    feed.publish(dilla_media::MediaEpoch {
        epoch: e.epoch,
        base_key: zeroize::Zeroizing::new(e.key),
        roster: e
            .roster
            .iter()
            .map(|(l, d)| (u16::try_from(*l).unwrap(), *d))
            .collect(),
        own_leaf: u16::try_from(e.own_leaf).unwrap(),
    });
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let loud = Arc::new(AtomicBool::new(true));
    let call = rt.block_on(async {
        let (tx, frames) = tokio::sync::mpsc::channel::<Vec<i16>>(50);
        let loud = loud.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_millis(10));
            let mut n = 0usize;
            loop {
                tick.tick().await;
                let on = loud.load(Ordering::SeqCst);
                let frame = (0..FRAME_SAMPLES)
                    .map(|i| {
                        let t = (n + i) as f32 / RATE as f32;
                        let x = (std::f32::consts::TAU * 440.0 * t).sin() * 0.3;
                        if on { (x * 32767.0) as i16 } else { 0 }
                    })
                    .collect();
                n += FRAME_SAMPLES;
                if tx.send(frame).await.is_err() {
                    break;
                }
            }
        });
        dilla_media::Call::join_with(
            dilla_media::LiveKitToken {
                url,
                token: zeroize::Zeroizing::new(a_token),
                ice_servers: Vec::new(),
            },
            feed as Arc<dyn dilla_media::EpochKeys>,
            dilla_media::CallOptions {
                mic: dilla_media::Mic::Pcm {
                    frames,
                    noise: NoiseMode::Off,
                },
                playout: false,
                key_timeout: Duration::from_secs(30),
                ..dilla_media::CallOptions::default()
            },
        )
        .await
        .expect("Alice joins")
    });
    let mut level = call.local_audio_level();
    let wait = |level: &mut watch::Receiver<f32>, what: &str, f: fn(f32) -> bool| {
        rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(10), level.wait_for(|l| f(*l)))
                .await
                .unwrap_or_else(|_| panic!("the local level never read {what}"))
                .expect("the call is live");
        });
    };
    wait(&mut level, "a tone", |l| l > SPEECH_RMS);
    loud.store(false, Ordering::SeqCst);
    wait(&mut level, "silence", |l| l < SPEECH_RMS);
    loud.store(true, Ordering::SeqCst);
    wait(&mut level, "a tone again", |l| l > SPEECH_RMS);
    // A mute tells the SFU from the call's runtime.
    rt.block_on(async { call.set_muted(true) });
    wait(&mut level, "0 while muted", |l| l == 0.0);
    rt.block_on(call.leave());
}

/// The KID a leaf seals under in an epoch, as the stats key it: `leaf << 8 | epoch & 0xff`, lowercase hex.
fn kid(leaf: u64, epoch: u64) -> String {
    format!("{:x}", (leaf << 8) | (epoch & 0xff))
}

/// The leaf `device` holds in an epoch's roster.
fn leaf_in(e: &Epoch, device: &[u8; 16]) -> u64 {
    e.roster
        .iter()
        .find(|(_, d)| d == device)
        .expect("in the roster")
        .0
}

/// Alice's call group CALL with a fixture Bob, as `call_raw_bob` builds it, keeping the instance (its Remove
/// proposals) and both members' lists ingested on Alice.
fn call_with_instance() -> (Instance, Relay, Core, RawPeer) {
    let instance = Instance::generate();
    let mut call = Relay::new(CALL);
    let mut alice = ready_core(0xa1, "alice");
    alice.call_create_and_register(&mut call, &instance, Some(&COMMUNITY), &VOICE);
    let mut bob = RawPeer::new(0xb2, 0xb3);
    bob.join_external_call(&mut call);
    alice.sync(&call);
    let body = bob.device_list_body();
    ingest_list_body(&mut alice, &call, bob.user, bob.device, &body);
    (instance, call, alice, bob)
}

/// A third member joins the call group by external commit; Alice and Bob apply it, Alice ingests its list.
fn join_third(
    call: &mut Relay,
    alice: &mut Core,
    bob: &mut RawPeer,
    user: u8,
    device: u8,
) -> RawPeer {
    let mut peer = RawPeer::new(user, device);
    let seq = peer.join_external_call(call);
    alice.sync(call);
    bob.apply_commit(call, seq);
    let body = peer.device_list_body();
    ingest_list_body(alice, call, peer.user, peer.device, &body);
    peer
}

/// A member queues the instance's proposal at `seq` (as its client does on catch-up) before the commit that carries it.
fn queue_proposal(peer: &mut RawPeer, call: &Relay, seq: u64) {
    use dilla_core::mls::DillaProcessed;
    use openmls::prelude::MlsMessageIn;
    use tls_codec::Deserialize as _;
    let row = call
        .handshakes
        .iter()
        .find(|h| h.seq == seq)
        .expect("the proposal row");
    let message = MlsMessageIn::tls_deserialize_exact(row.blob.as_slice())
        .expect("an MLSMessage")
        .try_into_protocol_message()
        .expect("a protocol message");
    let group = peer.group.as_mut().expect("joined");
    let DillaProcessed::Proposal(queued) = group
        .process_message(&peer.provider, message)
        .expect("process")
    else {
        panic!("expected a queued proposal");
    };
    group
        .store_pending_proposal(&peer.provider, *queued)
        .expect("store");
}

/// Polls until every `(receiver, kid)` pair has opened more than 50 frames under that KID (a second of Opus).
fn all_open(peers: &mut [&mut Peer], wants: &[(usize, String)], what: &str) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let stats: Vec<Value> = peers.iter_mut().map(|p| p.stats()).collect();
        if wants.iter().all(|(rx, k)| opened(&stats[*rx], k) > 50) {
            return;
        }
        assert!(Instant::now() < deadline, "{what}: {stats:?}");
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// e2e/media/e2ee-call.spec.ts "three contexts decrypt per KID; a join and a leave move every receiver to the new KID"
/// (and harness.spec.ts's three peers decoding each other): Alice and Bob talk at epoch e; Carol joins the call group
/// (epoch e+1); all three open each other under the e+1 KIDs and hear each other's tones, and nobody opens anything
/// more under an epoch-e KID. Then Bob is removed (epoch e+2): Alice and Carol move to the e+2 KIDs and refuse Bob's
/// e+1 frames, and Bob, still connected to the SFU with the last key he held (the test host cuts no session), opens
/// nothing Alice or Carol sent after he left.
#[test]
#[ignore = "needs dilla-testhost (Go) and the WASI core"]
fn three_peers_decode_each_other_and_a_join_and_a_leave_move_everyone_to_the_new_key() {
    let host = start_host();
    let (instance, mut call, mut alice, mut bob) = call_with_instance();
    let (a_dev, b_dev) = (hex(&alice.device), hex(&bob.device));
    let room = hex(&CALL);
    let (url, a_token) = token(&host.control, &room, &a_dev);
    let (_, b_token) = token(&host.control, &room, &b_dev);
    let mut a = Peer::start(&url, &a_token, 440);
    let mut b = Peer::start(&url, &b_token, 1000);
    let e0 = alice_epoch(&alice);
    a.epoch(&e0);
    b.epoch(&bob_epoch(&bob));
    a.next("connected", Duration::from_secs(30));
    b.next("connected", Duration::from_secs(30));
    hears(&mut a, &b_dev, 1000.0, Duration::from_secs(20));
    hears(&mut b, &a_dev, 440.0, Duration::from_secs(20));

    // ---- Carol joins: epoch e+1 ----
    let carol = join_third(&mut call, &mut alice, &mut bob, 0xc4, 0xc5);
    let c_dev = hex(&carol.device);
    let (ae1, be1, ce1) = (alice_epoch(&alice), bob_epoch(&bob), bob_epoch(&carol));
    assert_eq!(ae1.epoch, e0.epoch + 1);
    assert_eq!((ae1.epoch, ae1.key), (be1.epoch, be1.key));
    assert_eq!((ae1.epoch, ae1.key), (ce1.epoch, ce1.key));
    a.epoch(&ae1);
    b.epoch(&be1);
    let (_, c_token) = token(&host.control, &room, &c_dev);
    let mut c = Peer::start(&url, &c_token, 700);
    c.epoch(&ce1);
    c.next("connected", Duration::from_secs(30));
    let leaves1 = [
        leaf_in(&ae1, &alice.device),
        leaf_in(&ae1, &bob.device),
        leaf_in(&ae1, &carol.device),
    ];
    let mut wants = Vec::new();
    for rx in 0..3 {
        for (tx, leaf) in leaves1.iter().enumerate() {
            if tx != rx {
                wants.push((rx, kid(*leaf, ae1.epoch)));
            }
        }
    }
    all_open(
        &mut [&mut a, &mut b, &mut c],
        &wants,
        "every peer opens every other under e+1",
    );
    let ten = Duration::from_secs(10);
    hears(&mut a, &b_dev, 1000.0, ten);
    hears(&mut a, &c_dev, 700.0, ten);
    hears(&mut b, &a_dev, 440.0, ten);
    hears(&mut b, &c_dev, 700.0, ten);
    hears(&mut c, &a_dev, 440.0, ten);
    hears(&mut c, &b_dev, 1000.0, ten);
    // Every sender rekeyed: nothing more opens under an epoch-e KID.
    let old_a = kid(leaf_in(&e0, &alice.device), e0.epoch);
    let old_b = kid(leaf_in(&e0, &bob.device), e0.epoch);
    let (before_a, before_b) = (opened(&a.stats(), &old_b), opened(&b.stats(), &old_a));
    std::thread::sleep(Duration::from_secs(2));
    let (sa, sb, sc) = (a.stats(), b.stats(), c.stats());
    assert_eq!(opened(&sa, &old_b), before_a, "{sa}");
    assert_eq!(opened(&sb, &old_a), before_b, "{sb}");
    for s in [&sa, &sb, &sc] {
        assert_eq!(failed(s), 0, "{s}");
    }

    // ---- Bob is removed: epoch e+2 ----
    let proposal = instance.propose_remove(&mut call, bob.device);
    alice.sync(&call);
    alice.commit(&mut call);
    let mut carol = carol;
    queue_proposal(&mut carol, &call, proposal);
    carol.apply_commit(&call, call.through());
    let (ae2, ce2) = (alice_epoch(&alice), bob_epoch(&carol));
    assert_eq!(ae2.epoch, ae1.epoch + 1);
    assert_eq!((ae2.epoch, ae2.key), (ce2.epoch, ce2.key));
    assert!(
        ae2.roster.iter().all(|(_, d)| *d != bob.device),
        "Bob left the roster"
    );
    a.epoch(&ae2);
    c.epoch(&ce2);
    let (a2, c2) = (
        kid(leaf_in(&ae2, &alice.device), ae2.epoch),
        kid(leaf_in(&ae2, &carol.device), ae2.epoch),
    );
    all_open(
        &mut [&mut a, &mut c],
        &[(0, c2.clone()), (1, a2.clone())],
        "Alice and Carol move to the e+2 KIDs",
    );
    hears(&mut a, &c_dev, 700.0, Duration::from_secs(10));
    hears(&mut c, &a_dev, 440.0, Duration::from_secs(10));
    // From here on, no frame of Alice's or Carol's opens at Bob, and none of Bob's opens at Alice or Carol.
    let (a1, b1, c1) = (
        kid(leaves1[0], ae1.epoch),
        kid(leaves1[1], ae1.epoch),
        kid(leaves1[2], ae1.epoch),
    );
    let (sa, sb, sc) = (a.stats(), b.stats(), c.stats());
    let bob_at = (opened(&sb, &a1), opened(&sb, &c1));
    let at_alice_carol = (opened(&sa, &b1), opened(&sc, &b1));
    // Bob still publishes: a member that skipped the removal check would open his e+1 frames for its retention.
    for _ in 0..12 {
        std::thread::sleep(Duration::from_millis(250));
        let (sa, sb, sc) = (a.stats(), b.stats(), c.stats());
        assert_eq!(
            (opened(&sb, &a1), opened(&sb, &c1)),
            bob_at,
            "Bob opened a frame sent after he left: {sb}"
        );
        assert_eq!(opened(&sb, &a2) + opened(&sb, &c2), 0, "{sb}");
        assert_eq!(
            (opened(&sa, &b1), opened(&sc, &b1)),
            at_alice_carol,
            "a removed member's frame opened: {sa} {sc}"
        );
    }
    let (sa, sc) = (a.stats(), c.stats());
    for s in [&sa, &sc] {
        assert!(
            s["media"]["failed"]["E_SFRAME_SENDER_MISMATCH"]
                .as_u64()
                .unwrap_or(0)
                > 0,
            "Bob's e+1 frames are refused: {s}"
        );
    }
}

/// e2e/media/sender-binding.spec.ts "valid ciphertext under another member’s track identity is never rendered": Erin is
/// a member of the call group with an SFU identity of her own, but her peer seals with Bob's leaf and Bob's key of the
/// epoch (valid ciphertext). Bob himself is not in the room, so any frame Alice opened under his KID would be one of
/// those. Over five seconds Alice opens none, verifies neither device, hears no tone from Erin's track, and refuses the
/// frames as a sender mismatch.
#[test]
#[ignore = "needs dilla-testhost (Go) and the WASI core"]
fn ciphertext_under_another_members_track_identity_is_never_rendered() {
    let host = start_host();
    let (_instance, mut call, mut alice, mut bob) = call_with_instance();
    let erin = join_third(&mut call, &mut alice, &mut bob, 0xe4, 0xe5);
    let (a_dev, e_dev) = (hex(&alice.device), hex(&erin.device));
    let room = hex(&CALL);
    let (url, a_token) = token(&host.control, &room, &a_dev);
    let (_, e_token) = token(&host.control, &room, &e_dev);
    let ae = alice_epoch(&alice);
    let be = bob_epoch(&bob);
    assert_eq!((ae.epoch, ae.key), (be.epoch, be.key));
    let b_kid = kid(be.own_leaf, be.epoch);
    let mut a = Peer::listening(&url, &a_token);
    a.epoch(&ae);
    a.next("connected", Duration::from_secs(30));
    // Erin's SFU identity, Bob's leaf and frame key.
    let mut forged = Peer::start(&url, &e_token, 1000);
    forged.epoch(&be);
    forged.next("connected", Duration::from_secs(30));

    let deadline = Instant::now() + Duration::from_secs(20);
    let mismatched = |s: &Value| {
        s["media"]["failed"]["E_SFRAME_SENDER_MISMATCH"]
            .as_u64()
            .unwrap_or(0)
    };
    while mismatched(&a.stats()) == 0 {
        assert!(
            Instant::now() < deadline,
            "no forged frame reached Alice: {}",
            a.stats()
        );
        std::thread::sleep(Duration::from_millis(250));
    }
    // Absence over this window catches a receiver that skips the binding and opens Bob on Erin's track.
    for _ in 0..20 {
        let s = a.stats();
        assert_eq!(opened(&s, &b_kid), 0, "a forged frame opened: {s}");
        assert!(
            s["media"]["opened"]
                .as_object()
                .is_none_or(|o| o.is_empty()),
            "{s}"
        );
        assert!(
            s["media"]["verified"]
                .as_object()
                .is_none_or(|o| o.is_empty()),
            "a device was verified from a forged track: {s}"
        );
        assert!(
            s["peaks"][e_dev.as_str()]
                .as_f64()
                .is_none_or(|p| (p - 1000.0).abs() > 20.0),
            "{s}"
        );
        std::thread::sleep(Duration::from_millis(250));
    }
    let s = a.stats();
    assert!(
        mismatched(&s) > 50,
        "the forged frames are refused as a sender mismatch: {s}"
    );
}

/// `cmd/dilla-mediabot`, built once (or `DILLA_MEDIABOT`): the Go peer (internal/media, internal/sframe over
/// server-sdk-go).
fn mediabot() -> std::path::PathBuf {
    static BUILT: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    BUILT
        .get_or_init(|| {
            if let Some(p) = std::env::var_os("DILLA_MEDIABOT") {
                return p.into();
            }
            let root = repo_root();
            let out = root.join("target/dilla-mediabot");
            let status = std::process::Command::new("go")
                .args(["build", "-o"])
                .arg(&out)
                .arg("./cmd/dilla-mediabot")
                .current_dir(&root)
                .status()
                .expect("go");
            assert!(status.success(), "go build ./cmd/dilla-mediabot");
            out
        })
        .clone()
}

/// e2e/media/cross-sdk.spec.ts "the Go peer and Chromium decrypt each other (SP-15 cross-SDK)", with the desktop client
/// in Chromium's place: the Go peer (`cmd/dilla-mediabot`) joins as Bob with Bob's leaf and key and publishes its Opus
/// microphone; Alice's desktop call publishes her tone and the camera test pattern. Alice opens Bob's audio under his
/// KID from his verified device with nothing refused, and the Go peer decrypts Alice's microphone and camera with no
/// drop but the SFU's SIF frames. The Go peer publishes no video here: it waits for a camera grant in
/// `CanPublishSources`, and a raw debug token (which allows every source) lists none.
#[test]
#[ignore = "needs dilla-testhost (Go) and the WASI core"]
fn the_go_peer_and_a_rust_client_decrypt_each_other() {
    use std::io::Write as _;
    use std::process::{Command, Stdio};

    let bot_bin = mediabot();
    let host = start_host();
    let (_call, alice, bob, _) = call_raw_bob();
    let (a_dev, b_dev) = (hex(&alice.device), hex(&bob.device));
    let room = hex(&CALL);
    let (url, a_token) = token(&host.control, &room, &a_dev);
    let (_, b_token) = token(&host.control, &room, &b_dev);
    let be = bob_epoch(&bob);
    let b_kid = kid(be.own_leaf, be.epoch);
    let mut a = Peer::start(&url, &a_token, 440);
    a.epoch(&alice_epoch(&alice));
    a.next("connected", Duration::from_secs(30));
    a.send("share camera");
    assert_eq!(
        a.next("share", Duration::from_secs(15))["error"],
        Value::Null
    );

    let roster: Vec<String> = be
        .roster
        .iter()
        .map(|(l, d)| format!("{l}:{}", hex(d)))
        .collect();
    let media_dir = repo_root().join("internal/media/testdata");
    let mut bot = Command::new(bot_bin)
        .args(["-url", &url, "-token", &b_token, "-base-key-file", "-"])
        .args([
            "-leaf",
            &be.own_leaf.to_string(),
            "-epoch",
            &be.epoch.to_string(),
        ])
        .args(["-roster", &roster.join(","), "-publish", "opus"])
        .args([
            "-subscribe",
            "-expect-device",
            &a_dev,
            "-duration",
            "20s",
            "-media",
        ])
        .arg(&media_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("dilla-mediabot starts");
    {
        let mut stdin = bot.stdin.take().unwrap();
        writeln!(stdin, "{}", hex(&be.key)).unwrap();
    }

    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let s = a.stats();
        let verified = s["media"]["verified"][b_dev.as_str()].as_u64().unwrap_or(0);
        if opened(&s, &b_kid) > 50 && verified > 50 {
            assert_eq!(refused(&s), 0, "{s}");
            break;
        }
        assert!(
            Instant::now() < deadline,
            "Alice never opened the Go peer's audio: {s}"
        );
        std::thread::sleep(Duration::from_millis(250));
    }

    let out = bot.wait_with_output().expect("dilla-mediabot ends");
    assert!(out.status.success(), "dilla-mediabot exited {}", out.status);
    let report: Value = serde_json::from_slice(&out.stdout).expect("one JSON report");
    let published: Vec<&String> = report["published"].as_object().unwrap().keys().collect();
    assert_eq!(published, ["opus"], "{report}");
    assert!(
        report["decrypted_by_kind"]["microphone"].as_u64().unwrap() > 50,
        "{report}"
    );
    assert!(
        report["decrypted_by_kind"]["camera"].as_u64().unwrap() > 0,
        "{report}"
    );
    for (code, n) in report["dropped"].as_object().unwrap() {
        assert!(
            code == "sif" || n.as_u64() == Some(0),
            "the Go peer dropped {code}: {report}"
        );
    }
    // The SFU's SIF frames (it sends them on a track the Go peer has left) are refused before any header is read.
    let s = a.stats();
    assert_eq!(refused(&s), 0, "{s}");
}

/// Frames refused for any reason but the SFU's own SIF frames.
fn refused(s: &Value) -> u64 {
    failed(s) - s["media"]["failed"]["sif"].as_u64().unwrap_or(0)
}
