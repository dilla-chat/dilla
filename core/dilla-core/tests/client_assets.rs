// Native only, like tests/client_trust.rs: every test opens an in-memory SQLite connection.
#![cfg(not(target_arch = "wasm32"))]

//! Wire 8: the server assets group (kind 4) and its catalog (spec § 3, protocol/04 § Asset
//! envelope). Alice is a `ClientCore`; Bob is a fixture member (`RawPeer`) whose records are built
//! and signed here, so every receiver rule can be fed an input no honest client sends.

mod client_support;

use client_support::*;
use dilla_core::assets::{
    AAD_ASSET_MLS, ASSET_KIND_ICON, ASSET_KIND_SOUND, AssetMeta, AssetOp, AssetRecord, SoundMeta,
    derive_asset_id, encode_op, signing_bytes,
};
use dilla_core::cbor::{Encoder, decode_strict};
use dilla_core::identity::{DeviceEntry, DeviceList, Tier};
use dilla_core::ids::{CommunityId, DeviceId, InstanceId};
use dilla_core::mls::{DillaBinding, GroupKind};
use openmls_traits::signatures::Signer as _;
use tls_codec::Serialize as _;

const ASSETS: [u8; 16] = [0x4a; 16];

fn assets_binding() -> DillaBinding {
    DillaBinding {
        v: 1,
        instance_id: InstanceId::from_bytes(INSTANCE),
        community_id: Some(CommunityId::from_bytes(COMMUNITY)),
        target_id: COMMUNITY,
        kind: GroupKind::Assets,
        policy_version: POLICY,
        e2ee_version: 1,
        media_version: 0,
    }
}

/// Alice creates and registers the community's assets group.
fn create_assets(alice: &mut Core, relay: &mut Relay, instance: &Instance) {
    let body = alice
        .core
        .group_create_assets(&ASSETS, &COMMUNITY, POLICY, &instance.public())
        .expect("group_create_assets");
    let created = relay.register(&body).expect("register");
    let next_seq = decode_strict(&created, |d| {
        d.array(2)?;
        d.bytes_exact::<16>()?;
        d.uint()
    })
    .expect("201 body");
    alice
        .core
        .group_registered(&ASSETS, next_seq)
        .expect("group_registered");
}

/// Alice's assets group with Bob (a fixture member, user 0xb2 device 0xb3, SSK seed 0xf2) joined
/// by external commit; Bob's v1 list (`added_at` NOW) is not yet ingested.
fn alice_and_raw_bob() -> (Instance, Relay, Core, RawPeer) {
    let instance = Instance::generate();
    let mut relay = Relay::new(ASSETS);
    let mut alice = ready_core(0xa1, "alice");
    create_assets(&mut alice, &mut relay, &instance);
    let mut bob = RawPeer::new(0xb2, 0xb3);
    bob.join_external_as(&mut relay, &assets_binding());
    alice.sync(&relay);
    (instance, relay, alice, bob)
}

/// `alice_and_raw_bob` with Bob's signed v1 list cached on Alice.
fn trusted() -> (Instance, Relay, Core, RawPeer, DeviceList) {
    let (instance, relay, mut alice, bob) = alice_and_raw_bob();
    let body = bob.device_list_body();
    ingest_list_body(&mut alice, &relay, bob.user, bob.device, &body);
    (instance, relay, alice, bob, list_of(&body))
}

fn meta(name: &str) -> AssetMeta {
    AssetMeta::Sound(SoundMeta {
        name: name.to_owned(),
        icon: "🎉".to_owned(),
        duration_ms: 1_200,
        format: 0,
    })
}

/// A record `signer` signs, naming `device` as its uploader.
fn signed_by(
    signer: &RawPeer,
    device: [u8; 16],
    asset_id: [u8; 16],
    blob_id: [u8; 32],
    name: &str,
) -> AssetRecord {
    let mut record = AssetRecord {
        asset_id,
        kind: ASSET_KIND_SOUND,
        blob_id,
        key: [0x6b; 32],
        nonce: [0x6e; 12],
        size: 4_000,
        meta: meta(name),
        uploader_device: device,
        created_ms: NOW * 1_000,
        sig: [0; 64],
    };
    resign(signer, &mut record);
    record
}

fn resign(signer: &RawPeer, record: &mut AssetRecord) {
    record.sig = signer
        .signer
        .sign(&signing_bytes(&COMMUNITY, record))
        .expect("sign")
        .try_into()
        .expect("64 bytes");
}

/// The `asset_id` of blob `[b; 32]` in COMMUNITY: derived, never chosen.
fn aid(b: u8) -> [u8; 16] {
    derive_asset_id(&COMMUNITY, &[b; 32])
}

/// Bob's own record, its `asset_id` derived from its blob.
fn record(bob: &RawPeer, blob_id: u8, name: &str) -> AssetRecord {
    signed_by(bob, bob.device, aid(blob_id), [blob_id; 32], name)
}

/// Bob's own record for `asset_id` and `blob_id`, sent as an add.
fn add(peer: &mut RawPeer, relay: &mut Relay, blob_id: u8, name: &str) -> u64 {
    let r = record(peer, blob_id, name);
    send_op(peer, relay, &AssetOp::Add(r))
}

/// `peer` encrypts `op` into the assets group with the fixed `authenticated_data`, class 5.
fn send_op(peer: &mut RawPeer, relay: &mut Relay, op: &AssetOp) -> u64 {
    send_raw(peer, relay, &encode_op(op), AAD_ASSET_MLS, 5)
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
    let mut e = Encoder::new();
    e.array(3).uint(group.epoch()).bytes(&blob).uint(class);
    seq_of_answer(
        &relay
            .post_message(peer.device, &e.into_vec())
            .expect("upload"),
    )
}

/// One reference of `GET …/assets?kind=0`.
struct Ref {
    blob_id: [u8; 32],
    user: [u8; 16],
    device: [u8; 16],
    created_ts: u64,
    confirmed: bool,
}

fn live(bob: &RawPeer, blob_id: u8, created_ts: u64) -> Ref {
    Ref {
        blob_id: [blob_id; 32],
        user: bob.user,
        device: bob.device,
        created_ts,
        confirmed: true,
    }
}

fn refs_body(refs: &[Ref]) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(refs.len());
    for r in refs {
        e.array(6)
            .bytes(&r.blob_id)
            .bytes(&r.user)
            .bytes(&r.device)
            .uint(r.created_ts)
            .uint(4_016)
            .uint(u64::from(r.confirmed));
    }
    e.into_vec()
}

#[derive(Debug, PartialEq, Eq)]
struct Report {
    dropped: Vec<[u8; 16]>,
    needs_history: Vec<[u8; 16]>,
    complete: bool,
}

