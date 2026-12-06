// Native only: every test opens a real SQLite connection through rusqlite.
#![cfg(not(target_arch = "wasm32"))]

//! Part C wave 3, Task 12: the device-signed archive chunks and manifest (protocol/06 § Archive):
//! the chunk cursor over `app_messages`, provenance, the bucket padding, the manifest's writer check
//! against the newest own device list this device accepted, its floor, and the revoke rewrite.

use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
use dilla_core::cbor::{Encoder, decode_strict};
use dilla_core::identity::{k_backup, recovery_key_from_base32};
use dilla_core::ids::DeviceId;
use ed25519_dalek::{Signature, VerifyingKey};

mod client_support;
use client_support::{Core, NOW, code, enrolled_core, list_of, ready_core_with_key};

const CHUNK_DOMAIN: &[u8] = b"dilla archive v2";
const MANIFEST_DOMAIN: &[u8] = b"dilla manifest v2";
const KIB: usize = 1024;

fn kb(rk: &str) -> [u8; 32] {
    k_backup(&recovery_key_from_base32(rk).expect("rk"))
}

/// Opens a stored `[1, nonce, ciphertext]` object with the test's own AES-GCM.
fn open(key: &[u8; 32], aad: &[u8], stored: &[u8]) -> Vec<u8> {
    let (nonce, ct) = decode_strict(stored, |d| {
        d.array(3)?;
        assert_eq!(d.uint()?, 1);
        Ok((d.bytes_exact::<12>()?, d.bytes()?.to_vec()))
    })
    .expect("[1, nonce, ciphertext]");
    Aes256Gcm::new_from_slice(key)
        .expect("key")
        .decrypt(&Nonce::from(nonce), Payload { msg: &ct, aad })
        .expect("the object opens under K_backup and its aad")
}

fn chunk_aad(device: &[u8; 16], chunk_seq: u64) -> Vec<u8> {
    let mut a = CHUNK_DOMAIN.to_vec();
    a.extend_from_slice(device);
    a.extend_from_slice(&chunk_seq.to_be_bytes());
    a
}

/// `[chunk_seq, stored]`.
fn built(bytes: &[u8]) -> (u64, Vec<u8>) {
    decode_strict(bytes, |d| {
        d.array(2)?;
        Ok((d.uint()?, d.bytes()?.to_vec()))
    })
    .expect("[chunk_seq, stored]")
}

#[derive(Debug, Clone, PartialEq)]
struct Entry {
    group_id: [u8; 16],
    channel_id: [u8; 16],
    epoch: u64,
    seq: u64,
    sender_user: [u8; 16],
    sender_device: [u8; 16],
    recv_ts: u64,
    envelope: Vec<u8>,
    provenance: u64,
    shared_by: Option<[u8; 16]>,
}

struct Chunk {
    device: [u8; 16],
    chunk_seq: u64,
    entries: Vec<Entry>,
    entries_raw: Vec<u8>,
    pad: Vec<u8>,
    sig: [u8; 64],
}

fn chunk_parts(plain: &[u8]) -> Chunk {
    decode_strict(plain, |d| {
        d.array(6)?;
        assert_eq!(d.uint()?, 2, "v = 2");
        let device = d.bytes_exact()?;
        let chunk_seq = d.uint()?;
        let start = d.position();
        let n = d.array_len()?;
        let mut entries = Vec::with_capacity(n);
        for _ in 0..n {
            d.array(10)?;
            entries.push(Entry {
                group_id: d.bytes_exact()?,
                channel_id: d.bytes_exact()?,
                epoch: d.uint()?,
                seq: d.uint()?,
                sender_user: d.bytes_exact()?,
                sender_device: d.bytes_exact()?,
                recv_ts: d.uint()?,
                envelope: d.bytes()?.to_vec(),
                provenance: d.uint()?,
                shared_by: d.opt_bytes_exact()?,
            });
        }
        let entries_raw = plain[start..d.position()].to_vec();
        Ok(Chunk {
            device,
            chunk_seq,
            entries,
            entries_raw,
            pad: d.bytes()?.to_vec(),
            sig: d.bytes_exact()?,
        })
    })
    .expect("[v, device_id, chunk_seq, entries, pad, sig]")
}

