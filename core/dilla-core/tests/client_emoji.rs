// Native only, like tests/client_assets.rs: every test opens an in-memory SQLite connection.
#![cfg(not(target_arch = "wasm32"))]

//! Wire 10: custom server emoji (asset kind 3) in the community catalog. The owner prepares,
//! sends and confirms an emoji as a server icon is; Bob, another `ClientCore` in the assets group,
//! accepts it once the kind-3 reference list confirms it, and reads it with `custom_emoji` and
//! `custom_emoji_of`.

mod client_support;

use client_support::*;
use dilla_core::assets::{
    ASSET_KIND_EMOJI, EmojiMeta, Part, PictureMeta, PictureMime, derive_asset_id,
};
use dilla_core::cbor::{Encoder, decode_strict};

const ASSETS: [u8; 16] = [0x4a; 16];
/// The emoji references' `created_ts`: after the owner's device was added (`NOW`).
const TS: u64 = NOW + 10;
const PLAIN_LEN: u32 = 1_000;

fn still() -> PictureMeta {
    PictureMeta {
        mime: PictureMime::Png,
        animated: false,
        width: 128,
        height: 128,
        main: Part {
            offset: 0,
            len: PLAIN_LEN,
        },
        still: None,
    }
}

fn emoji(name: &str) -> EmojiMeta {
    EmojiMeta {
        name: name.to_owned(),
        picture: still(),
    }
}

fn create_assets(owner: &mut Core, relay: &mut Relay, instance: &Instance) {
    let body = owner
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
    owner
        .core
        .group_registered(&relay.group_id, next_seq)
        .expect("group_registered");
}

fn external_join(core: &mut Core, relay: &mut Relay) {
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
}

/// The owner created the community's assets group; Bob joined it by external commit; each
/// trusts the other's signed list.
fn owner_and_bob() -> (Relay, Core, Core) {
    let instance = Instance::generate();
    let mut relay = Relay::new(ASSETS);
    let mut owner = ready_core(0xa1, "owner");
    create_assets(&mut owner, &mut relay, &instance);
    let mut bob = ready_core(0xb2, "bob");
    external_join(&mut bob, &mut relay);
    owner.sync(&relay);
    ingest_core_list(&mut bob, &relay, &owner);
    ingest_core_list(&mut owner, &relay, &bob);
    (relay, owner, bob)
}

/// `[asset_id, blob_id, stored]` of `asset_prepare_emoji`.
type Prepared = ([u8; 16], [u8; 32], Vec<u8>);

fn prepare(owner: &mut Core, meta: &EmojiMeta, fill: u8) -> Result<Prepared, &'static str> {
    owner
        .core
        .asset_prepare_emoji(&COMMUNITY, &[fill; PLAIN_LEN as usize], meta, NOW * 1_000)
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

/// The owner's add goes out and is confirmed: the record enters the owner's catalog.
fn send_and_confirm(owner: &mut Core, relay: &mut Relay, asset_id: &[u8; 16]) {
    let upload = owner.core.asset_send_add(asset_id).expect("asset_send_add");
    let body = decode_strict(&upload, |d| {
        d.array(2)?;
        d.bytes_exact::<16>()?;
        Ok(d.bytes()?.to_vec())
    })
    .expect("upload shape");
    let answer = relay.post_message(owner.device, &body).expect("posted");
    owner
        .core
        .asset_send_confirm(asset_id, &answer)
        .expect("asset_send_confirm");
}

/// A kind-3 reference list: `[blob_id, uploader_user, uploader_device, created_ts, size,
/// confirmed]` per entry.
fn emoji_refs(owner: &Core, refs: &[([u8; 32], u64)]) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(refs.len());
    for (blob_id, created_ts) in refs {
        e.array(6)
            .bytes(blob_id)
            .bytes(&owner.user)
            .bytes(&owner.device)
            .uint(*created_ts)
            .uint(u64::from(PLAIN_LEN) + 16)
            .uint(1);
    }
    e.into_vec()
}

fn ingest_emoji(core: &mut Core, list: &[u8]) {
    core.core
        .asset_refs_ingest(&COMMUNITY, ASSET_KIND_EMOJI, list, NOW * 1_000)
        .expect("asset_refs_ingest kind 3");
}

/// One `custom_emoji` row: `[asset_id, name, animated, uploader_user, created_ts, suffix]`.
#[derive(Debug, PartialEq, Eq)]
struct Row {
    asset_id: [u8; 16],
    name: String,
    animated: u64,
    uploader_user: [u8; 16],
    created_ts: u64,
    suffix: u64,
}

fn custom_emoji(core: &Core) -> Vec<Row> {
    let bytes = core.core.custom_emoji(&COMMUNITY).expect("custom_emoji");
    decode_strict(&bytes, |d| {
        let n = d.array_len()?;
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            d.array(6)?;
            out.push(Row {
                asset_id: d.bytes_exact()?,
                name: d.text()?.to_owned(),
                animated: d.uint()?,
                uploader_user: d.bytes_exact()?,
                created_ts: d.uint()?,
                suffix: d.uint()?,
            });
        }
        Ok(out)
    })
    .expect("custom_emoji shape")
}

