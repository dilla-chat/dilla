// Native only, like tests/client_trust.rs: every test opens an in-memory SQLite connection.
#![cfg(not(target_arch = "wasm32"))]

//! Asset edits (protocol/04 § Asset edit): the instance's list of sealed names and icons, laid over
//! the records a device shows and never put into them. Alice and Carol are `ClientCore`s; Bob is a
//! fixture member (`RawPeer`) whose records and edits are built and signed here, so every rule can
//! be fed an input no honest client sends.

mod client_support;

use client_support::*;
use dilla_core::assets::{
    AAD_ASSET_MLS, ASSET_KIND_EMOJI, ASSET_KIND_ICON, ASSET_KIND_SOUND, AssetEdit, AssetMeta,
    AssetOp, AssetRecord, EditPlace, SoundMeta, decode_op, derive_asset_id, edit_signing_bytes,
    edit_verifies, encode_op, open_edit, seal_edit, signing_bytes,
};
use dilla_core::cbor::{Encoder, decode_strict};
use dilla_core::identity::{DeviceEntry, DeviceList, Tier};
use dilla_core::ids::{CommunityId, DeviceId, InstanceId};
use dilla_core::mls::{DillaBinding, DillaProcessed, GroupKind};
use openmls::prelude::MlsMessageIn;
use openmls_traits::signatures::Signer as _;
use tls_codec::{Deserialize as _, Serialize as _};

const ASSETS: [u8; 16] = [0x4a; 16];
const KEY: [u8; 32] = [0x6b; 32];
/// When a fixture reference was made, and when a fixture edit was: both after Bob's `added_at`.
const CREATED: u64 = NOW + 10;
const EDITED: u64 = NOW + 20;

// ---------------------------------------------------------------------------------------------
// The group, Bob's records and the reference list.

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

/// Alice's assets group with Bob joined by external commit; she holds no list of his yet.
fn untrusted() -> (Instance, Relay, Core, RawPeer) {
    let instance = Instance::generate();
    let mut relay = Relay::new(ASSETS);
    let mut alice = ready_core(0xa1, "alice");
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
    let mut bob = RawPeer::new(0xb2, 0xb3);
    bob.join_external_as(&mut relay, &assets_binding());
    alice.sync(&relay);
    (instance, relay, alice, bob)
}

/// `untrusted` with Bob's signed v1 list (`added_at` NOW) trusted on Alice.
fn trusted() -> (Instance, Relay, Core, RawPeer, DeviceList) {
    let (instance, relay, mut alice, bob) = untrusted();
    let v1 = trust(&mut alice, &relay, &bob);
    (instance, relay, alice, bob, v1)
}

fn trust(core: &mut Core, relay: &Relay, peer: &RawPeer) -> DeviceList {
    let body = peer.device_list_body();
    ingest_list_body(core, relay, peer.user, peer.device, &body);
    list_of(&body)
}

/// `trusted` with Bob's sounds `(blob, name)` accepted, in that order.
fn with_sounds(sounds: &[(u8, &str)]) -> (Instance, Relay, Core, RawPeer, DeviceList) {
    let (instance, mut relay, mut alice, mut bob, v1) = trusted();
    let refs: Vec<Ref> = sounds.iter().map(|(b, _)| live(&bob, *b)).collect();
    ingest_refs(&mut alice, &refs);
    for (blob, name) in sounds {
        let r = record(&bob, *blob, name);
        send_op(&mut bob, &mut relay, &AssetOp::Add(r));
    }
    alice.sync(&relay);
    assert_eq!(catalog(&alice).len(), sounds.len());
    (instance, relay, alice, bob, v1)
}

fn aid(b: u8) -> [u8; 16] {
    derive_asset_id(&COMMUNITY, &[b; 32])
}

fn record(signer: &RawPeer, blob: u8, name: &str) -> AssetRecord {
    let mut record = AssetRecord {
        asset_id: aid(blob),
        kind: ASSET_KIND_SOUND,
        blob_id: [blob; 32],
        key: KEY,
        nonce: [0x6e; 12],
        size: 4_000,
        meta: AssetMeta::Sound(SoundMeta {
            name: name.to_owned(),
            icon: "bell".to_owned(),
            duration_ms: 1_200,
            format: 0,
        }),
        uploader_device: signer.device,
        created_ms: NOW * 1_000,
        sig: [0; 64],
    };
    record.sig = sign(signer, &signing_bytes(&COMMUNITY, &record));
    record
}

fn sign(signer: &RawPeer, message: &[u8]) -> [u8; 64] {
    signer
        .signer
        .sign(message)
        .expect("sign")
        .try_into()
        .expect("64 bytes")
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

/// Bob decrypts an upload body (`[epoch, private_message, class]`) a core produced.
fn read_op(peer: &mut RawPeer, body: &[u8]) -> AssetOp {
    let blob = decode_strict(body, |d| {
        d.array(3)?;
        d.uint()?;
        let blob = d.bytes()?.to_vec();
        d.uint()?;
        Ok(blob)
    })
    .expect("upload body");
    let message = MlsMessageIn::tls_deserialize_exact(blob.as_slice())
        .expect("an MLSMessage")
        .try_into_protocol_message()
        .expect("a protocol message");
    let group = peer.group.as_mut().expect("joined");
    match group
        .process_raw_message(&peer.provider, message)
        .expect("decrypts")
    {
        DillaProcessed::Raw(raw) => decode_op(&raw.plaintext).expect("an asset envelope"),
        other => panic!("expected an application message, got {other:?}"),
    }
}

#[derive(Clone, Copy)]
struct Ref {
    blob_id: [u8; 32],
    user: [u8; 16],
    device: [u8; 16],
    created_ts: u64,
}

fn live(peer: &RawPeer, blob: u8) -> Ref {
    Ref {
        blob_id: [blob; 32],
        user: peer.user,
        device: peer.device,
        created_ts: CREATED,
    }
}

fn ingest_kind(core: &mut Core, kind: u8, refs: &[Ref]) -> Vec<[u8; 16]> {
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
    let report = core
        .core
        .asset_refs_ingest(&COMMUNITY, kind, &e.into_vec(), NOW * 1_000)
        .expect("asset_refs_ingest");
    needs_of(&report)
}

/// `needs_history_users` of a `[dropped, needs_history_users, complete]` report.
fn needs_of(report: &[u8]) -> Vec<[u8; 16]> {
    decode_strict(report, |d| {
        d.array(3)?;
        d.skip()?;
        let users = users(d)?;
        d.uint()?;
        Ok(users)
    })
    .expect("report")
}

fn users(
    d: &mut dilla_core::cbor::Decoder<'_>,
) -> Result<Vec<[u8; 16]>, dilla_core::cbor::CborError> {
    let n = d.array_len()?;
    (0..n).map(|_| d.bytes_exact::<16>()).collect()
}

/// The three lists as the caller reads them; answers the sounds' `needs_history_users`.
fn ingest_refs(core: &mut Core, refs: &[Ref]) -> Vec<[u8; 16]> {
    ingest_kind(core, ASSET_KIND_ICON, &[]);
    ingest_kind(core, ASSET_KIND_EMOJI, &[]);
    ingest_kind(core, ASSET_KIND_SOUND, refs)
}

fn ingest_history(
    core: &mut Core,
    user: &[u8; 16],
    lists: &[&DeviceList],
) -> Result<Vec<[u8; 16]>, &'static str> {
    core.core
        .asset_history_ingest(&COMMUNITY, user, &sec_history(lists))
        .map(|report| needs_of(&report))
        .map_err(|e| e.code)
}

// ---------------------------------------------------------------------------------------------
// The edit list and what is shown.

/// One row of `GET …/asset-edits?kind=0`.
#[derive(Clone)]
struct Row {
    blob_id: [u8; 32],
    rev: u64,
    user: [u8; 16],
    device: [u8; 16],
    edited_ts: u64,
    sealed: Vec<u8>,
}