fn decode_report(bytes: &[u8]) -> Report {
    decode_strict(bytes, |d| {
        d.array(3)?;
        let n = d.array_len()?;
        let dropped = (0..n)
            .map(|_| d.bytes_exact::<16>())
            .collect::<Result<_, _>>()?;
        let n = d.array_len()?;
        let needs_history = (0..n)
            .map(|_| d.bytes_exact::<16>())
            .collect::<Result<_, _>>()?;
        Ok(Report {
            dropped,
            needs_history,
            complete: d.uint()? == 1,
        })
    })
    .expect("report shape")
}

/// One read of the sound list, with the community's icon and emoji lists read (empty) alongside
/// it, as the caller reads all three: completeness is backed only by all three kinds' lists
/// (review I2, wire 10).
fn ingest_refs(alice: &mut Core, refs: &[Ref]) -> Report {
    for kind in [ASSET_KIND_ICON, dilla_core::assets::ASSET_KIND_EMOJI] {
        alice
            .core
            .asset_refs_ingest(&COMMUNITY, kind, &refs_body(&[]), NOW * 1_000)
            .expect("asset_refs_ingest kinds 1 and 3");
    }
    decode_report(
        &alice
            .core
            .asset_refs_ingest(&COMMUNITY, ASSET_KIND_SOUND, &refs_body(refs), NOW * 1_000)
            .expect("asset_refs_ingest"),
    )
}

/// The `assets` element of an assets group's `group_apply` result.
#[derive(Debug, Default, PartialEq, Eq)]
struct Assets {
    added: Vec<[u8; 16]>,
    hint_remove: bool,
    requests: Vec<[u8; 16]>,
    snapshot_seen_epoch: Option<u64>,
    needs_history: Vec<[u8; 16]>,
    /// `(asset_id, sender_user)` of each remove hint of a sound.
    removes: Vec<([u8; 16], [u8; 16])>,
}

fn apply(alice: &mut Core, relay: &Relay) -> Assets {
    let from = alice.group(&ASSETS).expect("assets row").next_seq;
    let bytes = alice
        .core
        .group_apply(
            &ASSETS,
            &relay.handshakes_from(from),
            &relay.messages_from(from),
            relay.through(),
        )
        .expect("group_apply");
    decode_strict(&bytes, |d| {
        d.array(7)?;
        for _ in 0..3 {
            d.uint()?;
        }
        d.skip()?;
        d.uint()?;
        d.uint()?;
        d.array(7)?;
        assert_eq!(d.bytes_exact::<16>()?, COMMUNITY);
        let n = d.array_len()?;
        let added = (0..n)
            .map(|_| d.bytes_exact::<16>())
            .collect::<Result<_, _>>()?;
        let hint_remove = d.uint()? == 1;
        let n = d.array_len()?;
        let requests = (0..n)
            .map(|_| d.bytes_exact::<16>())
            .collect::<Result<_, _>>()?;
        let snapshot_seen_epoch = d.opt_uint()?;
        let n = d.array_len()?;
        let needs_history = (0..n)
            .map(|_| d.bytes_exact::<16>())
            .collect::<Result<_, _>>()?;
        let n = d.array_len()?;
        let removes = (0..n)
            .map(|_| {
                d.array(2)?;
                Ok((d.bytes_exact::<16>()?, d.bytes_exact::<16>()?))
            })
            .collect::<Result<_, _>>()?;
        Ok(Assets {
            added,
            hint_remove,
            requests,
            snapshot_seen_epoch,
            needs_history,
            removes,
        })
    })
    .expect("a seven-element apply result")
}

#[derive(Debug, PartialEq, Eq)]
struct Entry {
    asset_id: [u8; 16],
    blob_id: [u8; 32],
    name: String,
    uploader_user: [u8; 16],
    created_ts: u64,
    suffix: u64,
}

fn catalog(alice: &Core) -> Vec<Entry> {
    let bytes = alice
        .core
        .assets_catalog(&COMMUNITY)
        .expect("assets_catalog");
    decode_strict(&bytes, |d| {
        let n = d.array_len()?;
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            d.array(13)?;
            let asset_id = d.bytes_exact::<16>()?;
            let blob_id = d.bytes_exact::<32>()?;
            d.bytes_exact::<32>()?;
            d.bytes_exact::<12>()?;
            d.uint()?;
            let name = d.text()?.to_owned();
            d.text()?;
            d.uint()?;
            let uploader_user = d.bytes_exact::<16>()?;
            let created_ts = d.uint()?;
            let suffix = d.uint()?;
            // No edit is listed in these tests.
            assert_eq!(d.uint()?, 0);
            d.null()?;
            out.push(Entry {
                asset_id,
                blob_id,
                name,
                uploader_user,
                created_ts,
                suffix,
            });
        }
        Ok(out)
    })
    .expect("catalog shape")
}

fn ids(alice: &Core) -> Vec<[u8; 16]> {
    catalog(alice).into_iter().map(|e| e.asset_id).collect()
}

fn dropped(alice: &Core) -> u64 {
    use rusqlite::OptionalExtension as _;
    let held: Option<Vec<u8>> = alice
        .probe
        .lock()
        .expect("lock")
        .query_row("SELECT v FROM app_meta WHERE k='asset_dropped'", [], |r| {
            r.get(0)
        })
        .optional()
        .expect("meta");
    held.map_or(0, |v| u64::from_be_bytes(v.try_into().expect("8 bytes")))
}

fn parked(alice: &Core) -> i64 {
    alice
        .probe
        .lock()
        .expect("lock")
        .query_row("SELECT COUNT(*) FROM app_asset_parked", [], |r| r.get(0))
        .expect("count")
}

/// A second device of Bob (same UMK and SSK), joined to the assets group.
/// Bob merges the join, so he still sends at the group's epoch.
fn bob_second(relay: &mut Relay, alice: &mut Core, bob: &mut RawPeer) -> RawPeer {
    let mut second = RawPeer::new_with_keys(0xb2, 0xb4, 0xb2, 0xf2);
    let seq = second.join_external_as(relay, &assets_binding());
    alice.sync(relay);
    bob.apply_commit(relay, seq);
    second
}

fn entry(peer: &RawPeer, added_at: u64, revoked_at: Option<u64>) -> DeviceEntry {
    DeviceEntry {
        device_id: DeviceId::from_bytes(peer.device),
        dsk_pub: peer.signer.public().try_into().expect("DSK"),
        tier: Tier::Native,
        added_at,
        revoked_at,
    }
}

// ---------------------------------------------------------------------------------------------
// The group.

