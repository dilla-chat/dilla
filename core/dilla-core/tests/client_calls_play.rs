//! Wire 8: sound plays travel encrypted in the call's own group (spec § 5, protocol/04 § Play
//! payload). L-CORE-52 is lifted for plays only: a call-group row of class 3 or 4 is decrypted and
//! accepted only as a play payload whose op matches its class, from a non-Bot member; every other
//! row stays skipped, never decrypted. Alice is a `ClientCore`; Bob is a fixture member (`RawPeer`)
//! so every receiver rule can be fed an input no honest client sends.
#![cfg(not(target_arch = "wasm32"))]
mod client_support;
use client_support::*;
use dilla_core::assets::{
    AAD_ASSET_MLS, AAD_PLAY_MLS, PlayOp, PlayPayload, decode_play, encode_play,
};
use dilla_core::cbor::{Encoder, decode_strict};
use dilla_core::client::ClientCore;
use dilla_core::mls::DillaProcessed;
use tls_codec::{Deserialize as _, Serialize as _};

const ASSET: [u8; 16] = [0x5a; 16];
const PLAY: [u8; 16] = [0x91; 16];

/// One element of the apply result's `plays` (index 7).
#[derive(Debug, PartialEq, Eq)]
struct Play {
    sender_user: [u8; 16],
    sender_device: [u8; 16],
    op: u64,
    play_id: [u8; 16],
    asset_id: Option<[u8; 16]>,
    recv_ts: u64,
    community: [u8; 16],
}

/// A call-group apply result: the six common elements, a null seventh, the plays, and (wire 10)
/// the call states, empty here.
struct CallApplied {
    next_seq: u64,
    new_seqs: Vec<u64>,
    assets_null: bool,
    plays: Vec<Play>,
}

