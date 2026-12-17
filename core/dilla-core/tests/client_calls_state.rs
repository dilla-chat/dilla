//! Wire 10: a screen share's quality travels encrypted in the call's own group as a call-state
//! payload (upload class 6, `authenticated_data` `"dilla call state v1"`, protocol/04 § Call state
//! payload). A call-group row of class 6 is decrypted and accepted only as a well-formed call
//! state from a non-Bot member that owns the stream it names; in a community voice call, a DM call
//! and a group-DM call alike. Alice is a `ClientCore`; Bob is a fixture member (`RawPeer`).
#![cfg(not(target_arch = "wasm32"))]
mod client_support;
use client_support::*;
use dilla_core::assets::{
    AAD_CALL_STATE_MLS, AAD_PLAY_MLS, CallState, ShareQuality, Watching, decode_call_state,
    encode_call_state,
};
use dilla_core::cbor::{Encoder, decode_strict};
use dilla_core::client::ClientCore;
use dilla_core::mls::DillaProcessed;
use tls_codec::{Deserialize as _, Serialize as _};

/// One element of the apply result's `call_states` (index 8).
#[derive(Debug, PartialEq, Eq)]
struct State {
    sender_user: [u8; 16],
    sender_device: [u8; 16],
    kind: u64,
    stream: [u8; 16],
    height: u64,
    fps: u64,
    seq: u64,
    recv_ts: u64,
    /// Kind 2's watched set (kind 1 has none, and kind 2 no stream, height or fps).
    streams: Vec<[u8; 16]>,
}

struct CallApplied {
    next_seq: u64,
    plays: usize,
    states: Vec<State>,
}

/// A call-group apply result: the six common elements, a null seventh, the plays, the call states.
fn decode_call_applied(bytes: &[u8]) -> CallApplied {
    decode_strict(bytes, |d| {
        d.array(9)?;
        d.uint()?;
        d.uint()?;
        let next_seq = d.uint()?;
        d.skip()?;
        d.uint()?;
        d.uint()?;
        assert!(d.try_null()?);
        let plays = d.array_len()?;
        for _ in 0..plays {
            d.skip()?;
        }
        let n = d.array_len()?;
        let mut states = Vec::with_capacity(n);
        for _ in 0..n {
            let len = d.array_len()?;
            let (sender_user, sender_device, kind) =
                (d.bytes_exact::<16>()?, d.bytes_exact::<16>()?, d.uint()?);
            states.push(if len == 8 {
                State {
                    sender_user,
                    sender_device,
                    kind,
                    stream: d.bytes_exact::<16>()?,
                    height: d.uint()?,
                    fps: d.uint()?,
                    seq: d.uint()?,
                    recv_ts: d.uint()?,
                    streams: vec![],
                }
            } else {
                assert_eq!((len, kind), (6, 2), "kind 2 is six elements");
                let streams = (0..d.array_len()?)
                    .map(|_| d.bytes_exact::<16>())
                    .collect::<Result<Vec<_>, _>>()?;
                State {
                    sender_user,
                    sender_device,
                    kind,
                    stream: [0; 16],
                    height: 0,
                    fps: 0,
                    seq: d.uint()?,
                    recv_ts: d.uint()?,
                    streams,
                }
            });
        }
        Ok(CallApplied {
            next_seq,
            plays,
            states,
        })
    })
    .expect("a nine-element call-group apply result")
}

fn apply_raw(core: &mut ClientCore, from: u64, relay: &Relay) -> Vec<u8> {
    core.group_apply(
        &relay.group_id,
        &relay.handshakes_from(from),
        &relay.messages_from(from),
        relay.through(),
    )
    .expect("group_apply")
}

fn apply(alice: &mut Core, relay: &Relay) -> CallApplied {
    let from = alice.group(&relay.group_id).expect("call row").next_seq;
    decode_call_applied(&apply_raw(&mut alice.core, from, relay))
}

fn send_raw(
    peer: &mut RawPeer,
    relay: &mut Relay,
    plaintext: &[u8],
    aad: &[u8],
    class: u64,
) -> u64 {
    let group = peer.group.as_mut().expect("joined");
    let blob = group
        .create_raw_message(&peer.provider, &peer.signer, plaintext, aad)
        .expect("create_raw_message")
        .tls_serialize_detached()
        .expect("serialize");
    let epoch = group.epoch();
    post_blob(relay, peer.device, epoch, &blob, class)
}

fn post_blob(relay: &mut Relay, device: [u8; 16], epoch: u64, blob: &[u8], class: u64) -> u64 {
    let mut e = Encoder::new();
    e.array(3).uint(epoch).bytes(blob).uint(class);
    seq_of_answer(&relay.post_message(device, &e.into_vec()).expect("upload"))
}