/// R5: the instance's external Add into a kind-4 group is accepted on the credential and
/// committed like a text group's; the added device joins by Welcome (`assets_welcomes_apply`), and
/// another device joins by external commit (`group_join_assets_external`).
#[test]
fn kind4_binding_accepted_by_welcome_and_external_join() {
    let instance = Instance::generate();
    let mut relay = Relay::new(ASSETS);
    let mut alice = ready_core(0xa1, "alice");
    create_assets(&mut alice, &mut relay, &instance);
    let row = alice.group(&ASSETS).expect("row");
    assert_eq!(row.kind, 4);

    let mut carol = ready_core(0xc1, "carol");
    let body = carol
        .core
        .group_join_assets_external(
            &ASSETS,
            &COMMUNITY,
            POLICY,
            &relay.info_body(),
            &relay.tree_body(),
        )
        .expect("group_join_assets_external");
    let answer = relay.resync(&body).expect("resync");
    let seq = decode_strict(&answer, |d| {
        d.array(2)?;
        let seq = d.uint()?;
        d.uint()?;
        Ok(seq)
    })
    .expect("200 body");
    carol.core.group_joined(&ASSETS, seq).expect("group_joined");
    assert_eq!(carol.group(&ASSETS).expect("row").kind, 4);
    alice.sync(&relay);

    // The instance's Add, committed by Alice, joins Dave by Welcome; the assets path refuses an
    // expected entry whose target is not its community.
    let mut dave = ready_core(0xd1, "dave");
    let kp = dave.first_key_package();
    instance.propose_add(&mut relay, &kp);
    alice.sync(&relay);
    ingest_add_candidate_in(&mut alice, &relay, &dave, &ASSETS);
    alice.commit(&mut relay);
    let expected = expected_entries(&[(ASSETS, Some(COMMUNITY), COMMUNITY, POLICY)]);
    assert_eq!(
        code(dave.core.assets_welcomes_apply(
            &relay.welcomes_body(dave.device),
            &expected_entries(&[(ASSETS, Some(COMMUNITY), CHANNEL, POLICY)]),
        )),
        "E_CORE_INPUT"
    );
    assert!(dave.group(&ASSETS).is_none());
    let outcomes = decode_outcomes(
        &dave
            .core
            .assets_welcomes_apply(&relay.welcomes_body(dave.device), &expected)
            .expect("assets_welcomes_apply"),
    );
    assert_eq!(outcomes.len(), 1, "{outcomes:?}");
    let row = dave.group(&ASSETS).expect("joined by Welcome");
    assert_eq!((row.kind, row.state), (4, 2));
}

/// R5: the instance's Add proposal into a kind-4 group is accepted on the credential (it waits as
/// a proposal, like a text group's), not refused as a pairing group's is.
#[test]
fn external_add_into_kind4_accepted_on_credential() {
    let (instance, mut relay, mut alice, _bob) = alice_and_raw_bob();
    let mut carol = ready_core(0xc1, "carol");
    let kp = carol.first_key_package();
    instance.propose_add(&mut relay, &kp);
    let applied = alice.sync(&relay);
    assert_eq!((applied.state, applied.proposals_pending), (2, 1));
    ingest_add_candidate_in(&mut alice, &relay, &carol, &ASSETS);
    let committed = alice.commit(&mut relay);
    assert_eq!(committed.proposals_pending, 0);
    assert_eq!(committed.epoch, applied.epoch + 1);
}

// ---------------------------------------------------------------------------------------------
// Receiver rule 2.

/// A valid record whose reference is live and confirmed is accepted; the same with its signature
/// broken is dropped and counted.
#[test]
fn bad_signature_dropped() {
    let (_, mut relay, mut alice, mut bob, _) = trusted();
    ingest_refs(
        &mut alice,
        &[live(&bob, 1, NOW + 10), live(&bob, 2, NOW + 11)],
    );
    let mut bad = record(&bob, 1, "Tada");
    bad.sig[0] ^= 1;
    send_op(&mut bob, &mut relay, &AssetOp::Add(bad));
    let good = record(&bob, 2, "Horn");
    send_op(&mut bob, &mut relay, &AssetOp::Add(good));
    let out = apply(&mut alice, &relay);
    assert_eq!(out.added, vec![aid(2)]);
    assert_eq!(ids(&alice), vec![aid(2)]);
    assert_eq!(dropped(&alice), 1);
    let entry = &catalog(&alice)[0];
    assert_eq!(
        (
            entry.name.as_str(),
            entry.uploader_user,
            entry.created_ts,
            entry.suffix
        ),
        ("Horn", bob.user, NOW + 11, 0)
    );
}

/// A record whose `blob_id` the list does not hold waits for the next read (the caller re-reads,
/// `hint_remove`), and is dropped when that read still lacks it.
#[test]
fn no_reference_dropped() {
    let (_, mut relay, mut alice, mut bob, _) = trusted();
    ingest_refs(&mut alice, &[]);
    add(&mut bob, &mut relay, 1, "Tada");
    let out = apply(&mut alice, &relay);
    assert!(out.added.is_empty());
    assert!(out.hint_remove, "the caller re-reads the list");
    assert_eq!(parked(&alice), 1);
    let report = ingest_refs(&mut alice, &[]);
    assert_eq!(
        report,
        Report {
            dropped: vec![],
            needs_history: vec![],
            complete: true
        }
    );
    assert_eq!(parked(&alice), 0);
    assert!(ids(&alice).is_empty());
    assert_eq!(dropped(&alice), 1);
}

/// A record whose reference is unconfirmed waits; a later read that has it confirmed accepts it,
/// one that still has it unconfirmed drops it.
#[test]
fn unconfirmed_reference_dropped() {
    let (_, mut relay, mut alice, mut bob, _) = trusted();
    let unconfirmed = |bob: &RawPeer, blob: u8| Ref {
        confirmed: false,
        ..live(bob, blob, NOW + 10)
    };
    ingest_refs(&mut alice, &[unconfirmed(&bob, 1), unconfirmed(&bob, 2)]);
    add(&mut bob, &mut relay, 1, "Tada");
    add(&mut bob, &mut relay, 2, "Horn");
    let out = apply(&mut alice, &relay);
    assert!(out.added.is_empty() && out.hint_remove);
    let report = ingest_refs(&mut alice, &[live(&bob, 1, NOW + 10), unconfirmed(&bob, 2)]);
    assert_eq!(ids(&alice), vec![aid(1)]);
    assert!(report.complete, "an unconfirmed reference needs no entry");
    assert_eq!(dropped(&alice), 1);
    assert_eq!(parked(&alice), 0);
}

