//! Wire 10: a screen share's quality travels encrypted in the call's own group as a call-state
//! payload (upload class 6, `authenticated_data` `"dilla call state v1"`, protocol/04 § Call state
//! payload). A call-group row of class 6 is decrypted and accepted only as a well-formed call
//! state from a non-Bot member that owns the stream it names; in a community voice call, a DM call
//! and a group-DM call alike. Alice is a `ClientCore`; Bob is a fixture member (`RawPeer`).
#![cfg(not(target_arch = "wasm32"))]
mod client_support;
use client_support::*;
use dilla_core::assets::{
    AAD_CALL_STATE_MLS, AAD_PLAY_MLS, CallState, ChatLine, MAX_CHAT_BYTES, ShareQuality, Watching,
    decode_call_state, encode_call_state,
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
    /// Kind 3's line id and text, and its place in the group's log.
    line: Option<([u8; 16], String, u64)>,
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
            states.push(if kind == 1 {
                assert_eq!(len, 8, "kind 1 is eight elements");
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
                    line: None,
                }
            } else if kind == 3 {
                assert_eq!(len, 8, "kind 3 is eight elements");
                let (line, text) = (d.bytes_exact::<16>()?, d.text()?.to_owned());
                let (seq, recv_ts) = (d.uint()?, d.uint()?);
                State {
                    sender_user,
                    sender_device,
                    kind,
                    stream: [0; 16],
                    height: 0,
                    fps: 0,
                    streams: vec![],
                    line: Some((line, text, d.uint()?)),
                    seq,
                    recv_ts,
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
                    line: None,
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
        line: None,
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
        line: None,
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

/// The id of the fixture's line, and its text: found nowhere else in these tests.
const LINE: [u8; 16] = [0x3c; 16];
const SUPPER: &str = "supper is ready";

/// `[v = 1, kind, line, text, seq]` as given; kind 3 is a line of the call's chat.
fn raw_line(kind: u64, text: &str) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(5)
        .uint(1)
        .uint(kind)
        .bytes(&LINE)
        .text(text)
        .uint(SENT);
    e.into_vec()
}

/// `peer` sends a line, well formed, as class 6.
fn send_line(peer: &mut RawPeer, relay: &mut Relay, text: &str) -> u64 {
    send_raw(peer, relay, &raw_line(3, text), AAD_CALL_STATE_MLS, 6)
}

fn line_of(peer: &RawPeer, relay: &Relay, seq: u64, text: &str) -> State {
    State {
        kind: 3,
        line: Some((LINE, text.to_owned(), seq)),
        ..bob_watching(peer, relay, seq, vec![])
    }
}

/// `[epoch, private_message, class]` of a `call_*_send`'s `[group_id, upload_body]`.
fn upload_of(out: &[u8]) -> (u64, Vec<u8>, u64) {
    let body = decode_strict(out, |d| {
        d.array(2)?;
        assert_eq!(d.bytes_exact::<16>()?, CALL);
        Ok(d.bytes()?.to_vec())
    })
    .expect("[group_id, upload_body]");
    decode_strict(&body, |d| {
        d.array(3)?;
        Ok((d.uint()?, d.bytes()?.to_vec(), d.uint()?))
    })
    .expect("[epoch, private_message, class]")
}

/// What `peer` reads of a sealed call state: its `authenticated_data` and its plaintext.
fn open_as(peer: &mut RawPeer, blob: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let message = openmls::prelude::MlsMessageIn::tls_deserialize_exact(blob)
        .expect("mls message")
        .try_into_protocol_message()
        .expect("protocol message");
    match peer
        .group
        .as_mut()
        .unwrap()
        .process_raw_message(&peer.provider, message)
        .expect("the peer decrypts")
    {
        DillaProcessed::Raw(raw) => (raw.aad, raw.plaintext),
        other => panic!("not an application message: {other:?}"),
    }
}

/// `call_chat_send` seals the line as class 6 with the call-state `authenticated_data`; a member
/// reads the very payload, and the sender's own upload carries nothing back to it.
#[test]
fn call_chat_send_round_trips() {
    let (mut call, mut alice, mut bob, _) = call_raw_bob();
    let out = alice
        .core
        .call_chat_send(&CALL, &LINE, SUPPER, 42)
        .expect("call_chat_send");
    let (epoch, blob, class) = upload_of(&out);
    assert_eq!(class, 6);
    assert_eq!(epoch, bob.group.as_ref().unwrap().epoch());
    assert!(
        !out.windows(SUPPER.len()).any(|w| w == SUPPER.as_bytes()),
        "the upload is sealed"
    );
    let seq = post_blob(&mut call, alice.device, epoch, &blob, class);
    let (aad, plaintext) = open_as(&mut bob, &blob);
    assert_eq!(aad, AAD_CALL_STATE_MLS);
    assert_eq!(
        decode_call_state(&plaintext),
        Ok(CallState::Chat(ChatLine {
            line: LINE,
            text: SUPPER.to_owned(),
            seq: 42,
        }))
    );
    let applied = apply(&mut alice, &call);
    assert!(applied.states.is_empty(), "its own upload");
    assert_eq!(applied.next_seq, seq + 1);
    // The instance sees sizes: a short line is as large as a share's quality.
    let quality = alice
        .core
        .call_state_send(&CALL, 1080, 60, 43)
        .expect("call_state_send");
    assert_eq!(upload_of(&quality).1.len(), blob.len());
}

/// A bad text is refused before anything is sealed, and no error says any of it.
#[test]
fn call_chat_send_refusals() {
    let (_call, mut alice, _bob, _) = call_raw_bob();
    let long = SUPPER.repeat(50);
    let nul = format!("{SUPPER}\0");
    for text in ["", " \n ", "\u{200b}", &long, &nul] {
        let e = alice
            .core
            .call_chat_send(&CALL, &LINE, text, 1)
            .expect_err("a bad text");
        assert_eq!(e.code, "E_CORE_INPUT");
        let printed = format!("{e} {e:?}");
        assert!(!printed.contains("supper"), "{printed}");
    }
    assert_eq!(
        code(alice.core.call_chat_send(&GROUP, &LINE, SUPPER, 1)),
        "E_CORE_NOT_FOUND"
    );
}

/// The longest text, with the largest counter, stays under the instance's ceiling for class 6.
#[test]
fn a_full_line_fits_the_ceiling() {
    let (_call, mut alice, mut bob, _) = call_raw_bob();
    let text = "å".repeat(MAX_CHAT_BYTES / 2);
    assert_eq!(text.len(), 640);
    let out = alice
        .core
        .call_chat_send(&CALL, &[0xff; 16], &text, u64::MAX)
        .expect("a full line");
    let (_, blob, _) = upload_of(&out);
    println!("a full line is {} bytes sealed", blob.len());
    assert!(blob.len() <= 1024, "{} bytes", blob.len());
    let (_, plaintext) = open_as(&mut bob, &blob);
    assert!(decode_call_state(&plaintext).is_ok());
}

#[test]
fn a_line_is_read_from_its_sender() {
    let (mut call, mut alice, mut bob, _) = call_raw_bob();
    let first = send_line(&mut bob, &mut call, SUPPER);
    let second = send_line(&mut bob, &mut call, "in\nfive minutes");
    let out = apply(&mut alice, &call);
    assert_eq!(
        out.states,
        vec![
            line_of(&bob, &call, first, SUPPER),
            line_of(&bob, &call, second, "in\nfive minutes"),
        ]
    );
    assert_eq!(out.next_seq, second + 1);
    assert!(alice.timeline(&CALL).is_empty(), "never a timeline row");
}

/// A Bot is heard no line, by its credential or by the instance's attestation, and sends none.
#[test]
fn a_bot_sends_and_is_heard_no_line() {
    let (mut call, mut alice, mut bob, _) = call_raw_bob();
    let mut bot = RawPeer::new_bot(0xe2, 0xe3);
    let joined = bot.join_external_call(&mut call);
    alice.sync(&call);
    bob.apply_commit(&call, joined);
    let body = bot.device_list_body();
    ingest_list_body(&mut alice, &call, bot.user, bot.device, &body);
    send_line(&mut bot, &mut call, SUPPER);
    assert!(apply(&mut alice, &call).states.is_empty());
    alice
        .core
        .account_kind_ingest(&bob.user, &account_kind_attestation(&bob.user, 1))
        .expect("attested Bot");
    send_line(&mut bob, &mut call, SUPPER);
    assert!(apply(&mut alice, &call).states.is_empty());

    const OP: [u8; 16] = [0x55; 16];
    let mut own = ClientCore::open(memory()).expect("open");
    own.bot_bootstrap_begin(&INSTANCE, &COMMUNITY, &[0x33; 16], &[0x77; 32])
        .expect("bootstrap begin");
    own.bot_bootstrap_complete(&[0x44; 16], "line bot", NOW)
        .expect("bootstrap complete");
    let mut call = Relay::new(CALL);
    let signer = Instance::generate().public();
    let upload = own
        .bot_group_create(&OP, &CALL, &VOICE, 1, POLICY, &signer)
        .expect("bot call group");
    call.register(&upload).expect("register");
    own.bot_group_registered(&OP, &CALL, 1).expect("registered");
    assert_eq!(
        code(own.call_chat_send(&CALL, &LINE, SUPPER, 1)),
        "E_CORE_INPUT"
    );
}

#[test]
fn a_line_from_an_unlisted_leaf_is_dropped() {
    let (mut call, mut alice, mut bob, _) = call_raw_bob();
    let mut forged = RawPeer::new_with_keys(0xb2, 0xd4, 0xb2, 0xf2);
    let joined = forged.join_external_call(&mut call);
    alice.sync(&call);
    bob.apply_commit(&call, joined);
    send_line(&mut forged, &mut call, SUPPER);
    assert!(apply(&mut alice, &call).states.is_empty());
    // The others are still heard.
    let seq = send_line(&mut bob, &mut call, SUPPER);
    assert_eq!(
        apply(&mut alice, &call).states,
        vec![line_of(&bob, &call, seq, SUPPER)]
    );
}

#[test]
fn a_line_uploaded_by_another_device_is_dropped() {
    let (mut call, mut alice, mut bob, _) = call_raw_bob();
    let group = bob.group.as_mut().expect("joined");
    let blob = group
        .create_raw_message(
            &bob.provider,
            &bob.signer,
            &raw_line(3, SUPPER),
            AAD_CALL_STATE_MLS,
        )
        .expect("create_raw_message")
        .tls_serialize_detached()
        .expect("serialize");
    let epoch = group.epoch();
    post_blob(&mut call, [0x22; 16], epoch, &blob, 6);
    assert!(apply(&mut alice, &call).states.is_empty());
}

/// The instance appends `blob` as a class-6 row, whatever its epoch: it checks nothing here.
fn serve(relay: &mut Relay, device: [u8; 16], epoch: u64, blob: Vec<u8>) -> u64 {
    let seq = seq_of_answer(&relay.push_message(device, epoch, Some(blob), false));
    relay.messages.last_mut().expect("the row").class = Some(6);
    seq
}

/// Attacker: an instance that serves a line after the commit which took its sender out of the
/// call. The line was sealed while its sender was in, and it is no line of the call any more.
#[test]
fn a_line_from_someone_who_was_removed_is_dropped() {
    let instance = Instance::generate();
    let mut call = Relay::new(CALL);
    let mut alice = ready_core(0xa1, "alice");
    alice.call_create_and_register(&mut call, &instance, Some(&COMMUNITY), &VOICE);
    let mut bob = RawPeer::new(0xb2, 0xb3);
    bob.join_external_call(&mut call);
    alice.sync(&call);
    let body = bob.device_list_body();
    ingest_list_body(&mut alice, &call, bob.user, bob.device, &body);
    let seq = send_line(&mut bob, &mut call, SUPPER);
    assert_eq!(
        apply(&mut alice, &call).states,
        vec![line_of(&bob, &call, seq, SUPPER)]
    );
    let group = bob.group.as_mut().expect("joined");
    let epoch = group.epoch();
    let blob = group
        .create_raw_message(
            &bob.provider,
            &bob.signer,
            &raw_line(3, SUPPER),
            AAD_CALL_STATE_MLS,
        )
        .expect("create_raw_message")
        .tls_serialize_detached()
        .expect("serialize");
    instance.propose_remove(&mut call, bob.device);
    alice.sync(&call);
    alice.commit(&mut call);
    let seq = serve(&mut call, bob.device, epoch, blob);
    let out = apply(&mut alice, &call);
    assert!(out.states.is_empty(), "{:?}", out.states);
    assert_eq!(out.next_seq, seq + 1);
}

/// A DM call has its own conversation: no line is sent into it, and none is taken from it.
#[test]
fn a_dm_call_has_no_lines() {
    let instance = Instance::generate();
    let mut call = Relay::new(CALL);
    let mut alice = ready_core(0xa1, "alice");
    alice.call_create_and_register(&mut call, &instance, None, &DM);
    let mut bob = RawPeer::new(0xb2, 0xb3);
    bob.join_external_as(&mut call, &call_binding(None, DM));
    alice.sync(&call);
    let body = bob.device_list_body();
    ingest_list_body(&mut alice, &call, bob.user, bob.device, &body);
    send_line(&mut bob, &mut call, SUPPER);
    let seq = send_state(&mut bob, &mut call, 720, 30);
    assert_eq!(
        apply(&mut alice, &call).states,
        vec![bob_state(&bob, &call, seq, 720, 30)]
    );
    assert_eq!(
        code(alice.core.call_chat_send(&CALL, &LINE, SUPPER, 1)),
        "E_CORE_INPUT"
    );
}

/// Attacker: an instance that serves a joiner the lines from before its join. It holds no key of
/// the epoch they were sealed at.
#[test]
fn a_joiner_reads_no_earlier_line() {
    let instance = Instance::generate();
    let mut call = Relay::new(CALL);
    let mut bob = RawPeer::new(0xb2, 0xb3);
    bob.create_call(&mut call, &instance);
    let early = send_line(&mut bob, &mut call, "before the join");
    let early_epoch = bob.group.as_ref().unwrap().epoch();
    let mut alice = ready_core(0xa1, "alice");
    pin_list(&mut alice, &bob);
    let commit = alice
        .core
        .call_group_join_external(
            &CALL,
            Some(&COMMUNITY),
            &VOICE,
            POLICY,
            &call.info_body(),
            &call.tree_body(),
        )
        .expect("join");
    let answer = call.resync(&commit).expect("the external commit");
    let joined = decode_strict(&answer, |d| {
        d.array(2)?;
        let seq = d.uint()?;
        d.uint()?;
        Ok(seq)
    })
    .expect("200 body");
    alice
        .core
        .group_joined(&CALL, joined)
        .expect("group_joined");
    let body = bob.device_list_body();
    ingest_list_body(&mut alice, &call, bob.user, bob.device, &body);
    bob.apply_commit(&call, joined);
    // The very bytes of the early line again, at a place the joiner reads.
    let blob = call
        .messages
        .iter()
        .find(|m| m.seq == early)
        .and_then(|m| m.blob.clone())
        .expect("the early row");
    serve(&mut call, bob.device, early_epoch, blob);
    let seq = send_line(&mut bob, &mut call, SUPPER);
    assert_eq!(bob.group.as_ref().unwrap().epoch(), early_epoch + 1);
    assert_eq!(
        apply(&mut alice, &call).states,
        vec![line_of(&bob, &call, seq, SUPPER)]
    );
}

/// The call gate that pauses the call's audio refuses a line too, as it does a play.
#[test]
fn a_paused_call_sends_no_line() {
    let (mut call, mut alice, _bob, _) = call_raw_bob();
    alice
        .core
        .call_chat_send(&CALL, &LINE, SUPPER, 1)
        .expect("not paused");
    let mut forged = RawPeer::new_with_keys(0xb2, 0xd4, 0xb2, 0xf2);
    forged.join_external_call(&mut call);
    alice.sync(&call);
    assert_eq!(
        code(alice.core.call_chat_send(&CALL, &LINE, SUPPER, 2)),
        "E_DEVICE_UNLISTED"
    );
}

/// The database holds no byte of a line, sent or received, while the call runs and after. The file
/// here is not encrypted, so what the core writes can be read: the account's name is found.
#[test]
fn a_line_leaves_no_plaintext_in_the_store() {
    const SENT_TEXT: &str = "the sent line's own words";
    const NAME: &str = "alice-in-plain-sight";
    let dir = tempfile_dir();
    let path = dir.join("store.db");
    let conn = rusqlite::Connection::open(&path).expect("sqlite file");
    conn.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))
        .expect("WAL");
    let conn = std::sync::Arc::new(std::sync::Mutex::new(conn));
    let instance = Instance::generate();
    let mut call = Relay::new(CALL);
    let mut alice = ready_core_on(conn, 0xa1, NAME);
    alice.call_create_and_register(&mut call, &instance, Some(&COMMUNITY), &VOICE);
    let mut bob = RawPeer::new(0xb2, 0xb3);
    bob.join_external_call(&mut call);
    alice.sync(&call);
    let body = bob.device_list_body();
    ingest_list_body(&mut alice, &call, bob.user, bob.device, &body);

    let scan = |when: &str| {
        let mut all = Vec::new();
        for file in ["store.db", "store.db-wal"] {
            let bytes = std::fs::read(dir.join(file)).expect(file);
            assert!(!bytes.is_empty(), "{when}: {file} is empty");
            all.extend(bytes);
        }
        let holds = |text: &str| all.windows(text.len()).any(|w| w == text.as_bytes());
        assert!(holds(NAME), "{when}: the scan reads what the core writes");
        assert!(!holds(SENT_TEXT), "{when}: the sent line");
        assert!(!holds(SUPPER), "{when}: the received line");
    };
    let out = alice
        .core
        .call_chat_send(&CALL, &LINE, SENT_TEXT, 1)
        .expect("call_chat_send");
    let (epoch, blob, class) = upload_of(&out);
    post_blob(&mut call, alice.device, epoch, &blob, class);
    scan("after sending");
    let seq = send_line(&mut bob, &mut call, SUPPER);
    assert_eq!(
        apply(&mut alice, &call).states,
        vec![line_of(&bob, &call, seq, SUPPER)]
    );
    scan("after receiving");
    alice.core.call_group_forget(&CALL).expect("forget");
    scan("after the forget");
    drop(alice);
    std::fs::remove_dir_all(&dir).expect("clean up");
}

fn tempfile_dir() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("dilla-call-line-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a folder for the database");
    dir
}

/// What an app from before does with a kind it does not know: the row is dropped, and the next one
/// is read. (Desktop alpha.49's core did exactly this with kind 3.)
#[test]
fn an_unknown_kind_is_dropped_and_the_next_row_is_read() {
    let (mut call, mut alice, mut bob, _) = call_raw_bob();
    send_raw(
        &mut bob,
        &mut call,
        &raw_line(4, SUPPER),
        AAD_CALL_STATE_MLS,
        6,
    );
    let seq = send_state(&mut bob, &mut call, 720, 30);
    let out = apply(&mut alice, &call);
    assert_eq!(out.states, vec![bob_state(&bob, &call, seq, 720, 30)]);
    assert_eq!(out.next_seq, seq + 1);
}