fn dsk_of(core: &Core) -> VerifyingKey {
    let list = list_of(&core.core.device_list_body().expect("list"));
    let entry = list
        .lookup(&DeviceId::from_bytes(core.device))
        .expect("listed");
    VerifyingKey::from_bytes(&entry.dsk_pub).expect("dsk")
}

const GROUP: [u8; 16] = [0x61; 16];
const CHANNEL: [u8; 16] = [0x62; 16];
const PEER: [u8; 16] = [0x63; 16];
const PEER_DEVICE: [u8; 16] = [0x64; 16];
const SHARER: [u8; 16] = [0x65; 16];

fn add_group(core: &Core) {
    core.probe
        .lock()
        .expect("lock")
        .execute(
            "INSERT INTO app_groups (group_id, kind, target_id, state) VALUES (?1, 1, ?2, 1)",
            rusqlite::params![GROUP.as_slice(), CHANNEL.as_slice()],
        )
        .expect("group row");
}

/// One stored message row of `GROUP` at `seq`, with an envelope of `len` bytes.
fn add_row(core: &Core, seq: u64, len: usize, provenance: u8, shared_by: Option<[u8; 16]>) {
    let envelope = vec![seq as u8; len];
    core.probe
        .lock()
        .expect("lock")
        .execute(
            "INSERT INTO app_messages (group_id, seq, epoch, recv_ts, status, sender_user, \
             sender_device, msg_id, type, envelope, franking_tag, provenance, shared_by) \
             VALUES (?1, ?2, 3, ?3, 0, ?4, ?5, ?6, 0, ?7, x'00', ?8, ?9)",
            rusqlite::params![
                GROUP.as_slice(),
                seq as i64,
                (1_000 + seq) as i64,
                PEER.as_slice(),
                PEER_DEVICE.as_slice(),
                [seq as u8; 16].as_slice(),
                envelope,
                provenance,
                shared_by.as_ref().map(<[u8; 16]>::as_slice),
            ],
        )
        .expect("message row");
}

fn archived_flags(core: &Core) -> Vec<(i64, i64)> {
    let c = core.probe.lock().expect("lock");
    c.prepare("SELECT seq, archived FROM app_messages ORDER BY seq")
        .expect("prepare")
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows")
}

fn chunk_of(core: &Core, key: &[u8; 32], bytes: &[u8]) -> (Chunk, usize) {
    let (seq, stored) = built(bytes);
    let plain = open(key, &chunk_aad(&core.device, seq), &stored);
    let len = plain.len();
    let chunk = chunk_parts(&plain);
    assert_eq!(chunk.chunk_seq, seq);
    (chunk, len)
}

#[test]
fn a_chunk_round_trips_and_carries_provenance() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    let key = kb(&rk);
    add_group(&a);
    add_row(&a, 1, 40, 0, None);
    add_row(&a, 2, 50, 2, Some(SHARER));
    let bytes = a
        .core
        .archive_chunk_build(4 << 20)
        .expect("build")
        .expect("a chunk");
    let (chunk, _) = chunk_of(&a, &key, &bytes);
    assert_eq!(chunk.device, a.device);
    assert_eq!(chunk.chunk_seq, 1, "the first chunk");
    assert_eq!(
        chunk.entries,
        vec![
            Entry {
                group_id: GROUP,
                channel_id: CHANNEL,
                epoch: 3,
                seq: 1,
                sender_user: PEER,
                sender_device: PEER_DEVICE,
                recv_ts: 1_001,
                envelope: vec![1; 40],
                provenance: 0,
                shared_by: None,
            },
            Entry {
                group_id: GROUP,
                channel_id: CHANNEL,
                epoch: 3,
                seq: 2,
                sender_user: PEER,
                sender_device: PEER_DEVICE,
                recv_ts: 1_002,
                envelope: vec![2; 50],
                provenance: 2,
                shared_by: Some(SHARER),
            },
        ]
    );
    // sig = Ed25519(DSK, "dilla archive v2" || CBOR([v, device_id, chunk_seq, entries, pad])).
    let mut e = Encoder::new();
    e.array(5)
        .uint(2)
        .bytes(&chunk.device)
        .uint(chunk.chunk_seq)
        .raw(&chunk.entries_raw)
        .bytes(&chunk.pad);
    let mut signed = CHUNK_DOMAIN.to_vec();
    signed.extend_from_slice(e.as_slice());
    dsk_of(&a)
        .verify_strict(&signed, &Signature::from_bytes(&chunk.sig))
        .expect("signed by this device's DSK");
    // The aad binds device and chunk_seq: under another seq it does not open.
    let (_, stored) = built(&bytes);
    let other = Aes256Gcm::new_from_slice(&key).expect("key");
    let (nonce, ct) = decode_strict(&stored, |d| {
        d.array(3)?;
        d.uint()?;
        Ok((d.bytes_exact::<12>()?, d.bytes()?.to_vec()))
    })
    .expect("stored");
    assert!(
        other
            .decrypt(
                &Nonce::from(nonce),
                Payload {
                    msg: &ct,
                    aad: &chunk_aad(&a.device, 2),
                },
            )
            .is_err()
    );
}

