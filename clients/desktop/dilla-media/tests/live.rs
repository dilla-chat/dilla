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
use serde_json::{Value, json};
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

/// A canary connected straight to the SFU is decoded by nobody (MD-13, SP-13, DEV-63; the retired browser canary): two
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

/// The real SFU offers AV1 but the client negotiates and sends VP8 (the retired browser codec check): dilla-testhost's SFU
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

/// Each verified remote camera a peer decodes, `device -> (frames, the newest frame is the test pattern)`.
fn cameras(p: &mut Peer) -> std::collections::BTreeMap<String, (u64, bool)> {
    p.send("videos");
    let v = p.next("videos", Duration::from_secs(5));
    v["videos"]
        .as_object()
        .unwrap()
        .iter()
        .filter_map(|(k, f)| {
            let dev = k.strip_suffix(":Camera")?;
            Some((
                dev.to_owned(),
                (f["frames"].as_u64().unwrap_or(0), f["bars"] == true),
            ))
        })
        .collect()
}

/// Polls until `p` has decoded more than `over` frames of each `(device, over)` camera, its newest frame the pattern.
fn sees_cameras(p: &mut Peer, wants: &[(&str, u64)], what: &str) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let seen = cameras(p);
        if wants
            .iter()
            .all(|(d, over)| seen.get(*d).is_some_and(|(n, bars)| n > over && *bars))
        {
            return;
        }
        assert!(Instant::now() < deadline, "{what}: {seen:?}");
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Frame accounting: every camera a peer decoded comes from a device its transform verified, and from a member.
fn accounted(p: &mut Peer, members: &[&str]) {
    let seen = cameras(p);
    let s = p.stats();
    for dev in seen.keys() {
        assert!(
            members.contains(&dev.as_str()),
            "a camera from a non-member: {s}"
        );
        assert!(
            s["media"]["verified"][dev.as_str()]
                .as_u64()
                .is_some_and(|n| n > 0),
            "a camera decoded from a device nothing verified: {s}"
        );
    }
}