/// Asset kinds are one number space: a record of an unknown kind is refused whole (the list of
/// kind 0 can hold no reference for it), and a kind-0 record whose blob the kind-0 list lacks
/// (a reference of another kind) is dropped.
#[test]
fn wrong_kind_reference_dropped() {
    let (_, mut relay, mut alice, mut bob, _) = trusted();
    ingest_refs(&mut alice, &[live(&bob, 1, NOW + 10)]);
    let mut other = record(&bob, 1, "Tada");
    other.kind = 1;
    resign(&bob, &mut other);
    send_op(&mut bob, &mut relay, &AssetOp::Add(other));
    add(&mut bob, &mut relay, 2, "Horn");
    let out = apply(&mut alice, &relay);
    assert!(out.added.is_empty());
    ingest_refs(&mut alice, &[live(&bob, 1, NOW + 10)]);
    assert!(ids(&alice).is_empty());
    assert_eq!(dropped(&alice), 2);
}

/// An add whose `uploader_device` is not its MLS sender is dropped, though it verifies under the
/// named device's key and the list names that device; so is a record whose reference names
/// another device.
#[test]
fn add_from_non_uploader_device_dropped() {
    let (_, mut relay, mut alice, mut bob, v1) = trusted();
    let mut second = bob_second(&mut relay, &mut alice, &mut bob);
    let v2 = sec_next(
        &v1,
        vec![entry(&bob, NOW, None), entry(&second, NOW, None)],
        0xf2,
    );
    call_ingest(&mut alice, &relay, &bob.user, second.device, &[&v1, &v2]);
    ingest_refs(
        &mut alice,
        &[live(&bob, 1, NOW + 10), live(&second, 2, NOW + 10)],
    );
    // Signed by the second device and naming it, sent by the first.
    let relayed = signed_by(&second, second.device, aid(2), [2; 32], "Tada");
    send_op(&mut bob, &mut relay, &AssetOp::Add(relayed));
    // Bob's own, but the reference for blob 2 names the second device.
    let mismatch = record(&bob, 2, "Horn");
    send_op(&mut bob, &mut relay, &AssetOp::Add(mismatch));
    let out = apply(&mut alice, &relay);
    assert!(out.added.is_empty());
    assert_eq!(dropped(&alice), 2);
    // The second device's own add of the same record is accepted.
    let own = signed_by(&second, second.device, aid(2), [2; 32], "Tada");
    send_op(&mut second, &mut relay, &AssetOp::Add(own));
    assert_eq!(apply(&mut alice, &relay).added, vec![aid(2)]);
}

/// A remove is a hint: it removes nothing; the re-read keeps the entry while its reference lives,
/// and drops it once the reference is gone.
#[test]
fn forged_remove_removes_nothing() {
    let (_, mut relay, mut alice, mut bob, _) = trusted();
    ingest_refs(&mut alice, &[live(&bob, 1, NOW + 10)]);
    add(&mut bob, &mut relay, 1, "Tada");
    apply(&mut alice, &relay);
    send_op(
        &mut bob,
        &mut relay,
        &AssetOp::Remove {
            asset_id: aid(1),
            kind: 0,
            user: None,
        },
    );
    let out = apply(&mut alice, &relay);
    assert!(out.hint_remove);
    assert_eq!(out.removes, vec![(aid(1), bob.user)], "who says it is gone");
    assert_eq!(ids(&alice), vec![aid(1)], "the hint alone removes nothing");
    let report = ingest_refs(&mut alice, &[live(&bob, 1, NOW + 10)]);
    assert!(report.dropped.is_empty());
    assert_eq!(ids(&alice), vec![aid(1)]);
    let report = ingest_refs(&mut alice, &[]);
    assert_eq!(report.dropped, vec![aid(1)]);
    assert!(ids(&alice).is_empty());
}

/// The caller names a sound's remover from the hint, so only a sound's hint is named: an emoji's says no more than
/// that the lists are to be read again.
#[test]
fn a_remove_hint_of_another_kind_names_nobody() {
    let (_, mut relay, mut alice, mut bob, _) = trusted();
    send_op(
        &mut bob,
        &mut relay,
        &AssetOp::Remove {
            asset_id: aid(1),
            kind: dilla_core::assets::ASSET_KIND_EMOJI,
            user: None,
        },
    );
    let out = apply(&mut alice, &relay);
    assert!(out.hint_remove && out.removes.is_empty());
}

#[test]
fn second_record_for_one_blob_refused() {
    let (_, mut relay, mut alice, mut bob, _) = trusted();
    ingest_refs(&mut alice, &[live(&bob, 1, NOW + 10)]);
    add(&mut bob, &mut relay, 1, "Tada");
    add(&mut bob, &mut relay, 1, "Horn");
    assert_eq!(apply(&mut alice, &relay).added, vec![aid(1)]);
    assert_eq!(ids(&alice), vec![aid(1)]);
    assert_eq!(dropped(&alice), 1);
}

#[test]
fn second_record_for_one_asset_id_refused() {
    let (_, mut relay, mut alice, mut bob, _) = trusted();
    ingest_refs(
        &mut alice,
        &[live(&bob, 1, NOW + 10), live(&bob, 2, NOW + 11)],
    );
    add(&mut bob, &mut relay, 1, "Tada");
    // Blob 2 under blob 1's asset_id: not derived from its blob, so refused whatever rule 4 says.
    let claimed = signed_by(&bob, bob.device, aid(1), [2; 32], "Horn");
    send_op(&mut bob, &mut relay, &AssetOp::Add(claimed));
    assert_eq!(apply(&mut alice, &relay).added, vec![aid(1)]);
    let held = catalog(&alice);
    assert_eq!((held.len(), held[0].blob_id), (1, [1; 32]));
    assert_eq!(dropped(&alice), 1);
}

/// The first record accepted for a blob wins, whatever a later one says; the very same record
/// again (a snapshot repeating it) is kept, not counted as dropped.
#[test]
fn first_accepted_wins() {
    let (_, mut relay, mut alice, mut bob, _) = trusted();
    ingest_refs(&mut alice, &[live(&bob, 1, NOW + 10)]);
    let first = record(&bob, 1, "Tada");
    let mut later = record(&bob, 1, "Horn");
    later.created_ms = first.created_ms - 1;
    resign(&bob, &mut later);
    send_op(
        &mut bob,
        &mut relay,
        &AssetOp::Snapshot {
            epoch: 1,
            part: 0,
            parts: 1,
            records: vec![first.clone(), later],
        },
    );
    send_op(&mut bob, &mut relay, &AssetOp::Add(first));
    let out = apply(&mut alice, &relay);
    assert_eq!(out.added, vec![aid(1)]);
    assert_eq!(out.snapshot_seen_epoch, Some(1));
    assert_eq!(catalog(&alice)[0].name, "Tada");
    assert_eq!(dropped(&alice), 1, "only the other record is dropped");
}