fn place(blob: u8, rev: u64) -> EditPlace {
    EditPlace {
        community: COMMUNITY,
        asset_id: aid(blob),
        rev,
    }
}

/// `signer`'s edit of `blob`, sealed under the fixture records' key and listed as theirs.
fn edit(signer: &RawPeer, blob: u8, rev: u64, name: &str) -> Row {
    let icon = "drum";
    let place = place(blob, rev);
    let made = AssetEdit {
        name: name.to_owned(),
        icon: icon.to_owned(),
        sig: sign(
            signer,
            &edit_signing_bytes(&place, name, icon, &signer.device),
        ),
    };
    Row {
        blob_id: [blob; 32],
        rev,
        user: signer.user,
        device: signer.device,
        edited_ts: EDITED,
        sealed: seal_edit(&KEY, &[rev as u8; 12], &place, &made).expect("seal_edit"),
    }
}

/// An edit that opens and whose signature is another device's.
fn forged(named: &RawPeer, blob: u8, rev: u64, name: &str) -> Row {
    let mut stranger = RawPeer::new(0xe2, 0xe3);
    stranger.device = named.device;
    let mut row = edit(&stranger, blob, rev, name);
    row.user = named.user;
    row
}

fn edits_body(rows: &[Row]) -> Vec<u8> {
    let mut rows: Vec<&Row> = rows.iter().collect();
    rows.sort_by_key(|r| r.blob_id);
    raw_edits_body(&rows)
}

fn raw_edits_body(rows: &[&Row]) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(rows.len());
    for r in rows {
        e.array(6)
            .bytes(&r.blob_id)
            .uint(r.rev)
            .bytes(&r.user)
            .bytes(&r.device)
            .uint(r.edited_ts)
            .bytes(&r.sealed);
    }
    e.into_vec()
}

fn try_edits(core: &mut Core, body: &[u8]) -> Result<(bool, Vec<[u8; 16]>), &'static str> {
    core.core
        .asset_edits_ingest(&COMMUNITY, body, NOW * 1_000)
        .map(|answer| {
            decode_strict(&answer, |d| {
                d.array(2)?;
                Ok((d.uint()? == 1, users(d)?))
            })
            .expect("[changed, needs_history_users]")
        })
        .map_err(|e| e.code)
}

/// One read of the edit list: `(changed, needs_history_users)`.
fn ingest_edits(core: &mut Core, rows: &[Row]) -> (bool, Vec<[u8; 16]>) {
    try_edits(core, &edits_body(rows)).expect("asset_edits_ingest")
}

/// One row of `assets_catalog`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    asset_id: [u8; 16],
    blob_id: [u8; 32],
    key: [u8; 32],
    nonce: [u8; 12],
    size: u64,
    name: String,
    icon: String,
    duration_ms: u64,
    uploader: [u8; 16],
    created_ts: u64,
    suffix: u64,
    edit_rev: u64,
    editor: Option<[u8; 16]>,
}

fn catalog(core: &Core) -> Vec<Entry> {
    let bytes = core
        .core
        .assets_catalog(&COMMUNITY)
        .expect("assets_catalog");
    decode_strict(&bytes, |d| {
        let n = d.array_len()?;
        (0..n)
            .map(|_| {
                d.array(13)?;
                Ok(Entry {
                    asset_id: d.bytes_exact()?,
                    blob_id: d.bytes_exact()?,
                    key: d.bytes_exact()?,
                    nonce: d.bytes_exact()?,
                    size: d.uint()?,
                    name: d.text()?.to_owned(),
                    icon: d.text()?.to_owned(),
                    duration_ms: d.uint()?,
                    uploader: d.bytes_exact()?,
                    created_ts: d.uint()?,
                    suffix: d.uint()?,
                    edit_rev: d.uint()?,
                    editor: d.opt_bytes_exact()?,
                })
            })
            .collect()
    })
    .expect("catalog shape")
}

/// `(name, edit_rev, editor)` of blob `[blob; 32]`.
fn shown(core: &Core, blob: u8) -> (String, u64, Option<[u8; 16]>) {
    let e = catalog(core)
        .into_iter()
        .find(|e| e.blob_id == [blob; 32])
        .expect("held");
    (e.name, e.edit_rev, e.editor)
}

fn names(core: &Core) -> Vec<(String, u64)> {
    catalog(core)
        .into_iter()
        .map(|e| (e.name, e.suffix))
        .collect()
}

fn as_shown(name: &str, rev: u64, editor: Option<&RawPeer>) -> (String, u64, Option<[u8; 16]>) {
    (name.to_owned(), rev, editor.map(|p| p.user))
}

/// The `asset_dropped` debug counter.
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

/// Whether the store, every table and page of it, holds `needle`.
fn store_holds(core: &Core, needle: &[u8]) -> bool {
    use std::sync::atomic::{AtomicU32, Ordering};
    static COPY: AtomicU32 = AtomicU32::new(0);
    let path = std::env::temp_dir().join(format!(
        "dilla-edits-{}-{}.db",
        std::process::id(),
        COPY.fetch_add(1, Ordering::Relaxed)
    ));
    core.probe
        .lock()
        .expect("lock")
        .execute("VACUUM INTO ?1", [path.to_str().expect("a path")])
        .expect("VACUUM INTO");
    let bytes = std::fs::read(&path).expect("the copy");
    std::fs::remove_file(&path).expect("remove the copy");
    bytes.windows(needle.len()).any(|w| w == needle)
}

/// The instance's Add of `joiner`, committed by Alice; it joins by Welcome. Answers the snapshot
/// uploads `[group_id, body]` Alice owes.
fn welcome_join(
    alice: &mut Core,
    relay: &mut Relay,
    instance: &Instance,
    joiner: &mut Core,
) -> Vec<Vec<u8>> {
    let kp = joiner.first_key_package();
    instance.propose_add(relay, &kp);
    alice.sync(relay);
    ingest_add_candidate_in(alice, relay, joiner, &ASSETS);
    alice.commit(relay);
    let bytes = alice
        .core
        .assets_after_commit(&ASSETS)
        .expect("assets_after_commit");
    let uploads = decode_strict(&bytes, |d| {
        let n = d.array_len()?;
        (0..n)
            .map(|_| {
                d.array(2)?;
                d.bytes_exact::<16>()?;
                Ok(d.bytes()?.to_vec())
            })
            .collect::<Result<Vec<_>, _>>()
    })
    .expect("uploads");
    let expected = expected_entries(&[(ASSETS, Some(COMMUNITY), COMMUNITY, POLICY)]);
    joiner
        .core
        .assets_welcomes_apply(&relay.welcomes_body(joiner.device), &expected)
        .expect("assets_welcomes_apply");
    uploads
}

/// The one upload body of the answer (`assets_due` action 1) a snapshot request drew from `core`,
/// past its backoff.
fn answer(core: &mut Core) -> Vec<u8> {
    let mut due = |now_ms| {
        core.core
            .assets_due(&COMMUNITY, now_ms)
            .expect("assets_due")
    };
    due(NOW * 1_000);
    decode_strict(&due(NOW * 1_000 + 5_001), |d| {
        d.array(1)?;
        d.array(3)?;
        assert_eq!(d.uint()?, 1, "an answer");
        d.array(1)?;
        d.array(2)?;
        d.bytes_exact::<16>()?;
        let body = d.bytes()?.to_vec();
        d.null()?;
        Ok(body)
    })
    .expect("one answer")
}

/// A second device of Bob, joined; Bob merges the join.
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
// What an edit changes.