/// The sender's counter every fixture call state carries.
const SENT: u64 = 1_765_620_003_000;

fn quality(stream: [u8; 16], height: u32, fps: u32) -> Vec<u8> {
    encode_call_state(&CallState::Quality(ShareQuality {
        stream,
        height,
        fps,
        seq: SENT,
    }))
}

fn watched(streams: &[[u8; 16]]) -> Vec<u8> {
    encode_call_state(&CallState::Watching(Watching {
        streams: streams.to_vec(),
        seq: SENT,
    }))
}

/// `[v = 1, 2, streams, seq]` as given, sorted or not.
fn raw_watched(streams: &[&[u8]]) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(4).uint(1).uint(2).array(streams.len());
    for s in streams {
        e.bytes(s);
    }
    e.uint(SENT);
    e.into_vec()
}

/// `peer` sends its own stream's quality, well formed, as class 6.
fn send_state(peer: &mut RawPeer, relay: &mut Relay, height: u32, fps: u32) -> u64 {
    let stream = peer.device;
    send_raw(
        peer,
        relay,
        &quality(stream, height, fps),
        AAD_CALL_STATE_MLS,
        6,
    )
}

fn recv_ts_of(relay: &Relay, seq: u64) -> u64 {
    relay
        .messages
        .iter()
        .find(|m| m.seq == seq)
        .expect("the row")
        .recv_ts
}

fn bob_state(bob: &RawPeer, relay: &Relay, seq: u64, height: u64, fps: u64) -> State {
    State {
        sender_user: bob.user,
        sender_device: bob.device,
        kind: 1,
        stream: bob.device,
        height,
        fps,
        seq: SENT,
        recv_ts: recv_ts_of(relay, seq),
        streams: vec![],
    }
}

fn bob_watching(bob: &RawPeer, relay: &Relay, seq: u64, streams: Vec<[u8; 16]>) -> State {
    State {
        sender_user: bob.user,
        sender_device: bob.device,
        kind: 2,
        stream: [0; 16],
        height: 0,
        fps: 0,
        seq: SENT,
        recv_ts: recv_ts_of(relay, seq),
        streams,
    }
}

#[test]
fn a_call_state_is_read_in_a_community_call() {
    let (mut call, mut alice, mut bob, _) = call_raw_bob();
    let seq = send_state(&mut bob, &mut call, 1080, 60);
    let out = apply(&mut alice, &call);
    assert_eq!(out.states, vec![bob_state(&bob, &call, seq, 1080, 60)]);
    assert_eq!(out.plays, 0);
    assert_eq!(out.next_seq, seq + 1);
    assert!(alice.timeline(&CALL).is_empty(), "never a timeline row");
}

/// A DM call takes call states too (it has no soundboard, but it shares screens).
#[test]
fn a_call_state_is_read_and_sent_in_a_dm_call() {
    let instance = Instance::generate();
    let mut call = Relay::new(CALL);
    let mut alice = ready_core(0xa1, "alice");
    alice.call_create_and_register(&mut call, &instance, None, &DM);
    let mut bob = RawPeer::new(0xb2, 0xb3);
    bob.join_external_as(&mut call, &call_binding(None, DM));
    alice.sync(&call);
    let body = bob.device_list_body();
    ingest_list_body(&mut alice, &call, bob.user, bob.device, &body);
    let seq = send_state(&mut bob, &mut call, 720, 30);
    assert_eq!(
        apply(&mut alice, &call).states,
        vec![bob_state(&bob, &call, seq, 720, 30)]
    );
    alice
        .core
        .call_state_send(&CALL, 1440, 60, 1)
        .expect("a DM call sends call state");
}