#[test]
fn a_chunk_is_padded_to_its_bucket() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    let key = kb(&rk);
    add_group(&a);
    add_row(&a, 1, 10, 0, None);
    let bytes = a
        .core
        .archive_chunk_build(4 << 20)
        .expect("build")
        .expect("chunk");
    let (chunk, len) = chunk_of(&a, &key, &bytes);
    assert_eq!(len, 64 * KIB, "a small chunk fills the 64 KiB bucket");
    assert!(chunk.pad.iter().all(|b| *b == 0), "the pad is zero");
    let (seq, _) = built(&bytes);
    a.core.archive_chunk_uploaded(seq).expect("uploaded");

    // Three 100 KiB envelopes under a 256 KiB budget: two fit, padded to the 256 KiB bucket.
    for seq in 2..=4 {
        add_row(&a, seq, 100 * KIB, 0, None);
    }
    let bytes = a
        .core
        .archive_chunk_build(256 * KIB)
        .expect("build")
        .expect("chunk");
    let (chunk, len) = chunk_of(&a, &key, &bytes);
    assert_eq!(len, 256 * KIB);
    assert_eq!(
        chunk.entries.iter().map(|e| e.seq).collect::<Vec<_>>(),
        vec![2, 3]
    );
    let (seq, _) = built(&bytes);
    a.core.archive_chunk_uploaded(seq).expect("uploaded");

    // Past 256 KiB of entries: the 1 MiB bucket.
    for seq in 5..=7 {
        add_row(&a, seq, 100 * KIB, 0, None);
    }
    let bytes = a
        .core
        .archive_chunk_build(4 << 20)
        .expect("build")
        .expect("chunk");
    let (chunk, len) = chunk_of(&a, &key, &bytes);
    assert_eq!(len, 1024 * KIB);
    assert_eq!(
        chunk.entries.iter().map(|e| e.seq).collect::<Vec<_>>(),
        vec![4, 5, 6, 7]
    );
}

#[test]
fn archived_rows_are_not_archived_again() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    let key = kb(&rk);
    add_group(&a);
    add_row(&a, 1, 10, 0, None);
    add_row(&a, 2, 10, 0, None);
    let first = a
        .core
        .archive_chunk_build(4 << 20)
        .expect("build")
        .expect("chunk");
    let (seq, _) = built(&first);
    assert_eq!(
        archived_flags(&a),
        vec![(1, 0), (2, 0)],
        "not before the upload"
    );
    assert_eq!(
        code(a.core.archive_chunk_uploaded(seq + 1)),
        "E_CORE_INPUT",
        "no chunk was built at that seq"
    );
    a.core.archive_chunk_uploaded(seq).expect("uploaded");
    assert_eq!(archived_flags(&a), vec![(1, 1), (2, 1)]);
    assert_eq!(a.core.archive_chunk_build(4 << 20).expect("build"), None);

    add_row(&a, 3, 10, 0, None);
    let next = a
        .core
        .archive_chunk_build(4 << 20)
        .expect("build")
        .expect("chunk");
    let (chunk, _) = chunk_of(&a, &key, &next);
    assert_eq!(chunk.chunk_seq, seq + 1, "a fresh chunk_seq");
    assert_eq!(
        chunk.entries.iter().map(|e| e.seq).collect::<Vec<_>>(),
        vec![3]
    );
}

