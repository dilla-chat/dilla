// Native only, like tests/client_assets.rs: every test opens an in-memory SQLite connection.
#![cfg(not(target_arch = "wasm32"))]

//! Wire 9: profile pictures (asset kind 2) through the core (spec § Records and key delivery,
//! protocol/04 § Which picture counts). Alice, Bob and Carol are `ClientCore`s; Mallory and Pat are
//! fixture members (`RawPeer`) whose records are built and signed here, so every receiver rule can
//! be fed an input no honest client sends.

mod client_support;

use base64::Engine as _;
use client_support::*;
use dilla_core::assets::{
    AAD_ASSET_MLS, AAD_AVATAR, ASSET_KIND_AVATAR, AssetMeta, AssetOp, AssetRecord, AssetScope,
    AvatarMeta, Part, PictureMeta, PictureMime, derive_asset_id_in, encode_op, open_picture,
    signing_bytes_in,
};
use dilla_core::cbor::{Encoder, decode_strict};
use dilla_core::client::{AvatarSend, synced_setting};
use dilla_core::envelope::{EnvelopeType, avatar_body};
use dilla_core::identity::{DeviceEntry, Tier};
use dilla_core::ids::{CommunityId, DeviceId, InstanceId};
use dilla_core::mls::{DillaBinding, GroupKind};
use openmls_traits::signatures::Signer as _;
use tls_codec::Serialize as _;

const ASSETS: [u8; 16] = [0x4a; 16];
const ASSETS2: [u8; 16] = [0x4b; 16];
const COMMUNITY2: [u8; 16] = [0x23; 16];
/// The instance's times of the references in these tests.
const CREATED: u64 = NOW + 100;
const CONFIRMED: u64 = NOW + 200;

fn assets_binding(community: [u8; 16]) -> DillaBinding {
    DillaBinding {
        v: 1,
        instance_id: InstanceId::from_bytes(INSTANCE),
        community_id: Some(CommunityId::from_bytes(community)),
        target_id: community,
        kind: GroupKind::Assets,
        policy_version: POLICY,
        e2ee_version: 1,
        media_version: 0,
    }
}

/// `core` creates and registers `community`'s assets group on `relay`.
fn create_assets(core: &mut Core, relay: &mut Relay, instance: &Instance, community: [u8; 16]) {
    let body = core
        .core
        .group_create_assets(&relay.group_id, &community, POLICY, &instance.public())
        .expect("group_create_assets");
    let created = relay.register(&body).expect("register");
    let next_seq = decode_strict(&created, |d| {
        d.array(2)?;
        d.bytes_exact::<16>()?;
        d.uint()
    })
    .expect("201 body");
    core.core
        .group_registered(&relay.group_id, next_seq)
        .expect("group_registered");
}

/// `core` joins `community`'s assets group on `relay` by external commit.
fn join_assets(core: &mut Core, relay: &mut Relay, community: [u8; 16]) {
    let body = core
        .core
        .group_join_assets_external(
            &relay.group_id,
            &community,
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
}

/// Alice and Bob in COMMUNITY's assets group, each holding the other's signed list.
fn alice_and_bob_assets() -> (Instance, Relay, Core, Core) {
    let instance = Instance::generate();
    let mut relay = Relay::new(ASSETS);
    let mut alice = ready_core(0xa1, "alice");
    let mut bob = ready_core(0xb2, "bob");
    create_assets(&mut alice, &mut relay, &instance, COMMUNITY);
    join_assets(&mut bob, &mut relay, COMMUNITY);
    alice.sync(&relay);
    ingest_core_list(&mut alice, &relay, &bob);
    ingest_core_list(&mut bob, &relay, &alice);
    (instance, relay, alice, bob)
}

fn picture(len: u32) -> PictureMeta {
    PictureMeta {
        mime: PictureMime::Png,
        animated: false,
        width: 256,
        height: 256,
        main: Part { offset: 0, len },
        still: None,
    }
}

/// `core` prepares a picture of `fill` bytes and has it confirmed at `confirmed_ts`: answers the
/// blob id and the stored bytes.
fn set_picture(core: &mut Core, fill: u8, confirmed_ts: u64) -> ([u8; 32], Vec<u8>) {
    let plain = vec![fill; 1_000];
    let out = core
        .core
        .avatar_prepare(&plain, &picture(1_000))
        .expect("avatar_prepare");
    let (asset_id, blob_id, stored) = decode_strict(&out, |d| {
        d.array(3)?;
        Ok((
            d.bytes_exact::<16>()?,
            d.bytes_exact::<32>()?,
            d.bytes()?.to_vec(),
        ))
    })
    .expect("[asset_id, blob_id, stored]");
    assert_eq!(asset_id, derive_asset_id_in(&AssetScope::User, &blob_id));
    core.core
        .avatar_confirmed(&blob_id, confirmed_ts)
        .expect("avatar_confirmed");
    (blob_id, stored)
}

/// The own record `core` exports for `avatar.record`.
fn own_record(core: &Core) -> AssetRecord {
    let value = core
        .core
        .avatar_own_export()
        .expect("avatar_own_export")
        .expect("an own record");
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(value)
        .expect("base64url");
    AssetRecord::decode(&bytes).expect("a record")
}

/// Posts an upload `[group_id, upload_body]` a core produced; answers its seq.
fn post(relay: &mut Relay, from: &Core, upload: &[u8]) -> u64 {
    let (group, body) = decode_strict(upload, |d| {
        d.array(2)?;
        Ok((d.bytes_exact::<16>()?, d.bytes()?.to_vec()))
    })
    .expect("[group_id, upload_body]");
    assert_eq!(group, relay.group_id);
    seq_of_answer(&relay.post_message(from.device, &body).expect("upload"))
}

fn send(core: &mut Core, relay: &mut Relay, community: [u8; 16], what: AvatarSend) -> u64 {
    let upload = core
        .core
        .avatar_send(&community, what)
        .expect("avatar_send")
        .expect("something to send");
    post(relay, core, &upload)
}

/// One row of an owner's list: `[blob_id, confirmed_ts, created_ts]`.
fn list(rows: &[([u8; 32], u64, u64)]) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(rows.len());
    for (blob, confirmed, created) in rows {
        e.array(3).bytes(blob).uint(*confirmed).uint(*created);
    }
    e.into_vec()
}