/// `call_state_send` seals the own stream's quality with the call-state `authenticated_data`, as
/// class 6, at the call group's epoch; a member decrypts the very payload, naming the sender's
/// own device as the stream.
#[test]
fn call_state_send_round_trips() {
    let (mut call, mut alice, mut bob, _) = call_raw_bob();
    let out = alice
        .core
        .call_state_send(&CALL, 1080, 60, 42)
        .expect("call_state_send");
    let (group, body) = decode_strict(&out, |d| {
        d.array(2)?;
        Ok((d.bytes_exact::<16>()?, d.bytes()?.to_vec()))
    })
    .expect("[group_id, upload_body]");
    assert_eq!(group, CALL);
    let (epoch, blob, class) = decode_strict(&body, |d| {
        d.array(3)?;
        Ok((d.uint()?, d.bytes()?.to_vec(), d.uint()?))
    })
    .expect("[epoch, private_message, class]");
    assert_eq!(class, 6);
    assert!(
        blob.len() <= 1024,
        "a call state fits the instance's 1 KiB ceiling: {} bytes",
        blob.len()
    );
    assert_eq!(epoch, bob.group.as_ref().unwrap().epoch());
    let seq = post_blob(&mut call, alice.device, epoch, &blob, class);
    let message = openmls::prelude::MlsMessageIn::tls_deserialize_exact(&blob)
        .expect("mls message")
        .try_into_protocol_message()
        .expect("protocol message");
    let raw = match bob
        .group
        .as_mut()
        .unwrap()
        .process_raw_message(&bob.provider, message)
        .expect("bob decrypts")
    {
        DillaProcessed::Raw(raw) => raw,
        other => panic!("not an application message: {other:?}"),
    };
    assert_eq!(raw.aad, AAD_CALL_STATE_MLS);
    assert_eq!(
        decode_call_state(&raw.plaintext),
        Ok(CallState::Quality(ShareQuality {
            stream: alice.device,
            height: 1080,
            fps: 60,
            seq: 42,
        }))
    );
    // Its own upload carries nothing back to Alice.
    let applied = apply(&mut alice, &call);
    assert!(applied.states.is_empty());
    assert_eq!(applied.next_seq, seq + 1);
}

#[test]
fn call_state_send_refusals() {
    let (_call, mut alice, _bob, _) = call_raw_bob();
    for (h, f) in [(0, 60), (8641, 60), (1080, 0), (1080, 241)] {
        assert_eq!(
            code(alice.core.call_state_send(&CALL, h, f, 1)),
            "E_CORE_INPUT",
            "{h}p{f}"
        );
    }
    assert_eq!(
        code(alice.core.call_state_send(&GROUP, 1080, 60, 1)),
        "E_CORE_NOT_FOUND"
    );
}

/// The `authenticated_data` keeps the classes apart: a call state under the play string, or with
/// none, and a play-string message as class 6, are dropped; so is a call state uploaded as a play.
#[test]
fn the_wrong_aad_or_class_is_dropped() {
    let (mut call, mut alice, mut bob, _) = call_raw_bob();
    let stream = bob.device;
    send_raw(
        &mut bob,
        &mut call,
        &quality(stream, 1080, 60),
        AAD_PLAY_MLS,
        6,
    );
    send_raw(&mut bob, &mut call, &quality(stream, 1080, 60), b"", 6);
    send_raw(
        &mut bob,
        &mut call,
        &quality(stream, 1080, 60),
        AAD_CALL_STATE_MLS,
        3,
    );
    send_raw(
        &mut bob,
        &mut call,
        &quality(stream, 1080, 60),
        AAD_CALL_STATE_MLS,
        1,
    );
    let out = apply(&mut alice, &call);
    assert!(out.states.is_empty());
    assert_eq!(out.plays, 0);
    // The group still reads the next well-formed one.
    let seq = send_state(&mut bob, &mut call, 720, 30);
    assert_eq!(
        apply(&mut alice, &call).states,
        vec![bob_state(&bob, &call, seq, 720, 30)]
    );
}

#[test]
fn garbage_is_dropped() {
    let (mut call, mut alice, mut bob, _) = call_raw_bob();
    let stream = bob.device;
    // The brief's first map shape, and the array without its counter.
    let map = vec![0xa4, 0x01, 0x01, 0x02, 0x40, 0x03, 0x01, 0x04, 0x01];
    let mut five = Encoder::new();
    five.array(5)
        .uint(1)
        .uint(1)
        .bytes(&stream)
        .uint(1080)
        .uint(60);
    let mut six_of_kind_2 = Encoder::new();
    six_of_kind_2
        .array(6)
        .uint(1)
        .uint(2)
        .bytes(&stream)
        .uint(1080)
        .uint(60)
        .uint(SENT);
    for body in [
        vec![],
        vec![0xa0],
        map,
        five.into_vec(),
        quality(stream, 8641, 60),
        quality(stream, 1080, 241),
        six_of_kind_2.into_vec(),
    ] {
        send_raw(&mut bob, &mut call, &body, AAD_CALL_STATE_MLS, 6);
    }
    let out = apply(&mut alice, &call);
    assert!(out.states.is_empty(), "{:?}", out.states);
}