#[test]
fn restored_rows_are_never_re_archived() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    let key = kb(&rk);
    add_group(&a);
    // A restored row (provenance 1) that a bug or a downgrade left un-archived.
    add_row(&a, 1, 10, 1, None);
    add_row(&a, 2, 10, 0, None);
    let bytes = a
        .core
        .archive_chunk_build(4 << 20)
        .expect("build")
        .expect("chunk");
    let (chunk, _) = chunk_of(&a, &key, &bytes);
    assert_eq!(
        chunk.entries.iter().map(|e| e.seq).collect::<Vec<_>>(),
        vec![2]
    );
    let (seq, _) = built(&bytes);
    a.core.archive_chunk_uploaded(seq).expect("uploaded");
    assert_eq!(a.core.archive_chunk_build(4 << 20).expect("build"), None);
}

// ---------------------------------------------------------------------------------------------
// The manifest.

fn chunk_list(entries: &[([u8; 16], u64, [u8; 32])]) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(entries.len());
    for (device, seq, blob) in entries {
        e.array(3).bytes(device).uint(*seq).bytes(blob);
    }
    e.into_vec()
}

/// `[version, stored]`.
fn staged(bytes: &[u8]) -> (u64, Vec<u8>) {
    decode_strict(bytes, |d| {
        d.array(2)?;
        Ok((d.uint()?, d.bytes()?.to_vec()))
    })
    .expect("[version, stored]")
}

fn sealed_objects(core: &Core) -> (Vec<u8>, Vec<u8>) {
    let sealed = core.core.sealed_objects().expect("sealed objects");
    decode_strict(&sealed, |d| {
        d.array(3)?;
        let root = d.bytes()?.to_vec();
        let state = d.bytes()?.to_vec();
        d.uint()?;
        Ok((root, state))
    })
    .expect("[root, state, uploaded]")
}

fn history(put_body: &[u8]) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(1).raw(put_body);
    e.into_vec()
}

#[test]
fn a_manifest_round_trips_and_is_signed_by_its_writer() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    let key = kb(&rk);
    let list = chunk_list(&[(a.device, 1, [9; 32])]);
    let stored = a.core.archive_manifest_seal(&list, 1).expect("seal");
    let plain = open(&key, MANIFEST_DOMAIN, &stored);
    let (signed, sig) = decode_strict(&plain, |d| {
        d.array(6)?;
        assert_eq!(d.uint()?, 2);
        let user: [u8; 16] = d.bytes_exact()?;
        let version = d.uint()?;
        let start = d.position();
        d.skip()?;
        let chunks = plain[start..d.position()].to_vec();
        let writer: [u8; 16] = d.bytes_exact()?;
        let sig: [u8; 64] = d.bytes_exact()?;
        let mut e = Encoder::new();
        e.array(5)
            .uint(2)
            .bytes(&user)
            .uint(version)
            .raw(&chunks)
            .bytes(&writer);
        assert_eq!(
            (user, version, chunks.clone(), writer),
            (a.user, 1, list.clone(), a.device)
        );
        let mut m = MANIFEST_DOMAIN.to_vec();
        m.extend_from_slice(e.as_slice());
        Ok((m, sig))
    })
    .expect("[v, user_id, version, chunks, writer_device, sig]");
    dsk_of(&a)
        .verify_strict(&signed, &Signature::from_bytes(&sig))
        .expect("the writer's DSK");
    assert_eq!(
        a.core.archive_manifest_open(&stored, 1).expect("open"),
        Some(list)
    );
    assert_eq!(
        code(a.core.archive_manifest_open(&stored, 2)),
        "E_CORE_INPUT",
        "the version must be the served one"
    );
}

#[test]
fn an_older_manifest_is_refused_by_the_floor() {
    let (mut a, _rk) = ready_core_with_key(0x42, "alice");
    let v1 = a
        .core
        .archive_manifest_seal(&chunk_list(&[(a.device, 1, [1; 32])]), 1)
        .expect("v1");
    let list2 = chunk_list(&[(a.device, 1, [1; 32]), (a.device, 2, [2; 32])]);
    let v2 = a.core.archive_manifest_seal(&list2, 2).expect("v2");
    assert_eq!(
        a.core.archive_manifest_open(&v2, 2).expect("v2"),
        Some(list2)
    );
    assert_eq!(
        code(a.core.archive_manifest_open(&v1, 1)),
        "E_CORE_ROLLBACK",
        "below the floor"
    );
    assert_eq!(
        a.core.archive_manifest_open(&v2, 2).expect("again"),
        None,
        "at the floor: nothing new"
    );
}