/// Three contexts decrypt per KID, and a join and a leave move every receiver to the new KID (the retired browser
/// call suite's three-member call, and its harness smoke of three peers decoding each other's microphone and camera).
/// Alice and Bob talk and share their cameras at epoch e. Carol joins the call group by external commit (epoch e+1)
/// and shares hers: all three open each other's microphone and camera under the e+1 KIDs, hear each other's tones and
/// see each other's camera pattern, and the cameras Alice and Bob already watched keep decoding across the commit with
/// no frame refused but at most 10 hold expiries (`refused_none`: track-bind timing, which the per-call counter cannot
/// tell from a commit's). Then Bob is removed: the instance proposes his Remove and Alice commits it (the server-side
/// removal; a client's own leave reaches the same Remove commit), epoch e+2. Alice and Carol move to the e+2 KIDs and,
/// from that install on, open none of Bob's e+1 microphone and camera frames (refused as a removed member's while e+1
/// is retained; once it is dropped, no key they hold opens them). Bob, still connected to the SFU with the last key he
/// held (the test host cuts no session; dillad's evictor does, tested in Go), keeps receiving Alice's and Carol's
/// frames (held under a KID he has no key for, then dropped), and opens and renders none of them.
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
    for p in [&mut a, &mut b] {
        p.send("share camera");
        assert_eq!(
            p.next("share", Duration::from_secs(15))["error"],
            Value::Null
        );
    }
    hears(&mut a, &b_dev, 1000.0, Duration::from_secs(20));
    hears(&mut b, &a_dev, 440.0, Duration::from_secs(20));
    sees_cameras(&mut a, &[(&b_dev, 5)], "Alice sees Bob's camera at e");
    sees_cameras(&mut b, &[(&a_dev, 5)], "Bob sees Alice's camera at e");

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
    c.send("share camera");
    assert_eq!(
        c.next("share", Duration::from_secs(15))["error"],
        Value::Null
    );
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
    // The cameras under e+1: every sender rekeyed at its install, so frames decoded from here on are e+1 frames; the
    // two cameras already watched carry on (30 more frames, about a second at the pattern's rate).
    let (at_a, at_b) = (cameras(&mut a), cameras(&mut b));
    sees_cameras(
        &mut a,
        &[(&b_dev, at_a[&b_dev].0 + 30), (&c_dev, 5)],
        "Alice sees both cameras at e+1",
    );
    sees_cameras(
        &mut b,
        &[(&a_dev, at_b[&a_dev].0 + 30), (&c_dev, 5)],
        "Bob sees both cameras at e+1",
    );
    sees_cameras(
        &mut c,
        &[(&a_dev, 5), (&b_dev, 5)],
        "Carol sees both cameras at e+1",
    );
    // Across the commit no frame was refused but at most 10 hold expiries (`refused_none`: track-bind timing; the
    // counter is per call, so it cannot tell those from a commit's): the frames that came under the new KID before the
    // receiver held its key were held and released. The drain on key install is held by
    // glue::a_held_frame_drains_when_its_track_is_bound_and_when_its_key_is_installed.
    for p in [&mut a, &mut b, &mut c] {
        let s = p.stats();
        refused_none(&s);
        assert_eq!(s["media"]["empty_recv"], 0, "{s}");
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
    let installed = Instant::now();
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
    // Alice and Carol each hold e+2 now (each opened the other's e+2 KID), and from that install on neither opens a
    // frame under Bob's e+1 KID again. The count is taken here and not at the window below, because the removal check
    // shows only while e+1 is retained, 10 s from the install: a member that skipped the check opens Bob's frames for
    // that long, and after it they are a stale epoch whatever the check does. From here the window's equality spans
    // the retention however late the window opens.
    let (a1, b1, c1) = (
        kid(leaves1[0], ae1.epoch),
        kid(leaves1[1], ae1.epoch),
        kid(leaves1[2], ae1.epoch),
    );
    let mismatch = |s: &Value| {
        s["media"]["failed"]["E_SFRAME_SENDER_MISMATCH"]
            .as_u64()
            .unwrap_or(0)
    };
    let (sa, sc) = (a.stats(), c.stats());
    let counted_after = installed.elapsed();
    let at_alice_carol = (opened(&sa, &b1), opened(&sc, &b1));
    let mismatch_at = (mismatch(&sa), mismatch(&sc));
    hears(&mut a, &c_dev, 700.0, ten);
    hears(&mut c, &a_dev, 440.0, ten);
    let (at_a, at_c) = (cameras(&mut a), cameras(&mut c));
    sees_cameras(
        &mut a,
        &[(&c_dev, at_a[&c_dev].0 + 30)],
        "Alice sees Carol's camera at e+2",
    );
    sees_cameras(
        &mut c,
        &[(&a_dev, at_c[&a_dev].0 + 30)],
        "Carol sees Alice's camera at e+2",
    );
    // The window. From here on, no frame of Alice's or Carol's opens or renders at Bob, and none of Bob's renders at
    // Alice or Carol; none of his has opened there since the count above.
    let (sa, sb, sc) = (a.stats(), b.stats(), c.stats());
    let bob_at = (opened(&sb, &a1), opened(&sb, &c1));
    // Frames under a KID Bob holds no key for are held, then dropped as `holdExpired` 2 s later (the hold's bound):
    // each one counted once, so the count grows only while Alice's and Carol's frames keep reaching him. It lags the
    // window by that 2 s: its growth proves frames arrived from about 2 s before the window to 2 s before its end.
    let expired = |s: &Value| s["media"]["failed"]["holdExpired"].as_u64().unwrap_or(0);
    let reached_bob = expired(&sb);
    // Bob's e+1 frames are refused as a removed member's while e+1 is retained (10 s after the e+2 install), then as a
    // stale epoch for 20 s more. Both are refusals of his frames, and the control counts both, so it reads them for
    // 30 s after the install. Past that his KID is unknown (held, then `holdExpired`), which this control does not
    // count: a window that opens that late fails it.
    let refused = |s: &Value| {
        mismatch(s)
            + s["media"]["failed"]["E_SFRAME_STALE_EPOCH"]
                .as_u64()
                .unwrap_or(0)
    };
    let refused_at = (refused(&sa), refused(&sc));
    let bob_cams = cameras(&mut b);
    let (a_cams, c_cams) = (cameras(&mut a), cameras(&mut c));
    // Bob still publishes: a member that skipped the removal check opens his e+1 frames for its retention, and every
    // one of them since the count after the e+2 install fails the last equality here.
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
    let (sa, sb, sc) = (a.stats(), b.stats(), c.stats());
    // The window's positive controls: Alice's and Carol's frames did reach Bob (held and dropped, about 3 s of two
    // microphones and two cameras; he opened none of them), and Bob's reached Alice and Carol (refused as a removed
    // member's, or as a stale epoch once e+1's retention ran out).
    assert!(
        expired(&sb) > reached_bob + 50,
        "no frame reached Bob in the window: {sb}"
    );
    assert!(
        refused(&sa) > refused_at.0,
        "none of Bob's frames reached Alice: {sa}"
    );
    assert!(
        refused(&sc) > refused_at.1,
        "none of Bob's frames reached Carol: {sc}"
    );
    // The equality's own control: since the count after the e+2 install, Alice and Carol each refused frames of Bob's
    // as a removed member's. That refusal exists only while e+1 is retained, so the count was taken inside the
    // retention, where a member without the removal check opens those frames instead. A count taken after it (an
    // `all_open` that took the whole 10 s) fails here; it does not pass with the removal unchecked.
    assert!(
        mismatch(&sa) > mismatch_at.0 && mismatch(&sc) > mismatch_at.1,
        "the count came {counted_after:?} after the e+2 install, past e+1's 10 s retention: this run could not check \
         the removal (no frame of Bob's was refused as a removed member's after it): {sa} {sc}"
    );
    for (dev, frames) in [(&a_dev, &bob_cams[&a_dev]), (&c_dev, &bob_cams[&c_dev])] {
        assert_eq!(
            cameras(&mut b)[dev.as_str()].0,
            frames.0,
            "Bob rendered a camera frame after he left"
        );
    }
    assert_eq!(
        cameras(&mut a)[&b_dev].0,
        a_cams[&b_dev].0,
        "Alice rendered Bob's camera after he left"
    );
    assert_eq!(
        cameras(&mut c)[&b_dev].0,
        c_cams[&b_dev].0,
        "Carol rendered Bob's camera after he left"
    );
    accounted(&mut a, &[&b_dev, &c_dev]);
    accounted(&mut c, &[&a_dev, &b_dev]);
    accounted(&mut b, &[&a_dev, &c_dev]);
}