// ---------------------------------------------------------------------------------------------
// Add-time key validity.

/// Bob's device revoked after the reference's `created_ts` still verifies; revoked at or before
/// it, it does not.
#[test]
fn revoked_after_created_ts_still_verifies() {
    let (_, mut relay, mut alice, mut bob, v1) = trusted();
    let second = bob_second(&mut relay, &mut alice, &mut bob);
    let v2 = sec_next(
        &v1,
        vec![entry(&bob, NOW, Some(NOW + 2)), entry(&second, NOW, None)],
        0xf2,
    );
    call_ingest(&mut alice, &relay, &bob.user, second.device, &[&v1, &v2]);
    ingest_refs(&mut alice, &[live(&bob, 1, NOW + 1)]);
    add(&mut bob, &mut relay, 1, "Tada");
    assert_eq!(apply(&mut alice, &relay).added, vec![aid(1)]);
}

#[test]
fn revoked_before_created_ts_refused() {
    let (_, mut relay, mut alice, mut bob, v1) = trusted();
    let second = bob_second(&mut relay, &mut alice, &mut bob);
    let v2 = sec_next(
        &v1,
        vec![entry(&bob, NOW, Some(NOW + 2)), entry(&second, NOW, None)],
        0xf2,
    );
    call_ingest(&mut alice, &relay, &bob.user, second.device, &[&v1, &v2]);
    ingest_refs(
        &mut alice,
        &[live(&bob, 1, NOW + 2), live(&bob, 2, NOW + 5)],
    );
    add(&mut bob, &mut relay, 1, "Tada");
    add(&mut bob, &mut relay, 2, "Horn");
    let out = apply(&mut alice, &relay);
    assert!(out.added.is_empty(), "revoked at or before created_ts");
    assert!(out.needs_history.is_empty());
    assert_eq!(dropped(&alice), 2);
}

/// A device the cached head no longer names (its later lists dropped it) parks the record; the
/// history from v1 names it, added before `created_ts`, so the record is accepted.
#[test]
fn unlisted_device_found_in_older_version_verifies() {
    let (_, mut relay, mut alice, mut bob, v1) = trusted();
    let second = bob_second(&mut relay, &mut alice, &mut bob);
    let v2 = sec_next(&v1, vec![entry(&second, NOW, None)], 0xf2);
    call_ingest(&mut alice, &relay, &bob.user, second.device, &[&v1, &v2]);
    ingest_refs(&mut alice, &[live(&bob, 1, NOW + 10)]);
    add(&mut bob, &mut relay, 1, "Tada");
    let out = apply(&mut alice, &relay);
    assert!(out.added.is_empty());
    assert_eq!(out.needs_history, vec![bob.user]);
    let report = decode_report(
        &alice
            .core
            .asset_history_ingest(&COMMUNITY, &bob.user, &sec_history(&[&v1, &v2]))
            .expect("asset_history_ingest"),
    );
    assert_eq!(
        report,
        Report {
            dropped: vec![],
            needs_history: vec![],
            complete: true
        }
    );
    assert_eq!(ids(&alice), vec![aid(1)]);
}

/// With no list of Bob held, his record waits for his history; once his list is trusted, the
/// history accepts it.
#[test]
fn missing_history_parks_then_accepts_on_ingest() {
    let (_, mut relay, mut alice, mut bob) = alice_and_raw_bob();
    ingest_refs(&mut alice, &[live(&bob, 1, NOW + 10)]);
    add(&mut bob, &mut relay, 1, "Tada");
    let out = apply(&mut alice, &relay);
    assert_eq!(out.needs_history, vec![bob.user]);
    let report = ingest_refs(&mut alice, &[live(&bob, 1, NOW + 10)]);
    assert_eq!(report.needs_history, vec![bob.user]);
    assert!(!report.complete);
    let body = bob.device_list_body();
    ingest_list_body(&mut alice, &relay, bob.user, bob.device, &body);
    let v1 = list_of(&body);
    let report = decode_report(
        &alice
            .core
            .asset_history_ingest(&COMMUNITY, &bob.user, &sec_history(&[&v1]))
            .expect("asset_history_ingest"),
    );
    assert!(report.needs_history.is_empty() && report.complete);
    assert_eq!(ids(&alice), vec![aid(1)]);
}

/// A history that cannot be had (none trusted, or one that does not chain) changes nothing: the
/// record stays parked and the catalog incomplete (fail closed).
#[test]
fn history_unavailable_stays_parked() {
    let (_, mut relay, mut alice, mut bob) = alice_and_raw_bob();
    ingest_refs(&mut alice, &[live(&bob, 1, NOW + 10)]);
    add(&mut bob, &mut relay, 1, "Tada");
    apply(&mut alice, &relay);
    let v1 = list_of(&bob.device_list_body());
    assert!(
        alice
            .core
            .asset_history_ingest(&COMMUNITY, &bob.user, &sec_history(&[&v1]))
            .is_err(),
        "no trusted list of Bob anchors the history"
    );
    let body = bob.device_list_body();
    ingest_list_body(&mut alice, &relay, bob.user, bob.device, &body);
    let forged = sec_next(&v1, vec![entry(&bob, NOW, None)], 0x0f);
    assert!(
        alice
            .core
            .asset_history_ingest(&COMMUNITY, &bob.user, &sec_history(&[&v1, &forged]))
            .is_err(),
        "a link signed by another SSK"
    );
    assert!(
        alice
            .core
            .asset_history_ingest(&COMMUNITY, &bob.user, &[0x80])
            .is_err(),
        "an empty history holds no trusted list"
    );
    assert_eq!(parked(&alice), 1);
    assert!(ids(&alice).is_empty());
    assert_eq!(dropped(&alice), 0);
}

// ---------------------------------------------------------------------------------------------
// The own sound, the send gate, the Bot, and names.

/// `asset_prepare_sound`'s answer: `[asset_id, blob_id, stored]`.
type Prepared = ([u8; 16], [u8; 32], Vec<u8>);

fn prepare(alice: &mut Core, name: &str) -> Result<Prepared, &'static str> {
    alice
        .core
        .asset_prepare_sound(&COMMUNITY, &[0x5a; 4_000], name, "🎺", 900, NOW * 1_000)
        .map(|bytes| {
            decode_strict(&bytes, |d| {
                d.array(3)?;
                Ok((
                    d.bytes_exact::<16>()?,
                    d.bytes_exact::<32>()?,
                    d.bytes()?.to_vec(),
                ))
            })
            .expect("prepare shape")
        })
        .map_err(|e| e.code)
}