/// The row has the new name and icon, and every other element is the record's. A snapshot sent
/// after it carries the original record byte for byte, and a joiner accepts it.
#[test]
fn an_edit_changes_what_is_shown_and_nothing_else() {
    let (instance, mut relay, mut alice, mut bob, _) =
        with_sounds(&[(3, "Tada"), (1, "Horn"), (2, "Beep")]);
    let before = catalog(&alice);
    assert_eq!(names(&alice).len(), 3);
    let row = edit(&bob, 2, 1, "Rimshot");
    assert_eq!(
        ingest_edits(&mut alice, std::slice::from_ref(&row)),
        (true, vec![])
    );
    let mut want = before.clone();
    let i = want
        .iter()
        .position(|e| e.blob_id == [2; 32])
        .expect("held");
    want[i].name = "Rimshot".to_owned();
    want[i].icon = "drum".to_owned();
    want[i].edit_rev = 1;
    want[i].editor = Some(bob.user);
    assert_eq!(catalog(&alice), want, "the name and icon alone changed");
    assert_eq!(
        ingest_edits(&mut alice, std::slice::from_ref(&row)),
        (false, vec![]),
        "the same list again changes nothing"
    );

    // Bob asks for a snapshot: Alice's answer carries the records as they were added.
    let for_device = bob.device;
    send_op(&mut bob, &mut relay, &AssetOp::Request { for_device });
    alice.sync(&relay);
    let AssetOp::Snapshot { records, .. } = read_op(&mut bob, &answer(&mut alice)) else {
        panic!("a snapshot");
    };
    let sent: Vec<Vec<u8>> = records.iter().map(AssetRecord::encode).collect();
    let mut original: Vec<Vec<u8>> = [(1, "Horn"), (2, "Beep"), (3, "Tada")]
        .iter()
        .map(|(b, n)| record(&bob, *b, n).encode())
        .collect();
    original.sort();
    let mut sorted = sent.clone();
    sorted.sort();
    assert_eq!(sorted, original, "byte for byte what Bob signed");

    // And so does the committer's snapshot, which a joiner accepts.
    let mut carol = ready_core(0xc1, "carol");
    let uploads = welcome_join(&mut alice, &mut relay, &instance, &mut carol);
    assert_eq!(uploads.len(), 1);
    relay
        .post_message(alice.device, &uploads[0])
        .expect("posted");
    carol.sync(&relay);
    trust(&mut carol, &relay, &bob);
    ingest_refs(&mut carol, &[live(&bob, 1), live(&bob, 2), live(&bob, 3)]);
    assert_eq!(catalog(&carol), before, "the joiner holds the records");
    // And with the list, the edited name.
    ingest_edits(&mut carol, &[row]);
    assert_eq!(catalog(&carol), want);
}

/// What `asset_prepare_edit` makes is what a receiver takes, the editor first of all: it judges its
/// own edit by its own accepted list.
#[test]
fn an_edit_this_device_makes_is_taken_here_and_elsewhere() {
    let (instance, mut relay, mut alice, bob, _) = with_sounds(&[(1, "Horn")]);
    let mut carol = ready_core(0xc1, "carol");
    let uploads = welcome_join(&mut alice, &mut relay, &instance, &mut carol);
    relay
        .post_message(alice.device, &uploads[0])
        .expect("posted");
    carol.sync(&relay);
    trust(&mut carol, &relay, &bob);
    ingest_core_list(&mut carol, &relay, &alice);
    ingest_refs(&mut carol, &[live(&bob, 1)]);

    let (rev, sealed) = prepare_edit(&mut alice, 1, 4, " Rimshot ", "drum").expect("prepared");
    assert_eq!((rev, sealed.len()), (5, 284));
    let opened = open_edit(&KEY, &place(1, 5), &sealed).expect("opens");
    assert_eq!(
        (opened.name.as_str(), opened.icon.as_str()),
        ("Rimshot", "drum")
    );
    let own = list_of(&alice.core.device_list_body().expect("own list"));
    let dsk = own
        .lookup(&DeviceId::from_bytes(alice.device))
        .expect("listed")
        .dsk_pub;
    assert!(edit_verifies(&place(1, 5), &opened, &alice.device, &dsk));
    assert_eq!(
        shown(&alice, 1),
        as_shown("Horn", 0, None),
        "not laid over yet"
    );
    // Another edit has another nonce, so the same words seal to other bytes.
    let (_, again) = prepare_edit(&mut alice, 1, 4, "Rimshot", "drum").expect("prepared");
    assert_ne!(again[..12], sealed[..12]);

    let mut row = Row {
        blob_id: [1; 32],
        rev,
        user: alice.user,
        device: alice.device,
        edited_ts: EDITED,
        sealed,
    };
    for core in [&mut alice, &mut carol] {
        assert_eq!(
            ingest_edits(core, std::slice::from_ref(&row)),
            (true, vec![])
        );
        assert_eq!(shown(core, 1), ("Rimshot".to_owned(), 5, Some([0xa1; 16])));
    }
    // A device whose clock ran ahead when it was added: its own edit is refused here too, and the
    // row says that the list names an edit nobody takes.
    ingest_edits(&mut alice, &[]);
    row.edited_ts = NOW - 1;
    ingest_edits(&mut alice, &[row]);
    assert_eq!(shown(&alice, 1), as_shown("Horn", 5, None));
}

/// A store with sounds in it that an earlier build made: the newest release (desktop 0.2.0-alpha.49, 702e94a58), whose
/// store is this one without `app_asset_edits`, and the two commits of the feature branch whose table lacks columns.
/// Opened here it lists its sounds and takes edits, this device's own among them, and the next open keeps them.
#[test]
fn a_store_from_before_edits_lists_and_takes_them() {
    let table = |row_hash: &str| {
        format!(
            "CREATE TABLE app_asset_edits (
               community_id BLOB NOT NULL, blob_id BLOB NOT NULL, rev INTEGER NOT NULL,
               state INTEGER NOT NULL CHECK (state IN (0, 1, 2, 3)), {row_hash}
               editor_user BLOB, editor_device BLOB, edited_ts INTEGER, sealed BLOB,
               taken_editor BLOB, taken_name TEXT, taken_icon TEXT,
               PRIMARY KEY (community_id, blob_id),
               CHECK ((state IN (0, 1)) = (sealed IS NOT NULL))
             ) WITHOUT ROWID;"
        )
    };
    let stores = [
        ("desktop 0.2.0-alpha.49", String::new()),
        ("28df5479c", table("")),
        ("d60cc5dda", table("row_hash BLOB NOT NULL,")),
    ];
    for (made_by, old_table) in stores {
        let (_, _, mut alice, bob, _) = with_sounds(&[(1, "Horn"), (2, "Tada")]);
        let before = catalog(&alice);
        alice
            .probe
            .lock()
            .expect("lock")
            .execute_batch(&format!("DROP TABLE app_asset_edits; {old_table}"))
            .expect("the old store");
        alice = alice.reopen();
        assert_eq!(catalog(&alice), before, "{made_by}: the sounds");
        assert_eq!(histories_due(&mut alice), (false, vec![]), "{made_by}");
        let (rev, sealed) = prepare_edit(&mut alice, 1, 0, "Rimshot", "drum").expect(made_by);
        let own = Row {
            blob_id: [1; 32],
            rev,
            user: alice.user,
            device: alice.device,
            edited_ts: EDITED,
            sealed,
        };
        let rows = [own, edit(&bob, 2, 1, "Ding")];
        assert_eq!(ingest_edits(&mut alice, &rows), (true, vec![]), "{made_by}");
        for _ in 0..2 {
            let horn = ("Rimshot".to_owned(), 1, Some(alice.user));
            assert_eq!(shown(&alice, 1), horn, "{made_by}");
            assert_eq!(
                shown(&alice, 2),
                as_shown("Ding", 1, Some(&bob)),
                "{made_by}"
            );
            alice = alice.reopen();
        }
    }
}

type Prepared = (u64, Vec<u8>);

fn prepare_edit(
    core: &mut Core,
    blob: u8,
    base_rev: u64,
    name: &str,
    icon: &str,
) -> Result<Prepared, &'static str> {
    core.core
        .asset_prepare_edit(&COMMUNITY, &aid(blob), base_rev, name, icon)
        .map(|bytes| {
            decode_strict(&bytes, |d| {
                d.array(2)?;
                Ok((d.uint()?, d.bytes()?.to_vec()))
            })
            .expect("[rev, sealed]")
        })
        .map_err(|e| e.code)
}