/// Whether a watched video's receive stream was replaced between two readings, by its decoded frames. `decoded` is what
/// the stream itself counted before and after: a rebuilt one starts at zero. `shown` is what the app was given, which
/// goes on across a rebuild. So one stream decodes at least as many frames as were shown in between (two are allowed
/// for statistics that are a moment old), and a rebuilt one falls short by what the first had decoded, however long
/// the time in between.
fn rebuilt(decoded: (u64, u64), shown: (u64, u64)) -> bool {
    let grew = |(before, after): (u64, u64)| after as i64 - before as i64;
    grew(decoded) < grew(shown) - 2
}

/// [`rebuilt`] sees a rebuild after a short wait and after a long one, where the new stream's count has passed the old
/// one's, and does not take an old reading for one.
#[test]
fn a_rebuilt_receive_stream_is_seen_by_its_decoded_frames() {
    // One stream: 32 decoded before, then 30 or 450 more shown.
    assert!(!rebuilt((32, 63), (31, 62)));
    assert!(!rebuilt((32, 480), (31, 481)));
    // Rebuilt right after the first reading, and since then every shown frame decoded by the new stream.
    assert!(rebuilt((32, 31), (31, 62)));
    assert!(rebuilt((32, 450), (31, 481)));
}

/// Starting a camera rebuilds none of the videos being watched. A participant's first video publish comes with a start
/// bitrate for libwebrtc. LiveKit's SDK wrote it into the offer, into every video section, the receive-only sections
/// of the watched videos included, and libwebrtc then rebuilt each of their receive streams: every watched video
/// froze for about half a second, and a packet in flight during the rebuild could leave one frozen for good. The
/// vendored SDK hands the start bitrate to libwebrtc's API and leaves the offer alone (core/vendor/README.md,
/// "livekit 0.11.0", the second change; tests/vendored_livekit.rs runs that code). Alice shares her camera and Bob
/// watches it. Bob shares his own, which Alice sees, and he goes on seeing hers. Across that, his receive stream for
/// her camera asks for no key frame: a rebuilt stream starts without one and asks at once, which is how this test
/// fails on upstream's SDK. The count is compared with the one before Bob's share and not with 0, because a first key
/// frame that is slow to decode on a loaded machine is asked for again, which is no rebuild. A rebuilt stream counts
/// from zero, so in such a run equal counts could hide a rebuild; the decoded frames show it then ([`rebuilt`]).
#[test]
#[ignore = "needs dilla-testhost (Go) and the WASI core"]
fn starting_a_camera_does_not_rebuild_the_videos_being_watched() {
    let host = start_host();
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
    a.send("share camera");
    assert_eq!(
        a.next("share", Duration::from_secs(15))["error"],
        Value::Null
    );
    // 30 frames: a rebuilt stream's count falls short by as many.
    sees_cameras(&mut b, &[(&a_dev, 30)], "Bob sees Alice's camera");
    // The decoded count is read before the shown one here and after it below, so a frame between the two readings never
    // looks like a missing one.
    let (asked_before, decoded_before) = b
        .camera_counts(&a_dev)
        .expect("Bob's statistics name the camera he decodes");
    let shown_before = cameras(&mut b)[&a_dev].0;

    // Bob's first video publish: the offer that carries the hint.
    b.send("share camera");
    assert_eq!(
        b.next("share", Duration::from_secs(15))["error"],
        Value::Null
    );
    sees_cameras(&mut a, &[(&b_dev, 5)], "Alice sees Bob's camera");
    // 30 more frames of Alice's camera, about two seconds at the pattern's rate: it did not stay frozen. That it did
    // not freeze for the half second of a rebuild is what the key frame count below shows.
    sees_cameras(
        &mut b,
        &[(&a_dev, shown_before + 30)],
        "Bob goes on seeing Alice's camera after he started his own",
    );
    let shown_after = cameras(&mut b)[&a_dev].0;
    let (asked_after, decoded_after) = b
        .camera_counts(&a_dev)
        .expect("Bob's statistics still name Alice's camera");
    assert_eq!(
        asked_after, asked_before,
        "Bob's receive stream for Alice's camera asked for a key frame when he started his own camera: it was rebuilt"
    );
    assert!(
        !rebuilt((decoded_before, decoded_after), (shown_before, shown_after)),
        "Bob's receive stream for Alice's camera was rebuilt when he started his own: it decoded {decoded_before} frames \
         before and {decoded_after} after, and he was shown {shown_before} and {shown_after}"
    );
}