/// Alice's own add goes out as class 5 and lands in her catalog on confirm; Bob's peer view of it
/// verifies. The send gate is the text groups': a pending member does not block it, a failed
/// leaf (an unlisted device) or a changed key does.
#[test]
fn send_gate_blocks_on_failed_or_changed_leaf_not_on_pending() {
    let (_, mut relay, mut alice, _bob) = alice_and_raw_bob();
    let (asset_id, blob_id, stored) = prepare(&mut alice, "Tada").expect("prepare");
    assert_eq!(dilla_core::attachment::blob_id(&stored), blob_id);
    let upload = alice
        .core
        .asset_send_add(&asset_id)
        .expect("pending does not block");
    let (group, body) = decode_strict(&upload, |d| {
        d.array(2)?;
        Ok((d.bytes_exact::<16>()?, d.bytes()?.to_vec()))
    })
    .expect("upload shape");
    assert_eq!(group, ASSETS);
    let class = decode_strict(&body, |d| {
        d.array(3)?;
        d.uint()?;
        d.bytes()?;
        d.uint()
    })
    .expect("upload body");
    assert_eq!(class, 5);
    let answer = relay.post_message(alice.device, &body).expect("posted");
    alice
        .core
        .asset_send_confirm(&asset_id, &answer)
        .expect("asset_send_confirm");
    assert_eq!(ids(&alice), vec![asset_id]);
    // Her own row is skipped on apply.
    assert!(apply(&mut alice, &relay).added.is_empty());

    // A failed leaf: Bob's list is trusted, then an unlisted second device of his joins.
    let (_, mut relay, mut alice, mut bob, _) = trusted();
    let (asset_id, _, _) = prepare(&mut alice, "Horn").expect("prepare");
    let _second = bob_second(&mut relay, &mut alice, &mut bob);
    assert_eq!(
        code(alice.core.asset_send_add(&asset_id)),
        "E_DEVICE_UNLISTED"
    );

    // A changed key: Bob's next list is signed under a new SSK.
    let (_, mut relay, mut alice, bob, v1) = trusted();
    let (asset_id, _, _) = prepare(&mut alice, "Horn").expect("prepare");
    let mut rotated = RawPeer::new_with_keys(0xb2, 0xd4, 0xd5, 0xd6);
    rotated.join_external_as(&mut relay, &assets_binding());
    alice.sync(&relay);
    let v2 = sec_next(&v1, vec![entry(&rotated, NOW + 2, None)], 0xd6);
    call_ingest(&mut alice, &relay, &bob.user, rotated.device, &[&v1, &v2]);
    assert_eq!(code(alice.core.asset_send_add(&asset_id)), "E_UMK_CHANGED");
}

/// Alice's own confirmed reference, created at `created_ts` (her device was added at NOW).
fn own_ref(alice: &Core, blob_id: [u8; 32], created_ts: u64) -> Ref {
    Ref {
        blob_id,
        user: alice.user,
        device: alice.device,
        created_ts,
        confirmed: true,
    }
}

/// Final review I2: the uploader runs the receivers' strict key check on its own record. A
/// reference created before this device's `added_at` (a clock that ran ahead at enrolment) makes
/// `asset_send_add` refuse with `E_ASSET_CLOCK` and send nothing; at `added_at` exactly it passes
/// (no skew window either way).
#[test]
fn own_add_refused_when_receivers_would_refuse_its_key() {
    let (_, mut relay, mut alice, _bob) = alice_and_raw_bob();
    let (asset_id, blob_id, _) = prepare(&mut alice, "Tada").expect("prepare");
    let own = own_ref(&alice, blob_id, NOW - 1);
    ingest_refs(&mut alice, &[own]);
    let before = relay.messages.len();
    assert_eq!(code(alice.core.asset_send_add(&asset_id)), "E_ASSET_CLOCK");
    assert_eq!(relay.messages.len(), before, "nothing was sent");
    assert!(ids(&alice).is_empty());
    // The unsent add is still there for the caller to discard once the reference is deleted.
    assert!(alice.core.asset_discard(&asset_id).unwrap());

    let (asset_id, blob_id, _) = prepare(&mut alice, "Horn").expect("prepare");
    let own = own_ref(&alice, blob_id, NOW);
    ingest_refs(&mut alice, &[own]);
    let upload = alice
        .core
        .asset_send_add(&asset_id)
        .expect("added_at == created_ts passes");
    let body = decode_strict(&upload, |d| {
        d.array(2)?;
        d.bytes_exact::<16>()?;
        Ok(d.bytes()?.to_vec())
    })
    .expect("upload shape");
    let answer = relay.post_message(alice.device, &body).expect("posted");
    alice
        .core
        .asset_send_confirm(&asset_id, &answer)
        .expect("confirm");
    assert_eq!(ids(&alice), vec![asset_id]);
}

/// Final review I2, at confirm: the reference list arrived only after the add was sealed, and
/// receivers will refuse the record. The confirm refuses with `E_ASSET_CLOCK`, the record stays out
/// of the uploader's catalog, and the outbox entry stays unsent (for the caller's discard, or the
/// outbox's delete of the reference).
#[test]
fn own_confirm_refused_when_receivers_would_refuse_its_key() {
    let (_, mut relay, mut alice, _bob) = alice_and_raw_bob();
    let (asset_id, blob_id, _) = prepare(&mut alice, "Tada").expect("prepare");
    let upload = alice
        .core
        .asset_send_add(&asset_id)
        .expect("no reference held yet");
    let body = decode_strict(&upload, |d| {
        d.array(2)?;
        d.bytes_exact::<16>()?;
        Ok(d.bytes()?.to_vec())
    })
    .expect("upload shape");
    let answer = relay.post_message(alice.device, &body).expect("posted");
    let own = own_ref(&alice, blob_id, NOW - 5);
    ingest_refs(&mut alice, &[own]);
    assert_eq!(
        code(alice.core.asset_send_confirm(&asset_id, &answer)),
        "E_ASSET_CLOCK"
    );
    assert!(
        ids(&alice).is_empty(),
        "never visible to the uploader alone"
    );
    assert!(alice.core.asset_discard(&asset_id).unwrap(), "still unsent");
}