#[test]
fn a_writer_keeps_everyone_elses_entries() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    let mut b = enrolled_core(&a, &rk, NOW + 60);
    let put_v2 = b.core.device_list_body().expect("B's list");
    a.core
        .own_device_list_update(&history(&put_v2))
        .expect("A adopts v2");
    let by_b = chunk_list(&[(b.device, 1, [7; 32])]);
    let stored = b.core.archive_manifest_seal(&by_b, 1).expect("B seals");
    assert_eq!(
        code(
            b.core
                .archive_manifest_seal(&chunk_list(&[(a.device, 1, [1; 32])]), 1)
        ),
        "E_CORE_INPUT",
        "B cannot add A's chunk"
    );
    assert_eq!(
        a.core.archive_manifest_open(&stored, 1).expect("open"),
        Some(by_b.clone())
    );
    assert_eq!(
        code(
            a.core
                .archive_manifest_seal(&chunk_list(&[(a.device, 1, [1; 32])]), 2)
        ),
        "E_CORE_INPUT",
        "dropping B's chunk"
    );
    let mut altered = vec![(a.device, 1, [1; 32]), (b.device, 1, [6; 32])];
    altered.sort();
    assert_eq!(
        code(a.core.archive_manifest_seal(&chunk_list(&altered), 2)),
        "E_CORE_INPUT",
        "B's chunk with another blob_id"
    );
    let mut moved = vec![(a.device, 1, [1; 32]), (b.device, 2, [7; 32])];
    moved.sort();
    assert_eq!(
        code(a.core.archive_manifest_seal(&chunk_list(&moved), 2)),
        "E_CORE_INPUT",
        "B's chunk under another chunk_seq"
    );
    let mut both = vec![(a.device, 1, [1; 32]), (b.device, 1, [7; 32])];
    both.sort();
    a.core
        .archive_manifest_seal(&chunk_list(&both), 2)
        .expect("appending its own");
}

/// Review Focus 3: a manifest written by a device this device's accepted list revoked is refused,
/// though it opens and its signature verifies, and nothing moves.
#[test]
fn a_manifest_by_a_revoked_device_is_refused() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    let mut b = enrolled_core(&a, &rk, NOW + 60);
    let put_v2 = b.core.device_list_body().expect("B's list");
    a.core
        .own_device_list_update(&history(&put_v2))
        .expect("A adopts v2");
    let (root, state) = sealed_objects(&b);
    a.core
        .device_list_revoke(&rk, &root, &state, &put_v2, &b.device, NOW + 120)
        .expect("A revokes B");
    a.core.device_list_published().expect("published");

    let stored = b
        .core
        .archive_manifest_seal(&chunk_list(&[(b.device, 1, [7; 32])]), 1)
        .expect("B still seals");
    assert_eq!(
        code(a.core.archive_manifest_open(&stored, 1)),
        "E_CORE_WRITER_REVOKED"
    );
    // Nothing moved: A's own first manifest still opens above the (absent) floor.
    let own = a
        .core
        .archive_manifest_seal(&chunk_list(&[(a.device, 1, [1; 32])]), 1)
        .expect("A seals");
    assert!(
        a.core
            .archive_manifest_open(&own, 1)
            .expect("open")
            .is_some()
    );
}