/// A member's call state about another device's stream is not its owner's: dropped.
#[test]
fn a_non_owner_is_dropped() {
    let (mut call, mut alice, mut bob, _) = call_raw_bob();
    let alices = alice.device;
    send_raw(
        &mut bob,
        &mut call,
        &quality(alices, 1080, 60),
        AAD_CALL_STATE_MLS,
        6,
    );
    send_raw(
        &mut bob,
        &mut call,
        &quality([0x11; 16], 1080, 60),
        AAD_CALL_STATE_MLS,
        6,
    );
    assert!(apply(&mut alice, &call).states.is_empty());
}

/// Review M6: a call state whose upload names another device than its MLS sender is dropped: the
/// instance's uploader and the sealing leaf must be one device.
#[test]
fn an_uploader_other_than_the_sender_is_dropped() {
    let (mut call, mut alice, mut bob, _) = call_raw_bob();
    let group = bob.group.as_mut().expect("joined");
    let blob = group
        .create_raw_message(
            &bob.provider,
            &bob.signer,
            &quality(bob.device, 1080, 60),
            AAD_CALL_STATE_MLS,
        )
        .expect("create_raw_message")
        .tls_serialize_detached()
        .expect("serialize");
    let epoch = group.epoch();
    post_blob(&mut call, alice.device, epoch, &blob, 6);
    post_blob(&mut call, [0x22; 16], epoch, &blob, 6);
    assert!(apply(&mut alice, &call).states.is_empty());
    // Its own upload is taken.
    let seq = send_state(&mut bob, &mut call, 720, 30);
    assert_eq!(
        apply(&mut alice, &call).states,
        vec![bob_state(&bob, &call, seq, 720, 30)]
    );
}

/// A sender whose leaf this device cannot validate, or a Bot, is dropped.
#[test]
fn an_unlisted_leaf_or_a_bot_is_dropped() {
    let (mut call, mut alice, mut bob, _) = call_raw_bob();
    let mut forged = RawPeer::new_with_keys(0xb2, 0xd4, 0xb2, 0xf2);
    let joined = forged.join_external_call(&mut call);
    alice.sync(&call);
    bob.apply_commit(&call, joined);
    send_state(&mut forged, &mut call, 1080, 60);
    assert!(apply(&mut alice, &call).states.is_empty());
    alice
        .core
        .account_kind_ingest(&bob.user, &account_kind_attestation(&bob.user, 1))
        .expect("attested Bot");
    send_state(&mut bob, &mut call, 1080, 60);
    assert!(apply(&mut alice, &call).states.is_empty());
}

/// A Bot's core reads no call state, and its call-group result keeps six elements.
#[test]
fn a_bot_core_keeps_six_elements() {
    const OP: [u8; 16] = [0x55; 16];
    let mut bot = ClientCore::open(memory()).expect("open");
    bot.bot_bootstrap_begin(&INSTANCE, &COMMUNITY, &[0x33; 16], &[0x77; 32])
        .expect("bootstrap begin");
    bot.bot_bootstrap_complete(&[0x44; 16], "state bot", NOW)
        .expect("bootstrap complete");
    let mut call = Relay::new(CALL);
    let upload = bot
        .bot_group_create(
            &OP,
            &CALL,
            &VOICE,
            1,
            POLICY,
            &Instance::generate().public(),
        )
        .expect("bot call group");
    call.register(&upload).expect("register");
    bot.bot_group_registered(&OP, &CALL, 1).expect("registered");
    let mut bob = RawPeer::new(0xb2, 0xb3);
    bob.join_external_call(&mut call);
    let seq = send_state(&mut bob, &mut call, 1080, 60);
    let out = apply_raw(&mut bot, 1, &call);
    let next_seq = decode_strict(&out, |d| {
        d.array(6)?;
        d.uint()?;
        d.uint()?;
        let next = d.uint()?;
        d.skip()?;
        d.uint()?;
        d.uint()?;
        Ok(next)
    })
    .expect("a six-element apply result");
    assert_eq!(next_seq, seq + 1);
}

/// Kind 2: a member's watched set is read from it, whichever streams it names (a watched set
/// speaks for its sender only); the very streams, ascending, come back.
#[test]
fn a_watched_set_is_read_from_its_sender() {
    let (mut call, mut alice, mut bob, _) = call_raw_bob();
    let mut sorted = vec![[0x11; 16], alice.device];
    sorted.sort_unstable();
    let seq = send_raw(
        &mut bob,
        &mut call,
        &watched(&sorted),
        AAD_CALL_STATE_MLS,
        6,
    );
    let empty = send_raw(&mut bob, &mut call, &watched(&[]), AAD_CALL_STATE_MLS, 6);
    assert_eq!(
        apply(&mut alice, &call).states,
        vec![
            bob_watching(&bob, &call, seq, sorted),
            bob_watching(&bob, &call, empty, vec![]),
        ]
    );
}