/// A sender whose credential says Bot, or whose account the instance attests as a Bot, never adds
/// an asset.
#[test]
fn bot_sender_dropped() {
    let (_, mut relay, mut alice, mut bob, _) = trusted();
    let mut bot = RawPeer::new_bot(0xe2, 0xe3);
    let seq = bot.join_external_as(&mut relay, &assets_binding());
    alice.sync(&relay);
    bob.apply_commit(&relay, seq);
    ingest_list_body(
        &mut alice,
        &relay,
        bot.user,
        bot.device,
        &bot.device_list_body(),
    );
    ingest_refs(
        &mut alice,
        &[live(&bot, 1, NOW + 10), live(&bob, 2, NOW + 10)],
    );
    add(&mut bot, &mut relay, 1, "Beep");
    assert!(apply(&mut alice, &relay).added.is_empty());
    alice
        .core
        .account_kind_ingest(&bob.user, &account_kind_attestation(&bob.user, 1))
        .expect("attested Bot");
    add(&mut bob, &mut relay, 2, "Boop");
    assert!(apply(&mut alice, &relay).added.is_empty());
    assert!(ids(&alice).is_empty());
    assert_eq!(dropped(&alice), 2);
}

/// Two equal `name_key`s accepted in a race: the later reference shows " (2)".
#[test]
fn race_suffix_marks_the_later_reference() {
    let (_, mut relay, mut alice, mut bob, _) = trusted();
    ingest_refs(
        &mut alice,
        &[live(&bob, 2, NOW + 20), live(&bob, 1, NOW + 10)],
    );
    add(&mut bob, &mut relay, 2, "tada ");
    add(&mut bob, &mut relay, 1, "Tada");
    assert_eq!(apply(&mut alice, &relay).added.len(), 2);
    let held = catalog(&alice);
    assert_eq!(
        held.iter()
            .map(|e| (e.asset_id, e.suffix))
            .collect::<Vec<_>>(),
        vec![(aid(1), 0), (aid(2), 2)]
    );
}

/// The client refuses a name the catalog (or its own unsent record) already holds, whatever its
/// case, spacing or composition, and a name `normalise_name` refuses.
#[test]
fn prepare_refuses_taken_name() {
    let (_, mut relay, mut alice, mut bob, _) = trusted();
    ingest_refs(&mut alice, &[live(&bob, 1, NOW + 10)]);
    add(&mut bob, &mut relay, 1, "Ä-Horn");
    apply(&mut alice, &relay);
    assert_eq!(
        prepare(&mut alice, " a\u{308}-horn "),
        Err("E_ASSET_NAME_TAKEN")
    );
    prepare(&mut alice, "Tada").expect("a free name");
    assert_eq!(prepare(&mut alice, "TADA"), Err("E_ASSET_NAME_TAKEN"));
    assert_eq!(prepare(&mut alice, "bell\u{7}"), Err("E_ASSET_META"));
    assert_eq!(prepare(&mut alice, "   "), Err("E_ASSET_META"));
}

/// Task 8: an unsent add whose `PUT` or confirm failed is discarded, and its name is free again; a
/// second discard drops nothing.
#[test]
fn discard_frees_an_unsent_name() {
    let (_, _relay, mut alice, _bob, _) = trusted();
    let (asset_id, _, _) = prepare(&mut alice, "Tada").expect("a free name");
    assert_eq!(prepare(&mut alice, "tada"), Err("E_ASSET_NAME_TAKEN"));
    assert!(alice.core.asset_discard(&asset_id).unwrap());
    assert!(!alice.core.asset_discard(&asset_id).unwrap());
    prepare(&mut alice, "tada").expect("the name is free again");
}

/// Rule 1: a row that is not class 5, or that carries another `authenticated_data`, is dropped
/// whole; a snapshot request is reported for Task 3.
#[test]
fn class_aad_and_requests() {
    let (_, mut relay, mut alice, mut bob, _) = trusted();
    ingest_refs(&mut alice, &[live(&bob, 1, NOW + 10)]);
    let add = encode_op(&AssetOp::Add(record(&bob, 1, "Tada")));
    send_raw(&mut bob, &mut relay, &add, b"dilla play v1", 5);
    send_raw(&mut bob, &mut relay, &add, AAD_ASSET_MLS, 1);
    send_op(
        &mut bob,
        &mut relay,
        &AssetOp::Request {
            for_device: [0x77; 16],
        },
    );
    let out = apply(&mut alice, &relay);
    assert!(out.added.is_empty());
    assert_eq!(out.requests, vec![[0x77; 16]]);
    assert_eq!(dropped(&alice), 2);
}

// ---------------------------------------------------------------------------------------------
// Fix round 1.

/// Review I1: a member device heals an assets group like any group (spec § 1 Restore).
#[test]
fn an_assets_group_heals() {
    let (_, _relay, alice, _bob) = alice_and_raw_bob();
    let snapshot = alice
        .core
        .group_heal_snapshot(&ASSETS)
        .expect("an assets group's heal snapshot");
    decode_strict(&snapshot, |d| {
        d.array(3)?;
        d.bytes()?;
        assert_eq!(d.array_len()?, 0);
        d.bytes()?;
        Ok(())
    })
    .expect("[GroupInfo, [], ratchet tree]");
}

/// Review I2: Mallory, a member with a confirmed reference of her own, signs a record naming Bob's
/// `asset_id` with her own blob. It is refused whether it arrives before or after Bob's, as an add
/// or relayed in a snapshot, and Bob's record is accepted.
#[test]
fn a_claimed_asset_id_is_refused_whatever_the_order() {
    for mallory_first in [true, false] {
        let (_, mut relay, mut alice, mut bob, _) = trusted();
        let mut mallory = RawPeer::new(0xc2, 0xc3);
        let seq = mallory.join_external_as(&mut relay, &assets_binding());
        alice.sync(&relay);
        bob.apply_commit(&relay, seq);
        ingest_list_body(
            &mut alice,
            &relay,
            mallory.user,
            mallory.device,
            &mallory.device_list_body(),
        );
        ingest_refs(
            &mut alice,
            &[live(&bob, 1, NOW + 10), live(&mallory, 3, NOW + 5)],
        );
        let claimed = signed_by(&mallory, mallory.device, aid(1), [3; 32], "Tada");
        let hijack = |mallory: &mut RawPeer, relay: &mut Relay| {
            send_op(mallory, relay, &AssetOp::Add(claimed.clone()));
            send_op(
                mallory,
                relay,
                &AssetOp::Snapshot {
                    epoch: 2,
                    part: 0,
                    parts: 1,
                    records: vec![claimed.clone()],
                },
            );
        };
        if mallory_first {
            hijack(&mut mallory, &mut relay);
            assert!(apply(&mut alice, &relay).added.is_empty());
            add(&mut bob, &mut relay, 1, "Tada");
        } else {
            add(&mut bob, &mut relay, 1, "Tada");
            hijack(&mut mallory, &mut relay);
        }
        apply(&mut alice, &relay);
        let held = catalog(&alice);
        assert_eq!(held.len(), 1, "mallory first: {mallory_first}");
        assert_eq!(
            (held[0].asset_id, held[0].blob_id, held[0].uploader_user),
            (aid(1), [1; 32], bob.user),
            "mallory first: {mallory_first}"
        );
        assert_eq!(dropped(&alice), 2, "mallory first: {mallory_first}");
    }
}