#[test]
fn an_edit_that_cannot_be_made_is_refused() {
    let (_, _, mut alice, _, _) = with_sounds(&[(1, "Horn")]);
    let long = "a".repeat(25);
    let wide = "i".repeat(33);
    for (blob, base, name, icon, code) in [
        (1, 0, long.as_str(), "drum", "E_ASSET_META"),
        (1, 0, " ", "drum", "E_ASSET_META"),
        (1, 0, "Rimshot", wide.as_str(), "E_ASSET_META"),
        (2, 0, "Rimshot", "drum", "E_CORE_NOT_FOUND"),
        (1, (1 << 63) - 1, "Rimshot", "drum", "E_CORE_INPUT"),
        (1, u64::MAX, "Rimshot", "drum", "E_CORE_INPUT"),
    ] {
        assert_eq!(prepare_edit(&mut alice, blob, base, name, icon), Err(code));
    }
    assert!(prepare_edit(&mut alice, 1, (1 << 63) - 2, "Rimshot", "drum").is_ok());
}

// ---------------------------------------------------------------------------------------------
// Edits and records in any order.

#[test]
fn an_edit_before_its_record_waits() {
    let (_, mut relay, mut alice, mut bob, _) = trusted();
    ingest_refs(&mut alice, &[live(&bob, 1)]);
    let row = edit(&bob, 1, 1, "Rimshot");
    assert_eq!(
        ingest_edits(&mut alice, &[row]),
        (false, vec![]),
        "nothing is shown yet"
    );
    assert_eq!(dropped(&alice), 0, "skipped is not refused");
    let r = record(&bob, 1, "Horn");
    send_op(&mut bob, &mut relay, &AssetOp::Add(r));
    alice.sync(&relay);
    assert_eq!(shown(&alice, 1), as_shown("Rimshot", 1, Some(&bob)));
}

/// A parked record is no record: judged under a forgery's key the row would be refused, and the
/// real record, accepted later, would find it gone.
#[test]
fn a_parked_forgery_does_not_use_up_the_row() {
    let (_, mut relay, mut alice, mut bob) = untrusted();
    ingest_refs(&mut alice, &[live(&bob, 1)]);
    ingest_edits(&mut alice, &[edit(&bob, 1, 1, "Rimshot")]);
    // Mallory's record for Bob's blob, under another key: parked, for Alice holds no list of Bob.
    let mut mallory = RawPeer::new(0xe2, 0xe3);
    let seq = mallory.join_external_as(&mut relay, &assets_binding());
    alice.sync(&relay);
    bob.apply_commit(&relay, seq);
    let mut forgery = record(&mallory, 1, "Fart");
    forgery.uploader_device = bob.device;
    forgery.key = [0xee; 32];
    let epoch = mallory.group.as_ref().expect("joined").epoch();
    send_op(
        &mut mallory,
        &mut relay,
        &AssetOp::Snapshot {
            epoch,
            part: 0,
            parts: 1,
            records: vec![forgery],
        },
    );
    alice.sync(&relay);
    let parked: i64 = alice
        .probe
        .lock()
        .expect("lock")
        .query_row("SELECT COUNT(*) FROM app_asset_parked", [], |r| r.get(0))
        .expect("count");
    assert_eq!((parked, catalog(&alice).len()), (1, 0));
    // The real record, then Bob's list and history: the forgery goes, the record is accepted.
    let r = record(&bob, 1, "Horn");
    send_op(&mut bob, &mut relay, &AssetOp::Add(r));
    alice.sync(&relay);
    let v1 = trust(&mut alice, &relay, &bob);
    assert_eq!(ingest_history(&mut alice, &bob.user, &[&v1]), Ok(vec![]));
    assert_eq!(
        shown(&alice, 1),
        as_shown("Rimshot", 1, Some(&bob)),
        "with no new list"
    );
}

/// The first rule needs no record: such a row is refused when the list is read, its bytes are not
/// kept, and the other rows are judged.
#[test]
fn a_row_out_of_range_is_not_stored() {
    let (_, mut relay, mut alice, mut bob, _) = trusted();
    let blobs = [1u8, 2, 3, 4, 5, 6, 7];
    let refs: Vec<Ref> = blobs.iter().map(|b| live(&bob, *b)).collect();
    ingest_refs(&mut alice, &refs);
    let marked = |blob: u8| [0xd0 | blob; 32];
    let mut rows: Vec<Row> = blobs
        .iter()
        .map(|b| {
            let mut row = edit(&bob, *b, 9, "Rimshot");
            row.sealed[100..132].copy_from_slice(&marked(*b));
            row
        })
        .collect();
    rows[0].sealed.push(0);
    rows[1].sealed.resize(1 << 20, 0xaa);
    rows[2].rev = 0;
    rows[3].edited_ts = 0;
    rows[4].edited_ts = 1 << 63;
    rows[5] = edit(&bob, 6, 9, "Rimshot");
    // The seventh is in range (its changed bytes do not open, which needs the record).
    assert_eq!(ingest_edits(&mut alice, &rows), (false, vec![]));
    assert_eq!(dropped(&alice), 5);
    for blob in 1..=5 {
        assert!(!store_holds(&alice, &marked(blob)), "row {blob}");
    }
    assert!(!store_holds(&alice, &[0xaa; 64]));
    assert!(
        store_holds(&alice, &marked(7)),
        "the search finds a kept row"
    );
    for blob in blobs {
        let r = record(&bob, blob, &format!("Horn {blob}"));
        send_op(&mut bob, &mut relay, &AssetOp::Add(r));
    }
    alice.sync(&relay);
    for blob in [1u8, 2, 3, 4, 5, 7] {
        let own = format!("Horn {blob}");
        // The number the list named is still the one a new edit is made on; 0 is none.
        let rev = if blob == 3 { 0 } else { 9 };
        assert_eq!(shown(&alice, blob), as_shown(&own, rev, None));
    }
    assert_eq!(shown(&alice, 6), as_shown("Rimshot", 9, Some(&bob)));
    assert_eq!(dropped(&alice), 6, "and the seventh is refused now");
}

/// A `rev` of 2^63 or more is no number an edit can have.
#[test]
fn a_rev_past_the_range_is_refused() {
    let (_, _, mut alice, bob, _) = with_sounds(&[(1, "Horn")]);
    ingest_edits(&mut alice, &[edit(&bob, 1, 1, "Rimshot")]);
    for rev in [1 << 63, u64::MAX] {
        assert_eq!(
            ingest_edits(&mut alice, &[edit(&bob, 1, rev, "Beep")]).1,
            Vec::<[u8; 16]>::new()
        );
        assert_eq!(shown(&alice, 1), as_shown("Rimshot", 0, None));
    }
}

// ---------------------------------------------------------------------------------------------
// The list is the current state.

#[test]
fn the_list_read_last_is_what_is_shown() {
    let (_, _, mut alice, bob, _) = with_sounds(&[(1, "Horn")]);
    assert!(ingest_edits(&mut alice, &[edit(&bob, 1, 5, "Five")]).0);
    assert_eq!(shown(&alice, 1), as_shown("Five", 5, Some(&bob)));
    assert!(ingest_edits(&mut alice, &[edit(&bob, 1, 3, "Three")]).0);
    assert_eq!(
        shown(&alice, 1),
        as_shown("Three", 3, Some(&bob)),
        "a restored instance's lower rev"
    );
    alice = alice.reopen();
    assert_eq!(shown(&alice, 1), as_shown("Three", 3, Some(&bob)));
    assert!(ingest_edits(&mut alice, &[]).0);
    assert_eq!(shown(&alice, 1), as_shown("Horn", 0, None));
    assert!(!ingest_edits(&mut alice, &[]).0);
}