/// Valid ciphertext under another member’s track identity is never rendered (the retired browser binding check): Erin is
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

/// The Go peer and a client decrypt each other (SP-15 cross-SDK; the retired browser suite ran it with Chromium), with
/// the desktop client as the client: the Go peer (`cmd/dilla-mediabot`) joins as Bob with Bob's leaf and key and publishes its Opus
/// microphone; Alice's desktop call publishes her tone and the camera test pattern. Alice opens Bob's audio under his
/// KID from his verified device with nothing refused, and the Go peer decrypts Alice's microphone and camera with no
/// drop but the SFU's SIF frames. The Go peer publishes no video here: it waits for a camera grant in
/// `CanPublishSources`, and a raw debug token (which allows every source) lists none.
#[test]
#[ignore = "needs dilla-testhost (Go) and the WASI core"]
fn the_go_peer_and_a_rust_client_decrypt_each_other() {
    use std::io::{Read as _, Write as _};
    use std::process::{Command, Stdio};

    // Built with the host, before anything here is timed (support::live::start_host_with).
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
    const BOT_SECONDS: u64 = 20;
    let mut bot = Bot(Some(
        Command::new(mediabot())
            .args(["-url", &url, "-token", &b_token, "-base-key-file", "-"])
            .args([
                "-leaf",
                &be.own_leaf.to_string(),
                "-epoch",
                &be.epoch.to_string(),
            ])
            .args(["-roster", &roster.join(","), "-publish", "opus"])
            .args(["-subscribe", "-expect-device", &a_dev, "-duration"])
            .arg(format!("{BOT_SECONDS}s"))
            .arg("-media")
            .arg(&media_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("dilla-mediabot starts"),
    ));
    let child = bot.0.as_mut().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        writeln!(stdin, "{}", hex(&be.key)).unwrap();
    }
    let drain = |mut r: Box<dyn std::io::Read + Send>| {
        std::thread::spawn(move || {
            let mut all = Vec::new();
            let _ = r.read_to_end(&mut all);
            all
        })
    };
    let stdout = drain(Box::new(child.stdout.take().unwrap()));
    let stderr = drain(Box::new(child.stderr.take().unwrap()));

    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let s = a.stats();
        let verified = s["media"]["verified"][b_dev.as_str()].as_u64().unwrap_or(0);
        if opened(&s, &b_kid) > 50 && verified > 50 {
            refused_none(&s);
            break;
        }
        assert!(
            Instant::now() < deadline,
            "Alice never opened the Go peer's audio: {s}"
        );
        std::thread::sleep(Duration::from_millis(250));
    }
    // Opened is not played: the Go peer's 1 kHz tone (internal/media/testdata/tone.ogg) decodes at Alice.
    hears(&mut a, &b_dev, 1000.0, Duration::from_secs(10));

    let status = bot.wait(Duration::from_secs(BOT_SECONDS + 30));
    let (stdout, stderr) = (stdout.join().unwrap(), stderr.join().unwrap());
    assert!(
        status.success(),
        "dilla-mediabot exited {status}: {}",
        String::from_utf8_lossy(&stderr)
    );
    let report: Value = serde_json::from_slice(&stdout).expect("one JSON report");
    // Printed without its drop samples (clear header bytes, reported never logged).
    let summary = json!({
        "published": report["published"],
        "decrypted_by_kind": report["decrypted_by_kind"],
        "dropped": report["dropped"],
    });
    let published: Vec<&String> = report["published"].as_object().unwrap().keys().collect();
    assert_eq!(published, ["opus"], "{summary}");
    assert!(
        report["decrypted_by_kind"]["microphone"].as_u64().unwrap() > 50,
        "{summary}"
    );
    assert!(
        report["decrypted_by_kind"]["camera"].as_u64().unwrap() > 0,
        "{summary}"
    );
    for (code, n) in report["dropped"].as_object().unwrap() {
        assert!(
            code == "sif" || n.as_u64() == Some(0),
            "the Go peer dropped {code}: {summary}"
        );
    }
    // The SFU's SIF frames (it sends them on a track the Go peer has left) are refused before any header is read.
    refused_none(&a.stats());
}

/// The Go peer's process: killed and reaped if the test ends (or panics) before it exits.
struct Bot(Option<std::process::Child>);

impl Bot {
    /// Waits for the bot to exit on its own, for at most `timeout`; past it the bot is killed and the test fails.
    fn wait(&mut self, timeout: Duration) -> std::process::ExitStatus {
        let child = self.0.as_mut().unwrap();
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                self.0 = None;
                return status;
            }
            assert!(
                Instant::now() < deadline,
                "dilla-mediabot did not exit within {timeout:?}"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

impl Drop for Bot {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// No frame refused but the SFU's own SIF frames and, as runner timing, a few held frames whose hold ran out before
/// their track was bound (`holdExpired`: dropped, never opened). Every other refusal is a failure of the crypto path.
fn refused_none(s: &Value) {
    let f = &s["media"]["failed"];
    let timing = f["holdExpired"].as_u64().unwrap_or(0);
    assert_eq!(
        failed(s) - f["sif"].as_u64().unwrap_or(0) - timing,
        0,
        "{s}"
    );
    assert!(timing <= 10, "{s}");
}