/// Review M1: a record whose signature does not verify under its uploader device's leaf key waits
/// only as its blob's one unverified row, so unsigned variants cannot fill the parking cap; records
/// that verify wait at most 64 per uploader device.
#[test]
fn unverified_variants_do_not_fill_the_parking_cap() {
    let (_, mut relay, mut alice, mut bob, _) = trusted();
    ingest_refs(&mut alice, &[]);
    for i in 0..20u64 {
        let mut variant = record(&bob, 1, "Tada");
        variant.created_ms += i;
        variant.sig = [i as u8; 64];
        send_op(&mut bob, &mut relay, &AssetOp::Add(variant));
    }
    apply(&mut alice, &relay);
    assert_eq!(parked(&alice), 1, "one unverified row for blob 1");
    let signed: Vec<AssetRecord> = (10..90u8).map(|b| record(&bob, b, "Horn")).collect();
    for (part, chunk) in signed.chunks(40).enumerate() {
        send_op(
            &mut bob,
            &mut relay,
            &AssetOp::Snapshot {
                epoch: 1,
                part: part as u32,
                parts: 2,
                records: chunk.to_vec(),
            },
        );
    }
    apply(&mut alice, &relay);
    // Task 3 fix round 1: one cap of 64 over every row of the sender, of every kind.
    assert_eq!(parked(&alice), 64);
}

// ---------------------------------------------------------------------------------------------
// Fix round 2: parking is keyed on the MLS-authenticated sender.

/// A second fixture member joined to the assets group; Bob merges the join.
fn join_member(
    relay: &mut Relay,
    alice: &mut Core,
    bob: &mut RawPeer,
    user: u8,
    device: u8,
) -> RawPeer {
    let mut peer = RawPeer::new(user, device);
    let seq = peer.join_external_as(relay, &assets_binding());
    alice.sync(relay);
    bob.apply_commit(relay, seq);
    peer
}

/// The parked rows' MLS sender devices and record hashes, in a stable order.
fn parked_rows(alice: &Core) -> Vec<([u8; 16], Vec<u8>)> {
    let guard = alice.probe.lock().expect("lock");
    let mut stmt = guard
        .prepare("SELECT sender_device,record_hash FROM app_asset_parked ORDER BY sender_device,record_hash")
        .expect("prepare");
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows")
}

fn snapshot(records: Vec<AssetRecord>) -> AssetOp {
    AssetOp::Snapshot {
        epoch: 1,
        part: 0,
        parts: 1,
        records,
    }
}

/// N2: Carol's unsigned records for Bob's blob never evict Bob's own parked unverified row; Carol
/// only ever replaces her own.
#[test]
fn another_sender_cannot_evict_a_parked_unverified_row() {
    let (_, mut relay, mut alice, mut bob, _) = trusted();
    let mut carol = join_member(&mut relay, &mut alice, &mut bob, 0xc2, 0xc3);
    ingest_refs(&mut alice, &[]);
    let mut bobs = record(&bob, 1, "Tada");
    bobs.sig = [0x01; 64];
    send_op(&mut bob, &mut relay, &AssetOp::Add(bobs));
    apply(&mut alice, &relay);
    let before = parked_rows(&alice);
    assert_eq!(before.len(), 1);
    assert_eq!(before[0].0, bob.device);
    for i in 0..5u64 {
        let mut hostile = record(&bob, 1, "Tada");
        hostile.created_ms += i + 1;
        hostile.sig = [0x02 + i as u8; 64];
        send_op(&mut carol, &mut relay, &snapshot(vec![hostile]));
    }
    apply(&mut alice, &relay);
    let after = parked_rows(&alice);
    assert_eq!(after.len(), 2, "one row per sender for the blob");
    assert!(after.contains(&before[0]), "Bob's row is intact");
    assert!(after.iter().any(|(sender, _)| *sender == carol.device));
}

/// N1: one sender's unsigned records naming 20 different uploader devices park at most 8.
#[test]
fn one_sender_parks_at_most_eight_unverified_rows_whatever_uploader_they_name() {
    let (_, mut relay, mut alice, mut bob, _) = trusted();
    ingest_refs(&mut alice, &[]);
    let forged: Vec<AssetRecord> = (0..20u8)
        .map(|i| {
            let mut r = signed_by(&bob, [0x40 + i; 16], aid(100 + i), [100 + i; 32], "Horn");
            r.sig = [i; 64];
            r
        })
        .collect();
    send_op(&mut bob, &mut relay, &snapshot(forged));
    apply(&mut alice, &relay);
    assert_eq!(parked(&alice), 8);
    assert!(
        parked_rows(&alice)
            .iter()
            .all(|(sender, _)| *sender == bob.device)
    );
}

/// A genuine record whose uploader device holds no leaf (it left, or never joined this group) is
/// relayed by Carol's snapshot; Bob's hostile unsigned record for the same blob does not displace
/// it, and the next reference list accepts the genuine record only.
#[test]
fn a_relayed_record_survives_a_hostile_record_for_its_blob() {
    let (_, mut relay, mut alice, mut bob, v1) = trusted();
    let mut carol = join_member(&mut relay, &mut alice, &mut bob, 0xc2, 0xc3);
    // Bob's other device, listed but not in the group.
    let ghost = RawPeer::new_with_keys(0xb2, 0xb5, 0xb2, 0xf2);
    let v2 = sec_next(
        &v1,
        vec![entry(&bob, NOW, None), entry(&ghost, NOW, None)],
        0xf2,
    );
    call_ingest(&mut alice, &relay, &bob.user, bob.device, &[&v1, &v2]);
    ingest_refs(&mut alice, &[]);
    let genuine = signed_by(&ghost, ghost.device, aid(1), [1; 32], "Tada");
    send_op(&mut carol, &mut relay, &snapshot(vec![genuine]));
    let mut hostile = signed_by(&ghost, ghost.device, aid(1), [1; 32], "Boo");
    hostile.sig = [0x07; 64];
    send_op(&mut bob, &mut relay, &snapshot(vec![hostile]));
    apply(&mut alice, &relay);
    assert_eq!(parked(&alice), 2);
    let report = ingest_refs(&mut alice, &[live(&ghost, 1, NOW + 10)]);
    assert!(report.complete);
    let held = catalog(&alice);
    assert_eq!(held.len(), 1);
    assert_eq!(
        (
            held[0].asset_id,
            held[0].name.as_str(),
            held[0].uploader_user
        ),
        (aid(1), "Tada", bob.user)
    );
    assert_eq!(parked(&alice), 0);
}