#[test]
fn a_bad_edit_leaves_the_last_good_one() {
    let (_, _, mut alice, bob, _) = with_sounds(&[(1, "Horn")]);
    let bad = forged(&bob, 1, 2, "Fart");
    // The forgery opens: only its signature is wrong.
    assert!(open_edit(&KEY, &place(1, 2), &bad.sealed).is_ok());
    ingest_edits(&mut alice, std::slice::from_ref(&bad));
    assert_eq!(
        shown(&alice, 1),
        as_shown("Horn", 2, None),
        "a device that never had rev 1"
    );
    assert_eq!(dropped(&alice), 1);
    ingest_edits(&mut alice, &[edit(&bob, 1, 1, "Rimshot")]);
    // Rev 2 is listed, rev 1 is shown, and nobody is named as rev 2's editor.
    let mut not_opening = edit(&bob, 1, 2, "Fart");
    not_opening.sealed[40] ^= 1;
    for row in [bad, not_opening, edit(&bob, 1, 1, "Fart")].iter_mut() {
        if row.rev == 1 {
            // A refused edit under the very number of the taken one.
            row.sealed[40] ^= 1;
        }
        ingest_edits(&mut alice, std::slice::from_ref(row));
        assert_eq!(shown(&alice, 1), as_shown("Rimshot", row.rev, None));
        alice = alice.reopen();
        assert_eq!(
            shown(&alice, 1),
            as_shown("Rimshot", row.rev, None),
            "the same after a restart"
        );
    }
}

/// A list that names no edit makes the device forget the one it took: a refused or a waiting edit
/// after it does not bring the old name back.
#[test]
fn a_restored_list_forgets_the_taken_edit() {
    for waits in [false, true] {
        let (_, _, mut alice, bob, _) = with_sounds(&[(1, "Horn")]);
        let carol = RawPeer::new(0xc1, 0xc2);
        ingest_edits(&mut alice, &[edit(&bob, 1, 1, "Rimshot")]);
        ingest_edits(&mut alice, &[]);
        let (row, needs) = if waits {
            (edit(&carol, 1, 1, "Fart"), vec![carol.user])
        } else {
            (forged(&bob, 1, 1, "Fart"), vec![])
        };
        assert_eq!(ingest_edits(&mut alice, &[row]).1, needs);
        assert_eq!(shown(&alice, 1), as_shown("Horn", 1, None));
        assert!(!store_holds(&alice, b"Rimshot"));
    }
}

/// An answer that is not the list's shape is refused whole: no row of it is used, and what the
/// device held stays.
#[test]
fn an_answer_of_another_shape_is_refused_whole() {
    let (_, _, mut alice, bob, _) = with_sounds(&[(1, "Horn"), (2, "Tada")]);
    ingest_edits(&mut alice, &[edit(&bob, 1, 1, "Rimshot")]);
    let held = catalog(&alice);
    let (one, two) = (edit(&bob, 1, 2, "Beep"), edit(&bob, 2, 1, "Boop"));
    let good = edits_body(&[one.clone(), two.clone()]);
    let mut trailing = good.clone();
    trailing.push(0);
    // The array head in two bytes.
    let mut long_head = vec![0x98, 0x02];
    long_head.extend_from_slice(&good[1..]);
    let many: Vec<Row> = (1..=49).map(|b| edit(&bob, b, 2, "Beep")).collect();
    let mut five = Encoder::new();
    five.array(2);
    let first = edits_body(std::slice::from_ref(&one));
    five.raw(&first[1..]);
    five.array(5)
        .bytes(&two.blob_id)
        .uint(1)
        .bytes(&two.user)
        .bytes(&two.device)
        .uint(EDITED);
    let mut short_user = Encoder::new();
    short_user.array(2);
    short_user.raw(&first[1..]);
    short_user
        .array(6)
        .bytes(&two.blob_id)
        .uint(1)
        .bytes(&two.user[..15])
        .bytes(&two.device)
        .uint(EDITED)
        .bytes(&two.sealed);
    for (what, body, code) in [
        ("trailing bytes", trailing, "E_CORE_INPUT"),
        ("not deterministic", long_head, "E_CORE_INPUT"),
        ("cut short", good[..good.len() - 1].to_vec(), "E_CORE_INPUT"),
        ("no array", vec![0x00], "E_CORE_INPUT"),
        ("empty", vec![], "E_CORE_INPUT"),
        ("a row of five", five.into_vec(), "E_CORE_INPUT"),
        ("a user of 15 bytes", short_user.into_vec(), "E_CORE_INPUT"),
        (
            "another order",
            raw_edits_body(&[&two, &one]),
            "E_CORE_INPUT",
        ),
        (
            "a sound named twice",
            raw_edits_body(&[&one, &one, &two]),
            "E_CORE_INPUT",
        ),
        ("a 49th row", edits_body(&many), "E_CORE_INPUT"),
    ] {
        assert_eq!(try_edits(&mut alice, &body), Err(code), "{what}");
        assert_eq!(catalog(&alice), held, "{what}");
    }
    assert_eq!(dropped(&alice), 0);
    assert!(try_edits(&mut alice, &edits_body(&many[..48])).is_ok());
    assert_eq!(try_edits(&mut alice, &good), Ok((true, vec![])));
    assert_eq!(shown(&alice, 1), as_shown("Beep", 2, Some(&bob)));
    assert_eq!(shown(&alice, 2), as_shown("Boop", 1, Some(&bob)));
}

// ---------------------------------------------------------------------------------------------
// Whose edits are taken.

#[test]
fn an_edit_by_an_unlisted_or_revoked_device_is_not_taken() {
    let (_, mut relay, mut alice, mut bob, v1) = with_sounds(&[(1, "Horn")]);
    let second = bob_second(&mut relay, &mut alice, &mut bob);
    // Bob's device is revoked at EDITED; his second was added after it.
    let v2 = sec_next(
        &v1,
        vec![
            entry(&bob, NOW, Some(EDITED)),
            entry(&second, EDITED + 1, None),
        ],
        0xf2,
    );
    call_ingest(&mut alice, &relay, &bob.user, second.device, &[&v1, &v2]);
    let none = as_shown("Horn", 1, None);
    let mut row = edit(&bob, 1, 1, "Rimshot");
    assert_eq!(
        ingest_edits(&mut alice, std::slice::from_ref(&row)),
        (true, vec![]),
        "the listed rev is new"
    );
    assert_eq!(shown(&alice, 1), none, "revoked at edited_ts");
    row.edited_ts = EDITED - 1;
    ingest_edits(&mut alice, std::slice::from_ref(&row));
    assert_eq!(shown(&alice, 1), as_shown("Rimshot", 1, Some(&bob)));
    ingest_edits(&mut alice, &[]);
    row.edited_ts = NOW - 1;
    ingest_edits(&mut alice, &[row]);
    assert_eq!(shown(&alice, 1), none, "before the device was added");
    ingest_edits(&mut alice, &[edit(&second, 1, 1, "Rimshot")]);
    assert_eq!(shown(&alice, 1), none, "the second device, not added yet");

    // A device no version of Bob's list names: his history settles it.
    let mut stranger = RawPeer::new(0xe2, 0xe3);
    stranger.user = bob.user;
    let row = edit(&stranger, 1, 1, "Rimshot");
    assert_eq!(ingest_edits(&mut alice, &[row]).1, vec![bob.user]);
    assert_eq!(shown(&alice, 1), none);
    let before = dropped(&alice);
    assert_eq!(
        ingest_history(&mut alice, &bob.user, &[&v1, &v2]),
        Ok(vec![])
    );
    assert_eq!(shown(&alice, 1), none);
    assert_eq!(dropped(&alice), before + 1, "refused, no longer waiting");
}

