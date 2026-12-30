// Native only, like tests/client_trust.rs: every test opens an in-memory SQLite connection.
#![cfg(not(target_arch = "wasm32"))]

//! Wire 8: how a sound catalog reaches a device (spec § 4 Joiner snapshots, § 1 Restore): the
//! committer's snapshot, the joiner's request and its timers, the answer's backoff, the
//! re-announce after a re-created group, and the own add's outbox. Alice and the joiners are
//! `ClientCore`s; Bob is a fixture member (`RawPeer`) who signs records and reads what the cores
//! send.

mod client_support;

use client_support::*;
use dilla_core::assets::{
    AAD_ASSET_MLS, ASSET_KIND_EMOJI, ASSET_KIND_ICON, ASSET_KIND_SOUND, AssetMeta, AssetOp,
    AssetRecord, SoundMeta, decode_op, derive_asset_id, encode_op, signing_bytes,
};
use dilla_core::cbor::{Encoder, decode_strict};
use dilla_core::identity::{DeviceEntry, DeviceList, Tier};
use dilla_core::ids::{CommunityId, DeviceId, InstanceId};
use dilla_core::mls::{DillaBinding, DillaProcessed, GroupKind};
use openmls::prelude::MlsMessageIn;
use openmls_traits::signatures::Signer as _;
use tls_codec::{Deserialize as _, Serialize as _};

const ASSETS: [u8; 16] = [0x4a; 16];
const ASSETS2: [u8; 16] = [0x4b; 16];
/// The test's clock: 90 s after an "old" reference (`NOW + 10`), at a "young" one (`NOW + 100`).
const T0: u64 = (NOW + 100) * 1_000;
const OLD: u64 = NOW + 10;
const YOUNG: u64 = NOW + 100;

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

fn create_assets(alice: &mut Core, relay: &mut Relay, instance: &Instance) {
    let body = alice
        .core
        .group_create_assets(&relay.group_id, &COMMUNITY, POLICY, &instance.public())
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
        .group_registered(&relay.group_id, next_seq)
        .expect("group_registered");
}

/// Alice's assets group with Bob joined by external commit and his v1 list trusted on Alice.
fn trusted() -> (Instance, Relay, Core, RawPeer, DeviceList) {
    let instance = Instance::generate();
    let mut relay = Relay::new(ASSETS);
    let mut alice = ready_core(0xa1, "alice");
    create_assets(&mut alice, &mut relay, &instance);
    let mut bob = RawPeer::new(0xb2, 0xb3);
    bob.join_external_as(&mut relay, &assets_binding());
    alice.sync(&relay);
    let body = bob.device_list_body();
    ingest_list_body(&mut alice, &relay, bob.user, bob.device, &body);
    (instance, relay, alice, bob, list_of(&body))
}

/// `trusted` with Bob's records for `blobs` added and accepted, their references old: Alice's
/// catalog is complete.
fn complete_alice(blobs: &[u8]) -> (Instance, Relay, Core, RawPeer, Vec<AssetRecord>) {
    let (instance, mut relay, mut alice, mut bob, _) = trusted();
    let refs: Vec<Ref> = blobs.iter().map(|b| live(&bob, *b, OLD)).collect();
    ingest_refs(&mut alice, &refs);
    let records: Vec<AssetRecord> = blobs.iter().map(|b| record(&bob, *b, "Tada")).collect();
    for r in &records {
        send_op(&mut bob, &mut relay, &AssetOp::Add(r.clone()));
    }
    alice.sync(&relay);
    assert!(alice.core.assets_complete(&COMMUNITY));
    (instance, relay, alice, bob, records)
}

fn meta(name: &str) -> AssetMeta {
    AssetMeta::Sound(SoundMeta {
        name: name.to_owned(),
        icon: "bell".to_owned(),
        duration_ms: 1_200,
        format: 0,
    })
}

fn signed_by(signer: &RawPeer, device: [u8; 16], blob: u8, name: &str) -> AssetRecord {
    let mut record = AssetRecord {
        asset_id: aid(blob),
        kind: ASSET_KIND_SOUND,
        blob_id: [blob; 32],
        key: [0x6b; 32],
        nonce: [0x6e; 12],
        size: 4_000,
        meta: meta(&format!("{name} {blob}")),
        uploader_device: device,
        created_ms: NOW * 1_000,
        sig: [0; 64],
    };
    record.sig = signer
        .signer
        .sign(&signing_bytes(&COMMUNITY, &record))
        .expect("sign")
        .try_into()
        .expect("64 bytes");
    record
}

fn aid(b: u8) -> [u8; 16] {
    derive_asset_id(&COMMUNITY, &[b; 32])
}

fn record(bob: &RawPeer, blob: u8, name: &str) -> AssetRecord {
    signed_by(bob, bob.device, blob, name)
}

fn snapshot_op(epoch: u64, part: u32, parts: u32, records: Vec<AssetRecord>) -> AssetOp {
    AssetOp::Snapshot {
        epoch,
        part,
        parts,
        records,
    }
}

fn send_op(peer: &mut RawPeer, relay: &mut Relay, op: &AssetOp) -> u64 {
    let group = peer.group.as_mut().expect("joined");
    let blob = group
        .create_raw_message(&peer.provider, &peer.signer, &encode_op(op), AAD_ASSET_MLS)
        .expect("create_raw_message")
        .tls_serialize_detached()
        .expect("serialize");
    let mut e = Encoder::new();
    e.array(3).uint(group.epoch()).bytes(&blob).uint(5);
    seq_of_answer(
        &relay
            .post_message(peer.device, &e.into_vec())
            .expect("upload"),
    )
}

fn epoch_of(peer: &RawPeer) -> u64 {
    peer.group.as_ref().expect("joined").epoch()
}

/// `peer` sends one snapshot part at its current epoch.
fn snap(
    peer: &mut RawPeer,
    relay: &mut Relay,
    part: u32,
    parts: u32,
    records: Vec<AssetRecord>,
) -> u64 {
    let epoch = epoch_of(peer);
    send_op(peer, relay, &snapshot_op(epoch, part, parts, records))
}

/// Bob decrypts an upload body (`[epoch, private_message, class]`) a core produced.
fn read_op(peer: &mut RawPeer, body: &[u8]) -> AssetOp {
    let (blob, class) = decode_strict(body, |d| {
        d.array(3)?;
        d.uint()?;
        let blob = d.bytes()?.to_vec();
        Ok((blob, d.uint()?))
    })
    .expect("upload body");
    assert_eq!(class, 5, "every assets-group upload is class 5");
    let message = MlsMessageIn::tls_deserialize_exact(blob.as_slice())
        .expect("an MLSMessage")
        .try_into_protocol_message()
        .expect("a protocol message");
    let group = peer.group.as_mut().expect("joined");
    match group
        .process_raw_message(&peer.provider, message)
        .expect("decrypts")
    {
        DillaProcessed::Raw(raw) => {
            assert_eq!(raw.aad, AAD_ASSET_MLS);
            decode_op(&raw.plaintext).expect("an asset envelope")
        }
        other => panic!("expected an application message, got {other:?}"),
    }
}

struct Ref {
    blob_id: [u8; 32],
    user: [u8; 16],
    device: [u8; 16],
    created_ts: u64,
}

fn live(peer: &RawPeer, blob: u8, created_ts: u64) -> Ref {
    Ref {
        blob_id: [blob; 32],
        user: peer.user,
        device: peer.device,
        created_ts,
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
            .uint(1);
    }
    e.into_vec()
}

/// Ingests the sound list with empty icon and emoji lists read before it, as the caller reads all
/// three (review I2: one kind's list alone backs no judgment); answers the report's `complete`.
fn ingest_refs(core: &mut Core, refs: &[Ref]) -> bool {
    ingest_kind(core, ASSET_KIND_ICON, &[]);
    ingest_kind(core, ASSET_KIND_EMOJI, &[]);
    ingest_kind(core, ASSET_KIND_SOUND, refs)
}