#[test]
fn revoking_a_device_rewrites_the_manifest_keeping_its_chunks() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    let mut b = enrolled_core(&a, &rk, NOW + 60);
    let put_v2 = b.core.device_list_body().expect("B's list");
    a.core
        .own_device_list_update(&history(&put_v2))
        .expect("A adopts v2");
    let list = chunk_list(&[(b.device, 1, [7; 32]), (b.device, 2, [8; 32])]);
    let by_b = b.core.archive_manifest_seal(&list, 4).expect("B seals");
    assert_eq!(
        a.core.archive_manifest_open(&by_b, 4).expect("open"),
        Some(list.clone())
    );
    assert_eq!(a.core.archive_manifest_staged().expect("staged"), None);

    let (root, state) = sealed_objects(&b);
    a.core
        .device_list_revoke(&rk, &root, &state, &put_v2, &b.device, NOW + 120)
        .expect("A revokes B");
    a.core.device_list_published().expect("published");

    let (version, stored) = staged(
        &a.core
            .archive_manifest_staged()
            .expect("staged")
            .expect("the revoke staged a rewrite"),
    );
    assert_eq!(version, 5, "the held version + 1");
    // B's own manifest is now refused, and A's rewrite, keeping B's chunks, is accepted.
    assert_eq!(
        code(a.core.archive_manifest_open(&by_b, 4)),
        "E_CORE_WRITER_REVOKED"
    );
    assert_eq!(
        a.core.archive_manifest_open(&stored, 5).expect("open"),
        Some(list),
        "the revoked device's chunks stay, vouched for by A"
    );
    assert_eq!(
        a.core.archive_manifest_staged().expect("staged"),
        None,
        "cleared once accepted"
    );
}

#[test]
fn a_revoke_with_no_manifest_held_stages_nothing() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    let b = enrolled_core(&a, &rk, NOW + 60);
    let put_v2 = b.core.device_list_body().expect("B's list");
    a.core
        .own_device_list_update(&history(&put_v2))
        .expect("A adopts v2");
    let (root, state) = sealed_objects(&b);
    a.core
        .device_list_revoke(&rk, &root, &state, &put_v2, &b.device, NOW + 120)
        .expect("A revokes B");
    assert_eq!(a.core.archive_manifest_staged().expect("staged"), None);
}

#[test]
fn an_uploaded_staged_manifest_becomes_the_held_one() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    let mut b = enrolled_core(&a, &rk, NOW + 60);
    let put_v2 = b.core.device_list_body().expect("B's list");
    a.core
        .own_device_list_update(&history(&put_v2))
        .expect("A adopts v2");
    let list = chunk_list(&[(b.device, 1, [7; 32])]);
    let by_b = b.core.archive_manifest_seal(&list, 1).expect("B seals");
    a.core.archive_manifest_open(&by_b, 1).expect("open");
    let (root, state) = sealed_objects(&b);
    a.core
        .device_list_revoke(&rk, &root, &state, &put_v2, &b.device, NOW + 120)
        .expect("A revokes B");
    let (version, stored) = staged(&a.core.archive_manifest_staged().unwrap().unwrap());
    assert_eq!(
        code(a.core.archive_manifest_staged_uploaded(version + 1)),
        "E_CORE_INPUT"
    );
    a.core
        .archive_manifest_staged_uploaded(version)
        .expect("uploaded");
    assert_eq!(a.core.archive_manifest_staged().expect("staged"), None);
    assert_eq!(
        a.core
            .archive_manifest_open(&stored, version)
            .expect("open"),
        None,
        "the uploaded copy is the floor"
    );
}

// ---------------------------------------------------------------------------------------------
// Fix round 1 (rulings R44-R46 and the review's minors).

/// `[version, chunks]` of `archive_manifest_held`, the chunks as their CBOR bytes.
fn held_of(core: &Core) -> Option<(u64, Vec<u8>)> {
    let bytes = core.core.archive_manifest_held().expect("held")?;
    Some(
        decode_strict(&bytes, |d| {
            d.array(2)?;
            let version = d.uint()?;
            let start = d.position();
            d.skip()?;
            Ok((version, bytes[start..d.position()].to_vec()))
        })
        .expect("[version, chunks]"),
    )
}