/// A list read again with the same row says nothing new: the taken edit keeps its editor, whose history is asked for
/// once and not at every read, and a refused one is counted once. Any other row is judged.
#[test]
fn an_edit_that_is_known_is_not_judged_twice() {
    let (_, mut relay, mut alice, mut bob, v1) = with_sounds(&[(1, "Horn"), (2, "Tada")]);
    // Bob's head names his second device alone: only the history knows the first.
    let second = bob_second(&mut relay, &mut alice, &mut bob);
    let v2 = sec_next(&v1, vec![entry(&second, NOW, None)], 0xf2);
    call_ingest(&mut alice, &relay, &bob.user, second.device, &[&v1, &v2]);
    let mut rows = [edit(&bob, 1, 1, "Rimshot"), forged(&bob, 2, 1, "Ding")];
    let asked = (true, vec![bob.user]);
    assert_eq!(ingest_edits(&mut alice, &rows), asked);
    assert_eq!(
        ingest_edits(&mut alice, &rows),
        (false, vec![bob.user]),
        "still waiting, so still asked for"
    );
    let history = ingest_history(&mut alice, &bob.user, &[&v1, &v2]);
    assert_eq!(history, Ok(vec![]));
    let taken = as_shown("Rimshot", 1, Some(&bob));
    let refused = as_shown("Tada", 1, None);
    assert_eq!((shown(&alice, 1), dropped(&alice)), (taken.clone(), 1));
    for _ in 0..2 {
        alice = alice.reopen();
        assert_eq!(ingest_edits(&mut alice, &rows), (false, vec![]));
        assert_eq!(
            (shown(&alice, 1), shown(&alice, 2)),
            (taken.clone(), refused.clone())
        );
        assert_eq!(dropped(&alice), 1, "refused once");
    }
    // The same number with another date is another row.
    rows[0].edited_ts += 1;
    assert_eq!(ingest_edits(&mut alice, &rows), asked);
}

/// A user whose history is awaited, and the version of their list trusted here.
type Awaited = ([u8; 16], Option<u64>);

/// `asset_histories_due`'s answer: whether the catalog changed, and who is awaited.
fn histories_due(core: &mut Core) -> (bool, Vec<Awaited>) {
    let answer = core
        .core
        .asset_histories_due(&COMMUNITY)
        .expect("asset_histories_due");
    decode_strict(&answer, |d| {
        d.array(2)?;
        let changed = d.uint()? == 1;
        let n = d.array_len()?;
        let awaited = (0..n)
            .map(|_| {
                d.array(2)?;
                Ok((d.bytes_exact::<16>()?, d.opt_uint()?))
            })
            .collect::<Result<_, _>>()?;
        Ok((changed, awaited))
    })
    .expect("due")
}

/// Bob's edit by his second device, refused by a history fetched just before he added it: judged again when his list or
/// his history here is a newer one, whichever comes, and not at every read until then.
#[test]
fn a_refusal_by_an_old_history_is_not_the_last_word() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Comes {
        ListThenRead,
        List,
        History,
    }
    for comes in [Comes::ListThenRead, Comes::List, Comes::History] {
        let (_, mut relay, mut alice, mut bob, v1) = with_sounds(&[(1, "Horn"), (2, "Tada")]);
        let second = bob_second(&mut relay, &mut alice, &mut bob);
        let rows = [
            edit(&second, 1, 1, "Rimshot"),
            forged(&second, 2, 1, "Ding"),
        ];
        assert_eq!(ingest_edits(&mut alice, &rows), (true, vec![bob.user]));
        assert_eq!(
            histories_due(&mut alice),
            (false, vec![(bob.user, Some(1))])
        );
        assert_eq!(
            ingest_history(&mut alice, &bob.user, &[&v1]),
            Ok(vec![]),
            "{comes:?}"
        );
        let horn = as_shown("Horn", 1, None);
        for _ in 0..2 {
            alice = alice.reopen();
            assert_eq!(ingest_edits(&mut alice, &rows), (false, vec![]));
            assert_eq!(histories_due(&mut alice), (false, vec![]));
            // The same history says nothing new.
            ingest_history(&mut alice, &bob.user, &[&v1]).expect("history");
            assert_eq!((shown(&alice, 1), dropped(&alice)), (horn.clone(), 2));
        }
        let v2 = sec_next(
            &v1,
            vec![entry(&bob, NOW, None), entry(&second, NOW, None)],
            0xf2,
        );
        if comes == Comes::History {
            ingest_history(&mut alice, &bob.user, &[&v1, &v2]).expect("history");
        } else {
            call_ingest(&mut alice, &relay, &bob.user, second.device, &[&v1, &v2]);
        }
        match comes {
            Comes::ListThenRead => {
                assert_eq!(ingest_edits(&mut alice, &rows), (true, vec![]));
            }
            Comes::List => assert_eq!(histories_due(&mut alice), (true, vec![])),
            Comes::History => {}
        }
        let taken = as_shown("Rimshot", 1, Some(&bob));
        assert_eq!(shown(&alice, 1), taken, "{comes:?}");
        assert_eq!(shown(&alice, 2), as_shown("Tada", 1, None), "{comes:?}");
        assert_eq!(dropped(&alice), 3, "the forged one, by its signature");
        ingest_edits(&mut alice, &rows);
        assert_eq!(histories_due(&mut alice), (false, vec![]), "{comes:?}");
        assert_eq!((shown(&alice, 1), dropped(&alice)), (taken, 3), "{comes:?}");
    }
}

/// A device that no version names: once for each new list, and the history that goes with it is awaited once more.
#[test]
fn a_device_never_listed_is_judged_once_for_each_list() {
    let (_, mut relay, mut alice, mut bob, v1) = with_sounds(&[(1, "Horn")]);
    let second = bob_second(&mut relay, &mut alice, &mut bob);
    let mut stranger = RawPeer::new(0xe2, 0xe3);
    stranger.user = bob.user;
    let rows = [edit(&stranger, 1, 1, "Rimshot")];
    ingest_edits(&mut alice, &rows);
    ingest_history(&mut alice, &bob.user, &[&v1]).expect("history");
    assert_eq!(dropped(&alice), 1);
    let v2 = sec_next(
        &v1,
        vec![entry(&bob, NOW, None), entry(&second, NOW, None)],
        0xf2,
    );
    call_ingest(&mut alice, &relay, &bob.user, second.device, &[&v1, &v2]);
    let awaited = (false, vec![(bob.user, Some(2))]);
    assert_eq!(histories_due(&mut alice), awaited);
    ingest_history(&mut alice, &bob.user, &[&v1, &v2]).expect("history");
    for _ in 0..2 {
        assert_eq!(ingest_edits(&mut alice, &rows), (false, vec![]));
        assert_eq!(histories_due(&mut alice), (false, vec![]));
        assert_eq!(dropped(&alice), 2);
    }
}

/// Whose history is awaited: uploaders of waiting records and editors of waiting edits, each once, with the version of
/// their list trusted here, or none. Another community's are its own.
#[test]
fn the_awaited_histories_are_named_with_the_list_held() {
    let (_, mut relay, mut alice, mut bob) = untrusted();
    assert_eq!(histories_due(&mut alice), (false, vec![]));
    ingest_refs(&mut alice, &[live(&bob, 1)]);
    let r = record(&bob, 1, "Horn");
    send_op(&mut bob, &mut relay, &AssetOp::Add(r));
    alice.sync(&relay);
    let awaited = (false, vec![(bob.user, None)]);
    assert_eq!(histories_due(&mut alice), awaited, "the record waits");
    let v1 = trust(&mut alice, &relay, &bob);
    ingest_history(&mut alice, &bob.user, &[&v1]).expect("history");
    assert_eq!(histories_due(&mut alice), (false, vec![]));
    let dave = RawPeer::new(0xd2, 0xd3);
    ingest_edits(&mut alice, &[edit(&dave, 1, 1, "Rimshot")]);
    assert_eq!(histories_due(&mut alice), (false, vec![(dave.user, None)]));
    let other = alice.core.asset_histories_due(&[0x77; 16]).expect("due");
    assert_eq!(other, [0x82, 0x00, 0x80]);
}