#[test]
fn an_emoji_add_joins_the_catalog_once_its_reference_is_confirmed() {
    let (mut relay, mut owner, mut bob) = owner_and_bob();
    let (asset_id, blob_id, stored) = prepare(&mut owner, &emoji("party"), 0x5a).expect("prepare");
    assert_eq!(dilla_core::attachment::blob_id(&stored), blob_id);
    assert_eq!(asset_id, derive_asset_id(&COMMUNITY, &blob_id));
    send_and_confirm(&mut owner, &mut relay, &asset_id);

    // Bob reads the add before the list: it waits for its reference.
    bob.sync(&relay);
    assert!(custom_emoji(&bob).is_empty(), "no confirmed reference yet");
    assert!(
        bob.core
            .custom_emoji_of(&COMMUNITY, &asset_id)
            .expect("custom_emoji_of")
            .is_none()
    );

    // The kind-3 list confirms it: Bob's catalog holds it.
    ingest_emoji(&mut bob, &emoji_refs(&owner, &[(blob_id, TS)]));
    assert_eq!(
        custom_emoji(&bob),
        vec![Row {
            asset_id,
            name: "party".to_owned(),
            animated: 0,
            uploader_user: owner.user,
            created_ts: TS,
            suffix: 0,
        }]
    );
    let shown = bob
        .core
        .custom_emoji_of(&COMMUNITY, &asset_id)
        .expect("custom_emoji_of")
        .expect("in the catalog");
    let (blob, size, meta) = decode_strict(&shown, |d| {
        d.array(5)?;
        let blob = d.bytes_exact::<32>()?;
        d.bytes_exact::<32>()?;
        d.bytes_exact::<12>()?;
        let size = d.uint()?;
        Ok((blob, size, d.bytes()?.to_vec()))
    })
    .expect("[blob_id, key, nonce, size, meta_cbor]");
    assert_eq!(blob, blob_id);
    assert_eq!(size, u64::from(PLAIN_LEN));
    assert_eq!(meta, still().encode(), "the six-element picture meta");

    // Neither the sound catalog nor the icon shows it.
    let sounds = bob.core.assets_catalog(&COMMUNITY).expect("assets_catalog");
    assert_eq!(sounds, vec![0x80], "the sound catalog is empty");
    assert!(bob.core.icon_of(&COMMUNITY).expect("icon_of").is_none());

    // The reference gone from the list drops the entry.
    ingest_emoji(&mut bob, &emoji_refs(&owner, &[]));
    assert!(custom_emoji(&bob).is_empty());
    assert!(
        bob.core
            .custom_emoji_of(&COMMUNITY, &asset_id)
            .expect("custom_emoji_of")
            .is_none()
    );
}

#[test]
fn prepare_refuses_a_bad_meta_with_e_core_input() {
    let (_relay, mut owner, _bob) = owner_and_bob();
    assert_eq!(
        prepare(&mut owner, &emoji("a"), 1).map(|_| ()),
        Err("E_CORE_INPUT"),
        "a one-byte name"
    );
    let jpeg = EmojiMeta {
        name: "party".to_owned(),
        picture: PictureMeta {
            mime: PictureMime::Jpeg,
            ..still()
        },
    };
    assert_eq!(
        prepare(&mut owner, &jpeg, 1).map(|_| ()),
        Err("E_CORE_INPUT")
    );
    let wide = EmojiMeta {
        name: "party".to_owned(),
        picture: PictureMeta {
            width: 129,
            ..still()
        },
    };
    assert_eq!(
        prepare(&mut owner, &wide, 1).map(|_| ()),
        Err("E_CORE_INPUT")
    );
}

#[test]
fn duplicate_names_get_a_suffix_by_reference_order() {
    let (mut relay, mut owner, mut bob) = owner_and_bob();
    let (first, first_blob, _) = prepare(&mut owner, &emoji("Party"), 1).expect("prepare");
    let (second, second_blob, _) = prepare(&mut owner, &emoji("party"), 2).expect("prepare");
    let (other, other_blob, _) = prepare(&mut owner, &emoji("tada"), 3).expect("prepare");
    for id in [&second, &other, &first] {
        send_and_confirm(&mut owner, &mut relay, id);
    }
    // Reference order is `created_ts`: "Party" first, whatever order the adds came in.
    ingest_emoji(
        &mut bob,
        &emoji_refs(
            &owner,
            &[
                (second_blob, TS + 2),
                (other_blob, TS + 1),
                (first_blob, TS),
            ],
        ),
    );
    bob.sync(&relay);
    let shown: Vec<([u8; 16], String, u64)> = custom_emoji(&bob)
        .into_iter()
        .map(|r| (r.asset_id, r.name, r.suffix))
        .collect();
    assert_eq!(
        shown,
        vec![
            (first, "Party".to_owned(), 0),
            (other, "tada".to_owned(), 0),
            (second, "party".to_owned(), 2),
        ]
    );
}