/// Ingests one kind's list alone; answers the report's `complete`.
fn ingest_kind(core: &mut Core, kind: u8, refs: &[Ref]) -> bool {
    let report = core
        .core
        .asset_refs_ingest(&COMMUNITY, kind, &refs_body(refs), T0)
        .expect("asset_refs_ingest");
    decode_strict(&report, |d| {
        d.array(3)?;
        d.skip()?;
        d.skip()?;
        Ok(d.uint()? == 1)
    })
    .expect("report")
}

type Upload = ([u8; 16], Vec<u8>);

fn decode_uploads(
    d: &mut dilla_core::cbor::Decoder<'_>,
) -> Result<Vec<Upload>, dilla_core::cbor::CborError> {
    let n = d.array_len()?;
    (0..n)
        .map(|_| {
            d.array(2)?;
            Ok((d.bytes_exact::<16>()?, d.bytes()?.to_vec()))
        })
        .collect()
}

fn after_commit(core: &mut Core) -> Vec<Upload> {
    let bytes = core
        .core
        .assets_after_commit(&ASSETS)
        .expect("assets_after_commit");
    decode_strict(&bytes, decode_uploads).expect("uploads")
}

#[derive(Debug)]
struct Due {
    action: u64,
    uploads: Option<Vec<Upload>>,
    data: Option<Vec<u8>>,
}

fn due(core: &mut Core, now_ms: u64) -> Vec<Due> {
    let bytes = core
        .core
        .assets_due(&COMMUNITY, now_ms)
        .expect("assets_due");
    decode_strict(&bytes, |d| {
        let n = d.array_len()?;
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            d.array(3)?;
            let action = d.uint()?;
            let uploads = if d.try_null()? {
                None
            } else {
                Some(decode_uploads(d)?)
            };
            let data = d.opt_bytes()?.map(<[u8]>::to_vec);
            out.push(Due {
                action,
                uploads,
                data,
            });
        }
        Ok(out)
    })
    .expect("due shape")
}

fn actions(due: &[Due]) -> Vec<u64> {
    due.iter().map(|d| d.action).collect()
}

/// Posts every upload of `uploads` as `from` into the relay.
fn post(relay: &mut Relay, from: [u8; 16], uploads: &[Upload]) {
    for (group, body) in uploads {
        assert_eq!(group, &relay.group_id);
        relay.post_message(from, body).expect("posted");
    }
}

fn ids(core: &Core) -> Vec<[u8; 16]> {
    let bytes = core
        .core
        .assets_catalog(&COMMUNITY)
        .expect("assets_catalog");
    let mut out: Vec<[u8; 16]> = decode_strict(&bytes, |d| {
        let n = d.array_len()?;
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            d.array(11)?;
            out.push(d.bytes_exact::<16>()?);
            for _ in 0..10 {
                d.skip()?;
            }
        }
        Ok(out)
    })
    .expect("catalog shape");
    out.sort();
    out
}

fn sorted(mut v: Vec<[u8; 16]>) -> Vec<[u8; 16]> {
    v.sort();
    v
}