/// `avatar_refs_ingest`'s `[changed, needs_history]`.
fn ingest(core: &mut Core, user: &[u8; 16], rows: &[([u8; 32], u64, u64)]) -> (bool, bool) {
    let out = core
        .core
        .avatar_refs_ingest(user, &list(rows))
        .expect("avatar_refs_ingest");
    decode_strict(&out, |d| {
        d.array(2)?;
        Ok((d.uint()? == 1, d.uint()? == 1))
    })
    .expect("[changed, needs_history]")
}

/// `avatar_of`'s `[blob_id, key, nonce, size, meta_cbor]`.
#[derive(Debug, PartialEq, Eq)]
struct Shown {
    blob_id: [u8; 32],
    key: [u8; 32],
    nonce: [u8; 12],
    size: u64,
    meta: Vec<u8>,
}

fn shown(core: &Core, user: &[u8; 16]) -> Option<Shown> {
    let out = core.core.avatar_of(user).expect("avatar_of")?;
    Some(
        decode_strict(&out, |d| {
            d.array(5)?;
            Ok(Shown {
                blob_id: d.bytes_exact()?,
                key: d.bytes_exact()?,
                nonce: d.bytes_exact()?,
                size: d.uint()?,
                meta: d.bytes()?.to_vec(),
            })
        })
        .expect("avatar_of shape"),
    )
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Changes {
    changed: Vec<[u8; 16]>,
    needs_list: Vec<[u8; 16]>,
    needs_history: Vec<[u8; 16]>,
    requests: Vec<([u8; 16], u64, Vec<[u8; 16]>)>,
    answered: Vec<[u8; 16]>,
}

fn take(core: &mut Core) -> Changes {
    let out = core
        .core
        .avatar_take_changes()
        .expect("avatar_take_changes");
    decode_strict(&out, |d| {
        let users = |d: &mut dilla_core::cbor::Decoder<'_>| -> Result<
            Vec<[u8; 16]>,
            dilla_core::cbor::CborError,
        > {
            let n = d.array_len()?;
            (0..n).map(|_| d.bytes_exact::<16>()).collect()
        };
        d.array(5)?;
        let changed = users(d)?;
        let needs_list = users(d)?;
        let needs_history = users(d)?;
        let n = d.array_len()?;
        let mut requests = Vec::with_capacity(n);
        for _ in 0..n {
            d.array(3)?;
            let community = d.bytes_exact::<16>()?;
            let seq = d.uint()?;
            requests.push((community, seq, users(d)?));
        }
        Ok(Changes {
            changed,
            needs_list,
            needs_history,
            requests,
            answered: users(d)?,
        })
    })
    .expect("changes shape")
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

/// A kind-2 record of `owner` naming `uploader` as its device, signed by `signer` in the user
/// scope.
fn raw_record(signer: &RawPeer, owner: [u8; 16], uploader: [u8; 16], blob: u8) -> AssetRecord {
    let blob_id = [blob; 32];
    let mut record = AssetRecord {
        asset_id: derive_asset_id_in(&AssetScope::User, &blob_id),
        kind: ASSET_KIND_AVATAR,
        blob_id,
        key: [0x6b; 32],
        nonce: [0x6e; 12],
        size: 1_000,
        meta: AssetMeta::Avatar(AvatarMeta {
            user_id: owner,
            picture: picture(1_000),
        }),
        uploader_device: uploader,
        created_ms: 0,
        sig: [0; 64],
    };
    record.sig = signer
        .signer
        .sign(&signing_bytes_in(&AssetScope::User, &record))
        .expect("sign")
        .try_into()
        .expect("64 bytes");
    record
}

/// `peer` encrypts `op` into the assets group with the fixed `authenticated_data`, class 5.
fn raw_op(peer: &mut RawPeer, relay: &mut Relay, op: &AssetOp) -> u64 {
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
// Receiving in an assets group.

#[test]
fn an_add_in_the_assets_group_is_shown_once_the_list_holds_it() {
    let (_, mut relay, mut alice, mut bob) = alice_and_bob_assets();
    let (blob, stored) = set_picture(&mut alice, 0x31, CONFIRMED);
    send(&mut alice, &mut relay, COMMUNITY, AvatarSend::Current);
    bob.sync(&relay);
    assert_eq!(shown(&bob, &alice.user), None, "no list read yet");
    assert_eq!(
        take(&mut bob),
        Changes {
            needs_list: vec![alice.user],
            ..Changes::default()
        }
    );
    assert_eq!(
        ingest(&mut bob, &alice.user, &[(blob, CONFIRMED, CREATED)]),
        (true, false)
    );
    let record = own_record(&alice);
    let got = shown(&bob, &alice.user).expect("the picture counts");
    assert_eq!(
        got,
        Shown {
            blob_id: blob,
            key: record.key,
            nonce: record.nonce,
            size: 1_000,
            meta: picture(1_000).encode(),
        }
    );
    assert_eq!(
        open_picture(AAD_AVATAR, &got.key, &got.nonce, &blob, got.size, &stored),
        Ok(vec![0x31; 1_000]),
        "Bob opens the stored blob with what avatar_of answers"
    );
    assert_eq!(take(&mut bob), Changes::default(), "taken once");
    // The same list again changes nothing; a record already held is not judged twice.
    assert_eq!(
        ingest(&mut bob, &alice.user, &[(blob, CONFIRMED, CREATED)]),
        (false, false)
    );
    assert_eq!(dropped(&bob), 0);
}

/// A record's `size` is its owner's word: one past the cap every picture is prepared under
/// (`MAX_PICTURE_STORED`, the sealed size) is dropped on arrival, so no client is ever asked to
/// fetch it; one exactly at the cap is taken as any other.
#[test]
fn a_record_naming_an_oversized_picture_is_dropped() {
    let (_, mut relay, _alice, mut bob) = alice_and_bob_assets();
    let mut mallory = RawPeer::new(0xd1, 0xd2);
    mallory.join_external_as(&mut relay, &assets_binding(COMMUNITY));
    bob.sync(&relay);
    let at_cap = (dilla_core::assets::MAX_PICTURE_STORED - 16) as u64;
    let signed = |mut r: AssetRecord| {
        r.sig = mallory
            .signer
            .sign(&signing_bytes_in(&AssetScope::User, &r))
            .expect("sign")
            .try_into()
            .expect("64 bytes");
        r
    };
    let mut over = raw_record(&mallory, mallory.user, mallory.device, 0x41);
    over.size = at_cap + 1;
    let over = signed(over);
    let mut fits = raw_record(&mallory, mallory.user, mallory.device, 0x42);
    fits.size = at_cap;
    let fits = signed(fits);
    raw_op(&mut mallory, &mut relay, &AssetOp::Add(over));
    bob.sync(&relay);
    assert_eq!(dropped(&bob), 1);
    assert_eq!(take(&mut bob), Changes::default(), "nothing to look up");
    raw_op(&mut mallory, &mut relay, &AssetOp::Add(fits));
    bob.sync(&relay);
    assert_eq!(dropped(&bob), 1, "the record at the cap is not dropped");
    assert_eq!(
        take(&mut bob),
        Changes {
            needs_list: vec![mallory.user],
            ..Changes::default()
        }
    );
}

#[test]
fn relayed_and_forged_records_change_nothing() {
    let (instance, mut relay, mut alice, mut bob) = alice_and_bob_assets();
    let (blob, _) = set_picture(&mut alice, 0x32, CONFIRMED);
    let genuine = own_record(&alice);
    let alice_list = [(blob, CONFIRMED, CREATED)];
    ingest(&mut bob, &alice.user, &alice_list);
    assert_eq!(shown(&bob, &alice.user), None, "no record yet");

    // (a) Mallory relays Alice's genuine record by op 5 into COMMUNITY2, which Alice is not in.
    let mut relay2 = Relay::new(ASSETS2);
    create_assets(&mut bob, &mut relay2, &instance, COMMUNITY2);
    let mut mallory2 = RawPeer::new(0xd1, 0xd3);
    mallory2.join_external_as(&mut relay2, &assets_binding(COMMUNITY2));
    bob.sync(&relay2);
    raw_op(
        &mut mallory2,
        &mut relay2,
        &AssetOp::Records {
            records: vec![genuine.clone()],
        },
    );
    bob.sync(&relay2);
    assert_eq!(shown(&bob, &alice.user), None, "Alice is no member there");
    assert_eq!(dropped(&bob), 1);
    assert_eq!(take(&mut bob), Changes::default(), "not even an answer");

    // (b) Mallory, a member of COMMUNITY, signs a record naming Alice with his own device.
    let mut mallory = RawPeer::new(0xd1, 0xd2);
    mallory.join_external_as(&mut relay, &assets_binding(COMMUNITY));
    alice.sync(&relay);
    bob.sync(&relay);
    let forged = raw_record(&mallory, alice.user, mallory.device, 0x00);
    let mut forged_on_blob = forged.clone();
    forged_on_blob.blob_id = blob;
    forged_on_blob.asset_id = derive_asset_id_in(&AssetScope::User, &blob);
    forged_on_blob.sig = mallory
        .signer
        .sign(&signing_bytes_in(&AssetScope::User, &forged_on_blob))
        .expect("sign")
        .try_into()
        .expect("64 bytes");
    // As his own add: the sender is not the owner.
    raw_op(
        &mut mallory,
        &mut relay,
        &AssetOp::Add(forged_on_blob.clone()),
    );
    bob.sync(&relay);
    assert_eq!(dropped(&bob), 2);
    assert_eq!(shown(&bob, &alice.user), None);
    // As a relay: it names Alice's current blob, so it waits for Alice's history, which never
    // names Mallory's device: dropped then.
    raw_op(
        &mut mallory,
        &mut relay,
        &AssetOp::Records {
            records: vec![forged_on_blob],
        },
    );
    bob.sync(&relay);
    assert_eq!(shown(&bob, &alice.user), None);
    let changes = take(&mut bob);
    assert_eq!(changes.needs_history, vec![alice.user]);
    assert_eq!(changes.answered, vec![alice.user]);
    let history = sec_history(&[&list_of(&alice.core.device_list_body().expect("list"))]);
    let out = bob
        .core
        .avatar_history_ingest(&alice.user, &history)
        .expect("avatar_history_ingest");
    assert_eq!(out, {
        let mut e = Encoder::new();
        e.array(2).uint(0).uint(0);
        e.into_vec()
    });
    assert_eq!(dropped(&bob), 3);
    assert_eq!(shown(&bob, &alice.user), None);

    // Alice's own add counts; the picture shows.
    send(&mut alice, &mut relay, COMMUNITY, AvatarSend::Current);
    bob.sync(&relay);
    assert_eq!(
        shown(&bob, &alice.user).map(|s| s.blob_id),
        Some(blob),
        "the held list already makes it count"
    );
    assert_eq!(take(&mut bob).changed, vec![alice.user]);

    // (c) Mallory forges Alice's remove: Bob only re-reads her list, which still holds it.
    raw_op(
        &mut mallory,
        &mut relay,
        &AssetOp::Remove {
            asset_id: genuine.asset_id,
            kind: ASSET_KIND_AVATAR,
            user: Some(alice.user),
        },
    );
    bob.sync(&relay);
    assert_eq!(
        take(&mut bob),
        Changes {
            needs_list: vec![alice.user],
            ..Changes::default()
        }
    );
    assert_eq!(ingest(&mut bob, &alice.user, &alice_list), (false, false));
    assert_eq!(shown(&bob, &alice.user).map(|s| s.blob_id), Some(blob));
    // A remove naming a user who holds no leaf here is dropped without a re-read.
    raw_op(
        &mut mallory,
        &mut relay,
        &AssetOp::Remove {
            asset_id: [1; 16],
            kind: ASSET_KIND_AVATAR,
            user: Some([0x77; 16]),
        },
    );
    bob.sync(&relay);
    assert_eq!(take(&mut bob), Changes::default());
    assert_eq!(dropped(&bob), 4);
}

/// An op 5 answer counts as answered only when its record is kept: one whose signature does not
/// verify, or whose owner holds no leaf in the group, leaves `answered` empty, so the wait for a
/// real answer goes on; the genuine record relayed by any member is answered and shown.
#[test]
fn only_a_kept_relayed_record_is_answered() {
    let (_, mut relay, mut alice, mut bob) = alice_and_bob_assets();
    let (blob, _) = set_picture(&mut alice, 0x34, CONFIRMED);
    let genuine = own_record(&alice);
    ingest(&mut bob, &alice.user, &[(blob, CONFIRMED, CREATED)]);
    let mut mallory = RawPeer::new(0xd1, 0xd2);
    mallory.join_external_as(&mut relay, &assets_binding(COMMUNITY));
    bob.sync(&relay);
    let before = dropped(&bob);

    // Alice's record with one signature byte flipped: her listed device, a signature that fails.
    let mut tampered = genuine.clone();
    tampered.sig[0] ^= 0x01;
    raw_op(
        &mut mallory,
        &mut relay,
        &AssetOp::Records {
            records: vec![tampered],
        },
    );
    bob.sync(&relay);
    assert_eq!(dropped(&bob), before + 1, "the bad signature is dropped");
    assert_eq!(shown(&bob, &alice.user), None);
    assert_eq!(
        take(&mut bob),
        Changes::default(),
        "a dropped answer is no answer"
    );

    // A validly signed record of a user who holds no leaf in this group.
    let outsider = RawPeer::new(0xf1, 0xf2);
    let foreign = raw_record(&outsider, outsider.user, outsider.device, 0x45);
    raw_op(
        &mut mallory,
        &mut relay,
        &AssetOp::Records {
            records: vec![foreign],
        },
    );
    bob.sync(&relay);
    assert_eq!(
        dropped(&bob),
        before + 2,
        "the non-member's record is dropped"
    );
    assert_eq!(
        take(&mut bob),
        Changes::default(),
        "nor is a non-member answered"
    );

    // The genuine record, relayed by Mallory, is kept: answered and shown.
    raw_op(
        &mut mallory,
        &mut relay,
        &AssetOp::Records {
            records: vec![genuine],
        },
    );
    bob.sync(&relay);
    assert_eq!(dropped(&bob), before + 2);
    assert_eq!(shown(&bob, &alice.user).map(|s| s.blob_id), Some(blob));
    assert_eq!(
        take(&mut bob),
        Changes {
            changed: vec![alice.user],
            answered: vec![alice.user],
            ..Changes::default()
        }
    );
}

/// (d) of the review focus: a type 9 in a community's text group is refused as a class lie is,
/// shown nowhere and judged never; the same envelope in a DM is read.
#[test]
fn a_type_9_outside_a_dm_is_refused() {
    let instance = Instance::generate();
    let mut pat = RawPeer::new(0xe1, 0xe2);
    let record = raw_record(&pat, pat.user, pat.device, 0x44);
    let body = avatar_body(&encode_op(&AssetOp::Add(record)));
    let envelope = fold_envelope([0x5a; 16], EnvelopeType::AvatarRecord, None, &body);

    let mut text = Relay::new(GROUP);
    let mut alice = ready_core(0xa1, "alice");
    alice.create_and_register(&mut text, &instance);
    pat.join_external_as(&mut text, &text_binding(CHANNEL));
    alice.sync(&text);
    ingest_list_body(
        &mut alice,
        &text,
        pat.user,
        pat.device,
        &pat.device_list_body(),
    );
    let seq = pat.send_envelope(&mut text, &envelope);
    alice.sync(&text);
    assert!(alice.timeline(&GROUP).is_empty(), "nothing is shown");
    let stored: Option<i64> = alice
        .probe
        .lock()
        .expect("lock")
        .query_row(
            "SELECT type FROM app_messages WHERE group_id=?1 AND seq=?2",
            rusqlite::params![GROUP.as_slice(), seq as i64],
            |r| r.get(0),
        )
        .expect("the row is stored");
    assert_eq!(stored, Some(255), "refused as a class lie");
    assert_eq!(take(&mut alice), Changes::default());

    // The same kind of envelope in a DM is read: Alice re-reads its owner's list.
    let mut dm = Relay::new(DM_GROUP);
    alice.create_and_register_in(&mut dm, &instance, None, &DM_CHANNEL);
    let mut quinn = RawPeer::new(0xe5, 0xe6);
    quinn.join_external_as(&mut dm, &dm_binding(DM_CHANNEL));
    alice.sync(&dm);
    ingest_list_body(
        &mut alice,
        &dm,
        quinn.user,
        quinn.device,
        &quinn.device_list_body(),
    );
    let record = raw_record(&quinn, quinn.user, quinn.device, 0x45);
    let body = avatar_body(&encode_op(&AssetOp::Add(record)));
    quinn.send_envelope(
        &mut dm,
        &fold_envelope([0x5c; 16], EnvelopeType::AvatarRecord, None, &body),
    );
    alice.sync(&dm);
    assert!(alice.timeline(&DM_GROUP).is_empty(), "nothing is shown");
    assert_eq!(
        take(&mut alice),
        Changes {
            needs_list: vec![quinn.user],
            ..Changes::default()
        }
    );
    // A type 9 in a DM carrying someone else's record is dropped.
    let foreign = raw_record(&quinn, pat.user, quinn.device, 0x46);
    let before = dropped(&alice);
    quinn.send_envelope(
        &mut dm,
        &fold_envelope(
            [0x5d; 16],
            EnvelopeType::AvatarRecord,
            None,
            &avatar_body(&encode_op(&AssetOp::Add(foreign))),
        ),
    );
    alice.sync(&dm);
    assert_eq!(dropped(&alice), before + 1);
    assert_eq!(take(&mut alice), Changes::default());
}

// ---------------------------------------------------------------------------------------------
// Which picture counts.

#[test]
fn the_newest_confirmed_wins_and_the_old_blob_stops_counting() {
    let (_, mut relay, mut alice, mut bob) = alice_and_bob_assets();
    let (first, _) = set_picture(&mut alice, 0x41, CONFIRMED);
    ingest(&mut bob, &alice.user, &[(first, CONFIRMED, CREATED)]);
    send(&mut alice, &mut relay, COMMUNITY, AvatarSend::Current);
    bob.sync(&relay);
    assert_eq!(shown(&bob, &alice.user).map(|s| s.blob_id), Some(first));
    take(&mut bob);

    let (second, _) = set_picture(&mut alice, 0x42, CONFIRMED + 100);
    send(&mut alice, &mut relay, COMMUNITY, AvatarSend::Current);
    bob.sync(&relay);
    assert_eq!(
        shown(&bob, &alice.user).map(|s| s.blob_id),
        Some(first),
        "the held list does not name the second yet"
    );
    assert_eq!(take(&mut bob).needs_list, vec![alice.user]);
    let both = [
        (first, CONFIRMED, CREATED),
        (second, CONFIRMED + 100, CREATED + 50),
    ];
    assert_eq!(ingest(&mut bob, &alice.user, &both), (true, false));
    assert_eq!(shown(&bob, &alice.user).map(|s| s.blob_id), Some(second));
    // The old blob confirmed later (a far-future created_ms could not do this): it wins, and the
    // held second record stops counting; Bob holds no record of the first any more.
    let swapped = [
        (first, CONFIRMED + 200, CREATED),
        (second, CONFIRMED + 100, CREATED + 50),
    ];
    assert_eq!(ingest(&mut bob, &alice.user, &swapped), (true, false));
    assert_eq!(shown(&bob, &alice.user), None);
    // Same confirm second, same created second: the greater blob id wins on every receiver.
    let tie = [
        (first, CONFIRMED + 300, CREATED),
        (second, CONFIRMED + 300, CREATED),
    ];
    ingest(&mut bob, &alice.user, &tie);
    assert_eq!(
        shown(&bob, &alice.user),
        None,
        "a dropped record stays gone"
    );
    // Alice sends the second again: it counts only if its blob id is the greater.
    send(&mut alice, &mut relay, COMMUNITY, AvatarSend::Current);
    bob.sync(&relay);
    assert_eq!(
        shown(&bob, &alice.user).map(|s| s.blob_id),
        (second > first).then_some(second)
    );
    // A pending reference (confirmed_ts 0) never counts.
    ingest(&mut bob, &alice.user, &[(second, 0, CREATED)]);
    assert_eq!(shown(&bob, &alice.user), None);
}

/// Add-time key validity, as for sounds: a device revoked after the reference's `created_ts` still
/// stands; revoked at or before it, its record is dropped.
#[test]
fn a_revoked_device_record_stands_by_its_reference_time() {
    let instance = Instance::generate();
    let mut relay = Relay::new(ASSETS);
    let mut alice = ready_core(0xa1, "alice");
    create_assets(&mut alice, &mut relay, &instance, COMMUNITY);
    let mut pat = RawPeer::new(0xe1, 0xe2);
    pat.join_external_as(&mut relay, &assets_binding(COMMUNITY));
    alice.sync(&relay);
    let body = pat.device_list_body();
    ingest_list_body(&mut alice, &relay, pat.user, pat.device, &body);
    let v1 = list_of(&body);
    let mut second = RawPeer::new_with_keys(0xe1, 0xe4, 0xe1, 0x21);
    let seq = second.join_external_as(&mut relay, &assets_binding(COMMUNITY));
    alice.sync(&relay);
    pat.apply_commit(&relay, seq);
    let v2 = sec_next(
        &v1,
        vec![entry(&pat, NOW, Some(NOW + 2)), entry(&second, NOW, None)],
        0x21,
    );
    call_ingest(&mut alice, &relay, &pat.user, second.device, &[&v1, &v2]);

    // Referenced before the revocation: it stands.
    let before = raw_record(&pat, pat.user, pat.device, 0x51);
    ingest(
        &mut alice,
        &pat.user,
        &[(before.blob_id, NOW + 50, NOW + 1)],
    );
    raw_op(&mut pat, &mut relay, &AssetOp::Add(before.clone()));
    alice.sync(&relay);
    assert_eq!(
        shown(&alice, &pat.user).map(|s| s.blob_id),
        Some(before.blob_id)
    );
    assert_eq!(dropped(&alice), 0);

    // Referenced at the revocation: dropped.
    let at = raw_record(&pat, pat.user, pat.device, 0x52);
    assert_eq!(
        ingest(&mut alice, &pat.user, &[(at.blob_id, NOW + 60, NOW + 2)]),
        (true, false),
        "the first stops counting"
    );
    raw_op(&mut pat, &mut relay, &AssetOp::Add(at));
    alice.sync(&relay);
    assert_eq!(shown(&alice, &pat.user), None);
    assert_eq!(dropped(&alice), 1);
}

// ---------------------------------------------------------------------------------------------
// DMs.

#[test]
fn a_dm_record_arrives_as_type_9_and_is_never_shown() {
    let instance = Instance::generate();
    let mut dm = Relay::new(DM_GROUP);
    let mut alice = ready_core(0xa1, "alice");
    let mut bob = ready_core(0xb2, "bob");
    alice.create_and_register_in(&mut dm, &instance, None, &DM_CHANNEL);
    bob.join_external_in(&mut dm, None, &DM_CHANNEL);
    alice.sync(&dm);
    ingest_core_list(&mut alice, &dm, &bob);
    ingest_core_list(&mut bob, &dm, &alice);

    let (blob, _) = set_picture(&mut alice, 0x61, CONFIRMED);
    let request = alice
        .core
        .avatar_dm_request()
        .expect("avatar_dm_request")
        .expect("a current record");
    // Bob opened the DM and wrote; Alice has not: her picture is not owed there yet.
    bob.send(&mut dm, &DM_GROUP, "hello", NOW + 1);
    alice.sync(&dm);
    assert_eq!(
        code(alice.core.send_prepare(&DM_GROUP, &request, NOW + 2)),
        "E_CORE_STATE"
    );
    assert!(
        alice
            .core
            .avatar_pending_places(&[DM_GROUP])
            .expect("pending")
            .is_empty()
    );
    alice.send(&mut dm, &DM_GROUP, "hi", NOW + 3);
    assert_eq!(
        alice
            .core
            .avatar_pending_places(&[DM_GROUP])
            .expect("pending"),
        vec![DM_GROUP]
    );
    // Type 9 goes up as class 1 (control), never as a post.
    let msg_id = alice.prepare_request(&DM_GROUP, &request, NOW + 4);
    let (_, body) = alice.encrypt(&msg_id);
    let class = decode_strict(&body, |d| {
        d.array(3)?;
        d.uint()?;
        d.bytes()?;
        d.uint()
    })
    .expect("[epoch, message, class]");
    assert_eq!(class, 1);
    let answer = dm.post_message(alice.device, &body).expect("upload");
    alice
        .core
        .send_confirm(&msg_id, &answer)
        .expect("send_confirm");
    alice
        .core
        .avatar_delivered(&DM_GROUP, Some(&blob))
        .expect("delivered");
    assert!(
        alice
            .core
            .avatar_pending_places(&[DM_GROUP])
            .expect("pending")
            .is_empty()
    );

    bob.sync(&dm);
    let rows = bob.timeline(&DM_GROUP);
    assert_eq!(
        rows.iter().map(|r| r.body.as_str()).collect::<Vec<_>>(),
        vec!["hello", "hi"],
        "the record is never a row"
    );
    assert_eq!(
        take(&mut bob),
        Changes {
            needs_list: vec![alice.user],
            ..Changes::default()
        }
    );
    ingest(&mut bob, &alice.user, &[(blob, CONFIRMED, CREATED)]);
    assert_eq!(shown(&bob, &alice.user).map(|s| s.blob_id), Some(blob));

    // A community's text group takes no type 9.
    let mut text = Relay::new(GROUP);
    alice.create_and_register(&mut text, &instance);
    alice.send(&mut text, &GROUP, "in a server", NOW + 5);
    assert_eq!(
        code(alice.core.send_prepare(&GROUP, &request, NOW + 6)),
        "E_CORE_INPUT"
    );
    // Nor a body that is not this device's own record.
    let mallory = RawPeer::new(0xd1, 0xd2);
    let foreign = raw_record(&mallory, mallory.user, mallory.device, 0x71);
    let mut e = Encoder::new();
    e.array(5)
        .uint(9)
        .null()
        .text(&avatar_body(&encode_op(&AssetOp::Add(foreign))))
        .array(0)
        .null();
    assert_eq!(
        code(alice.core.send_prepare(&DM_GROUP, &e.into_vec(), NOW + 7)),
        "E_CORE_INPUT"
    );
}

/// Review I1: a first contact's type 9 arrives with their first message, before the receiver holds
/// their signed list. It waits as pending history and is judged when the leaf is released.
#[test]
fn a_type_9_held_for_its_senders_list_is_judged_on_release() {
    let mut dm = Relay::new(DM_GROUP);
    let mut alice = ready_core(0xa1, "alice");
    let mut bob = ready_core(0xb2, "bob");
    alice.create_and_register_in(&mut dm, &Instance::generate(), None, &DM_CHANNEL);
    bob.join_external_in(&mut dm, None, &DM_CHANNEL);
    alice.sync(&dm);
    ingest_core_list(&mut alice, &dm, &bob);

    let (blob, _) = set_picture(&mut alice, 0x62, CONFIRMED);
    alice.send(&mut dm, &DM_GROUP, "hi", NOW + 1);
    let request = alice
        .core
        .avatar_dm_request()
        .expect("avatar_dm_request")
        .expect("a current record");
    let msg_id = alice.prepare_request(&DM_GROUP, &request, NOW + 2);
    let (_, body) = alice.encrypt(&msg_id);
    let answer = dm.post_message(alice.device, &body).expect("upload");
    alice
        .core
        .send_confirm(&msg_id, &answer)
        .expect("send_confirm");

    // Bob holds no list for Alice yet: both rows wait, and the record is not judged.
    bob.sync(&dm);
    assert!(bob.timeline(&DM_GROUP).iter().all(|r| r.body != "hi"));
    assert_eq!(take(&mut bob), Changes::default());
    assert_eq!(dropped(&bob), 0);

    ingest_core_list(&mut bob, &dm, &alice);
    let recovered = bob
        .core
        .revalidate_pending(&DM_GROUP, dm.leaf_of(alice.device), 256)
        .expect("revalidate_pending");
    assert_eq!(recovered, 2);
    assert_eq!(
        bob.timeline(&DM_GROUP)
            .iter()
            .map(|r| r.body.as_str())
            .collect::<Vec<_>>(),
        vec!["hi"],
        "the released record is never a row"
    );
    // As on the live path: the record prompts a read of Alice's list, then counts.
    assert_eq!(
        take(&mut bob),
        Changes {
            needs_list: vec![alice.user],
            ..Changes::default()
        }
    );
    ingest(&mut bob, &alice.user, &[(blob, CONFIRMED, CREATED)]);
    assert_eq!(shown(&bob, &alice.user).map(|s| s.blob_id), Some(blob));
    assert_eq!(dropped(&bob), 0);
}

// ---------------------------------------------------------------------------------------------
// Requests and answers.

#[test]
fn requests_and_answers() {
    let (instance, mut relay, mut alice, mut bob) = alice_and_bob_assets();
    let mut carol = ready_core(0xc1, "carol");
    join_assets(&mut carol, &mut relay, COMMUNITY);
    alice.sync(&relay);
    bob.sync(&relay);
    ingest_core_list(&mut carol, &relay, &alice);
    let (blob, _) = set_picture(&mut alice, 0x71, CONFIRMED);
    send(&mut alice, &mut relay, COMMUNITY, AvatarSend::Current);
    carol.sync(&relay);
    ingest(&mut carol, &alice.user, &[(blob, CONFIRMED, CREATED)]);
    assert!(shown(&carol, &alice.user).is_some());
    take(&mut carol);
    bob.sync(&relay);
    take(&mut bob);

    let seq = send(
        &mut bob,
        &mut relay,
        COMMUNITY,
        AvatarSend::Request(vec![alice.user, [0x99; 16]]),
    );
    alice.sync(&relay);
    assert_eq!(
        take(&mut alice).requests,
        vec![(COMMUNITY, seq, vec![alice.user])],
        "the owner answers for itself; nobody holds the other user's record"
    );
    carol.sync(&relay);
    assert_eq!(
        take(&mut carol).requests,
        vec![(COMMUNITY, seq, vec![alice.user])]
    );
    // Nothing held of an unknown user: nothing to send.
    assert_eq!(
        carol
            .core
            .avatar_send(&COMMUNITY, AvatarSend::Records(vec![[0x99; 16]]))
            .expect("avatar_send"),
        None
    );
    send(
        &mut carol,
        &mut relay,
        COMMUNITY,
        AvatarSend::Records(vec![alice.user]),
    );
    bob.sync(&relay);
    let changes = take(&mut bob);
    assert_eq!(changes.answered, vec![alice.user]);
    assert_eq!(changes.needs_list, vec![alice.user]);
    ingest(&mut bob, &alice.user, &[(blob, CONFIRMED, CREATED)]);
    assert_eq!(shown(&bob, &alice.user).map(|s| s.blob_id), Some(blob));

    // 1 to 48 distinct users.
    let many: Vec<[u8; 16]> = (0..49u8).map(|i| [i; 16]).collect();
    for users in [many.clone(), vec![], vec![alice.user, alice.user]] {
        assert_eq!(
            code(
                bob.core
                    .avatar_send(&COMMUNITY, AvatarSend::Request(users.clone()))
            ),
            "E_CORE_INPUT"
        );
        assert_eq!(
            code(bob.core.avatar_send(&COMMUNITY, AvatarSend::Records(users))),
            "E_CORE_INPUT"
        );
    }
    assert!(
        bob.core
            .avatar_send(&COMMUNITY, AvatarSend::Request(many[..48].to_vec()))
            .expect("48 users")
            .is_some()
    );
    let _ = instance;
}

/// Security review of Task 3: a record held from elsewhere (another community, a DM) never goes
/// into an assets group its owner holds no leaf in, by an answer to a request or by a send.
#[test]
fn a_record_is_never_answered_into_a_community_its_owner_is_not_in() {
    let (instance, mut relay, mut alice, mut bob) = alice_and_bob_assets();
    let mut carol = ready_core(0xc1, "carol");
    join_assets(&mut carol, &mut relay, COMMUNITY);
    alice.sync(&relay);
    bob.sync(&relay);
    ingest_core_list(&mut carol, &relay, &alice);
    // Carol holds Alice's record (both in COMMUNITY) and Pat's (both in COMMUNITY2 only).
    let (blob, _) = set_picture(&mut alice, 0x81, CONFIRMED);
    send(&mut alice, &mut relay, COMMUNITY, AvatarSend::Current);
    carol.sync(&relay);
    ingest(&mut carol, &alice.user, &[(blob, CONFIRMED, CREATED)]);
    let mut relay2 = Relay::new(ASSETS2);
    create_assets(&mut carol, &mut relay2, &instance, COMMUNITY2);
    let mut pat = RawPeer::new(0xe1, 0xe2);
    pat.join_external_as(&mut relay2, &assets_binding(COMMUNITY2));
    carol.sync(&relay2);
    ingest_list_body(
        &mut carol,
        &relay2,
        pat.user,
        pat.device,
        &pat.device_list_body(),
    );
    let pats = raw_record(&pat, pat.user, pat.device, 0x82);
    ingest(&mut carol, &pat.user, &[(pats.blob_id, CONFIRMED, CREATED)]);
    raw_op(&mut pat, &mut relay2, &AssetOp::Add(pats.clone()));
    carol.sync(&relay2);
    assert_eq!(
        shown(&carol, &pat.user).map(|s| s.blob_id),
        Some(pats.blob_id)
    );
    take(&mut carol);

    // Bob asks COMMUNITY for both: Carol answers for Alice only.
    let seq = send(
        &mut bob,
        &mut relay,
        COMMUNITY,
        AvatarSend::Request(vec![pat.user, alice.user]),
    );
    carol.sync(&relay);
    assert_eq!(
        take(&mut carol).requests,
        vec![(COMMUNITY, seq, vec![alice.user])]
    );
    // Asked to send Pat's into COMMUNITY: nothing goes.
    assert_eq!(
        carol
            .core
            .avatar_send(&COMMUNITY, AvatarSend::Records(vec![pat.user]))
            .expect("avatar_send"),
        None
    );
    // Asked for both: the upload carries Alice's alone.
    send(
        &mut carol,
        &mut relay,
        COMMUNITY,
        AvatarSend::Records(vec![pat.user, alice.user]),
    );
    bob.sync(&relay);
    let changes = take(&mut bob);
    assert_eq!(changes.answered, vec![alice.user]);
    assert_eq!(dropped(&bob), 0, "no record of a non-member reached Bob");
    // In COMMUNITY2, where Pat is a member, Carol does send it.
    assert!(
        carol
            .core
            .avatar_send(&COMMUNITY2, AvatarSend::Records(vec![pat.user]))
            .expect("avatar_send")
            .is_some()
    );
}

// ---------------------------------------------------------------------------------------------
// The own record: places, crash resend, export and restore.

#[test]
fn pending_places_cover_crash_resend() {
    let instance = Instance::generate();
    let mut alice = ready_core(0xa1, "alice");
    let mut dm = Relay::new(DM_GROUP);
    alice.create_and_register_in(&mut dm, &instance, None, &DM_CHANNEL);
    alice.send(&mut dm, &DM_GROUP, "hi", NOW + 1);
    // A DM where Alice never wrote is never owed her picture.
    let mut quiet = Relay::new(OTHER_GROUP);
    alice.create_and_register_in(&mut quiet, &instance, None, &OTHER_CHANNEL);
    let places = [COMMUNITY, DM_GROUP, OTHER_GROUP];
    let pending = |core: &Core| core.core.avatar_pending_places(&places).expect("pending");

    assert!(pending(&alice).is_empty(), "no picture yet");
    alice
        .core
        .avatar_prepare(&[1; 1_000], &picture(1_000))
        .expect("avatar_prepare");
    assert!(pending(&alice).is_empty(), "not confirmed yet");
    let (first, _) = set_picture(&mut alice, 0x91, CONFIRMED);
    assert_eq!(pending(&alice), vec![COMMUNITY, DM_GROUP]);
    alice
        .core
        .avatar_delivered(&COMMUNITY, Some(&first))
        .expect("delivered");
    // The crash: a reload keeps what is owed.
    let mut alice = alice.reopen();
    assert_eq!(pending(&alice), vec![DM_GROUP]);
    alice
        .core
        .avatar_delivered(&DM_GROUP, Some(&first))
        .expect("delivered");
    assert!(pending(&alice).is_empty());

    let (second, _) = set_picture(&mut alice, 0x92, CONFIRMED + 1);
    assert_ne!(first, second);
    assert_eq!(pending(&alice), vec![COMMUNITY, DM_GROUP]);

    // A clear owes every place the remove, until it is delivered there.
    alice.core.avatar_cleared().expect("avatar_cleared");
    assert_eq!(pending(&alice), vec![COMMUNITY, DM_GROUP]);
    let request = alice
        .core
        .avatar_dm_request()
        .expect("avatar_dm_request")
        .expect("the remove");
    let op = decode_strict(&request, |d| {
        d.array(5)?;
        assert_eq!(d.uint()?, 9);
        d.null()?;
        let body = d.text()?.to_owned();
        assert_eq!(d.array_len()?, 0);
        d.null()?;
        Ok(body)
    })
    .expect("a type-9 request");
    let op = dilla_core::assets::decode_op(
        &base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(op)
            .expect("base64url"),
    )
    .expect("an op");
    assert_eq!(
        op,
        AssetOp::Remove {
            asset_id: derive_asset_id_in(&AssetScope::User, &second),
            kind: ASSET_KIND_AVATAR,
            user: Some(alice.user),
        }
    );
    alice
        .core
        .avatar_delivered(&COMMUNITY, None)
        .expect("delivered");
    assert_eq!(pending(&alice), vec![DM_GROUP]);
    assert_eq!(alice.core.avatar_own_export().expect("export"), None);
}

#[test]
fn own_record_restores_on_a_new_device() {
    assert!(synced_setting("avatar.record"), "it syncs, under K_backup");
    let (mut first, rk) = ready_core_with_key(0xa1, "alice");
    let mut second = enrolled_core(&first, &rk, NOW + 1);
    assert_ne!(first.device, second.device);
    let (blob, _) = set_picture(&mut first, 0xa5, CONFIRMED);
    let value = first
        .core
        .avatar_own_export()
        .expect("export")
        .expect("a value");
    assert!(value.len() <= 1_024);

    second.core.avatar_own_restore(&value).expect("restore");
    assert_eq!(shown(&second, &second.user), None, "no list read yet");
    let me = second.user;
    assert_eq!(
        ingest(&mut second, &me, &[(blob, CONFIRMED, CREATED)]),
        (true, false)
    );
    assert_eq!(shown(&second, &second.user).map(|s| s.blob_id), Some(blob));
    // The record is the first device's: the second neither sends it as its own nor owes it.
    assert_eq!(second.core.avatar_dm_request().expect("request"), None);
    assert!(
        second
            .core
            .avatar_pending_places(&[COMMUNITY])
            .expect("pending")
            .is_empty()
    );
    // Nor can a confirm (a speculative one, as recovery makes) promote it to its own add: the restored
    // record answers E_CORE_NOT_FOUND and stays restored, displayed and unsendable.
    assert_eq!(
        code(second.core.avatar_confirmed(&blob, CONFIRMED)),
        "E_CORE_NOT_FOUND"
    );
    assert_eq!(second.core.avatar_dm_request().expect("request"), None);
    assert!(
        second
            .core
            .avatar_pending_places(&[COMMUNITY])
            .expect("pending")
            .is_empty()
    );
    assert_eq!(
        second.core.avatar_own_export().expect("export"),
        Some(value.clone())
    );
    assert_eq!(shown(&second, &second.user).map(|s| s.blob_id), Some(blob));

    // Another account's record, or a damaged one, is refused and changes nothing.
    let mut bob = ready_core(0xb2, "bob");
    set_picture(&mut bob, 0xb5, CONFIRMED);
    let bobs = bob
        .core
        .avatar_own_export()
        .expect("export")
        .expect("value");
    assert_eq!(code(second.core.avatar_own_restore(&bobs)), "E_CORE_INPUT");
    let mut damaged = value.clone().into_bytes();
    let last = damaged.len() - 2;
    damaged[last] = if damaged[last] == b'A' { b'B' } else { b'A' };
    assert_eq!(
        code(
            second
                .core
                .avatar_own_restore(&String::from_utf8(damaged).expect("ascii"))
        ),
        "E_CORE_INPUT"
    );
    assert_eq!(
        code(second.core.avatar_own_restore("not base64!")),
        "E_CORE_INPUT"
    );
    assert_eq!(shown(&second, &second.user).map(|s| s.blob_id), Some(blob));
}