fn decode_call_applied(bytes: &[u8]) -> CallApplied {
    decode_strict(bytes, |d| {
        d.array(9)?;
        d.uint()?;
        d.uint()?;
        let next_seq = d.uint()?;
        let n = d.array_len()?;
        let new_seqs = (0..n).map(|_| d.uint()).collect::<Result<_, _>>()?;
        d.uint()?;
        d.uint()?;
        let assets_null = d.try_null()?;
        let n = d.array_len()?;
        let mut plays = Vec::with_capacity(n);
        for _ in 0..n {
            d.array(7)?;
            plays.push(Play {
                sender_user: d.bytes_exact::<16>()?,
                sender_device: d.bytes_exact::<16>()?,
                op: d.uint()?,
                play_id: d.bytes_exact::<16>()?,
                asset_id: d.opt_bytes_exact::<16>()?,
                recv_ts: d.uint()?,
                community: d.bytes_exact::<16>()?,
            });
        }
        assert_eq!(d.array_len()?, 0, "no call state here");
        Ok(CallApplied {
            next_seq,
            new_seqs,
            assets_null,
            plays,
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

/// `peer` encrypts `plaintext` into its group with MLS `authenticated_data` `aad`, uploaded as
/// `class`; answers its seq and the ciphertext.
fn send_raw(
    peer: &mut RawPeer,
    relay: &mut Relay,
    plaintext: &[u8],
    aad: &[u8],
    class: u64,
) -> (u64, Vec<u8>) {
    let group = peer.group.as_mut().expect("joined");
    let blob = group
        .create_raw_message(&peer.provider, &peer.signer, plaintext, aad)
        .expect("create_raw_message")
        .tls_serialize_detached()
        .expect("serialize");
    let epoch = group.epoch();
    (post_blob(relay, peer.device, epoch, &blob, class), blob)
}

/// Uploads `blob` as `device`'s `[epoch, blob, class]`; answers its seq.
fn post_blob(relay: &mut Relay, device: [u8; 16], epoch: u64, blob: &[u8], class: u64) -> u64 {
    let mut e = Encoder::new();
    e.array(3).uint(epoch).bytes(blob).uint(class);
    seq_of_answer(&relay.post_message(device, &e.into_vec()).expect("upload"))
}

fn play_payload(play_id: [u8; 16], asset_id: [u8; 16]) -> Vec<u8> {
    encode_play(&PlayPayload {
        op: PlayOp::Play,
        play_id,
        asset_id: Some(asset_id),
        sent_ms: NOW * 1_000,
    })
}

fn stop_payload(play_id: [u8; 16]) -> Vec<u8> {
    encode_play(&PlayPayload {
        op: PlayOp::Stop,
        play_id,
        asset_id: None,
        sent_ms: NOW * 1_000 + 500,
    })
}

/// `peer` sends a well-formed play of `asset_id` as class 3.
fn send_play(peer: &mut RawPeer, relay: &mut Relay, play_id: [u8; 16], asset_id: [u8; 16]) -> u64 {
    send_raw(
        peer,
        relay,
        &play_payload(play_id, asset_id),
        AAD_PLAY_MLS,
        3,
    )
    .0
}

fn recv_ts_of(relay: &Relay, seq: u64) -> u64 {
    relay
        .messages
        .iter()
        .find(|m| m.seq == seq)
        .expect("the row")
        .recv_ts
}

fn bob_play(
    bob: &RawPeer,
    relay: &Relay,
    seq: u64,
    op: u64,
    play_id: [u8; 16],
    asset_id: Option<[u8; 16]>,
) -> Play {
    Play {
        sender_user: bob.user,
        sender_device: bob.device,
        op,
        play_id,
        asset_id,
        recv_ts: recv_ts_of(relay, seq),
        community: COMMUNITY,
    }
}

#[test]
fn play_decrypted_in_call_group() {
    let (mut call, mut alice, mut bob, _) = call_raw_bob();
    let seq = send_play(&mut bob, &mut call, PLAY, ASSET);
    let out = apply(&mut alice, &call);
    assert_eq!(
        out.plays,
        vec![bob_play(&bob, &call, seq, 0, PLAY, Some(ASSET))]
    );
    assert!(out.assets_null, "a call group carries no assets element");
    assert!(out.new_seqs.is_empty(), "a play is never a timeline row");
    assert_eq!(out.next_seq, seq + 1);
    assert!(alice.timeline(&CALL).is_empty());
}

/// Every row that is not class 3 or 4 stays skipped and is never decrypted: the very ciphertext of
/// a skipped class-1 row, posted again as class 3, still decrypts (a decrypted generation would be
/// refused as reused).
#[test]
fn other_call_group_payloads_still_skipped() {
    let (mut call, mut alice, mut bob, _) = call_raw_bob();
    let epoch = bob.group.as_ref().unwrap().epoch();
    let (skipped, blob) = send_raw(
        &mut bob,
        &mut call,
        &play_payload(PLAY, ASSET),
        AAD_PLAY_MLS,
        1,
    );
    let text = bob.send(&mut call, "not a call payload");
    let out = apply(&mut alice, &call);
    assert!(out.plays.is_empty(), "{:?}", out.plays);
    assert!(out.new_seqs.is_empty());
    assert_eq!(out.next_seq, text + 1);
    assert!(skipped < text);
    let again = post_blob(&mut call, bob.device, epoch, &blob, 3);
    let out = apply(&mut alice, &call);
    assert_eq!(
        out.plays,
        vec![bob_play(&bob, &call, again, 0, PLAY, Some(ASSET))]
    );
    assert!(alice.timeline(&CALL).is_empty());
}

#[test]
fn class_mismatch_dropped() {
    let (mut call, mut alice, mut bob, _) = call_raw_bob();
    send_raw(
        &mut bob,
        &mut call,
        &play_payload(PLAY, ASSET),
        AAD_PLAY_MLS,
        4,
    );
    send_raw(&mut bob, &mut call, &stop_payload(PLAY), AAD_PLAY_MLS, 3);
    let out = apply(&mut alice, &call);
    assert!(out.plays.is_empty(), "{:?}", out.plays);
    // The group still reads the next well-formed play.
    let seq = send_play(&mut bob, &mut call, [0x92; 16], ASSET);
    let out = apply(&mut alice, &call);
    assert_eq!(
        out.plays,
        vec![bob_play(&bob, &call, seq, 0, [0x92; 16], Some(ASSET))]
    );
}

#[test]
fn play_with_null_asset_dropped() {
    let (mut call, mut alice, mut bob, _) = call_raw_bob();
    let mut e = Encoder::new();
    e.array(5).uint(1).uint(0).bytes(&PLAY).null().uint(NOW);
    let seq = send_raw(&mut bob, &mut call, &e.into_vec(), AAD_PLAY_MLS, 3).0;
    let out = apply(&mut alice, &call);
    assert!(out.plays.is_empty());
    assert_eq!(out.next_seq, seq + 1);
}

/// A call-group application message with any other `authenticated_data` is refused.
#[test]
fn play_with_another_aad_dropped() {
    let (mut call, mut alice, mut bob, _) = call_raw_bob();
    send_raw(
        &mut bob,
        &mut call,
        &play_payload(PLAY, ASSET),
        AAD_ASSET_MLS,
        3,
    );
    send_raw(&mut bob, &mut call, &play_payload(PLAY, ASSET), b"", 3);
    assert!(apply(&mut alice, &call).plays.is_empty());
}

/// A sender whose credential says Bot, or whose account the instance attests as a Bot, never plays.
#[test]
fn bot_play_dropped() {
    let (mut call, mut alice, mut bob, _) = call_raw_bob();
    let mut bot = RawPeer::new_bot(0xe2, 0xe3);
    let joined = bot.join_external_call(&mut call);
    alice.sync(&call);
    bob.apply_commit(&call, joined);
    ingest_list_body(
        &mut alice,
        &call,
        bot.user,
        bot.device,
        &bot.device_list_body(),
    );
    send_play(&mut bot, &mut call, PLAY, ASSET);
    assert!(apply(&mut alice, &call).plays.is_empty());
    alice
        .core
        .account_kind_ingest(&bob.user, &account_kind_attestation(&bob.user, 1))
        .expect("attested Bot");
    send_play(&mut bob, &mut call, [0x92; 16], ASSET);
    assert!(apply(&mut alice, &call).plays.is_empty());
}

/// A play from a leaf this device cannot validate against its cached signed list is dropped, as
/// the call gate pauses the call's audio for it.
#[test]
fn play_from_an_unlisted_leaf_dropped() {
    let (mut call, mut alice, mut bob, _) = call_raw_bob();
    let mut forged = RawPeer::new_with_keys(0xb2, 0xd4, 0xb2, 0xf2);
    let joined = forged.join_external_call(&mut call);
    alice.sync(&call);
    bob.apply_commit(&call, joined);
    send_play(&mut forged, &mut call, PLAY, ASSET);
    assert!(apply(&mut alice, &call).plays.is_empty());
}

#[test]
fn stop_names_play_id() {
    let (mut call, mut alice, mut bob, _) = call_raw_bob();
    let played = send_play(&mut bob, &mut call, PLAY, ASSET);
    let stopped = send_raw(&mut bob, &mut call, &stop_payload(PLAY), AAD_PLAY_MLS, 4).0;
    let out = apply(&mut alice, &call);
    assert_eq!(
        out.plays,
        vec![
            bob_play(&bob, &call, played, 0, PLAY, Some(ASSET)),
            bob_play(&bob, &call, stopped, 1, PLAY, None),
        ]
    );
}

/// Play rule 5 (Task 1 ruling): a play of a sound this device has not cached is still returned,
/// and nothing it does starts a fetch: the call group's result carries no assets instruction and
/// no asset table (catalog, parking, outbox, snapshot state) changes.
#[test]
fn uncached_play_is_returned_and_fetches_nothing() {
    let (mut call, mut alice, mut bob, _) = call_raw_bob();
    let counts = |alice: &Core| -> Vec<(String, i64)> {
        let c = alice.probe.lock().expect("lock");
        let mut s = c
            .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name LIKE 'app_asset%' ORDER BY name")
            .expect("tables");
        let names: Vec<String> = s
            .query_map([], |r| r.get(0))
            .expect("names")
            .collect::<Result<_, _>>()
            .expect("names");
        names
            .into_iter()
            .map(|n| {
                let count = c
                    .query_row(&format!("SELECT COUNT(*) FROM \"{n}\""), [], |r| r.get(0))
                    .expect("count");
                (n, count)
            })
            .collect()
    };
    let before = counts(&alice);
    assert!(!before.is_empty(), "the asset tables exist");
    let seq = send_play(&mut bob, &mut call, PLAY, [0xee; 16]);
    let out = apply(&mut alice, &call);
    assert_eq!(
        out.plays,
        vec![bob_play(&bob, &call, seq, 0, PLAY, Some([0xee; 16]))]
    );
    assert!(out.assets_null, "no request, hint or fetch instruction");
    assert_eq!(counts(&alice), before);
    assert_eq!(
        alice.core.assets_catalog(&COMMUNITY).expect("catalog"),
        vec![0x80],
        "the play adds nothing to the catalog"
    );
}

/// `call_play_send` encrypts a play (class 3) or a stop (class 4) into the call group with the
/// play `authenticated_data`; a member decrypts the very payload.
#[test]
fn call_play_send_encrypts_play_and_stop() {
    let (mut call, mut alice, mut bob, _) = call_raw_bob();
    for (op, asset, class) in [(0u8, Some(ASSET), 3u64), (1, None, 4)] {
        let out = alice
            .core
            .call_play_send(&CALL, op, &PLAY, asset.as_ref(), NOW * 1_000)
            .expect("call_play_send");
        let (group, body) = decode_strict(&out, |d| {
            d.array(2)?;
            Ok((d.bytes_exact::<16>()?, d.bytes()?.to_vec()))
        })
        .expect("[group_id, upload_body]");
        assert_eq!(group, CALL);
        let (epoch, blob, got_class) = decode_strict(&body, |d| {
            d.array(3)?;
            Ok((d.uint()?, d.bytes()?.to_vec(), d.uint()?))
        })
        .expect("[epoch, private_message, class]");
        assert_eq!(got_class, class);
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
        assert_eq!(raw.aad, AAD_PLAY_MLS);
        let p = decode_play(&raw.plaintext).expect("a play payload");
        assert_eq!(
            (p.op.as_u8(), p.play_id, p.asset_id, p.sent_ms),
            (op, PLAY, asset, NOW * 1_000)
        );
        // Its own upload carries nothing back to Alice.
        let applied = apply(&mut alice, &call);
        assert!(applied.plays.is_empty());
        assert_eq!(applied.next_seq, seq + 1);
    }
}

#[test]
fn call_play_send_refusals() {
    let (mut call, mut alice, _bob, _) = call_raw_bob();
    // An op that disagrees with its asset_id, or an unknown op.
    assert_eq!(
        code(alice.core.call_play_send(&CALL, 0, &PLAY, None, NOW)),
        "E_CORE_INPUT"
    );
    assert_eq!(
        code(
            alice
                .core
                .call_play_send(&CALL, 1, &PLAY, Some(&ASSET), NOW)
        ),
        "E_CORE_INPUT"
    );
    assert_eq!(
        code(alice.core.call_play_send(&CALL, 2, &PLAY, None, NOW)),
        "E_CORE_INPUT"
    );
    // Not a call group, or an unknown one.
    assert_eq!(
        code(
            alice
                .core
                .call_play_send(&GROUP, 0, &PLAY, Some(&ASSET), NOW)
        ),
        "E_CORE_NOT_FOUND"
    );
    // The call gate: a leaf that fails validation pauses plays as it pauses audio.
    let mut forged = RawPeer::new_with_keys(0xb2, 0xd4, 0xb2, 0xf2);
    forged.join_external_call(&mut call);
    alice.sync(&call);
    assert_eq!(
        code(
            alice
                .core
                .call_play_send(&CALL, 0, &PLAY, Some(&ASSET), NOW)
        ),
        "E_DEVICE_UNLISTED"
    );
}

/// DM and group-DM calls have no soundboard: sending refuses before anything is encrypted.
#[test]
fn a_dm_call_sends_no_plays() {
    let instance = Instance::generate();
    let mut call = Relay::new(CALL);
    let mut alice = ready_core(0xa1, "alice");
    alice.call_create_and_register(&mut call, &instance, None, &DM);
    assert_eq!(
        code(
            alice
                .core
                .call_play_send(&CALL, 0, &PLAY, Some(&ASSET), NOW)
        ),
        "E_CORE_INPUT"
    );
}

/// A Bot's core never decrypts a play, and its call-group result keeps the six elements the Go
/// Bot's `decodeApply` requires.
#[test]
fn a_bot_core_skips_plays_and_keeps_six_elements() {
    const OP: [u8; 16] = [0x55; 16];
    let mut bot = ClientCore::open(memory()).expect("open");
    bot.bot_bootstrap_begin(&INSTANCE, &COMMUNITY, &[0x33; 16], &[0x77; 32])
        .expect("bootstrap begin");
    bot.bot_bootstrap_complete(&[0x44; 16], "play bot", NOW)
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
    let seq = send_play(&mut bob, &mut call, PLAY, ASSET);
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