/// The signature does not name the user: the list of the one the instance names decides. Naming
/// somebody else, whose list does not hold the device, shows nothing.
#[test]
fn nobody_is_named_for_a_device_their_list_does_not_hold() {
    let (_, mut relay, mut alice, mut bob, _) = with_sounds(&[(1, "Horn")]);
    let mut dave = RawPeer::new(0xd2, 0xd3);
    let seq = dave.join_external_as(&mut relay, &assets_binding());
    alice.sync(&relay);
    bob.apply_commit(&relay, seq);
    let dave_v1 = trust(&mut alice, &relay, &dave);
    let mut row = edit(&bob, 1, 1, "Rimshot");
    row.user = dave.user;
    assert_eq!(ingest_edits(&mut alice, &[row]).1, vec![dave.user]);
    assert_eq!(shown(&alice, 1), as_shown("Horn", 1, None));
    ingest_history(&mut alice, &dave.user, &[&dave_v1]).expect("history");
    assert_eq!(shown(&alice, 1), as_shown("Horn", 1, None));
    // Named as the device's own user, it is taken.
    ingest_edits(&mut alice, &[edit(&bob, 1, 1, "Rimshot")]);
    assert_eq!(shown(&alice, 1), as_shown("Rimshot", 1, Some(&bob)));
}

/// An editor whose history is missing is asked for, the last taken edit stays meanwhile, and the
/// edit shows once the history is there. The waiting is over a restart.
#[test]
fn an_edit_waits_for_its_editors_history() {
    let (_, mut relay, mut alice, mut bob, v1) = with_sounds(&[(1, "Horn"), (2, "Tada")]);
    // Bob's head names his second device alone: only the history knows the first.
    let second = bob_second(&mut relay, &mut alice, &mut bob);
    let v2 = sec_next(&v1, vec![entry(&second, NOW, None)], 0xf2);
    ingest_edits(&mut alice, &[edit(&bob, 2, 1, "Ding")]);
    call_ingest(&mut alice, &relay, &bob.user, second.device, &[&v1, &v2]);
    let rows = [edit(&bob, 1, 1, "Rimshot"), edit(&bob, 2, 2, "Dong")];
    assert_eq!(ingest_edits(&mut alice, &rows), (true, vec![bob.user]));
    assert_eq!(shown(&alice, 1), as_shown("Horn", 1, None));
    assert_eq!(shown(&alice, 2), as_shown("Ding", 2, None));
    assert_eq!(dropped(&alice), 0, "waiting is not refused");
    alice = alice.reopen();
    // A history that does not chain changes nothing.
    assert!(ingest_history(&mut alice, &bob.user, &[&v2]).is_err());
    assert_eq!(shown(&alice, 1), as_shown("Horn", 1, None));
    assert_eq!(
        ingest_history(&mut alice, &bob.user, &[&v1, &v2]),
        Ok(vec![])
    );
    assert_eq!(shown(&alice, 1), as_shown("Rimshot", 1, Some(&bob)));
    assert_eq!(shown(&alice, 2), as_shown("Dong", 2, Some(&bob)));
}

/// One history settles a parked record and the edit its uploader made of it, and is not asked for again.
#[test]
fn a_history_that_settles_a_record_and_its_edit_is_asked_for_once() {
    let (_, mut relay, mut alice, mut bob, v1) = trusted();
    let second = bob_second(&mut relay, &mut alice, &mut bob);
    let v2 = sec_next(&v1, vec![entry(&second, NOW, None)], 0xf2);
    call_ingest(&mut alice, &relay, &bob.user, second.device, &[&v1, &v2]);
    ingest_refs(&mut alice, &[live(&bob, 1)]);
    ingest_edits(&mut alice, &[edit(&bob, 1, 1, "Rimshot")]);
    let r = record(&bob, 1, "Horn");
    send_op(&mut bob, &mut relay, &AssetOp::Add(r));
    alice.sync(&relay);
    assert!(catalog(&alice).is_empty(), "parked for the history");
    assert_eq!(
        ingest_history(&mut alice, &bob.user, &[&v1, &v2]),
        Ok(vec![])
    );
    assert_eq!(shown(&alice, 1), as_shown("Rimshot", 1, Some(&bob)));
}

/// An edit that starts to wait because its record was accepted now asks for its editor's history
/// in that call's answer.
#[test]
fn a_record_accepted_later_asks_for_its_editors_history() {
    let (_, mut relay, mut alice, mut bob, _) = trusted();
    let carol = RawPeer::new(0xc1, 0xc2);
    // Parked for want of the reference; the list read accepts it.
    let r = record(&bob, 1, "Horn");
    send_op(&mut bob, &mut relay, &AssetOp::Add(r));
    alice.sync(&relay);
    let row = edit(&carol, 1, 1, "Rimshot");
    assert_eq!(ingest_edits(&mut alice, &[row]), (false, vec![]));
    assert_eq!(ingest_refs(&mut alice, &[]), Vec::<[u8; 16]>::new());

    let (_, mut relay, mut alice, mut bob, _) = trusted();
    ingest_edits(&mut alice, &[edit(&carol, 1, 1, "Rimshot")]);
    let r = record(&bob, 1, "Horn");
    send_op(&mut bob, &mut relay, &AssetOp::Add(r));
    // Not `ingest_refs`: the edit list was read before the reference one.
    alice.sync(&relay);
    assert_eq!(
        ingest_kind(&mut alice, ASSET_KIND_SOUND, &[live(&bob, 1)]),
        vec![carol.user]
    );
    assert_eq!(shown(&alice, 1), as_shown("Horn", 1, None));
}

/// The own sound enters the catalog when its add is confirmed, and the edit that waited for it is judged then: the
/// confirm answers whose history that edit now needs.
#[test]
fn an_own_sound_confirmed_later_asks_for_its_editors_history() {
    let (_, mut relay, mut alice, mut bob, _) = trusted();
    let carol = RawPeer::new(0xc1, 0xc2);
    let bytes = alice
        .core
        .asset_prepare_sound(&COMMUNITY, &[0x5a; 4_000], "Horn", "bell", 900, NOW * 1_000)
        .expect("prepared");
    let (asset_id, blob_id) = decode_strict(&bytes, |d| {
        d.array(3)?;
        let ids = (d.bytes_exact::<16>()?, d.bytes_exact::<32>()?);
        d.skip()?;
        Ok(ids)
    })
    .expect("prepare shape");
    let own = Ref {
        blob_id,
        user: alice.user,
        device: alice.device,
        created_ts: CREATED,
    };
    ingest_refs(&mut alice, &[own]);
    let upload = alice.core.asset_send_add(&asset_id).expect("sealed");
    let body = decode_strict(&upload, |d| {
        d.array(2)?;
        d.bytes_exact::<16>()?;
        Ok(d.bytes()?.to_vec())
    })
    .expect("upload shape");
    // Somebody who has the add already edits the sound before this device's own confirm.
    let AssetOp::Add(sent) = read_op(&mut bob, &body) else {
        panic!("an add");
    };
    let place = EditPlace {
        community: COMMUNITY,
        asset_id,
        rev: 1,
    };
    let made = AssetEdit {
        name: "Rimshot".to_owned(),
        icon: "drum".to_owned(),
        sig: sign(
            &carol,
            &edit_signing_bytes(&place, "Rimshot", "drum", &carol.device),
        ),
    };
    let row = Row {
        blob_id,
        rev: 1,
        user: carol.user,
        device: carol.device,
        edited_ts: EDITED,
        sealed: seal_edit(&sent.key, &[1; 12], &place, &made).expect("seal_edit"),
    };
    assert_eq!(ingest_edits(&mut alice, &[row]), (false, vec![]));
    let answer = relay.post_message(alice.device, &body).expect("posted");
    assert_eq!(
        alice.core.asset_send_confirm(&asset_id, &answer),
        Ok(vec![carol.user])
    );
}