/// Ruling R44: after the instance rolls the manifest back below this device's floor, a seal at the
/// served version + 1 still goes out, its confirmation moves nothing, and the floor moves only once
/// a write lands above it.
#[test]
fn a_rolled_back_server_is_climbed_back() {
    let (mut a, _rk) = ready_core_with_key(0x42, "alice");
    let list = chunk_list(&[(a.device, 1, [1; 32])]);
    let v2 = a.core.archive_manifest_seal(&list, 2).expect("v2");
    let v5 = a.core.archive_manifest_seal(&list, 5).expect("v5");
    assert_eq!(
        a.core.archive_manifest_open(&v5, 5).expect("v5"),
        Some(list.clone())
    );
    // The instance now serves v2.
    assert_eq!(
        code(a.core.archive_manifest_open(&v2, 2)),
        "E_CORE_ROLLBACK"
    );
    let more = chunk_list(&[(a.device, 1, [1; 32]), (a.device, 2, [2; 32])]);
    let v3 = a
        .core
        .archive_manifest_seal(&more, 3)
        .expect("a seal at served + 1");
    a.core
        .archive_manifest_staged_uploaded(3)
        .expect("confirmed");
    assert_eq!(
        held_of(&a),
        Some((5, list)),
        "below the floor: nothing moves"
    );
    assert_eq!(a.core.archive_manifest_staged().expect("staged"), None);
    assert_eq!(
        code(a.core.archive_manifest_open(&v3, 3)),
        "E_CORE_ROLLBACK"
    );
    // Writes go on until one lands above the floor.
    a.core.archive_manifest_seal(&more, 4).expect("v4");
    a.core
        .archive_manifest_staged_uploaded(4)
        .expect("v4 stored");
    assert_eq!(held_of(&a).map(|h| h.0), Some(5));
    let v6 = a.core.archive_manifest_seal(&more, 6).expect("v6");
    a.core
        .archive_manifest_staged_uploaded(6)
        .expect("v6 stored");
    assert_eq!(held_of(&a), Some((6, more)));
    assert_eq!(
        a.core.archive_manifest_open(&v6, 6).expect("v6"),
        None,
        "at the floor"
    );
}

/// Ruling R45: the held list is readable, and a manifest its revoked writer left on the instance is
/// replaced by restaging the held list at the served version + 1.
#[test]
fn the_held_list_is_readable_and_restaged_over_a_revoked_writer() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    let mut b = enrolled_core(&a, &rk, NOW + 60);
    assert_eq!(held_of(&a), None);
    assert_eq!(
        code(a.core.archive_manifest_restage(1)),
        "E_CORE_STATE",
        "nothing held"
    );
    let put_v2 = b.core.device_list_body().expect("B's list");
    a.core
        .own_device_list_update(&history(&put_v2))
        .expect("A adopts v2");
    let list = chunk_list(&[(b.device, 1, [7; 32])]);
    let v1 = b.core.archive_manifest_seal(&list, 1).expect("B seals v1");
    a.core.archive_manifest_open(&v1, 1).expect("A takes v1");
    assert_eq!(held_of(&a), Some((1, list.clone())));
    let (root, state) = sealed_objects(&b);
    a.core
        .device_list_revoke(&rk, &root, &state, &put_v2, &b.device, NOW + 120)
        .expect("A revokes B");
    a.core.device_list_published().expect("published");
    // B, revoked, writes v2 before A's rewrite lands.
    let by_b = b.core.archive_manifest_seal(&list, 2).expect("B seals v2");
    assert_eq!(
        code(a.core.archive_manifest_open(&by_b, 2)),
        "E_CORE_WRITER_REVOKED"
    );
    let (version, stored) = staged(&a.core.archive_manifest_restage(2).expect("restage"));
    assert_eq!(version, 3);
    assert_eq!(
        staged(
            &a.core
                .archive_manifest_staged()
                .expect("staged")
                .expect("staged")
        ),
        (version, stored.clone())
    );
    assert_eq!(
        a.core.archive_manifest_open(&stored, 3).expect("open"),
        Some(list),
        "A's restaged copy, keeping B's chunks, is accepted"
    );
    assert_eq!(a.core.archive_manifest_staged().expect("staged"), None);
}

/// Envelope lengths that put a chunk's plaintext, less its pad element, 25 bytes short of 4 MiB,
/// where no pad of any CBOR head length fits exactly. A one-entry chunk holds 87 bytes besides
/// its entry; a two-entry chunk with a 10-byte first envelope (an 87-byte entry) holds 174. Each
/// entry with a 5-byte envelope head holds 81 bytes besides its envelope.
const GAP_ALONE: usize = (4 << 20) - 25 - 87 - 81;
const GAP_SECOND: usize = (4 << 20) - 25 - 174 - 81;