fn dropped(core: &Core) -> u64 {
    use rusqlite::OptionalExtension as _;
    let held: Option<Vec<u8>> = core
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

fn parked(core: &Core) -> i64 {
    core.probe
        .lock()
        .expect("lock")
        .query_row("SELECT COUNT(*) FROM app_asset_parked", [], |r| r.get(0))
        .expect("count")
}

fn state_col(core: &Core, column: &str) -> Option<u64> {
    core.probe
        .lock()
        .expect("lock")
        .query_row(
            &format!("SELECT {column} FROM app_asset_state WHERE community_id=?1"),
            [COMMUNITY.as_slice()],
            |r| r.get::<_, Option<i64>>(0),
        )
        .expect("state row")
        .map(|v| v as u64)
}

/// The instance's Adds of `joiners`, committed by Alice; each joins by Welcome. Answers the
/// commit's uploads from `assets_after_commit`.
fn welcome_join(
    alice: &mut Core,
    relay: &mut Relay,
    instance: &Instance,
    joiners: &mut [&mut Core],
) -> Vec<Upload> {
    for j in joiners.iter_mut() {
        let kp = j.first_key_package();
        instance.propose_add(relay, &kp);
    }
    alice.sync(relay);
    for j in joiners.iter() {
        ingest_add_candidate_in(alice, relay, j, &ASSETS);
    }
    alice.commit(relay);
    let uploads = after_commit(alice);
    let expected = expected_entries(&[(ASSETS, Some(COMMUNITY), COMMUNITY, POLICY)]);
    for j in joiners.iter_mut() {
        let outcomes = decode_outcomes(
            &j.core
                .assets_welcomes_apply(&relay.welcomes_body(j.device), &expected)
                .expect("assets_welcomes_apply"),
        );
        assert_eq!(outcomes.len(), 1);
        assert_eq!(j.group(&ASSETS).expect("joined").state, 2);
    }
    uploads
}

/// `core` joins the relay's assets group by external commit; answers the commit's seq.
fn external_join(core: &mut Core, relay: &mut Relay) -> u64 {
    let body = core
        .core
        .group_join_assets_external(
            &relay.group_id,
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
    core.core
        .group_joined(&relay.group_id, seq)
        .expect("group_joined");
    seq
}

fn entry(peer: &RawPeer, added_at: u64) -> DeviceEntry {
    DeviceEntry {
        device_id: DeviceId::from_bytes(peer.device),
        dsk_pub: peer.signer.public().try_into().expect("DSK"),
        tier: Tier::Native,
        added_at,
        revoked_at: None,
    }
}

// ---------------------------------------------------------------------------------------------
// Completeness and the committer.

#[test]
fn empty_list_joiner_is_complete_at_once() {
    let instance = Instance::generate();
    let mut relay = Relay::new(ASSETS);
    let mut alice = ready_core(0xa1, "alice");
    create_assets(&mut alice, &mut relay, &instance);
    let mut carol = ready_core(0xc1, "carol");
    welcome_join(&mut alice, &mut relay, &instance, &mut [&mut carol]);
    assert!(
        !carol.core.assets_complete(&COMMUNITY),
        "no list read since the join"
    );
    assert!(ingest_refs(&mut carol, &[]));
    assert!(carol.core.assets_complete(&COMMUNITY));
    assert!(due(&mut carol, T0).is_empty());
    assert!(
        due(&mut carol, T0 + 31_000).is_empty(),
        "nothing to wait for"
    );
}

/// Review I2, wire 10: no two kinds' lists back a judgment. A joiner that read the lists of only
/// two catalog kinds (sounds, the icon and the emoji, in any order) still waits, its join open;
/// reading the third settles it. A prune forgets every read.
#[test]
fn completeness_needs_all_three_lists() {
    let (s, i, e) = (ASSET_KIND_SOUND, ASSET_KIND_ICON, ASSET_KIND_EMOJI);
    for order in [
        [s, i, e],
        [i, s, e],
        [s, e, i],
        [e, s, i],
        [i, e, s],
        [e, i, s],
    ] {
        let instance = Instance::generate();
        let mut relay = Relay::new(ASSETS);
        let mut alice = ready_core(0xa1, "alice");
        create_assets(&mut alice, &mut relay, &instance);
        let mut carol = ready_core(0xc1, "carol");
        welcome_join(&mut alice, &mut relay, &instance, &mut [&mut carol]);
        let joined = state_col(&carol, "joined_epoch");
        assert!(joined.is_some(), "{order:?}: waiting");

        for kind in &order[..2] {
            assert!(!ingest_kind(&mut carol, *kind, &[]), "{order:?}: {kind}");
            assert!(!carol.core.assets_complete(&COMMUNITY));
            assert_eq!(state_col(&carol, "complete"), Some(0));
            assert_eq!(
                state_col(&carol, "joined_epoch"),
                joined,
                "the join stays open"
            );
        }
        // Reading a kind again backs nothing more.
        assert!(!ingest_kind(&mut carol, order[0], &[]));
        assert_eq!(state_col(&carol, "joined_epoch"), joined);

        assert!(
            ingest_kind(&mut carol, order[2], &[]),
            "{order:?}: all three read"
        );
        assert!(carol.core.assets_complete(&COMMUNITY));
        assert_eq!(state_col(&carol, "complete"), Some(1));
        assert_eq!(state_col(&carol, "joined_epoch"), None, "settled");

        carol.core.asset_mark_pruned(&COMMUNITY).expect("pruned");
        assert!(
            !ingest_kind(&mut carol, order[2], &[]),
            "a prune forgets every read"
        );
        assert!(!ingest_kind(&mut carol, order[1], &[]));
        assert!(ingest_kind(&mut carol, order[0], &[]));
    }
}

#[test]
fn creation_sends_no_snapshot() {
    let instance = Instance::generate();
    let mut relay = Relay::new(ASSETS);
    let mut alice = ready_core(0xa1, "alice");
    create_assets(&mut alice, &mut relay, &instance);
    assert!(ingest_refs(&mut alice, &[]));
    let mut carol = ready_core(0xc1, "carol");
    let mut dave = ready_core(0xd1, "dave");
    let uploads = welcome_join(
        &mut alice,
        &mut relay,
        &instance,
        &mut [&mut carol, &mut dave],
    );
    assert!(uploads.is_empty(), "the creator's catalog is empty");
    assert!(due(&mut alice, T0 + 60_000).is_empty());
}

#[test]
fn committer_answers_add_with_one_snapshot() {
    let (instance, mut relay, mut alice, bob, records) = complete_alice(&[1, 2]);
    let mut carol = ready_core(0xc1, "carol");
    let uploads = welcome_join(&mut alice, &mut relay, &instance, &mut [&mut carol]);
    assert_eq!(uploads.len(), 1, "one snapshot, one part");
    assert!(after_commit(&mut alice).is_empty(), "owed once");
    post(&mut relay, alice.device, &uploads);
    carol.sync(&relay);
    ingest_list_body(
        &mut carol,
        &relay,
        bob.user,
        bob.device,
        &bob.device_list_body(),
    );
    assert!(ingest_refs(
        &mut carol,
        &[live(&bob, 1, OLD), live(&bob, 2, OLD)]
    ));
    assert_eq!(
        ids(&carol),
        sorted(records.iter().map(|r| r.asset_id).collect())
    );
    // A commit that adds nobody owes nothing.
    alice.commit(&mut relay);
    assert!(after_commit(&mut alice).is_empty());
}

/// The answer to the commit was lost and the committer takes it from the log: it owes the snapshot all the same.
#[test]
fn committer_owes_the_snapshot_of_a_commit_it_took_from_the_log() {
    let (instance, mut relay, mut alice, _bob, _records) = complete_alice(&[1]);
    let mut carol = ready_core(0xc1, "carol");
    let kp = carol.first_key_package();
    instance.propose_add(&mut relay, &kp);
    alice.sync(&relay);
    ingest_add_candidate_in(&mut alice, &relay, &carol, &ASSETS);
    let body = alice
        .core
        .commit_build(&ASSETS, &relay.proposals_body())
        .expect("commit_build");
    relay.commit(&body).expect("it lands");
    alice.sync(&relay);
    assert_eq!(after_commit(&mut alice).len(), 1);
    assert!(after_commit(&mut alice).is_empty(), "owed once");
}

/// Fix round 1 (I2): one confirmed reference with no add stops no committer snapshot, and the
/// joiner still receives every sound that does have an add.
#[test]
fn committer_snapshot_not_stopped_by_a_reference_without_an_add() {
    let (instance, mut relay, mut alice, bob, records) = complete_alice(&[1]);
    let refs = [live(&bob, 1, OLD), live(&bob, 2, OLD)];
    assert!(!ingest_refs(&mut alice, &refs), "blob 2's add never came");
    let mut carol = ready_core(0xc1, "carol");
    let uploads = welcome_join(&mut alice, &mut relay, &instance, &mut [&mut carol]);
    assert_eq!(uploads.len(), 1, "a snapshot of what Alice holds");
    post(&mut relay, alice.device, &uploads);
    carol.sync(&relay);
    ingest_list_body(
        &mut carol,
        &relay,
        bob.user,
        bob.device,
        &bob.device_list_body(),
    );
    assert!(!ingest_refs(&mut carol, &refs));
    assert_eq!(
        ids(&carol),
        sorted(records.iter().map(|r| r.asset_id).collect())
    );
    assert_eq!((dropped(&carol), parked(&carol)), (0, 0));
}

#[test]
fn answer_not_stopped_by_a_reference_without_an_add() {
    let (_, mut relay, mut alice, mut bob, records) = complete_alice(&[1, 2]);
    assert!(!ingest_refs(
        &mut alice,
        &[live(&bob, 1, OLD), live(&bob, 2, OLD), live(&bob, 3, OLD)]
    ));
    send_op(
        &mut bob,
        &mut relay,
        &AssetOp::Request {
            for_device: [0x77; 16],
        },
    );
    alice.sync(&relay);
    due(&mut alice, T0);
    let out = due(&mut alice, T0 + 5_000);
    let answers: Vec<&Due> = out.iter().filter(|d| d.action == 1).collect();
    assert_eq!(answers.len(), 1, "{out:?}");
    match read_op(
        &mut bob,
        &answers[0].uploads.as_ref().expect("uploads")[0].1,
    ) {
        AssetOp::Snapshot { records: sent, .. } => assert_eq!(sent, records),
        other => panic!("expected a snapshot, got {other:?}"),
    }
}

#[test]
fn committer_sends_nothing_without_a_list_read_or_when_blocked() {
    // No list read since a prune.
    let (instance, mut relay, mut alice, _bob, _) = complete_alice(&[1]);
    alice
        .core
        .asset_mark_pruned(&COMMUNITY)
        .expect("asset_mark_pruned");
    let mut carol = ready_core(0xc1, "carol");
    assert!(welcome_join(&mut alice, &mut relay, &instance, &mut [&mut carol]).is_empty());

    // Blocked: an unlisted device of Bob's joined (a failed leaf).
    let (instance, mut relay, mut alice, mut bob, _) = complete_alice(&[1]);
    let mut second = RawPeer::new_with_keys(0xb2, 0xb4, 0xb2, 0xf2);
    let seq = second.join_external_as(&mut relay, &assets_binding());
    alice.sync(&relay);
    bob.apply_commit(&relay, seq);
    let mut carol = ready_core(0xc1, "carol");
    assert!(welcome_join(&mut alice, &mut relay, &instance, &mut [&mut carol]).is_empty());
}

#[test]
fn snapshot_covers_every_device_of_the_commit() {
    let (instance, mut relay, mut alice, bob, records) = complete_alice(&[1, 2, 3]);
    let mut carol = ready_core(0xc1, "carol");
    let mut dave = ready_core(0xd1, "dave");
    let uploads = welcome_join(
        &mut alice,
        &mut relay,
        &instance,
        &mut [&mut carol, &mut dave],
    );
    assert_eq!(uploads.len(), 1, "one message for both joiners");
    post(&mut relay, alice.device, &uploads);
    let want = sorted(records.iter().map(|r| r.asset_id).collect());
    for joiner in [&mut carol, &mut dave] {
        joiner.sync(&relay);
        ingest_list_body(
            joiner,
            &relay,
            bob.user,
            bob.device,
            &bob.device_list_body(),
        );
        let refs: Vec<Ref> = [1, 2, 3].iter().map(|b| live(&bob, *b, OLD)).collect();
        assert!(ingest_refs(joiner, &refs));
        assert!(joiner.core.assets_complete(&COMMUNITY));
        assert_eq!(ids(joiner), want);
        assert!(due(joiner, T0 + 31_000).is_empty(), "nothing to request");
    }
}

// ---------------------------------------------------------------------------------------------
// Requests.

#[test]
fn external_join_requests_at_once_when_list_has_sound() {
    let (_, mut relay, _alice, mut bob, _) = complete_alice(&[1]);
    let mut carol = ready_core(0xc1, "carol");
    let seq = external_join(&mut carol, &mut relay);
    bob.apply_commit(&relay, seq);
    assert!(due(&mut carol, T0).is_empty(), "no list read yet");
    assert!(!ingest_refs(&mut carol, &[live(&bob, 1, YOUNG)]));
    let out = due(&mut carol, T0);
    assert_eq!(actions(&out), vec![0], "at once, though the sound is new");
    let uploads = out[0].uploads.as_ref().expect("uploads");
    assert_eq!(uploads.len(), 1);
    match read_op(&mut bob, &uploads[0].1) {
        AssetOp::Request { for_device } => assert_eq!(for_device, carol.device),
        other => panic!("expected a request, got {other:?}"),
    }
}

#[test]
fn joiner_requests_after_30s_without_snapshot() {
    let instance = Instance::generate();
    let mut relay = Relay::new(ASSETS);
    let mut alice = ready_core(0xa1, "alice");
    create_assets(&mut alice, &mut relay, &instance);
    let mut carol = ready_core(0xc1, "carol");
    assert!(welcome_join(&mut alice, &mut relay, &instance, &mut [&mut carol]).is_empty());
    let bob = RawPeer::new(0xb2, 0xb3);
    assert!(!ingest_refs(&mut carol, &[live(&bob, 1, OLD)]));
    assert!(due(&mut carol, T0).is_empty(), "the join is seen");
    assert!(due(&mut carol, T0 + 29_999).is_empty());
    assert_eq!(actions(&due(&mut carol, T0 + 30_000)), vec![0]);
    assert!(due(&mut carol, T0 + 30_001).is_empty());
}

#[test]
fn no_request_when_snapshot_arrived_for_join_epoch() {
    let (instance, mut relay, mut alice, bob, _) = complete_alice(&[1]);
    let mut carol = ready_core(0xc1, "carol");
    let uploads = welcome_join(&mut alice, &mut relay, &instance, &mut [&mut carol]);
    post(&mut relay, alice.device, &uploads);
    carol.sync(&relay);
    // A snapshot alone ends no wait (security review): only a complete catalog does.
    assert!(
        state_col(&carol, "joined_epoch").is_some(),
        "the list is unread"
    );
    ingest_list_body(
        &mut carol,
        &relay,
        bob.user,
        bob.device,
        &bob.device_list_body(),
    );
    assert!(ingest_refs(&mut carol, &[live(&bob, 1, OLD)]));
    assert_eq!(state_col(&carol, "joined_epoch"), None, "served");
    assert!(due(&mut carol, T0).is_empty());
    assert!(
        due(&mut carol, T0 + 30_000).is_empty(),
        "the snapshot arrived"
    );
    // Blob 2 was added just now; its add is still on its way.
    assert!(!ingest_refs(
        &mut carol,
        &[live(&bob, 1, OLD), live(&bob, 2, YOUNG)]
    ));
    assert!(due(&mut carol, T0 + 59_999).is_empty());
    assert_eq!(
        actions(&due(&mut carol, T0 + 60_000)),
        vec![0],
        "a reference without an entry for 60 s"
    );
}

#[test]
fn repeat_request_at_most_once_a_minute() {
    let (_, mut relay, _alice, mut bob, _) = complete_alice(&[1]);
    let mut carol = ready_core(0xc1, "carol");
    let seq = external_join(&mut carol, &mut relay);
    bob.apply_commit(&relay, seq);
    ingest_refs(&mut carol, &[live(&bob, 1, OLD)]);
    assert_eq!(actions(&due(&mut carol, T0)), vec![0]);
    assert!(due(&mut carol, T0 + 1).is_empty());
    assert!(due(&mut carol, T0 + 59_999).is_empty());
    assert_eq!(actions(&due(&mut carol, T0 + 60_000)), vec![0]);
}

#[test]
fn pruned_marks_incomplete_and_requests() {
    let (_, _relay, mut alice, bob, _) = complete_alice(&[1]);
    alice
        .core
        .asset_mark_pruned(&COMMUNITY)
        .expect("asset_mark_pruned");
    assert!(!alice.core.assets_complete(&COMMUNITY));
    assert!(due(&mut alice, T0).is_empty(), "the list is read first");
    assert!(
        ingest_refs(&mut alice, &[live(&bob, 1, OLD)]),
        "nothing was missed"
    );
    alice
        .core
        .asset_mark_pruned(&COMMUNITY)
        .expect("asset_mark_pruned");
    assert!(!ingest_refs(
        &mut alice,
        &[live(&bob, 1, OLD), live(&bob, 2, OLD)]
    ));
    assert_eq!(actions(&due(&mut alice, T0)), vec![0]);
}

// ---------------------------------------------------------------------------------------------
// Answers.

// The seeded draws (`assets_test_seed`) are a test hook: this and the two other seeded tests below run where the
// feature is on (server.yml's native `cargo test --workspace --all-features`).
#[cfg(feature = "test-hooks")]
#[test]
fn answer_waits_0_to_5s_and_is_cancelled_by_a_seen_snapshot() {
    let (_, mut relay, mut alice, mut bob, records) = complete_alice(&[1, 2]);
    alice.core.assets_test_seed(7).expect("seed");
    send_op(
        &mut bob,
        &mut relay,
        &AssetOp::Request {
            for_device: [0x77; 16],
        },
    );
    alice.sync(&relay);
    assert!(due(&mut alice, T0).is_empty(), "this seed draws above 0");
    let deadline = state_col(&alice, "answer_due_ms").expect("drawn");
    assert!((T0..=T0 + 5_000).contains(&deadline), "{deadline}");
    assert!(due(&mut alice, deadline - 1).is_empty());
    let out = due(&mut alice, deadline);
    assert_eq!(actions(&out), vec![1]);
    let uploads = out[0].uploads.as_ref().expect("uploads");
    assert_eq!(uploads.len(), 1);
    match read_op(&mut bob, &uploads[0].1) {
        AssetOp::Snapshot {
            epoch,
            part,
            parts,
            records: sent,
        } => {
            assert_eq!((epoch, part, parts), (epoch_of(&bob), 0, 1));
            assert_eq!(sent, records);
        }
        other => panic!("expected a snapshot, got {other:?}"),
    }
    assert_eq!(state_col(&alice, "answer_since_seq"), None);

    // Another request, then someone else's snapshot: Alice stays silent.
    send_op(
        &mut bob,
        &mut relay,
        &AssetOp::Request {
            for_device: [0x78; 16],
        },
    );
    alice.sync(&relay);
    due(&mut alice, T0 + 10_000);
    // An empty part, or one of refused records, delivers nothing and silences nobody.
    snap(&mut bob, &mut relay, 0, 1, vec![]);
    let mut forged = records[0].clone();
    forged.sig = [0x01; 64];
    snap(&mut bob, &mut relay, 0, 1, vec![forged]);
    alice.sync(&relay);
    assert!(state_col(&alice, "answer_since_seq").is_some());
    snap(&mut bob, &mut relay, 0, 1, records.clone());
    alice.sync(&relay);
    assert!(due(&mut alice, T0 + 20_000).is_empty());
    assert_eq!(state_col(&alice, "answer_since_seq"), None);
}

/// Security review of Task 3: one member's narrow snapshot (a single record the others hold, or
/// a part whose siblings never come) must not silence the answers of everyone else.
#[test]
fn single_record_snapshot_from_a_hostile_member_does_not_cancel_an_answer() {
    let (_, mut relay, mut alice, mut bob, records) = complete_alice(&[1, 2]);
    send_op(
        &mut bob,
        &mut relay,
        &AssetOp::Request {
            for_device: [0x77; 16],
        },
    );
    alice.sync(&relay);
    due(&mut alice, T0);
    snap(&mut bob, &mut relay, 0, 1, vec![records[0].clone()]);
    snap(&mut bob, &mut relay, 0, 2, records.clone());
    alice.sync(&relay);
    assert!(
        state_col(&alice, "answer_since_seq").is_some(),
        "still owed"
    );
    let out = due(&mut alice, T0 + 5_000);
    assert_eq!(actions(&out), vec![1], "Alice answers anyway");
    match read_op(&mut bob, &out[0].uploads.as_ref().expect("uploads")[0].1) {
        AssetOp::Snapshot { records: sent, .. } => assert_eq!(sent, records),
        other => panic!("expected a snapshot, got {other:?}"),
    }
}

/// Copies of every held record that keep the genuine `sig` but change one other field.
fn sig_preserving_copies(records: &[AssetRecord]) -> [Vec<AssetRecord>; 2] {
    let rekeyed = records
        .iter()
        .map(|r| {
            let mut copy = r.clone();
            copy.key[0] ^= 0x01;
            copy
        })
        .collect();
    let renamed = records
        .iter()
        .map(|r| {
            let mut copy = r.clone();
            copy.meta = meta("Forged");
            copy
        })
        .collect();
    [rekeyed, renamed]
}

/// Fix round 1 (I1): a whole snapshot of copies with the genuine `sig` and a changed `key` or
/// `meta` is not the held record: it cancels no answer.
#[test]
fn sig_preserving_copies_cancel_no_answer() {
    for which in 0..2 {
        let (_, mut relay, mut alice, mut bob, records) = complete_alice(&[1, 2]);
        let copies = sig_preserving_copies(&records)[which].clone();
        send_op(
            &mut bob,
            &mut relay,
            &AssetOp::Request {
                for_device: [0x77; 16],
            },
        );
        alice.sync(&relay);
        due(&mut alice, T0);
        snap(&mut bob, &mut relay, 0, 1, copies);
        alice.sync(&relay);
        assert!(
            state_col(&alice, "answer_since_seq").is_some(),
            "still owed"
        );
        assert_eq!(dropped(&alice), 2, "both copies refused");
        let out = due(&mut alice, T0 + 5_000);
        assert_eq!(actions(&out), vec![1]);
        match read_op(&mut bob, &out[0].uploads.as_ref().expect("uploads")[0].1) {
            AssetOp::Snapshot { records: sent, .. } => assert_eq!(sent, records),
            other => panic!("expected a snapshot, got {other:?}"),
        }
    }
}

/// Fix round 1 (I1): the same copies, carried in a re-created group, suppress no re-announce.
#[cfg(feature = "test-hooks")]
#[test]
fn sig_preserving_copies_suppress_no_reannounce() {
    for which in 0..2 {
        let (instance, _relay, mut alice, _bob, records) = complete_alice(&[1, 2, 3]);
        let copies = sig_preserving_copies(&records)[which].clone();
        alice.core.assets_test_seed(11).expect("seed");
        let (mut relay2, mut carol) = recreate(&mut alice, &instance);
        snap(&mut carol, &mut relay2, 0, 1, copies);
        alice.sync(&relay2);
        due(&mut alice, T0);
        let out = due(&mut alice, T0 + 10_000);
        assert_eq!(actions(&out), vec![2]);
        match read_op(&mut carol, &out[0].uploads.as_ref().expect("uploads")[0].1) {
            AssetOp::Snapshot { records: sent, .. } => {
                assert_eq!(sent, records, "every original record re-announced")
            }
            other => panic!("expected a snapshot, got {other:?}"),
        }
    }
}

/// Security finding, fix round 1: before the first list read one sender's unsigned records with
/// no reference park at most 8 (`WAIT_REFERENCE`), as they do after a prune.
#[test]
fn unsigned_records_without_reference_park_at_most_eight_before_the_first_list_read() {
    let instance = Instance::generate();
    let mut relay = Relay::new(ASSETS);
    let mut alice = ready_core(0xa1, "alice");
    create_assets(&mut alice, &mut relay, &instance);
    let mut dave = ready_core(0xd1, "dave");
    welcome_join(&mut alice, &mut relay, &instance, &mut [&mut dave]);
    let mut mallory = RawPeer::new(0xe2, 0xe3);
    mallory.join_external_as(&mut relay, &assets_binding());
    dave.sync(&relay);
    assert!(
        state_col(&dave, "joined_epoch").is_some(),
        "before the list read"
    );
    for blob in 40..60u8 {
        let mut add = record(&mallory, blob, "Junk");
        add.sig = [blob; 64];
        send_op(&mut mallory, &mut relay, &AssetOp::Add(add));
    }
    dave.sync(&relay);
    assert_eq!(parked(&dave), 8, "the cap of 8 holds before the read");
    // And after a prune, for a member that read the list.
    let (_, mut relay, mut alice, _bob, _) = complete_alice(&[1]);
    alice
        .core
        .asset_mark_pruned(&COMMUNITY)
        .expect("asset_mark_pruned");
    let mut mallory = RawPeer::new(0xe2, 0xe3);
    mallory.join_external_as(&mut relay, &assets_binding());
    alice.sync(&relay);
    for blob in 40..60u8 {
        let mut add = record(&mallory, blob, "Junk");
        add.sig = [blob; 64];
        send_op(&mut mallory, &mut relay, &AssetOp::Add(add));
    }
    alice.sync(&relay);
    assert_eq!(parked(&alice), 8, "the cap of 8 holds after a prune");
}

/// A joiner (Dave) and a member joined after him (who relays), from `complete_alice(blobs)`;
/// Alice's own snapshot for the Add is not posted.
fn joiner_and_relayer(blobs: &[u8]) -> (Relay, Core, RawPeer, RawPeer, Vec<AssetRecord>) {
    let (instance, mut relay, mut alice, bob, records) = complete_alice(blobs);
    let mut dave = ready_core(0xd1, "dave");
    welcome_join(&mut alice, &mut relay, &instance, &mut [&mut dave]);
    let mut relayer = RawPeer::new(0xe2, 0xe3);
    relayer.join_external_as(&mut relay, &assets_binding());
    dave.sync(&relay);
    (relay, dave, bob, relayer, records)
}

#[test]
fn snapshot_of_only_parked_records_does_not_end_a_joiners_wait() {
    let (mut relay, mut dave, bob, mut relayer, _) = joiner_and_relayer(&[1]);
    snap(
        &mut relayer,
        &mut relay,
        0,
        1,
        vec![record(&bob, 9, "Bogus")],
    );
    dave.sync(&relay);
    assert_eq!(parked(&dave), 1, "waits for the list");
    assert!(
        state_col(&dave, "joined_epoch").is_some(),
        "a parked record ends no wait"
    );
    ingest_list_body(
        &mut dave,
        &relay,
        bob.user,
        bob.device,
        &bob.device_list_body(),
    );
    assert!(!ingest_refs(&mut dave, &[live(&bob, 1, OLD)]));
    assert!(state_col(&dave, "joined_epoch").is_some());
    assert!(due(&mut dave, T0).is_empty(), "the join is seen");
    assert_eq!(
        actions(&due(&mut dave, T0 + 30_000)),
        vec![0],
        "Dave still requests"
    );
}

#[test]
fn full_multi_part_snapshot_cancels_the_answer_and_completes_the_joiner() {
    // The answerer: both parts from one sender, covering its catalog.
    let (_, mut relay, mut alice, mut bob, records) = complete_alice(&[1, 2, 3]);
    send_op(
        &mut bob,
        &mut relay,
        &AssetOp::Request {
            for_device: [0x77; 16],
        },
    );
    alice.sync(&relay);
    due(&mut alice, T0);
    snap(&mut bob, &mut relay, 0, 2, records[..2].to_vec());
    alice.sync(&relay);
    assert!(
        state_col(&alice, "answer_since_seq").is_some(),
        "half a snapshot"
    );
    snap(&mut bob, &mut relay, 1, 2, records[2..].to_vec());
    alice.sync(&relay);
    assert_eq!(state_col(&alice, "answer_since_seq"), None, "covered");
    assert!(due(&mut alice, T0 + 10_000).is_empty());

    // The joiner: the same two parts complete its catalog and end its wait.
    let (mut relay, mut dave, bob, mut relayer, records) = joiner_and_relayer(&[1, 2, 3]);
    ingest_list_body(
        &mut dave,
        &relay,
        bob.user,
        bob.device,
        &bob.device_list_body(),
    );
    let refs: Vec<Ref> = [1, 2, 3].iter().map(|b| live(&bob, *b, OLD)).collect();
    assert!(!ingest_refs(&mut dave, &refs));
    assert!(due(&mut dave, T0).is_empty(), "the join is seen");
    snap(&mut relayer, &mut relay, 0, 2, records[..2].to_vec());
    dave.sync(&relay);
    assert!(state_col(&dave, "joined_epoch").is_some(), "incomplete");
    snap(&mut relayer, &mut relay, 1, 2, records[2..].to_vec());
    dave.sync(&relay);
    assert!(dave.core.assets_complete(&COMMUNITY));
    assert_eq!(state_col(&dave, "joined_epoch"), None, "complete");
    assert!(due(&mut dave, T0 + 30_000).is_empty(), "nothing to request");
}

#[test]
fn late_device_answers_unanswered_request_from_log() {
    let (_, mut relay, mut alice, mut bob, records) = complete_alice(&[1]);
    // While Alice is offline: a request answered by Bob's snapshot, then one nobody answered.
    send_op(
        &mut bob,
        &mut relay,
        &AssetOp::Request {
            for_device: [0x77; 16],
        },
    );
    snap(&mut bob, &mut relay, 0, 1, records.clone());
    alice.sync(&relay);
    assert!(due(&mut alice, T0).is_empty());
    assert!(
        due(&mut alice, T0 + 5_000).is_empty(),
        "already answered in the log"
    );
    send_op(
        &mut bob,
        &mut relay,
        &AssetOp::Request {
            for_device: [0x78; 16],
        },
    );
    alice.sync(&relay);
    let mut answers = due(&mut alice, T0 + 10_000);
    answers.extend(due(&mut alice, T0 + 15_000));
    assert_eq!(actions(&answers), vec![1], "answered once, within 5 s");
    match read_op(
        &mut bob,
        &answers[0].uploads.as_ref().expect("uploads")[0].1,
    ) {
        AssetOp::Snapshot { records: sent, .. } => assert_eq!(sent, records),
        other => panic!("expected a snapshot, got {other:?}"),
    }
    assert_eq!(state_col(&alice, "answer_since_seq"), None);
}

// ---------------------------------------------------------------------------------------------
// Merging snapshots.

#[test]
fn duplicate_snapshots_merge_harmlessly() {
    let (_, mut relay, mut alice, mut bob, _) = trusted();
    ingest_refs(&mut alice, &[live(&bob, 1, OLD), live(&bob, 2, OLD)]);
    let both = vec![record(&bob, 1, "Tada"), record(&bob, 2, "Tada")];
    let epoch = epoch_of(&bob);
    send_op(
        &mut bob,
        &mut relay,
        &snapshot_op(epoch, 0, 1, both.clone()),
    );
    send_op(
        &mut bob,
        &mut relay,
        &snapshot_op(epoch, 0, 1, both.clone()),
    );
    send_op(&mut bob, &mut relay, &snapshot_op(epoch, 0, 1, both));
    alice.sync(&relay);
    assert_eq!(ids(&alice), sorted(vec![aid(1), aid(2)]));
    assert_eq!((dropped(&alice), parked(&alice)), (0, 0));
    assert!(alice.core.assets_complete(&COMMUNITY));
}

#[test]
fn snapshot_records_rechecked_against_list_read_after() {
    let (_, mut relay, mut alice, mut bob, _) = trusted();
    alice
        .core
        .asset_mark_pruned(&COMMUNITY)
        .expect("asset_mark_pruned");
    let three: Vec<AssetRecord> = [1, 2, 3].iter().map(|b| record(&bob, *b, "Tada")).collect();
    snap(&mut bob, &mut relay, 0, 1, three);
    alice.sync(&relay);
    assert_eq!(parked(&alice), 3, "waiting for the list");
    assert!(ingest_refs(
        &mut alice,
        &[live(&bob, 1, OLD), live(&bob, 3, OLD)]
    ));
    assert_eq!(ids(&alice), sorted(vec![aid(1), aid(3)]));
    assert_eq!((dropped(&alice), parked(&alice)), (1, 0));
}

#[test]
fn snapshot_parts_merge_without_reassembly() {
    let (_, mut relay, mut alice, mut bob, _) = trusted();
    ingest_refs(
        &mut alice,
        &[live(&bob, 1, OLD), live(&bob, 2, OLD), live(&bob, 3, OLD)],
    );
    let [r1, r2, r3] = [1, 2, 3].map(|b| record(&bob, b, "Tada"));
    snap(&mut bob, &mut relay, 1, 2, vec![r3]);
    alice.sync(&relay);
    assert_eq!(ids(&alice), vec![aid(3)], "part 1 alone is merged");
    assert!(!alice.core.assets_complete(&COMMUNITY));
    snap(&mut bob, &mut relay, 0, 2, vec![r1, r2]);
    alice.sync(&relay);
    assert_eq!(ids(&alice), sorted(vec![aid(1), aid(2), aid(3)]));
    assert!(alice.core.assets_complete(&COMMUNITY));
}

// ---------------------------------------------------------------------------------------------
// Restore.

/// The instance closed ASSETS; Alice marks it gone and re-creates the group as ASSETS2, which
/// Carol (a fixture member) joins by external commit.
fn recreate(alice: &mut Core, instance: &Instance) -> (Relay, RawPeer) {
    alice
        .probe
        .lock()
        .expect("lock")
        .execute(
            "UPDATE app_groups SET state=4 WHERE group_id=?1",
            [ASSETS.as_slice()],
        )
        .expect("gone");
    let mut relay = Relay::new(ASSETS2);
    create_assets(alice, &mut relay, instance);
    let mut carol = RawPeer::new(0xc2, 0xc3);
    carol.join_external_as(&mut relay, &assets_binding());
    alice.sync(&relay);
    (relay, carol)
}

#[cfg(feature = "test-hooks")]
#[test]
fn recreated_group_reannounces_after_0_to_10s_with_original_signatures() {
    let (instance, _relay, mut alice, _bob, records) = complete_alice(&[1, 2, 3]);
    alice.core.assets_test_seed(11).expect("seed");
    let (mut relay2, mut carol) = recreate(&mut alice, &instance);
    // Carol already carried record 1 in the new group.
    snap(&mut carol, &mut relay2, 0, 1, vec![records[0].clone()]);
    alice.sync(&relay2);
    assert!(due(&mut alice, T0).is_empty(), "this seed draws above 0");
    let deadline = state_col(&alice, "reannounce_due_ms").expect("drawn");
    assert!((T0..=T0 + 10_000).contains(&deadline), "{deadline}");
    assert!(due(&mut alice, deadline - 1).is_empty());
    let out = due(&mut alice, deadline);
    assert_eq!(actions(&out), vec![2]);
    let uploads = out[0].uploads.as_ref().expect("uploads");
    assert!(uploads.iter().all(|(g, _)| *g == ASSETS2));
    match read_op(&mut carol, &uploads[0].1) {
        AssetOp::Snapshot { records: sent, .. } => {
            assert_eq!(
                sent,
                records[1..].to_vec(),
                "original signatures, not carried ones"
            );
        }
        other => panic!("expected a snapshot, got {other:?}"),
    }
    assert_eq!(state_col(&alice, "carried"), None);
    assert!(due(&mut alice, deadline + 20_000).is_empty(), "once");
}

#[test]
fn reannounced_record_without_live_reference_not_accepted() {
    let (_, mut relay, mut alice, mut bob, _) = trusted();
    ingest_refs(&mut alice, &[live(&bob, 1, OLD)]);
    // Blob 5's sound was removed before the restore; its cached record comes back.
    let reannounced = vec![record(&bob, 1, "Tada"), record(&bob, 5, "Gone")];
    snap(&mut bob, &mut relay, 0, 1, reannounced);
    alice.sync(&relay);
    assert!(ingest_refs(&mut alice, &[live(&bob, 1, OLD)]));
    assert_eq!(ids(&alice), vec![aid(1)]);
    assert_eq!((dropped(&alice), parked(&alice)), (1, 0));
}

#[test]
fn recreator_not_complete_by_creating() {
    let (instance, _relay, mut alice, bob, _) = complete_alice(&[1]);
    let _ = recreate(&mut alice, &instance);
    assert!(
        !alice.core.assets_complete(&COMMUNITY),
        "creating proves nothing"
    );
    assert!(!ingest_refs(
        &mut alice,
        &[live(&bob, 1, OLD), live(&bob, 2, OLD)]
    ));
    assert!(ingest_refs(&mut alice, &[live(&bob, 1, OLD)]));
}

// ---------------------------------------------------------------------------------------------
// The own add's outbox.

#[test]
fn unsent_add_retried_then_reference_deleted_after_24h() {
    let (_, _relay, mut alice, mut bob, _) = trusted();
    let prepared = alice
        .core
        .asset_prepare_sound(&COMMUNITY, &[0x5a; 4_000], "Tada", "bell", 900, NOW * 1_000)
        .expect("asset_prepare_sound");
    let (asset_id, blob_id) = decode_strict(&prepared, |d| {
        d.array(3)?;
        let ids = (d.bytes_exact::<16>()?, d.bytes_exact::<32>()?);
        d.bytes()?;
        Ok(ids)
    })
    .expect("prepare shape");
    let start = NOW * 1_000;
    assert!(
        due(&mut alice, start + 61_000).is_empty(),
        "no confirmed reference"
    );
    let own = Ref {
        blob_id,
        user: alice.user,
        device: alice.device,
        // Confirmed a moment ago (a reference this old without an entry would also make Alice
        // request a snapshot, which finds nothing to send: spec § Failure modes).
        created_ts: NOW + 100,
    };
    ingest_refs(&mut alice, &[own]);
    assert!(
        due(&mut alice, start + 30_000).is_empty(),
        "the add dialog may still send it"
    );
    let out = due(&mut alice, start + 61_000);
    assert_eq!(actions(&out), vec![3]);
    assert_eq!(out[0].data.as_deref(), Some(asset_id.as_slice()));
    let uploads = out[0].uploads.as_ref().expect("uploads");
    match read_op(&mut bob, &uploads[0].1) {
        AssetOp::Add(r) => assert_eq!((r.asset_id, r.blob_id), (asset_id, blob_id)),
        other => panic!("expected an add, got {other:?}"),
    }
    // Never confirmed: after 24 h the reference goes.
    let out = due(&mut alice, start + 86_400_000);
    let delete: Vec<&Due> = out.iter().filter(|d| d.action != 0).collect();
    assert_eq!(delete.len(), 1, "{out:?}");
    assert_eq!(delete[0].action, 4);
    assert!(delete[0].uploads.is_none());
    assert_eq!(delete[0].data.as_deref(), Some(blob_id.as_slice()));
    assert!(
        due(&mut alice, start + 86_400_001)
            .iter()
            .all(|d| d.action == 0),
        "the outbox entry is gone"
    );
}

/// Final review I2: an unsent add whose retry receivers would refuse (its reference predates this
/// device's `added_at`) is never sent: the outbox drops it and asks for the reference's delete
/// (action 4) at once, not after 24 h.
#[test]
fn unsent_add_refused_by_the_key_check_deletes_its_reference() {
    let (_, _relay, mut alice, _bob, _) = trusted();
    let prepared = alice
        .core
        .asset_prepare_sound(&COMMUNITY, &[0x5a; 4_000], "Tada", "bell", 900, NOW * 1_000)
        .expect("asset_prepare_sound");
    let blob_id = decode_strict(&prepared, |d| {
        d.array(3)?;
        d.bytes_exact::<16>()?;
        let blob = d.bytes_exact::<32>()?;
        d.bytes()?;
        Ok(blob)
    })
    .expect("prepare shape");
    let own = Ref {
        blob_id,
        user: alice.user,
        device: alice.device,
        created_ts: NOW - 1,
    };
    ingest_refs(&mut alice, &[own]);
    let out = due(&mut alice, NOW * 1_000 + 61_000);
    let outbox: Vec<&Due> = out.iter().filter(|d| d.action >= 3).collect();
    assert_eq!(outbox.len(), 1, "{out:?}");
    assert_eq!(outbox[0].action, 4);
    assert!(outbox[0].uploads.is_none());
    assert_eq!(outbox[0].data.as_deref(), Some(blob_id.as_slice()));
    assert!(
        due(&mut alice, NOW * 1_000 + 122_000)
            .iter()
            .all(|d| d.action < 3),
        "the outbox entry is gone"
    );
}

// ---------------------------------------------------------------------------------------------
// Task 2 review m1: a joiner reaches a complete catalog of records from departed devices.

/// Bob's departed device (in his signed list, holding no leaf) uploaded 12 sounds; another member
/// relays them all to Dave, a joiner, in one snapshot.
fn twelve_from_a_departed_device(list_first: bool) {
    let (instance, mut relay, mut alice, bob, v1) = trusted();
    let ghost = RawPeer::new_with_keys(0xb2, 0xb5, 0xb2, 0xf2);
    let v2 = sec_next(&v1, vec![entry(&bob, NOW), entry(&ghost, NOW)], 0xf2);
    let blobs: Vec<u8> = (20..32).collect();
    let records: Vec<AssetRecord> = blobs
        .iter()
        .map(|b| signed_by(&ghost, ghost.device, *b, "Ghost"))
        .collect();
    let refs = || -> Vec<Ref> { blobs.iter().map(|b| live(&ghost, *b, OLD)).collect() };

    let mut dave = ready_core(0xd1, "dave");
    welcome_join(&mut alice, &mut relay, &instance, &mut [&mut dave]);
    // The relaying member joins after Dave, so Dave reads its messages.
    let mut relayer = RawPeer::new(0xe2, 0xe3);
    relayer.join_external_as(&mut relay, &assets_binding());
    dave.sync(&relay);
    ingest_list_body(
        &mut dave,
        &relay,
        bob.user,
        bob.device,
        &bob.device_list_body(),
    );
    if list_first {
        // Dave holds only Bob's v1, which does not name the departed device: every record waits
        // for Bob's history, behind a confirmed reference.
        assert!(!ingest_refs(&mut dave, &refs()));
    } else {
        call_ingest(&mut dave, &relay, &bob.user, bob.device, &[&v1, &v2]);
    }
    snap(&mut relayer, &mut relay, 0, 1, records.clone());
    dave.sync(&relay);
    assert_eq!(parked(&dave), 12, "none cut by the unverified cap");
    if list_first {
        let report = dave
            .core
            .asset_history_ingest(&COMMUNITY, &bob.user, &sec_history(&[&v1, &v2]))
            .expect("asset_history_ingest");
        assert!(!report.is_empty());
    } else {
        assert!(ingest_refs(&mut dave, &refs()));
    }
    assert_eq!(
        ids(&dave),
        sorted(records.iter().map(|r| r.asset_id).collect())
    );
    assert!(dave.core.assets_complete(&COMMUNITY));
    assert_eq!((dropped(&dave), parked(&dave)), (0, 0));
    assert!(due(&mut dave, T0 + 31_000).is_empty(), "no request needed");
}

#[test]
fn joiner_settles_twelve_records_of_departed_devices_from_one_snapshot() {
    twelve_from_a_departed_device(false);
}

#[test]
fn joiner_that_read_the_list_first_settles_all_twelve_too() {
    twelve_from_a_departed_device(true);
}

// ---------------------------------------------------------------------------------------------
// Wire 9: the server icon rides in snapshots; a profile picture never does.

/// Bob's kind-1 icon record for blob `[blob; 32]`, signed in the community scope.
fn icon_record(bob: &RawPeer, blob: u8) -> AssetRecord {
    let blob_id = [blob; 32];
    let mut record = AssetRecord {
        asset_id: derive_asset_id(&COMMUNITY, &blob_id),
        kind: dilla_core::assets::ASSET_KIND_ICON,
        blob_id,
        key: [0x6c; 32],
        nonce: [0x6f; 12],
        size: 1_000,
        meta: AssetMeta::Icon(still_picture()),
        uploader_device: bob.device,
        created_ms: NOW * 1_000,
        sig: [0; 64],
    };
    record.sig = bob
        .signer
        .sign(&signing_bytes(&COMMUNITY, &record))
        .expect("sign")
        .try_into()
        .expect("64 bytes");
    record
}

fn still_picture() -> dilla_core::assets::PictureMeta {
    dilla_core::assets::PictureMeta {
        mime: dilla_core::assets::PictureMime::Png,
        animated: false,
        width: 256,
        height: 256,
        main: dilla_core::assets::Part {
            offset: 0,
            len: 1_000,
        },
        still: None,
    }
}

#[test]
fn a_snapshot_carries_the_icon_and_never_an_avatar() {
    use dilla_core::assets::{ASSET_KIND_AVATAR, AssetScope, AvatarMeta};
    let (_, mut relay, mut alice, mut bob, sounds) = complete_alice(&[1]);
    // The icon: its kind-1 list, then Bob's add.
    let icon = icon_record(&bob, 9);
    let report = alice
        .core
        .asset_refs_ingest(
            &COMMUNITY,
            ASSET_KIND_ICON,
            &refs_body(&[live(&bob, 9, OLD)]),
            T0,
        )
        .expect("asset_refs_ingest kind 1");
    assert!(!report.is_empty());
    send_op(&mut bob, &mut relay, &AssetOp::Add(icon.clone()));
    alice.sync(&relay);
    let shown = alice
        .core
        .icon_of(&COMMUNITY)
        .expect("icon_of")
        .expect("an icon");
    let (blob, meta) = decode_strict(&shown, |d| {
        d.array(5)?;
        let blob = d.bytes_exact::<32>()?;
        d.bytes_exact::<32>()?;
        d.bytes_exact::<12>()?;
        assert_eq!(d.uint()?, 1_000);
        Ok((blob, d.bytes()?.to_vec()))
    })
    .expect("[blob_id, key, nonce, size, meta]");
    assert_eq!(blob, [9; 32]);
    assert_eq!(meta, still_picture().encode());
    assert!(
        alice.core.assets_complete(&COMMUNITY),
        "the icon is held too"
    );
    // The sound list read again leaves the icon alone.
    assert!(ingest_kind(
        &mut alice,
        ASSET_KIND_SOUND,
        &[live(&bob, 1, OLD)]
    ));
    assert!(alice.core.icon_of(&COMMUNITY).expect("icon_of").is_some());
    // The catalog of sounds does not list it.
    let catalog = alice.core.assets_catalog(&COMMUNITY).expect("catalog");
    let n = decode_strict(&catalog, |d| {
        let n = d.array_len()?;
        for _ in 0..n {
            d.skip()?;
        }
        Ok(n)
    })
    .expect("catalog");
    assert_eq!(n, 1);

    // Bob's profile picture, held by Alice.
    let blob_id = [0x2a; 32];
    let mut avatar = AssetRecord {
        asset_id: dilla_core::assets::derive_asset_id_in(&AssetScope::User, &blob_id),
        kind: ASSET_KIND_AVATAR,
        blob_id,
        key: [0x6d; 32],
        nonce: [0x70; 12],
        size: 1_000,
        meta: AssetMeta::Avatar(AvatarMeta {
            user_id: bob.user,
            picture: still_picture(),
        }),
        uploader_device: bob.device,
        created_ms: 0,
        sig: [0; 64],
    };
    avatar.sig = bob
        .signer
        .sign(&dilla_core::assets::signing_bytes_in(
            &AssetScope::User,
            &avatar,
        ))
        .expect("sign")
        .try_into()
        .expect("64 bytes");
    let mut list = Encoder::new();
    list.array(1).array(3).bytes(&blob_id).uint(YOUNG).uint(OLD);
    alice
        .core
        .avatar_refs_ingest(&bob.user, &list.into_vec())
        .expect("avatar_refs_ingest");
    send_op(&mut bob, &mut relay, &AssetOp::Add(avatar));
    alice.sync(&relay);
    assert!(
        alice
            .core
            .avatar_of(&bob.user)
            .expect("avatar_of")
            .is_some(),
        "Alice holds Bob's picture"
    );

    // A request: Alice's answer carries the sound and the icon, and no profile picture.
    send_op(
        &mut bob,
        &mut relay,
        &AssetOp::Request {
            for_device: [0x77; 16],
        },
    );
    alice.sync(&relay);
    // The answer waits 0 to 5 s.
    let mut out = due(&mut alice, T0);
    if out.is_empty() {
        out = due(&mut alice, T0 + 5_000);
    }
    assert_eq!(actions(&out), vec![1]);
    let uploads = out[0].uploads.as_ref().expect("uploads");
    match read_op(&mut bob, &uploads[0].1) {
        AssetOp::Snapshot { records, .. } => {
            assert_eq!(
                records.iter().map(|r| r.kind).collect::<Vec<_>>(),
                vec![0, 1]
            );
            assert_eq!(records, vec![sounds[0].clone(), icon]);
        }
        other => panic!("expected a snapshot, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------
// Wire 10: custom emoji (kind 3) ride in snapshots beside the sounds and the icon.

/// Bob's kind-3 emoji record number `i`, its blob `i` big-endian then `0x3e`s, signed in the
/// community scope.
fn emoji_record(bob: &RawPeer, i: u16) -> AssetRecord {
    let mut blob_id = [0x3e; 32];
    blob_id[..2].copy_from_slice(&i.to_be_bytes());
    let mut record = AssetRecord {
        asset_id: derive_asset_id(&COMMUNITY, &blob_id),
        kind: ASSET_KIND_EMOJI,
        blob_id,
        key: [0x6c; 32],
        nonce: [0x6f; 12],
        size: 1_000,
        meta: AssetMeta::Emoji(dilla_core::assets::EmojiMeta {
            name: format!("e{i}"),
            picture: dilla_core::assets::PictureMeta {
                width: 128,
                height: 128,
                ..still_picture()
            },
        }),
        uploader_device: bob.device,
        created_ms: NOW * 1_000,
        sig: [0; 64],
    };
    record.sig = bob
        .signer
        .sign(&signing_bytes(&COMMUNITY, &record))
        .expect("sign")
        .try_into()
        .expect("64 bytes");
    record
}

#[test]
fn a_snapshot_carries_the_emoji() {
    let (_, mut relay, mut alice, mut bob, sounds) = complete_alice(&[1]);
    let count = dilla_core::assets::MAX_EMOJI_PER_COMMUNITY as u16;
    let emoji: Vec<AssetRecord> = (0..count).map(|i| emoji_record(&bob, i)).collect();
    let refs: Vec<Ref> = emoji
        .iter()
        .map(|r| Ref {
            blob_id: r.blob_id,
            user: bob.user,
            device: bob.device,
            created_ts: OLD + 1,
        })
        .collect();
    assert!(
        !ingest_kind(&mut alice, ASSET_KIND_EMOJI, &refs),
        "250 confirmed references, no entry yet"
    );
    for r in &emoji {
        send_op(&mut bob, &mut relay, &AssetOp::Add(r.clone()));
    }
    alice.sync(&relay);
    assert!(
        alice.core.assets_complete(&COMMUNITY),
        "every emoji is held"
    );

    // A request: Alice's answer carries the sound and all 250 emoji, over several parts.
    send_op(
        &mut bob,
        &mut relay,
        &AssetOp::Request {
            for_device: [0x77; 16],
        },
    );
    alice.sync(&relay);
    let mut out = due(&mut alice, T0);
    if out.is_empty() {
        out = due(&mut alice, T0 + 5_000);
    }
    assert_eq!(actions(&out), vec![1]);
    let uploads = out[0].uploads.as_ref().expect("uploads");
    // 251 records at 48 a part.
    assert_eq!(uploads.len(), 6, "a 250-emoji catalog spans parts");
    let mut carried = Vec::new();
    for (n, (_, body)) in uploads.iter().enumerate() {
        match read_op(&mut bob, body) {
            AssetOp::Snapshot {
                part,
                parts,
                records,
                ..
            } => {
                assert_eq!((part, parts), (n as u32, 6));
                carried.extend(records);
            }
            other => panic!("expected a snapshot, got {other:?}"),
        }
    }
    let mut expected = vec![sounds[0].clone()];
    expected.extend(emoji);
    assert_eq!(
        carried, expected,
        "the sound, then every emoji, in list order"
    );
}