// ---------------------------------------------------------------------------------------------
// Names.

fn prepare_sound(core: &mut Core, name: &str) -> Result<[u8; 16], &'static str> {
    core.core
        .asset_prepare_sound(&COMMUNITY, &[0x5a; 4_000], name, "bell", 900, NOW * 1_000)
        .map(|bytes| {
            decode_strict(&bytes, |d| {
                d.array(3)?;
                let id = d.bytes_exact::<16>()?;
                d.skip()?;
                d.skip()?;
                Ok(id)
            })
            .expect("prepare shape")
        })
        .map_err(|e| e.code)
}

#[test]
fn the_name_check_sees_edited_names() {
    let (_, _, mut alice, bob, _) = with_sounds(&[(1, "airhorn"), (2, "tada")]);
    assert_eq!(
        prepare_edit(&mut alice, 2, 0, "Airhorn ", "drum"),
        Err("E_ASSET_NAME_TAKEN")
    );
    ingest_edits(&mut alice, &[edit(&bob, 1, 1, "Rimshot")]);
    // Taken for a new sound and for another sound's edit, compared as names always are.
    assert_eq!(
        prepare_sound(&mut alice, "RIMSHOT"),
        Err("E_ASSET_NAME_TAKEN")
    );
    assert_eq!(
        prepare_edit(&mut alice, 2, 0, "rimshot", "drum"),
        Err("E_ASSET_NAME_TAKEN")
    );
    // The sound keeps its own name for a new icon alone.
    assert!(prepare_edit(&mut alice, 1, 1, "Rimshot", "bell").is_ok());
    // "airhorn" is free, for an edit and for a new sound.
    assert!(prepare_edit(&mut alice, 2, 0, "airhorn", "drum").is_ok());
    let unsent = prepare_sound(&mut alice, "airhorn").expect("free");
    // And taken by the unsent sound from then on.
    assert_eq!(
        prepare_edit(&mut alice, 1, 1, "airhorn", "drum"),
        Err("E_ASSET_NAME_TAKEN")
    );
    assert!(alice.core.asset_discard(&unsent).expect("discard"));
    assert!(prepare_edit(&mut alice, 1, 1, "airhorn", "drum").is_ok());
}

#[test]
fn two_sounds_edited_to_one_name_get_a_suffix() {
    let (_, _, mut alice, bob, _) = with_sounds(&[(1, "one"), (2, "two"), (3, "three")]);
    ingest_edits(
        &mut alice,
        &[edit(&bob, 1, 1, "Rimshot"), edit(&bob, 3, 1, "rimshot")],
    );
    let of = |n: &str, s: u64| (n.to_owned(), s);
    assert_eq!(
        names(&alice),
        vec![of("Rimshot", 0), of("two", 0), of("rimshot", 2)]
    );
    // One edited to a record's name stands after it, and one renamed away leaves no suffix.
    ingest_edits(&mut alice, &[edit(&bob, 3, 2, "one")]);
    assert_eq!(
        names(&alice),
        vec![of("one", 0), of("two", 0), of("one", 2)]
    );
    ingest_edits(
        &mut alice,
        &[edit(&bob, 1, 2, "four"), edit(&bob, 3, 2, "one")],
    );
    assert_eq!(
        names(&alice),
        vec![of("four", 0), of("two", 0), of("one", 0)]
    );
}

// ---------------------------------------------------------------------------------------------
// An edit goes with its reference.

#[test]
fn a_removed_reference_drops_its_edit() {
    let (_, mut relay, mut alice, mut bob, _) = with_sounds(&[(1, "Horn"), (2, "Tada")]);
    let refs = [live(&bob, 1), live(&bob, 2)];
    // Blob 3 has a row and no record: that goes too.
    let rows = [
        edit(&bob, 1, 1, "Rimshot"),
        edit(&bob, 2, 1, "Ding"),
        edit(&bob, 3, 1, "Waits"),
    ];
    ingest_edits(&mut alice, &rows);
    ingest_refs(&mut alice, &refs[1..]);
    assert_eq!(names(&alice), vec![("Ding".to_owned(), 0)]);
    assert!(!store_holds(&alice, b"Rimshot"));
    // The same bytes added again.
    let again = [refs[0], refs[1], live(&bob, 3)];
    ingest_refs(&mut alice, &again);
    for (blob, name) in [(1, "Horn"), (3, "Beep")] {
        let r = record(&bob, blob, name);
        send_op(&mut bob, &mut relay, &AssetOp::Add(r));
    }
    alice.sync(&relay);
    assert_eq!(shown(&alice, 1), as_shown("Horn", 0, None));
    assert_eq!(shown(&alice, 3), as_shown("Beep", 0, None));
    assert_eq!(shown(&alice, 2), as_shown("Ding", 1, Some(&bob)));
    ingest_edits(&mut alice, &rows);
    assert_eq!(shown(&alice, 1), as_shown("Rimshot", 1, Some(&bob)));
    assert_eq!(shown(&alice, 3), as_shown("Waits", 1, Some(&bob)));
}

/// A reference deleted and made again between two reads names the same blob: `created_ts` tells it
/// is a new one, or within the same second the device that made it, and it starts without the old
/// one's edit.
#[test]
fn a_new_reference_to_the_same_bytes_starts_without_the_edit() {
    let (_, _, mut alice, bob, _) = with_sounds(&[(1, "Horn"), (2, "Tada"), (3, "Gong")]);
    let rows = [
        edit(&bob, 1, 1, "Rimshot"),
        edit(&bob, 2, 1, "Ding"),
        edit(&bob, 3, 1, "Dong"),
    ];
    ingest_edits(&mut alice, &rows);
    let mut refs = [live(&bob, 1), live(&bob, 2), live(&bob, 3)];
    refs[0].created_ts = EDITED + 5;
    refs[2].device = [0xd9; 16];
    ingest_refs(&mut alice, &refs);
    assert_eq!(shown(&alice, 1), as_shown("Horn", 0, None));
    assert_eq!(shown(&alice, 3), as_shown("Gong", 0, None));
    assert_eq!(shown(&alice, 2), as_shown("Ding", 1, Some(&bob)));
}

/// The remove this device sends drops its entry at once, and the edit with it.
#[test]
fn the_own_remove_drops_the_edit() {
    let (_, mut relay, mut alice, mut bob, _) = with_sounds(&[(1, "Horn")]);
    ingest_edits(&mut alice, &[edit(&bob, 1, 1, "Rimshot")]);
    assert_eq!(shown(&alice, 1), as_shown("Rimshot", 1, Some(&bob)));
    let upload = alice
        .core
        .asset_send_remove(&COMMUNITY, &aid(1), ASSET_KIND_SOUND)
        .expect("asset_send_remove");
    let body = decode_strict(&upload, |d| {
        d.array(2)?;
        d.bytes_exact::<16>()?;
        Ok(d.bytes()?.to_vec())
    })
    .expect("upload");
    relay.post_message(alice.device, &body).expect("posted");
    alice.sync(&relay);
    let r = record(&bob, 1, "Horn");
    send_op(&mut bob, &mut relay, &AssetOp::Add(r));
    alice.sync(&relay);
    assert_eq!(shown(&alice, 1), as_shown("Horn", 0, None));
}

/// Another community's list touches this one's sounds as little as its records do, also where the
/// two name the same bytes.
#[test]
fn an_edit_list_is_its_communitys_own() {
    let (_, _, mut alice, bob, _) = with_sounds(&[(1, "Horn")]);
    let row = edit(&bob, 1, 1, "Rimshot");
    ingest_edits(&mut alice, std::slice::from_ref(&row));
    for list in [edits_body(&[row]), edits_body(&[])] {
        alice
            .core
            .asset_edits_ingest(&[0x99; 16], &list, NOW * 1_000)
            .expect("another community's list");
        assert_eq!(shown(&alice, 1), as_shown("Rimshot", 1, Some(&bob)));
    }
}