/// Review M1: a selection whose total has no exact pad leaves its last row for the next chunk,
/// which then fills the 4 MiB bucket.
#[test]
fn a_chunk_in_a_pad_gap_waits_and_fills_the_4_mib_bucket() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    let key = kb(&rk);
    add_group(&a);
    add_row(&a, 1, 10, 0, None);
    add_row(&a, 2, GAP_SECOND, 0, None);
    let bytes = a
        .core
        .archive_chunk_build(4 << 20)
        .expect("build")
        .expect("chunk");
    let (chunk, len) = chunk_of(&a, &key, &bytes);
    assert_eq!(
        chunk.entries.iter().map(|e| e.seq).collect::<Vec<_>>(),
        vec![1]
    );
    assert_eq!(len, 64 * KIB);
    a.core
        .archive_chunk_uploaded(built(&bytes).0)
        .expect("uploaded");
    let bytes = a
        .core
        .archive_chunk_build(4 << 20)
        .expect("build")
        .expect("chunk");
    let (chunk, len) = chunk_of(&a, &key, &bytes);
    assert_eq!(
        chunk.entries.iter().map(|e| e.seq).collect::<Vec<_>>(),
        vec![2]
    );
    assert_eq!(len, 4 << 20);
}

/// Review M1: a single row with no exact pad in any bucket is a limit, not an empty archive.
#[test]
fn a_single_row_with_no_exact_pad_is_a_limit() {
    let (mut a, _rk) = ready_core_with_key(0x42, "alice");
    add_group(&a);
    add_row(&a, 1, GAP_ALONE, 0, None);
    assert_eq!(code(a.core.archive_chunk_build(4 << 20)), "E_CORE_LIMIT");
}

/// Review M3 (ruling R46): the rows of a built chunk are kept in the store, so its confirmation
/// marks them after a restart.
#[test]
fn a_built_chunk_is_confirmed_after_a_restart() {
    let (mut a, _rk) = ready_core_with_key(0x42, "alice");
    add_group(&a);
    add_row(&a, 1, 10, 0, None);
    let (seq, _) = built(
        &a.core
            .archive_chunk_build(4 << 20)
            .expect("build")
            .expect("chunk"),
    );
    let Core { core, probe, .. } = a;
    drop(core);
    let mut reopened = dilla_core::client::ClientCore::open(probe.clone()).expect("reopen");
    reopened
        .archive_chunk_uploaded(seq)
        .expect("confirmed after a restart");
    assert_eq!(reopened.archive_chunk_build(4 << 20).expect("build"), None);
}

/// Review M4: a malformed held manifest never blocks a revocation: it is dropped and nothing is
/// staged.
#[test]
fn a_malformed_held_manifest_never_blocks_a_revoke() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    let b = enrolled_core(&a, &rk, NOW + 60);
    let put_v2 = b.core.device_list_body().expect("B's list");
    a.core
        .own_device_list_update(&history(&put_v2))
        .expect("A adopts v2");
    a.probe
        .lock()
        .expect("lock")
        .execute(
            "INSERT INTO app_meta (k, v) VALUES ('archive_manifest', x'ff')",
            [],
        )
        .expect("a malformed record");
    let (root, state) = sealed_objects(&b);
    a.core
        .device_list_revoke(&rk, &root, &state, &put_v2, &b.device, NOW + 120)
        .expect("the revoke succeeds");
    assert_eq!(a.core.archive_manifest_staged().expect("staged"), None);
    assert_eq!(held_of(&a), None, "the malformed record is dropped");
}

/// Review M6: a manifest past the kind-3 cap is refused before it is uploaded.
#[test]
fn a_manifest_past_the_cap_is_a_limit() {
    let (mut a, _rk) = ready_core_with_key(0x42, "alice");
    let entries: Vec<_> = (1..=20_000u64).map(|s| (a.device, s, [3; 32])).collect();
    assert_eq!(
        code(a.core.archive_manifest_seal(&chunk_list(&entries), 1)),
        "E_CORE_LIMIT"
    );
    let fewer: Vec<_> = (1..=1_000u64).map(|s| (a.device, s, [3; 32])).collect();
    a.core
        .archive_manifest_seal(&chunk_list(&fewer), 1)
        .expect("under the cap");
}