/// `call_watching_send` seals the watched set, sorted and without a repeat, as class 6 with the
/// call-state `authenticated_data`; a full set of 16 still fits the 1 KiB ceiling.
#[test]
fn call_watching_send_round_trips() {
    let (mut call, mut alice, mut bob, _) = call_raw_bob();
    let mut streams: Vec<[u8; 16]> = (0..16u8).rev().map(|i| [i; 16]).collect();
    streams.push([3; 16]);
    let out = alice
        .core
        .call_watching_send(&CALL, &streams, 42)
        .expect("call_watching_send");
    let body = decode_strict(&out, |d| {
        d.array(2)?;
        assert_eq!(d.bytes_exact::<16>()?, CALL);
        Ok(d.bytes()?.to_vec())
    })
    .expect("[group_id, upload_body]");
    let (epoch, blob, class) = decode_strict(&body, |d| {
        d.array(3)?;
        Ok((d.uint()?, d.bytes()?.to_vec(), d.uint()?))
    })
    .expect("[epoch, private_message, class]");
    assert_eq!(class, 6);
    assert!(
        blob.len() <= 1024,
        "a full watched set fits the instance's 1 KiB ceiling: {} bytes",
        blob.len()
    );
    let seq = post_blob(&mut call, alice.device, epoch, &blob, class);
    let message = openmls::prelude::MlsMessageIn::tls_deserialize_exact(&blob)
        .expect("mls message")
        .try_into_protocol_message()
        .expect("protocol message");
    let raw = match bob
        .group
        .as_mut()
        .unwrap()
        .process_raw_message(&bob.provider, message)
        .expect("bob decrypts")
    {
        DillaProcessed::Raw(raw) => raw,
        other => panic!("not an application message: {other:?}"),
    };
    assert_eq!(raw.aad, AAD_CALL_STATE_MLS);
    assert_eq!(
        decode_call_state(&raw.plaintext),
        Ok(CallState::Watching(Watching {
            streams: (0..16u8).map(|i| [i; 16]).collect(),
            seq: 42,
        }))
    );
    let applied = apply(&mut alice, &call);
    assert!(applied.states.is_empty(), "its own upload");
    assert_eq!(applied.next_seq, seq + 1);
    // An empty set is sent; 17 streams are not; nor is a set into a group that is no call.
    alice
        .core
        .call_watching_send(&CALL, &[], 43)
        .expect("an empty set");
    let seventeen: Vec<[u8; 16]> = (0..17u8).map(|i| [i; 16]).collect();
    assert_eq!(
        code(alice.core.call_watching_send(&CALL, &seventeen, 44)),
        "E_CORE_INPUT"
    );
    assert_eq!(
        code(alice.core.call_watching_send(&GROUP, &[], 44)),
        "E_CORE_NOT_FOUND"
    );
}

/// A malformed watched set is dropped whole: 17 streams, a repeat, an unsorted set, a 15-byte key.
#[test]
fn a_bad_watched_set_is_dropped() {
    let (mut call, mut alice, mut bob, _) = call_raw_bob();
    let seventeen: Vec<[u8; 16]> = (0..17u8).map(|i| [i; 16]).collect();
    let seventeen: Vec<&[u8]> = seventeen.iter().map(|s| s.as_slice()).collect();
    for body in [
        raw_watched(&seventeen),
        raw_watched(&[&[1; 16], &[1; 16]]),
        raw_watched(&[&[2; 16], &[1; 16]]),
        raw_watched(&[&[1; 15]]),
    ] {
        send_raw(&mut bob, &mut call, &body, AAD_CALL_STATE_MLS, 6);
    }
    assert!(apply(&mut alice, &call).states.is_empty());
}

/// A watched set posted under another device than its MLS sender is dropped (the uploader rule
/// holds for kind 2 as for kind 1).
#[test]
fn a_watched_set_from_another_uploader_is_dropped() {
    let (mut call, mut alice, mut bob, _) = call_raw_bob();
    let group = bob.group.as_mut().expect("joined");
    let blob = group
        .create_raw_message(
            &bob.provider,
            &bob.signer,
            &watched(&[alice.device]),
            AAD_CALL_STATE_MLS,
        )
        .expect("create_raw_message")
        .tls_serialize_detached()
        .expect("serialize");
    let epoch = group.epoch();
    post_blob(&mut call, [0x22; 16], epoch, &blob, 6);
    assert!(apply(&mut alice, &call).states.is_empty());
}
