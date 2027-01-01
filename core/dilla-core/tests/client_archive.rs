// Native only: every test opens a real SQLite connection through rusqlite.
#![cfg(not(target_arch = "wasm32"))]

//! Part C wave 3, Task 12: the device-signed archive chunks and manifest (protocol/06 § Archive):
//! the chunk cursor over `app_messages`, provenance, the bucket padding, the manifest's writer check
//! against the newest own device list this device accepted, its floor, and the revoke rewrite.

use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
use dilla_core::cbor::{Encoder, decode_strict};
use dilla_core::client::{ClientCore, ClientError, RemovalFeedEntry};
use dilla_core::envelope::{Envelope, EnvelopeType};
use dilla_core::identity::{k_backup, recovery_key_from_base32, sha256};
use dilla_core::ids::DeviceId;
use ed25519_dalek::{Signature, VerifyingKey};

mod archive_support;
mod client_support;
use archive_support::archives;
use client_support::{
    Core, GROUP as MLS_GROUP, INSTANCE, INSTANCE_SIGNER_PUB, Instance, NO_HITS, NOW, RawPeer,
    Relay, account_kind_attestation, activity, alice_and_bob_trusted, attachment, code,
    enrolled_core, fold_envelope, ingest_list_body, list_of, ready_core, ready_core_with_key,
    search_page, sec_entry, sec_ingest, sec_next,
};

/// SHA-256 of the staged manifest's stored bytes: what a client hashes over the object it PUT.
fn staged_digest(core: &ClientCore) -> [u8; 32] {
    let staged = core
        .archive_manifest_staged()
        .expect("staged")
        .expect("a staged manifest");
    let stored = decode_strict(&staged, |d| {
        d.array(2)?;
        d.uint()?;
        Ok(d.bytes()?.to_vec())
    })
    .expect("[version, stored]");
    sha256(&stored)
}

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
    sender_user: Option<[u8; 16]>,
    sender_device: [u8; 16],
    recv_ts: u64,
    envelope: Option<Vec<u8>>,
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
                sender_user: d.opt_bytes_exact()?,
                sender_device: d.bytes_exact()?,
                recv_ts: d.uint()?,
                envelope: d.opt_bytes()?.map(<[u8]>::to_vec),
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
                sender_user: Some(PEER),
                sender_device: PEER_DEVICE,
                recv_ts: 1_001,
                envelope: Some(vec![1; 40]),
                provenance: 0,
                shared_by: None,
            },
            Entry {
                group_id: GROUP,
                channel_id: CHANNEL,
                epoch: 3,
                seq: 2,
                sender_user: Some(PEER),
                sender_device: PEER_DEVICE,
                recv_ts: 1_002,
                envelope: Some(vec![2; 50]),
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

/// Ruling R59: the writer uploads once 1 MiB of entries waits. `archive_pending_bytes` is the encoded size of every
/// entry the next chunks would carry (content and deletion entries, without the list head), and nothing once archived.
#[test]
fn pending_bytes_are_the_entries_a_chunk_would_carry() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    let key = kb(&rk);
    add_group(&a);
    assert_eq!(a.core.archive_pending_bytes().expect("pending"), 0);
    add_row(&a, 1, 10, 0, None);
    add_row(&a, 2, 300, 2, Some(SHARER));
    add_row(&a, 3, 70_000, 0, None);
    add_row(&a, 4, 10, 0, None);
    a.probe
        .lock()
        .expect("lock")
        .execute(
            "UPDATE app_messages SET status = 2, envelope = NULL WHERE seq = 4",
            [],
        )
        .expect("a deletion");
    let pending = a.core.archive_pending_bytes().expect("pending");
    let built_bytes = a
        .core
        .archive_chunk_build(4 << 20)
        .expect("build")
        .expect("chunk");
    let (chunk, _) = chunk_of(&a, &key, &built_bytes);
    assert_eq!(chunk.entries.len(), 4);
    assert_eq!(
        pending,
        chunk.entries_raw.len() as u64 - 1,
        "the entries, less the list head"
    );
    assert_eq!(
        a.core.archive_pending_bytes().expect("pending"),
        pending,
        "built is not archived"
    );
    a.core
        .archive_chunk_uploaded(chunk.chunk_seq)
        .expect("uploaded");
    assert_eq!(a.core.archive_pending_bytes().expect("pending"), 0);
}

/// An edit without its message waits: it is in no chunk and does not count as waiting bytes, so the writer is not due
/// for it. It goes with the message once that is here.
#[test]
fn an_edit_waits_for_its_message_before_it_is_archived() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    let key = kb(&rk);
    add_group(&a);
    let sender = (PEER, PEER_DEVICE);
    let edit = env(2, EnvelopeType::Edit, Some(1), "edited comet");
    put_message(&a, &GROUP, 2, sender, &edit, 0, None);
    assert_eq!(a.core.archive_pending_bytes().expect("pending"), 0);
    assert_eq!(a.core.archive_chunk_build(4 << 20).expect("build"), None);

    let message = env(1, EnvelopeType::Message, None, "first comet");
    put_message(&a, &GROUP, 1, sender, &message, 0, None);
    let pending = a.core.archive_pending_bytes().expect("pending");
    let bytes = a
        .core
        .archive_chunk_build(4 << 20)
        .expect("build")
        .expect("a chunk");
    let (chunk, _) = chunk_of(&a, &key, &bytes);
    assert_eq!(
        chunk.entries.iter().map(|e| e.seq).collect::<Vec<_>>(),
        [1, 2]
    );
    assert_eq!(
        pending,
        chunk.entries_raw.len() as u64 - 1,
        "the entries, less the list head"
    );
}

/// Newer rows are archived while the edit waits, and then the message comes from the archive: the edit is not passed by.
#[test]
fn an_edit_that_waited_is_archived_after_newer_rows() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    let key = kb(&rk);
    add_group(&a);
    let sender = (PEER, PEER_DEVICE);
    let edit = env(2, EnvelopeType::Edit, Some(1), "edited comet");
    put_message(&a, &GROUP, 2, sender, &edit, 0, None);
    let newer = env(3, EnvelopeType::Message, None, "newer comet");
    put_message(&a, &GROUP, 3, sender, &newer, 0, None);
    Writer::new().chunk(&mut a);
    assert_eq!(a.core.archive_pending_bytes().expect("pending"), 0);

    let message = env(1, EnvelopeType::Message, None, "first comet");
    put_message(&a, &GROUP, 1, sender, &message, 1, None);
    let bytes = a
        .core
        .archive_chunk_build(4 << 20)
        .expect("build")
        .expect("a chunk");
    let (chunk, _) = chunk_of(&a, &key, &bytes);
    let taken: Vec<u64> = chunk.entries.iter().map(|e| e.seq).collect();
    assert_eq!(taken, [2]);
}

/// The message at seq 1 was removed before this device read it, seq 2 is a shared copy of its edit, and seq 3 is a live
/// repeat of the message, which the less trusted edit does not show to be one (ruling R52). An edit below a message is no
/// edit of it: it waits, and the repeat goes alone.
#[test]
fn an_edit_of_a_removed_message_waits_beside_a_live_repeat() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    let key = kb(&rk);
    add_group(&a);
    let sender = (PEER, PEER_DEVICE);
    put_deleted_marker(&a, 1);
    let edit = env(2, EnvelopeType::Edit, Some(1), "edited comet");
    put_message(&a, &GROUP, 2, sender, &edit, 2, Some(SHARER));
    let repeat = env(1, EnvelopeType::Message, None, "first comet");
    put_message(&a, &GROUP, 3, sender, &repeat, 0, None);
    let bytes = a
        .core
        .archive_chunk_build(4 << 20)
        .expect("build")
        .expect("a chunk");
    let (chunk, _) = chunk_of(&a, &key, &bytes);
    let taken: Vec<(u64, bool)> = chunk
        .entries
        .iter()
        .map(|e| (e.seq, e.envelope.is_some()))
        .collect();
    assert_eq!(taken, [(1, false), (3, true)]);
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
    assert!(a.core.archive_manifest_open(&v1, 1).expect("v1").is_some());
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
    let by_b = b.core.archive_manifest_seal(&list, 1).expect("B seals");
    assert_eq!(
        a.core.archive_manifest_open(&by_b, 1).expect("open"),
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
    assert_eq!(version, 2, "the held version + 1");
    // B's own manifest is now refused, and A's rewrite, keeping B's chunks, is accepted.
    assert_eq!(
        code(a.core.archive_manifest_open(&by_b, 1)),
        "E_CORE_WRITER_REVOKED"
    );
    assert_eq!(
        a.core.archive_manifest_open(&stored, 2).expect("open"),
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
    let digest = sha256(&stored);
    assert_eq!(
        code(
            a.core
                .archive_manifest_staged_uploaded(version + 1, &digest)
        ),
        "E_CORE_STATE"
    );
    a.core
        .archive_manifest_staged_uploaded(version, &digest)
        .expect("uploaded");
    assert_eq!(
        code(a.core.archive_manifest_staged_uploaded(version, &digest)),
        "E_CORE_INPUT",
        "nothing staged any more"
    );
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
    let v1 = a.core.archive_manifest_seal(&list, 1).expect("v1");
    a.core.archive_manifest_open(&v1, 1).expect("v1");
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
        .archive_manifest_staged_uploaded(3, &staged_digest(&a.core))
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
        .archive_manifest_staged_uploaded(4, &staged_digest(&a.core))
        .expect("v4 stored");
    assert_eq!(held_of(&a).map(|h| h.0), Some(5));
    let v6 = a.core.archive_manifest_seal(&more, 6).expect("v6");
    a.core
        .archive_manifest_staged_uploaded(6, &staged_digest(&a.core))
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
    b.core.archive_manifest_open(&v1, 1).expect("B takes v1");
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
    let mut reopened = ClientCore::open(probe.clone()).expect("reopen");
    assert_eq!(
        reopened.archive_chunk_pending().expect("pending"),
        Some(seq),
        "the pending chunk is found after a restart"
    );
    reopened
        .archive_chunk_uploaded(seq)
        .expect("confirmed after a restart");
    assert_eq!(reopened.archive_chunk_pending().expect("pending"), None);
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

// ---------------------------------------------------------------------------------------------
// Fix round 2 (ruling R48 and the re-review).

/// A: with no manifest held, only the first write (version 1, `If-None-Match: *`) is sealed. A
/// higher version names a manifest this device never took, whose other entries it would drop.
#[test]
fn a_device_holding_nothing_cannot_replace_an_existing_manifest() {
    let (mut a, _rk) = ready_core_with_key(0x42, "alice");
    let list = chunk_list(&[(a.device, 1, [1; 32])]);
    assert_eq!(code(a.core.archive_manifest_seal(&list, 2)), "E_CORE_STATE");
    assert_eq!(a.core.archive_manifest_staged().expect("staged"), None);
    a.core
        .archive_manifest_seal(&list, 1)
        .expect("the first write");
}

fn put_meta(core: &Core, key: &str, value: rusqlite::types::Value) {
    core.probe
        .lock()
        .expect("lock")
        .execute(
            "INSERT INTO app_meta (k, v) VALUES (?1, ?2) ON CONFLICT (k) DO UPDATE SET v = excluded.v",
            rusqlite::params![key, value],
        )
        .expect("meta row");
}

fn meta_value(core: &Core, key: &str) -> Option<rusqlite::types::Value> {
    use rusqlite::OptionalExtension;
    core.probe
        .lock()
        .expect("lock")
        .query_row("SELECT v FROM app_meta WHERE k = ?1", [key], |r| r.get(0))
        .optional()
        .expect("meta")
}

/// `[version, chunks]`, the held record's encoding.
fn held_record(version: u64, chunks: &[u8]) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(2).uint(version).raw(chunks);
    e.into_vec()
}

/// A, B and B's list adopted by A, for the revocation tests: `(a, b, rk, put_v2)`.
fn pair() -> (Core, Core, String, Vec<u8>) {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    let b = enrolled_core(&a, &rk, NOW + 60);
    let put_v2 = b.core.device_list_body().expect("B's list");
    a.core
        .own_device_list_update(&history(&put_v2))
        .expect("A adopts v2");
    (a, b, rk, put_v2)
}

fn revoke(a: &mut Core, b: &Core, rk: &str, put_v2: &[u8]) -> Result<Vec<u8>, ClientError> {
    let (root, state) = sealed_objects(b);
    a.core
        .device_list_revoke(rk, &root, &state, put_v2, &b.device, NOW + 120)
}

/// B (ruling R48): a held list whose rewrite at version + 1 passes the instance's cap never stops a
/// revocation. Version 23 seals to exactly the cap; version 24 needs one byte more.
#[test]
fn a_held_list_at_the_cap_edge_still_revokes() {
    let (mut a, b, rk, put_v2) = pair();
    // Stored = 36 + plaintext; plaintext = 102 + the version's length + the chunk list. Chunk entries
    // are 54 bytes with a 2-byte chunk_seq (24..=255) and 55 with a 3-byte one; the list's head is 3.
    let mut entries: Vec<_> = (24..=45u64).map(|s| (a.device, s, [5; 32])).collect();
    entries.extend((256..256 + 19_042u64).map(|s| (a.device, s, [5; 32])));
    let list = chunk_list(&entries);
    assert_eq!(list.len(), (1 << 20) + 64 - 36 - 102 - 1);
    put_meta(
        &a,
        "archive_manifest",
        rusqlite::types::Value::Blob(held_record(23, &list)),
    );
    revoke(&mut a, &b, &rk, &put_v2).expect("the revoke commits");
    assert_eq!(a.core.archive_manifest_staged().expect("staged"), None);
    assert_eq!(held_of(&a), Some((23, list.clone())), "the floor is kept");
    assert_eq!(
        code(a.core.archive_manifest_seal(&list, 24)),
        "E_CORE_LIMIT",
        "version 24 passes the cap"
    );
    a.core
        .archive_manifest_seal(&list, 23)
        .expect("version 23 fits exactly");
}

/// B and C (ruling R48): a held version with no successor keeps the record and stages nothing.
#[test]
fn a_held_version_with_no_successor_still_revokes_and_is_kept() {
    let (mut a, b, rk, put_v2) = pair();
    let list = chunk_list(&[(a.device, 1, [1; 32])]);
    let record = held_record(i64::MAX as u64, &list);
    put_meta(
        &a,
        "archive_manifest",
        rusqlite::types::Value::Blob(record.clone()),
    );
    revoke(&mut a, &b, &rk, &put_v2).expect("the revoke commits");
    assert_eq!(a.core.archive_manifest_staged().expect("staged"), None);
    assert_eq!(
        meta_value(&a, "archive_manifest"),
        Some(rusqlite::types::Value::Blob(record))
    );
}

/// C (ruling R48): a storage fault reading the held record fails the revocation and deletes
/// nothing. The fault is a held value of the wrong SQL type, which the BLOB read refuses.
#[test]
fn a_storage_fault_reading_the_held_manifest_never_deletes_it() {
    let (mut a, b, rk, put_v2) = pair();
    put_meta(&a, "archive_manifest", rusqlite::types::Value::Integer(5));
    assert_eq!(code(revoke(&mut a, &b, &rk, &put_v2)), "E_CORE_STORAGE");
    assert_eq!(
        meta_value(&a, "archive_manifest"),
        Some(rusqlite::types::Value::Integer(5))
    );
}

/// C (ruling R48): a restage goes at most one rollback episode (1024 versions) past the held
/// version, and never to a version with no successor.
#[test]
fn a_restage_is_bounded_by_one_rollback_episode() {
    let (mut a, _rk) = ready_core_with_key(0x42, "alice");
    let list = chunk_list(&[(a.device, 1, [1; 32])]);
    let v1 = a.core.archive_manifest_seal(&list, 1).expect("v1");
    a.core.archive_manifest_open(&v1, 1).expect("v1");
    assert_eq!(
        code(a.core.archive_manifest_restage(1 + 1025)),
        "E_CORE_LIMIT"
    );
    assert_eq!(
        code(a.core.archive_manifest_restage(i64::MAX as u64)),
        "E_CORE_LIMIT"
    );
    let (version, _) = staged(&a.core.archive_manifest_restage(1 + 1024).expect("within"));
    assert_eq!(version, 1026);
}

/// D: one staged slot serves the seal and the revocation, so a confirmation names the exact object
/// uploaded. A seal at v2 carrying chunk X, then a revocation restaging v2 without X: confirming the
/// seal's bytes is refused and leaves the revocation's copy staged.
#[test]
fn a_confirmation_names_the_exact_staged_object() {
    let (mut a, b, rk, put_v2) = pair();
    let base = chunk_list(&[(a.device, 1, [1; 32])]);
    let v1 = a.core.archive_manifest_seal(&base, 1).expect("v1");
    a.core.archive_manifest_open(&v1, 1).expect("v1");
    let with_x = chunk_list(&[(a.device, 1, [1; 32]), (a.device, 2, [2; 32])]);
    let sealed = a
        .core
        .archive_manifest_seal(&with_x, 2)
        .expect("seal v2 with X");
    revoke(&mut a, &b, &rk, &put_v2).expect("revoke");
    let (version, restaged) = staged(&a.core.archive_manifest_staged().unwrap().unwrap());
    assert_eq!(version, 2);
    assert_ne!(restaged, sealed);
    assert_eq!(
        code(a.core.archive_manifest_staged_uploaded(2, &sha256(&sealed))),
        "E_CORE_STATE"
    );
    assert_eq!(held_of(&a).map(|h| h.0), Some(1), "nothing moved");
    assert_eq!(
        staged(&a.core.archive_manifest_staged().unwrap().unwrap()),
        (2, restaged.clone()),
        "the revocation's copy stays staged"
    );
    a.core
        .archive_manifest_staged_uploaded(2, &sha256(&restaged))
        .expect("the uploaded copy");
    assert_eq!(held_of(&a), Some((2, base)));
}

// ---------------------------------------------------------------------------------------------
// Task 13: the restore import (protocol/06 § Restore).

fn env(id: u8, kind: EnvelopeType, reply_to: Option<u8>, body: &str) -> Envelope {
    fold_envelope([id; 16], kind, reply_to.map(|r| [r; 16]), body)
}

/// One shown row of `group` at `seq` from `sender`, carrying `envelope`, as a live or shared row is
/// stored.
fn put_message(
    core: &Core,
    group: &[u8; 16],
    seq: u64,
    sender: ([u8; 16], [u8; 16]),
    envelope: &Envelope,
    provenance: u8,
    shared_by: Option<[u8; 16]>,
) {
    core.probe
        .lock()
        .expect("lock")
        .execute(
            "INSERT INTO app_messages (group_id, seq, epoch, recv_ts, status, sender_user, \
             sender_device, msg_id, type, reply_to, body, envelope, franking_tag, provenance, \
             shared_by) VALUES (?1, ?2, 3, ?3, 0, ?4, ?5, ?6, ?7, ?8, ?9, ?10, x'00', ?11, ?12)",
            rusqlite::params![
                group.as_slice(),
                seq as i64,
                (1_000 + seq) as i64,
                sender.0.as_slice(),
                sender.1.as_slice(),
                envelope.msg_id.as_bytes().as_slice(),
                envelope.kind.as_u8(),
                envelope.reply_to.as_ref().map(|r| r.as_bytes().to_vec()),
                envelope.body,
                envelope.encode().expect("envelope"),
                provenance,
                shared_by.as_ref().map(<[u8; 16]>::as_slice),
            ],
        )
        .expect("message row");
}

fn drop_message(core: &Core, group: &[u8; 16], seq: u64) {
    core.probe
        .lock()
        .expect("lock")
        .execute(
            "DELETE FROM app_messages WHERE group_id = ?1 AND seq = ?2",
            rusqlite::params![group.as_slice(), seq as i64],
        )
        .expect("delete");
}

/// The chunks one device wrote and the manifest listing them, held by that device.
struct Writer {
    list: Vec<([u8; 16], u64, [u8; 32])>,
    version: u64,
    manifest: Vec<u8>,
}

impl Writer {
    fn new() -> Self {
        Writer {
            list: Vec::new(),
            version: 0,
            manifest: Vec::new(),
        }
    }

    /// Lists `list` in the next manifest version, held by `core`.
    fn publish(&mut self, core: &mut Core) {
        self.version += 1;
        let manifest = core
            .core
            .archive_manifest_seal(&chunk_list(&self.list), self.version)
            .expect("seal");
        core.core
            .archive_manifest_staged_uploaded(self.version, &sha256(&manifest))
            .expect("held");
        self.manifest = manifest;
    }

    /// Builds the next chunk from the rows waiting, lists it and confirms both: `(stored, blob_id)`.
    fn chunk(&mut self, core: &mut Core) -> (Vec<u8>, [u8; 32]) {
        let (seq, stored) = built(
            &core
                .core
                .archive_chunk_build(4 << 20)
                .expect("build")
                .expect("a chunk"),
        );
        let blob = sha256(&stored);
        self.list.push((core.device, seq, blob));
        self.list.sort_unstable();
        self.publish(core);
        core.core.archive_chunk_uploaded(seq).expect("uploaded");
        (stored, blob)
    }
}

/// `[imported, skipped, unheld_group, gap]`, the gap `[device_id, chunk_seq]` or null.
type Outcome = (u64, u64, u64, Option<([u8; 16], u64)>);

fn import(core: &mut Core, stored: &[u8], blob: &[u8; 32]) -> Outcome {
    import_waiting(core, stored, blob).0
}

/// The channels of the entries counted in `unheld_group`, each with the newest `recv_ts` among them.
type Waiting = Vec<([u8; 16], u64)>;

/// [`import`] with the result's fifth element, `waiting` (protocol/06 § Restore, "Importing a chunk"). A result of four
/// elements (no `waiting`) answers `None` for it.
fn import_waiting(core: &mut Core, stored: &[u8], blob: &[u8; 32]) -> (Outcome, Option<Waiting>) {
    let bytes = core.core.archive_import(stored, blob).expect("import");
    decode_strict(&bytes, |d| {
        let n = d.array_len()?;
        let imported = d.uint()?;
        let skipped = d.uint()?;
        let unheld = d.uint()?;
        let gap = if d.try_null()? {
            None
        } else {
            d.array(2)?;
            Some((d.bytes_exact()?, d.uint()?))
        };
        let waiting = if n == 5 {
            let m = d.array_len()?;
            let mut w = Vec::with_capacity(m);
            for _ in 0..m {
                d.array(2)?;
                w.push((d.bytes_exact()?, d.uint()?));
            }
            Some(w)
        } else {
            None
        };
        Ok(((imported, skipped, unheld, gap), waiting))
    })
    .expect("[imported, skipped, unheld_group, gap, waiting]")
}

#[derive(Debug, PartialEq)]
struct Held {
    status: i64,
    reason: String,
    body: String,
    provenance: i64,
    shared_by: Option<[u8; 16]>,
    archived: i64,
    sig_key: Option<Vec<u8>>,
    mention: i64,
}

fn held_row(core: &Core, group: &[u8; 16], seq: u64) -> Option<Held> {
    use rusqlite::OptionalExtension;
    core.probe
        .lock()
        .expect("lock")
        .query_row(
            "SELECT status, reason, COALESCE(edit_body, body), provenance, shared_by, archived, \
             sender_sig_key, mention FROM app_messages WHERE group_id = ?1 AND seq = ?2",
            rusqlite::params![group.as_slice(), seq as i64],
            |r| {
                Ok(Held {
                    status: r.get(0)?,
                    reason: r.get(1)?,
                    body: r.get(2)?,
                    provenance: r.get(3)?,
                    shared_by: r.get(4)?,
                    archived: r.get(5)?,
                    sig_key: r.get(6)?,
                    mention: r.get(7)?,
                })
            },
        )
        .optional()
        .expect("row")
}

/// The restoring device: a second device of `a`'s account that holds `w`'s manifest and the group.
fn restorer(a: &Core, rk: &str, w: &Writer) -> Core {
    let mut b = enrolled_core(a, rk, NOW + 60);
    add_group(&b);
    b.core
        .archive_manifest_open(&w.manifest, w.version)
        .expect("open")
        .expect("taken");
    b
}

fn mention_of(user: &[u8; 16]) -> String {
    let hex: String = user.iter().map(|b| format!("{b:02x}")).collect();
    format!("<@{hex}>")
}

#[test]
fn restoring_fills_an_empty_store() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    add_group(&a);
    let body = format!("first comet {}", mention_of(&a.user));
    let sender = (PEER, PEER_DEVICE);
    put_message(
        &a,
        &GROUP,
        1,
        sender,
        &env(1, EnvelopeType::Message, None, &body),
        0,
        None,
    );
    let second = env(2, EnvelopeType::Message, None, "second comet");
    put_message(&a, &GROUP, 2, sender, &second, 2, Some(SHARER));
    let mut w = Writer::new();
    let (stored, blob) = w.chunk(&mut a);
    let mut b = restorer(&a, &rk, &w);
    b.probe
        .lock()
        .expect("lock")
        .execute("UPDATE app_groups SET state = 2", [])
        .expect("joined");
    assert_eq!(import(&mut b, &stored, &blob), (2, 0, 0, None));
    let first = held_row(&b, &GROUP, 1).expect("restored");
    assert_eq!(
        (
            first.status,
            first.body.as_str(),
            first.provenance,
            first.shared_by,
            first.archived
        ),
        (0, body.as_str(), 1, None, 1),
        "your archive, never archived again"
    );
    let second = held_row(&b, &GROUP, 2).expect("restored");
    assert_eq!(
        (
            second.status,
            second.provenance,
            second.shared_by,
            second.archived
        ),
        (0, 2, Some(SHARER), 1),
        "shared history stays shared"
    );
    assert_eq!(
        (&first.sig_key, &second.sig_key),
        (&None, &None),
        "no leaf vouches for them"
    );
    let bodies: Vec<String> = b.timeline(&GROUP).into_iter().map(|r| r.body).collect();
    assert!(bodies.contains(&body) && bodies.contains(&"second comet".to_owned()));
    assert_ne!(
        b.core
            .search(2, None, None, "second comet", None, 50)
            .expect("search"),
        NO_HITS,
        "restored rows are searchable"
    );
    // Review Focus 4: history is not new. No unread, no mention.
    assert_eq!(first.mention, 0);
    let row = activity(&b.core)
        .into_iter()
        .find(|r| r.group_id == GROUP)
        .expect("the group's activity");
    assert_eq!((row.unread, row.mentions, row.last_seq), (0, 0, 0));
    assert_eq!(b.core.archive_chunk_build(4 << 20).expect("build"), None);
    // The same chunk again (a repeated download) changes nothing.
    assert_eq!(import(&mut b, &stored, &blob), (0, 2, 0, None));
}

/// Ruling R56: a timeline row carries its provenance and sharer, so the UI can say "From your archive" (1) or name
/// who shared it (2); a live row says 0.
#[test]
fn a_timeline_row_carries_its_provenance() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    add_group(&a);
    let sender = (PEER, PEER_DEVICE);
    put_message(
        &a,
        &GROUP,
        1,
        sender,
        &env(1, EnvelopeType::Message, None, "lived"),
        0,
        None,
    );
    put_message(
        &a,
        &GROUP,
        2,
        sender,
        &env(2, EnvelopeType::Message, None, "shared"),
        2,
        Some(SHARER),
    );
    let live: Vec<(u64, u64, Option<[u8; 16]>)> = a
        .timeline(&GROUP)
        .into_iter()
        .map(|r| (r.seq, r.provenance, r.shared_by))
        .collect();
    assert_eq!(live, vec![(1, 0, None), (2, 2, Some(SHARER))]);
    let mut w = Writer::new();
    let (stored, blob) = w.chunk(&mut a);
    let mut b = restorer(&a, &rk, &w);
    assert_eq!(import(&mut b, &stored, &blob), (2, 0, 0, None));
    let restored: Vec<(u64, u64, Option<[u8; 16]>)> = b
        .timeline(&GROUP)
        .into_iter()
        .map(|r| (r.seq, r.provenance, r.shared_by))
        .collect();
    assert_eq!(
        restored,
        vec![(1, 1, None), (2, 2, Some(SHARER))],
        "from your archive; still shared"
    );
}

#[test]
fn restoring_never_upgrades_shared_to_live() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    add_group(&a);
    let sender = (PEER, PEER_DEVICE);
    let shared = env(1, EnvelopeType::Message, None, "shared comet");
    let again = env(2, EnvelopeType::Message, None, "shared twice");
    let lived = env(3, EnvelopeType::Message, None, "lived comet");
    put_message(&a, &GROUP, 1, sender, &shared, 2, Some(SHARER));
    put_message(&a, &GROUP, 2, sender, &again, 2, Some(SHARER));
    put_message(&a, &GROUP, 3, sender, &lived, 0, None);
    let mut w = Writer::new();
    let (stored, blob) = w.chunk(&mut a);
    let mut b = restorer(&a, &rk, &w);
    let other = [0x67; 16];
    // B already holds seq 2 and 3 as history another member shared.
    put_message(&b, &GROUP, 2, sender, &again, 2, Some(other));
    put_message(&b, &GROUP, 3, sender, &lived, 2, Some(other));
    assert_eq!(import(&mut b, &stored, &blob), (2, 1, 0, None));
    let provenance = |seq| {
        let r = held_row(&b, &GROUP, seq).expect("row");
        (r.provenance, r.shared_by, r.sig_key)
    };
    assert_eq!(
        provenance(1),
        (2, Some(SHARER), None),
        "a shared entry stays shared"
    );
    assert_eq!(
        provenance(2),
        (2, Some(other), None),
        "an equal rank never replaces"
    );
    assert_eq!(
        provenance(3),
        (1, None, None),
        "archive beats shared, never live"
    );
}

#[test]
fn a_live_row_is_never_replaced_by_its_archive_copy() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    add_group(&a);
    let lived = env(1, EnvelopeType::Message, None, "lived comet");
    put_message(&a, &GROUP, 1, (PEER, PEER_DEVICE), &lived, 0, None);
    let mut w = Writer::new();
    let (stored, blob) = w.chunk(&mut a);
    let mut b = restorer(&a, &rk, &w);
    put_message(&b, &GROUP, 1, (PEER, PEER_DEVICE), &lived, 0, None);
    b.probe
        .lock()
        .expect("lock")
        .execute(
            "UPDATE app_messages SET sender_sig_key = x'5151', body = 'as received'",
            [],
        )
        .expect("live trust");
    let before = held_row(&b, &GROUP, 1);
    assert_eq!(import(&mut b, &stored, &blob), (0, 1, 0, None));
    assert_eq!(held_row(&b, &GROUP, 1), before, "the live row is untouched");
}

/// Seals `plain` as chunk `(device, chunk_seq)` under K_backup, as a writer does.
fn seal_chunk(key: &[u8; 32], device: &[u8; 16], chunk_seq: u64, plain: &[u8]) -> Vec<u8> {
    let nonce = [7u8; 12];
    let ct = Aes256Gcm::new_from_slice(key)
        .expect("key")
        .encrypt(
            &Nonce::from(nonce),
            Payload {
                msg: plain,
                aad: &chunk_aad(device, chunk_seq),
            },
        )
        .expect("seal");
    let mut e = Encoder::new();
    e.array(3).uint(1).bytes(&nonce).bytes(&ct);
    e.into_vec()
}

#[test]
fn a_tampered_chunk_is_a_gap_and_the_rest_imports() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    let key = kb(&rk);
    add_group(&a);
    let sender = (PEER, PEER_DEVICE);
    let first_env = env(1, EnvelopeType::Message, None, "first comet");
    put_message(&a, &GROUP, 1, sender, &first_env, 0, None);
    let mut w = Writer::new();
    let (first, first_blob) = w.chunk(&mut a);
    let second_env = env(2, EnvelopeType::Message, None, "second comet");
    put_message(&a, &GROUP, 2, sender, &second_env, 0, None);
    let (second, second_blob) = w.chunk(&mut a);
    // A forged copy of chunk 1: it opens under K_backup, but one letter of an envelope changed
    // after the writer signed it. A's next manifest lists it in chunk 1's place.
    let mut plain = open(&key, &chunk_aad(&a.device, 1), &first);
    let at = plain
        .windows(11)
        .position(|w| w == b"first comet")
        .expect("the body");
    plain[at] = b'F';
    let forged = seal_chunk(&key, &a.device, 1, &plain);
    let forged_blob = sha256(&forged);
    w.list[0].2 = forged_blob;
    w.publish(&mut a);
    let mut b = restorer(&a, &rk, &w);
    // Bytes that are not the listed object: a gap, nothing imported.
    let mut tampered = second.clone();
    let last = tampered.len() - 1;
    tampered[last] ^= 1;
    assert_eq!(
        import(&mut b, &tampered, &second_blob),
        (0, 0, 0, Some((a.device, 2)))
    );
    // The listed object, whose signature does not verify: a gap.
    assert_eq!(
        import(&mut b, &forged, &forged_blob),
        (0, 0, 0, Some((a.device, 1)))
    );
    assert_eq!(held_row(&b, &GROUP, 1), None, "nothing of a refused chunk");
    // The rest imports.
    assert_eq!(import(&mut b, &second, &second_blob), (1, 0, 0, None));
    assert_eq!(
        held_row(&b, &GROUP, 2).expect("restored").body,
        "second comet"
    );
    // An object the held manifest does not list names no chunk: refused, not a gap.
    assert_eq!(
        code(b.core.archive_import(&first, &first_blob)),
        "E_CORE_INPUT"
    );
}

#[test]
fn an_edit_and_a_delete_in_the_archive_fold() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    add_group(&a);
    let sender = (PEER, PEER_DEVICE);
    let first = env(1, EnvelopeType::Message, None, "first comet");
    let second = env(2, EnvelopeType::Message, None, "second comet");
    put_message(&a, &GROUP, 1, sender, &first, 0, None);
    put_message(&a, &GROUP, 2, sender, &second, 0, None);
    let mut w = Writer::new();
    let (targets, targets_blob) = w.chunk(&mut a);
    let edit = env(3, EnvelopeType::Edit, Some(1), "edited comet");
    let delete = env(4, EnvelopeType::Delete, Some(2), "");
    put_message(&a, &GROUP, 3, sender, &edit, 0, None);
    put_message(&a, &GROUP, 4, sender, &delete, 0, None);
    let (folds, folds_blob) = w.chunk(&mut a);
    let mut b = restorer(&a, &rk, &w);
    // The folds arrive first: the fold is the same in any order.
    assert_eq!(import(&mut b, &folds, &folds_blob), (2, 0, 0, None));
    assert_eq!(import(&mut b, &targets, &targets_blob), (2, 0, 0, None));
    let edited = b.row_at(&GROUP, 1);
    assert_eq!(
        (edited.body.as_str(), edited.edited_seq),
        ("edited comet", 3)
    );
    assert_eq!(held_row(&b, &GROUP, 2).expect("row").status, 2, "deleted");
    assert_eq!(
        b.core
            .search(2, None, None, "second comet", None, 50)
            .expect("search"),
        NO_HITS
    );
}

/// A row of the MLS group restored into `alice` from a chunk she wrote herself, as a device that
/// never held it: built, listed, then dropped from her store and imported.
fn restore_into(
    alice: &mut Core,
    w: &mut Writer,
    seq: u64,
    sender: ([u8; 16], [u8; 16]),
    body: &str,
) {
    assert_eq!(archive_into(alice, w, seq, sender, body), (1, 0, 0, None));
}

/// `restore_into`, answering the import's outcome.
fn archive_into(
    alice: &mut Core,
    w: &mut Writer,
    seq: u64,
    sender: ([u8; 16], [u8; 16]),
    body: &str,
) -> Outcome {
    let envelope = env(seq as u8, EnvelopeType::Message, None, body);
    put_message(alice, &MLS_GROUP, seq, sender, &envelope, 0, None);
    let (stored, blob) = w.chunk(alice);
    drop_message(alice, &MLS_GROUP, seq);
    import(alice, &stored, &blob)
}

#[test]
fn a_restored_message_from_a_revoked_leaf_is_retracted() {
    // A fresh device restores before it ever cached Bob's list: Bob's leaf and a second device of
    // his (same keys) are members; Bob's v2 revokes the first.
    let instance = Instance::generate();
    let mut relay = Relay::new(MLS_GROUP);
    let mut alice = ready_core(0xa1, "alice");
    alice.create_and_register(&mut relay, &instance);
    let mut bob = RawPeer::new(0xb2, 0xb3);
    bob.join_external(&mut relay);
    let mut survivor = RawPeer::new_with_keys(0xb2, 0xd4, 0xb2, 0xf2);
    survivor.join_external(&mut relay);
    alice.sync(&relay);
    let mut w = Writer::new();
    let bob_pair = (bob.user, bob.device);
    restore_into(&mut alice, &mut w, 100, bob_pair, "restored comet");
    assert_eq!(alice.row_at(&MLS_GROUP, 100).body, "restored comet");
    let v1 = list_of(&bob.device_list_body());
    let mut revoked = v1.unsigned.entries[0].clone();
    revoked.revoked_at = Some(NOW + 2);
    let v2 = sec_next(&v1, vec![revoked, sec_entry(&survivor)], 0xf2);
    sec_ingest(&mut alice, &relay, &bob.user, survivor.device, &[&v1, &v2]);
    let row = held_row(&alice, &MLS_GROUP, 100).expect("row");
    assert_eq!(
        (row.status, row.reason.as_str(), row.body.as_str()),
        (1, "E_DEVICE_REVOKED", ""),
        "the revoked device's restored row is retracted"
    );
    assert_eq!(
        alice
            .core
            .search(2, None, None, "restored comet", None, 50)
            .expect("search"),
        NO_HITS
    );
    // A row of the revoked device restored after the list is retracted as it lands.
    restore_into(&mut alice, &mut w, 101, bob_pair, "later comet");
    let row = held_row(&alice, &MLS_GROUP, 101).expect("row");
    assert_eq!(
        (row.status, row.reason.as_str(), row.body.as_str()),
        (1, "E_DEVICE_REVOKED", "")
    );
    // The listed survivor's restored row stays.
    restore_into(
        &mut alice,
        &mut w,
        102,
        (bob.user, survivor.device),
        "kept comet",
    );
    assert_eq!(alice.row_at(&MLS_GROUP, 102).body, "kept comet");
}

/// A search lists restored history by when it was received at first, not by when it was restored: a row restored after
/// a live message, at a later seq, is still the older of the two.
#[test]
fn a_search_orders_restored_history_by_its_own_time() {
    let instance = Instance::generate();
    let mut relay = Relay::new(MLS_GROUP);
    let mut alice = ready_core(0xa1, "alice");
    alice.create_and_register(&mut relay, &instance);
    let mut bob = RawPeer::new(0xb2, 0xb3);
    bob.join_external(&mut relay);
    alice.sync(&relay);
    let (_, live) = alice.send(&mut relay, &MLS_GROUP, "live comet", NOW + 1);
    let mut w = Writer::new();
    // The chunk carries the live row too, which this device holds already.
    let old = archive_into(&mut alice, &mut w, 100, (bob.user, bob.device), "old comet");
    assert_eq!(old, (1, 1, 0, None));
    let found = alice.core.search(2, None, None, "comet", None, 50);
    let found = search_page(&found.expect("search")).1;
    assert_eq!(
        found.iter().map(|h| (h.seq, h.ts)).collect::<Vec<_>>(),
        [(live, alice.row_at(&MLS_GROUP, live).recv_ts), (100, 1_100)]
    );
}

#[test]
fn a_live_row_replaces_its_restored_copy() {
    let instance = Instance::generate();
    let mut relay = Relay::new(MLS_GROUP);
    let mut alice = ready_core(0xa1, "alice");
    alice.create_and_register(&mut relay, &instance);
    let mut bob = RawPeer::new(0xb2, 0xb3);
    bob.join_external(&mut relay);
    alice.sync(&relay);
    let list = bob.device_list_body();
    ingest_list_body(&mut alice, &relay, bob.user, bob.device, &list);
    let seq = bob.send(&mut relay, "live comet");
    let mut w = Writer::new();
    restore_into(
        &mut alice,
        &mut w,
        seq,
        (bob.user, bob.device),
        "archived comet",
    );
    assert_eq!(
        held_row(&alice, &MLS_GROUP, seq).expect("row").provenance,
        1
    );
    alice.sync(&relay);
    let row = held_row(&alice, &MLS_GROUP, seq).expect("row");
    assert_eq!(
        (row.provenance, row.body.as_str(), row.archived),
        (0, "live comet", 0),
        "live beats archive"
    );
    assert!(row.sig_key.is_some(), "the live row carries its leaf");
}

/// Ruling R50: a live marker that brings no content (the instance pruned the ciphertext) keeps the
/// restored row and its provenance.
#[test]
fn a_pruned_live_marker_keeps_the_restored_content() {
    let instance = Instance::generate();
    let mut relay = Relay::new(MLS_GROUP);
    let mut alice = ready_core(0xa1, "alice");
    alice.create_and_register(&mut relay, &instance);
    let mut bob = RawPeer::new(0xb2, 0xb3);
    bob.join_external(&mut relay);
    alice.sync(&relay);
    let list = bob.device_list_body();
    ingest_list_body(&mut alice, &relay, bob.user, bob.device, &list);
    let seq = bob.send(&mut relay, "live comet");
    relay
        .messages
        .iter_mut()
        .find(|m| m.seq == seq)
        .expect("the row")
        .blob = None;
    let mut w = Writer::new();
    restore_into(
        &mut alice,
        &mut w,
        seq,
        (bob.user, bob.device),
        "archived comet",
    );
    alice.sync(&relay);
    let row = held_row(&alice, &MLS_GROUP, seq).expect("row");
    assert_eq!(
        (row.status, row.provenance, row.body.as_str()),
        (0, 1, "archived comet"),
        "the restored content stays"
    );
    // The cursor moved on: the marker is not delivered again.
    let later = bob.send(&mut relay, "after comet");
    alice.sync(&relay);
    assert_eq!(alice.row_at(&MLS_GROUP, later).body, "after comet");
}

/// Security review #4: only a live row that decrypted and was authenticated replaces a restored
/// copy. A row that fails (here its uploader is not its MLS sender) keeps it.
#[test]
fn a_failed_live_row_keeps_the_restored_copy() {
    let (_instance, mut relay, mut alice, mut bob) = alice_and_raw_bob(true);
    let mismatched = bob.send(&mut relay, "live comet");
    relay
        .messages
        .iter_mut()
        .find(|m| m.seq == mismatched)
        .expect("the row")
        .uploader = [0x99; 16];
    let mut w = Writer::new();
    let pair = (bob.user, bob.device);
    restore_into(&mut alice, &mut w, mismatched, pair, "archived comet");
    alice.sync(&relay);
    let row = held_row(&alice, &MLS_GROUP, mismatched).expect("row");
    assert_eq!(
        (row.status, row.provenance, row.body.as_str()),
        (0, 1, "archived comet")
    );
}

/// Alice holding the MLS group with Bob, a raw member; his list is cached when `listed`.
fn alice_and_raw_bob(listed: bool) -> (Instance, Relay, Core, RawPeer) {
    let instance = Instance::generate();
    let mut relay = Relay::new(MLS_GROUP);
    let mut alice = ready_core(0xa1, "alice");
    alice.create_and_register(&mut relay, &instance);
    let mut bob = RawPeer::new(0xb2, 0xb3);
    bob.join_external(&mut relay);
    alice.sync(&relay);
    if listed {
        let list = bob.device_list_body();
        ingest_list_body(&mut alice, &relay, bob.user, bob.device, &list);
    }
    (instance, relay, alice, bob)
}

/// The restored row at `seq` is blanked: deleted, with no body left to show or find.
fn assert_blanked(alice: &Core, seq: u64, words: &str) {
    let row = held_row(alice, &MLS_GROUP, seq).expect("row");
    assert_eq!((row.status, row.body.as_str()), (2, ""), "seq {seq}");
    assert_eq!(
        alice
            .core
            .search(2, None, None, words, None, 50)
            .expect("search"),
        NO_HITS,
        "seq {seq}"
    );
}

/// Ruling R54 and fix round 1 #2: a sender's deletion wins over any provenance, whether catch-up
/// delivers it or the server reports it (op 21).
#[test]
fn a_deletion_blanks_a_restored_copy_on_both_paths() {
    let (_instance, mut relay, mut alice, mut bob) = alice_and_raw_bob(true);
    let deleted = bob.send(&mut relay, "deleted comet");
    relay.delete_message(deleted);
    let mut w = Writer::new();
    let pair = (bob.user, bob.device);
    restore_into(&mut alice, &mut w, deleted, pair, "archived deletion");
    alice.sync(&relay);
    assert_blanked(&alice, deleted, "archived deletion");
    // Op 21 on a restored copy the relay never served. The chunk also carries the deletion just
    // made (ruling R55), which meets the blanked row and is skipped.
    assert_eq!(
        archive_into(&mut alice, &mut w, 100, pair, "reported deletion"),
        (1, 1, 0, None)
    );
    alice.core.message_deleted(&MLS_GROUP, 100).expect("op 21");
    assert_blanked(&alice, 100, "reported deletion");
}

/// `message.deleted` comes while only a restored copy is held, and then a page that was fetched before the deletion brings
/// the live row, of a device this one can check or of one whose list comes later. The message stays deleted, and no table
/// and no chunk has its text.
#[test]
fn a_late_live_row_does_not_bring_a_deleted_restored_copy_back() {
    for listed in [true, false] {
        let (_instance, mut relay, mut alice, mut bob) = alice_and_raw_bob(listed);
        let seq = bob.send(&mut relay, "zebra comet");
        let mut w = Writer::new();
        let pair = (bob.user, bob.device);
        restore_into(&mut alice, &mut w, seq, pair, "zebra comet");
        alice.core.message_deleted(&MLS_GROUP, seq).expect("op 21");
        assert_blanked(&alice, seq, "zebra comet");
        alice.sync(&relay);
        if !listed {
            let list = bob.device_list_body();
            ingest_list_body(&mut alice, &relay, bob.user, bob.device, &list);
        }
        assert_blanked(&alice, seq, "zebra comet");
        assert_eq!(alice.places("zebra comet"), [""; 0], "listed {listed}");
        assert!(!archives(&mut alice, "zebra comet"), "listed {listed}");
    }
}

/// The same of an edit, deleted while only its restored copy is held: its live row does not change the message again.
#[test]
fn a_late_live_row_does_not_bring_a_deleted_restored_edit_back() {
    const POST: [u8; 16] = [0x51; 16];
    let (_instance, mut relay, mut alice, mut bob) = alice_and_raw_bob(true);
    let sent = [
        fold_envelope(POST, EnvelopeType::Message, None, "first comet"),
        fold_envelope([0x52; 16], EnvelopeType::Edit, Some(POST), "zebra comet"),
    ];
    let [post, edit] = sent.each_ref().map(|e| bob.send_envelope(&mut relay, e));
    for (seq, envelope) in [post, edit].into_iter().zip(&sent) {
        let pair = (bob.user, bob.device);
        put_message(&alice, &MLS_GROUP, seq, pair, envelope, 0, None);
    }
    let (stored, blob) = Writer::new().chunk(&mut alice);
    for seq in [post, edit] {
        drop_message(&alice, &MLS_GROUP, seq);
    }
    assert_eq!(import(&mut alice, &stored, &blob), (2, 0, 0, None));
    assert_eq!(alice.row_at(&MLS_GROUP, post).body, "zebra comet");
    alice.core.message_deleted(&MLS_GROUP, edit).expect("op 21");
    assert_eq!(alice.row_at(&MLS_GROUP, post).body, "first comet");
    alice.sync(&relay);
    assert_eq!(alice.row_at(&MLS_GROUP, post).body, "first comet");
    assert_eq!(alice.places("zebra comet"), [""; 0]);
    assert!(!archives(&mut alice, "zebra comet"));
}

/// A moderator's removal of `target`, signed by `actor`, as the removal feed serves it.
fn signed_removal(actor: &mut Core, revision: u64, target: u64) -> RemovalFeedEntry {
    let signed = actor
        .core
        .sign_removal(
            &[revision as u8 + 90; 16],
            &MLS_GROUP,
            target,
            NOW + 30,
            NOW,
        )
        .expect("sign proof");
    let (proof, signature) = decode_strict(&signed, |d| {
        d.array(2)?;
        Ok((d.bytes()?.to_vec(), d.bytes_exact::<64>()?))
    })
    .expect("signed removal shape");
    RemovalFeedEntry {
        revision,
        proof,
        signature,
        accepted_at: NOW + 1,
    }
}

/// Ruling R54: a removal always wins. A removed seq is never restored; only its deletion is stored, for the archive.
#[test]
fn a_removed_message_is_not_restored() {
    let (_instance, mut relay, mut alice, mut bob) = alice_and_bob_trusted();
    let (_, seq) = bob.send(&mut relay, &MLS_GROUP, "removed comet", NOW + 1);
    let entry = signed_removal(&mut bob, 1, seq);
    assert_eq!(
        alice
            .core
            .ingest_removals(&MLS_GROUP, &[entry])
            .expect("remove"),
        1
    );
    let mut w = Writer::new();
    let pair = (bob.user, bob.device);
    assert_eq!(
        archive_into(&mut alice, &mut w, seq, pair, "removed comet"),
        (0, 1, 0, None),
        "skipped"
    );
    let marker = held_row(&alice, &MLS_GROUP, seq).expect("the deletion");
    assert_eq!(
        (marker.status, marker.body.as_str(), marker.archived),
        (2, "", 0)
    );
}

/// Ruling R54: the removal feed blanks a restored copy it finds.
#[test]
fn a_removal_after_a_restore_blanks_the_copy() {
    let (_instance, mut relay, mut alice, mut bob) = alice_and_bob_trusted();
    let (_, seq) = bob.send(&mut relay, &MLS_GROUP, "live comet", NOW + 1);
    let mut w = Writer::new();
    restore_into(
        &mut alice,
        &mut w,
        seq,
        (bob.user, bob.device),
        "restored comet",
    );
    let entry = signed_removal(&mut bob, 1, seq);
    assert_eq!(
        alice
            .core
            .ingest_removals(&MLS_GROUP, &[entry])
            .expect("remove"),
        1
    );
    assert_blanked(&alice, seq, "restored comet");
}

/// Ruling R54: a live row whose seq a removal took is stored as a deleted marker, which blanks the
/// restored copy it meets (the tombstone is written straight into the store here, as one that
/// landed while the copy was held).
#[test]
fn a_tombstone_marker_blanks_a_restored_copy() {
    let (_instance, mut relay, mut alice, mut bob) = alice_and_bob_trusted();
    let (_, seq) = bob.send(&mut relay, &MLS_GROUP, "live comet", NOW + 1);
    let mut w = Writer::new();
    restore_into(
        &mut alice,
        &mut w,
        seq,
        (bob.user, bob.device),
        "restored comet",
    );
    alice
        .probe
        .lock()
        .expect("lock")
        .execute(
            "INSERT INTO app_removal_tombstones (group_id, seq, revision) VALUES (?1, ?2, 1)",
            rusqlite::params![MLS_GROUP.as_slice(), seq as i64],
        )
        .expect("tombstone");
    alice.sync(&relay);
    assert_blanked(&alice, seq, "restored comet");
    assert_blanked(&alice, seq, "live comet");
}

/// Fix round 1 #3 (R52 for a target not held): a shared delete never blanks a live edit. The
/// live target arrives pruned, so the edit meets no held target.
#[test]
fn a_shared_delete_never_blanks_a_live_edit_of_an_unheld_target() {
    let (_instance, mut relay, mut alice, mut bob) = alice_and_raw_bob(true);
    let pair = (bob.user, bob.device);
    let delete = env(0x40, EnvelopeType::Delete, Some(0x31), "");
    put_message(&alice, &MLS_GROUP, 100, pair, &delete, 2, Some(SHARER));
    let mut w = Writer::new();
    let (stored, blob) = w.chunk(&mut alice);
    drop_message(&alice, &MLS_GROUP, 100);
    assert_eq!(import(&mut alice, &stored, &blob), (1, 0, 0, None));
    let target = bob.send_envelope(&mut relay, &env(0x31, EnvelopeType::Message, None, "live"));
    let edit = bob.send_envelope(
        &mut relay,
        &env(0x32, EnvelopeType::Edit, Some(0x31), "edited live"),
    );
    relay
        .messages
        .iter_mut()
        .find(|m| m.seq == target)
        .expect("the target")
        .blob = None;
    alice.sync(&relay);
    assert_eq!(
        held_row(&alice, &MLS_GROUP, edit).expect("edit").body,
        "edited live",
        "the live edit keeps its body"
    );
}

/// Fix round 1 #4: a live row held for its sender's list that a restored copy keeps out leaves no
/// pending evidence: the restored row is never released as live.
#[test]
fn a_held_live_row_kept_out_by_a_restored_copy_leaves_no_evidence() {
    let (_instance, mut relay, mut alice, mut bob) = alice_and_raw_bob(false);
    let seq = bob.send(&mut relay, "live comet");
    let mut w = Writer::new();
    restore_into(
        &mut alice,
        &mut w,
        seq,
        (bob.user, bob.device),
        "archived comet",
    );
    alice.sync(&relay);
    let pending: i64 = alice
        .probe
        .lock()
        .expect("lock")
        .query_row(
            "SELECT COUNT(*) FROM app_pending_history WHERE group_id = ?1 AND seq = ?2",
            rusqlite::params![MLS_GROUP.as_slice(), seq as i64],
            |r| r.get(0),
        )
        .expect("count");
    assert_eq!(pending, 0, "no evidence for a row not stored");
    let list = bob.device_list_body();
    ingest_list_body(&mut alice, &relay, bob.user, bob.device, &list);
    let row = held_row(&alice, &MLS_GROUP, seq).expect("row");
    assert_eq!(
        (row.status, row.provenance, row.body.as_str(), row.sig_key),
        (0, 1, "archived comet", None),
        "the restored copy stays restored"
    );
}

/// Fix round 1 #6: the own account's list judges its own devices' restored rows. A revocation,
/// made here or adopted from another device, retracts them.
#[test]
fn a_revoked_own_device_s_restored_rows_are_retracted() {
    let (mut a, mut b, rk, _) = pair();
    add_group(&a);
    add_group(&b);
    let own = env(1, EnvelopeType::Message, None, "own comet");
    put_message(&b, &GROUP, 1, (b.user, b.device), &own, 0, None);
    let mut w = Writer::new();
    let (stored, blob) = w.chunk(&mut b);
    // C enrols from B, so its list names A, B and C.
    let mut c = restorer(&b, &rk, &w);
    let put_v3 = c.core.device_list_body().expect("C's list");
    a.core
        .own_device_list_update(&history(&put_v3))
        .expect("A adopts v3");
    a.core
        .archive_manifest_open(&w.manifest, w.version)
        .expect("open")
        .expect("taken");
    assert_eq!(import(&mut a, &stored, &blob), (1, 0, 0, None));
    assert_eq!(import(&mut c, &stored, &blob), (1, 0, 0, None));
    revoke(&mut a, &b, &rk, &put_v3).expect("A revokes B");
    a.core.device_list_published().expect("published");
    let retracted = |core: &Core| {
        let row = held_row(core, &GROUP, 1).expect("row");
        (row.status, row.reason, row.body)
    };
    let gone = (1, "E_DEVICE_REVOKED".to_owned(), String::new());
    assert_eq!(retracted(&a), gone, "revoked here");
    let put_v4 = a.core.device_list_body().expect("A's list");
    c.core
        .own_device_list_update(&history(&put_v4))
        .expect("C adopts v4");
    assert_eq!(retracted(&c), gone, "revoked by another device");
}

/// Fix round 1 #7 (R51): a held shared row whose commitment `C` disagrees with the signed entry's
/// is not raised, though it names the same sender and epoch.
#[test]
fn a_shared_row_with_another_commitment_is_not_raised() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    add_group(&a);
    let sender = (PEER, PEER_DEVICE);
    put_message(
        &a,
        &GROUP,
        1,
        sender,
        &env(1, EnvelopeType::Message, None, "one comet"),
        0,
        None,
    );
    let mut w = Writer::new();
    let (stored, blob) = w.chunk(&mut a);
    let mut b = restorer(&a, &rk, &w);
    let other = [0x67; 16];
    let forged = env(1, EnvelopeType::Message, None, "forged comet");
    put_message(&b, &GROUP, 1, sender, &forged, 2, Some(other));
    assert_eq!(import(&mut b, &stored, &blob), (0, 1, 0, None));
    let row = held_row(&b, &GROUP, 1).expect("row");
    assert_eq!(
        (row.provenance, row.shared_by, row.body.as_str()),
        (2, Some(other), "forged comet")
    );
}

/// Fix round 1 #5: an entry of a group this device does not hold is counted apart, so a restore
/// can import its chunk again after joining.
#[test]
fn an_entry_of_an_unheld_group_is_counted_apart() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    add_group(&a);
    let sender = (PEER, PEER_DEVICE);
    put_message(
        &a,
        &GROUP,
        1,
        sender,
        &env(1, EnvelopeType::Message, None, "one comet"),
        0,
        None,
    );
    let mut w = Writer::new();
    let (stored, blob) = w.chunk(&mut a);
    let mut b = enrolled_core(&a, &rk, NOW + 60);
    b.core
        .archive_manifest_open(&w.manifest, w.version)
        .expect("open")
        .expect("taken");
    assert_eq!(import(&mut b, &stored, &blob), (0, 0, 1, None));
    add_group(&b);
    assert_eq!(import(&mut b, &stored, &blob), (1, 0, 0, None));
}

/// The client's restore marker is kept in the store (encrypted with it), as opaque bytes: put, read back, replaced,
/// cleared; one past the bound is refused and the kept one stays.
#[test]
fn the_restore_marker_is_kept_in_the_store() {
    let (mut a, _rk) = ready_core_with_key(0x42, "alice");
    assert_eq!(a.core.archive_restore_marker().expect("read"), None);
    a.core
        .archive_restore_marker_put(&[2, 0x84, 1, 1, 0x80, 0x80])
        .expect("put");
    assert_eq!(
        a.core.archive_restore_marker().expect("read"),
        Some(vec![2, 0x84, 1, 1, 0x80, 0x80])
    );
    a.core
        .archive_restore_marker_put(&[])
        .expect("an empty one (an old version's)");
    assert_eq!(
        a.core.archive_restore_marker().expect("read"),
        Some(Vec::new())
    );
    let big = vec![0; dilla_core::client::MAX_RESTORE_MARKER + 1];
    let refused = a.core.archive_restore_marker_put(&big).unwrap_err();
    assert_eq!(refused.code, "E_CORE_LIMIT");
    assert_eq!(
        a.core.archive_restore_marker().expect("read"),
        Some(Vec::new())
    );
    a.core.archive_restore_marker_clear().expect("clear");
    assert_eq!(a.core.archive_restore_marker().expect("read"), None);
}

/// protocol/06 § Restore, "Importing a chunk": the result's fifth element names, once each, the channels of the entries
/// that wait for a group, with the newest `recv_ts` among them; it is empty once the group is held, and on a gap.
#[test]
fn the_waiting_entries_name_their_channel_and_newest_time() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    add_group(&a);
    let sender = (PEER, PEER_DEVICE);
    for seq in 1..=3 {
        let body = format!("comet {seq}");
        put_message(
            &a,
            &GROUP,
            seq,
            sender,
            &env(seq as u8, EnvelopeType::Message, None, &body),
            0,
            None,
        );
    }
    let mut w = Writer::new();
    let (stored, blob) = w.chunk(&mut a);
    let mut b = enrolled_core(&a, &rk, NOW + 60);
    b.core
        .archive_manifest_open(&w.manifest, w.version)
        .expect("open")
        .expect("taken");
    assert_eq!(
        import_waiting(&mut b, &stored, &blob),
        ((0, 0, 3, None), Some(vec![(CHANNEL, 1_003)]))
    );
    add_group(&b);
    assert_eq!(
        import_waiting(&mut b, &stored, &blob),
        ((3, 0, 0, None), Some(Vec::new()))
    );
    let mut bad = stored.clone();
    bad[0] ^= 1;
    let gap = import_waiting(&mut b, &bad, &blob);
    assert_eq!(gap.1, Some(Vec::new()), "a gap waits for nothing");
    assert!(gap.0.3.is_some());
}

/// Ruling R51: a held shared row is raised to the archive's rank only when it names the signed
/// entry's sender and epoch, besides carrying the same commitment.
#[test]
fn a_shared_row_with_another_sender_is_not_raised() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    add_group(&a);
    let sender = (PEER, PEER_DEVICE);
    let one = env(1, EnvelopeType::Message, None, "one comet");
    let two = env(2, EnvelopeType::Message, None, "two comet");
    put_message(&a, &GROUP, 1, sender, &one, 0, None);
    put_message(&a, &GROUP, 2, sender, &two, 0, None);
    let mut w = Writer::new();
    let (stored, blob) = w.chunk(&mut a);
    let mut b = restorer(&a, &rk, &w);
    let other = [0x67; 16];
    put_message(&b, &GROUP, 1, (PEER, [0x68; 16]), &one, 2, Some(other));
    put_message(&b, &GROUP, 2, sender, &two, 2, Some(other));
    b.probe
        .lock()
        .expect("lock")
        .execute("UPDATE app_messages SET epoch = 4 WHERE seq = 2", [])
        .expect("another epoch");
    assert_eq!(import(&mut b, &stored, &blob), (0, 2, 0, None));
    for seq in [1, 2] {
        let row = held_row(&b, &GROUP, seq).expect("row");
        assert_eq!((row.provenance, row.shared_by), (2, Some(other)));
    }
}

/// Ruling R52: a fold counts only when its row is at least as trusted as its target.
fn edit_onto_live_target(provenance: u8) {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    add_group(&a);
    let sender = (PEER, PEER_DEVICE);
    let edit = env(2, EnvelopeType::Edit, Some(1), "edited comet");
    let shared_by = (provenance == 2).then_some(SHARER);
    let target = env(1, EnvelopeType::Message, None, "first comet");
    put_message(&a, &GROUP, 1, sender, &target, provenance, shared_by);
    put_message(&a, &GROUP, 2, sender, &edit, provenance, shared_by);
    let mut w = Writer::new();
    let (stored, blob) = w.chunk(&mut a);
    let mut b = restorer(&a, &rk, &w);
    put_message(&b, &GROUP, 1, sender, &target, 0, None);
    assert_eq!(import(&mut b, &stored, &blob), (1, 1, 0, None));
    let row = b.row_at(&GROUP, 1);
    assert_eq!((row.body.as_str(), row.edited_seq), ("first comet", 0));
}

#[test]
fn a_shared_edit_leaves_a_live_target_unchanged() {
    edit_onto_live_target(2);
}

#[test]
fn an_archive_edit_leaves_a_live_target_unchanged() {
    edit_onto_live_target(0);
}

// ---------------------------------------------------------------------------------------------
// Ruling R55: deletions travel in the archive.

/// A deleted row as catch-up stores it for a seq never held: no user, no envelope.
fn put_deleted_marker(core: &Core, seq: u64) {
    core.probe
        .lock()
        .expect("lock")
        .execute(
            "INSERT INTO app_messages (group_id, seq, epoch, recv_ts, status, sender_device, \
             body, franking_tag) VALUES (?1, ?2, 3, ?3, 2, ?4, '', x'00')",
            rusqlite::params![
                GROUP.as_slice(),
                seq as i64,
                (1_000 + seq) as i64,
                PEER_DEVICE.as_slice()
            ],
        )
        .expect("marker row");
}

/// The entries of the chunk `w` listed last, as `core` wrote it.
fn last_entries(core: &Core, key: &[u8; 32], w: &Writer, stored: &[u8]) -> Vec<Entry> {
    let seq = w.list.last().expect("a chunk").1;
    chunk_parts(&open(key, &chunk_aad(&core.device, seq), stored)).entries
}

#[test]
fn a_deletion_after_archiving_travels_in_a_later_chunk() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    let key = kb(&rk);
    add_group(&a);
    let sender = (PEER, PEER_DEVICE);
    let first = env(1, EnvelopeType::Message, None, "first comet");
    put_message(&a, &GROUP, 1, sender, &first, 0, None);
    // A deletion that reached this device before its first archive.
    put_deleted_marker(&a, 2);
    let mut w = Writer::new();
    let (stored, _) = w.chunk(&mut a);
    let entries = last_entries(&a, &key, &w, &stored);
    assert_eq!(entries.len(), 2);
    assert!(entries[0].envelope.is_some());
    assert_eq!(
        (
            entries[1].seq,
            entries[1].sender_user,
            entries[1].sender_device,
            entries[1].envelope.clone(),
            entries[1].provenance
        ),
        (2, None, PEER_DEVICE, None, 0),
        "a deletion entry, its sender fields as stored"
    );
    // The archived row is deleted afterwards (op 21): its deletion goes in the next chunk.
    a.core.message_deleted(&GROUP, 1).expect("op 21");
    let (stored, _) = w.chunk(&mut a);
    let entries = last_entries(&a, &key, &w, &stored);
    assert_eq!(
        entries
            .iter()
            .map(|e| (e.seq, e.sender_user, e.envelope.clone(), e.provenance))
            .collect::<Vec<_>>(),
        [(1, Some(PEER), None, 0)]
    );
    assert_eq!(
        a.core.archive_chunk_build(4 << 20).expect("build"),
        None,
        "taken once"
    );
}

/// Content archived in chunk 1, its deletion in chunk 2: `(writer, rk, w, chunk 1, chunk 2)`.
type Deleted = (
    Core,
    String,
    Writer,
    (Vec<u8>, [u8; 32]),
    (Vec<u8>, [u8; 32]),
);

fn deleted_after_archiving() -> Deleted {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    add_group(&a);
    let first = env(1, EnvelopeType::Message, None, "first comet");
    put_message(&a, &GROUP, 1, (PEER, PEER_DEVICE), &first, 0, None);
    let mut w = Writer::new();
    let content = w.chunk(&mut a);
    a.core.message_deleted(&GROUP, 1).expect("op 21");
    let deletion = w.chunk(&mut a);
    (a, rk, w, content, deletion)
}

fn assert_restored_deleted(core: &mut Core) {
    let row = held_row(core, &GROUP, 1).expect("row");
    assert_eq!(
        (row.status, row.body.as_str(), row.provenance, row.archived),
        (2, "", 1, 1)
    );
    assert_eq!(
        core.core
            .search(2, None, None, "first comet", None, 50)
            .expect("search"),
        NO_HITS
    );
    assert_eq!(
        core.core.archive_chunk_build(4 << 20).expect("build"),
        None,
        "a restored deletion is not archived again"
    );
}

#[test]
fn a_restored_deletion_hides_the_older_content() {
    let (a, rk, w, (content, content_blob), (deletion, deletion_blob)) = deleted_after_archiving();
    // Newest chunk first: the deletion's marker holds the seq at the archive's rank.
    let mut b = restorer(&a, &rk, &w);
    assert_eq!(import(&mut b, &deletion, &deletion_blob), (1, 0, 0, None));
    assert_eq!(import(&mut b, &content, &content_blob), (0, 1, 0, None));
    assert_restored_deleted(&mut b);
    // Oldest first: the deletion blanks the restored content.
    let mut c = restorer(&a, &rk, &w);
    assert_eq!(import(&mut c, &content, &content_blob), (1, 0, 0, None));
    assert_eq!(import(&mut c, &deletion, &deletion_blob), (1, 0, 0, None));
    assert_restored_deleted(&mut c);
}

#[test]
fn a_deletion_entry_never_touches_a_live_row() {
    let (a, rk, w, _, (deletion, deletion_blob)) = deleted_after_archiving();
    let mut b = restorer(&a, &rk, &w);
    let lived = env(1, EnvelopeType::Message, None, "lived comet");
    put_message(&b, &GROUP, 1, (PEER, PEER_DEVICE), &lived, 0, None);
    let before = held_row(&b, &GROUP, 1);
    assert_eq!(import(&mut b, &deletion, &deletion_blob), (0, 1, 0, None));
    assert_eq!(held_row(&b, &GROUP, 1), before, "live wins");
}

/// Fix round 3: a row deleted between the build and its confirmation is not marked archived, so
/// its deletion goes in the next chunk.
#[test]
fn a_deletion_during_the_upload_is_not_lost() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    let key = kb(&rk);
    add_group(&a);
    let first = env(1, EnvelopeType::Message, None, "first comet");
    put_message(&a, &GROUP, 1, (PEER, PEER_DEVICE), &first, 0, None);
    let (seq, stored) = built(
        &a.core
            .archive_chunk_build(4 << 20)
            .expect("build")
            .expect("a chunk"),
    );
    a.core.message_deleted(&GROUP, 1).expect("op 21");
    let mut w = Writer::new();
    w.list.push((a.device, seq, sha256(&stored)));
    w.publish(&mut a);
    a.core.archive_chunk_uploaded(seq).expect("uploaded");
    let (stored, _) = w.chunk(&mut a);
    let entries = last_entries(&a, &key, &w, &stored);
    assert_eq!(
        entries
            .iter()
            .map(|e| (e.seq, e.envelope.clone()))
            .collect::<Vec<_>>(),
        [(1, None)],
        "the deletion entry"
    );
    assert_eq!(a.core.archive_chunk_build(4 << 20).expect("build"), None);
}

/// Fix round 3: a server-only deletion drops the author's edits, and that drop travels: a restorer
/// keeps no edit envelope at rest.
#[test]
fn a_deleted_message_s_edits_do_not_survive_on_a_restorer() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    add_group(&a);
    let sender = (PEER, PEER_DEVICE);
    let first = env(1, EnvelopeType::Message, None, "first comet");
    let edit = env(2, EnvelopeType::Edit, Some(1), "edited comet");
    put_message(&a, &GROUP, 1, sender, &first, 0, None);
    put_message(&a, &GROUP, 2, sender, &edit, 0, None);
    let mut w = Writer::new();
    let (content, content_blob) = w.chunk(&mut a);
    a.core.message_deleted(&GROUP, 1).expect("op 21");
    let (deletion, deletion_blob) = w.chunk(&mut a);
    let mut b = restorer(&a, &rk, &w);
    assert_eq!(import(&mut b, &content, &content_blob), (2, 0, 0, None));
    assert_eq!(import(&mut b, &deletion, &deletion_blob), (2, 0, 0, None));
    let at_rest: (i64, Option<Vec<u8>>) = b
        .probe
        .lock()
        .expect("lock")
        .query_row(
            "SELECT status, envelope FROM app_messages WHERE group_id = ?1 AND seq = 2",
            [GROUP.as_slice()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("the edit row");
    assert_eq!(at_rest, (2, None), "no edit envelope at rest");
    assert_eq!(
        b.core
            .search(2, None, None, "edited comet", None, 50)
            .expect("search"),
        NO_HITS
    );
}

/// Fix round 4: deleting a repeat of a msg_id leaves the original's edits as they are.
#[test]
fn a_deleted_repeat_keeps_the_original_s_edits() {
    let (_instance, mut relay, mut alice, mut bob) = alice_and_raw_bob(true);
    let original = env(0x31, EnvelopeType::Message, None, "original comet");
    let original_seq = bob.send_envelope(&mut relay, &original);
    let repeat = env(0x31, EnvelopeType::Message, None, "repeat comet");
    let repeat_seq = bob.send_envelope(&mut relay, &repeat);
    let edit = env(0x32, EnvelopeType::Edit, Some(0x31), "edited comet");
    bob.send_envelope(&mut relay, &edit);
    alice.sync(&relay);
    assert_eq!(alice.row_at(&MLS_GROUP, original_seq).body, "edited comet");
    alice
        .core
        .message_deleted(&MLS_GROUP, repeat_seq)
        .expect("op 21");
    assert_eq!(
        alice.row_at(&MLS_GROUP, original_seq).body,
        "edited comet",
        "the original's edit still shows"
    );
}

/// Fix round 4: a confirmation matches the rank its entry carried. A live row that replaced a
/// shared copy during the upload is not confirmed under the shared rank: it goes out as content.
#[test]
fn a_live_row_replacing_a_shared_copy_during_the_upload_is_archived() {
    let (_instance, mut relay, mut alice, mut bob) = alice_and_raw_bob(true);
    let seq = bob.send(&mut relay, "live comet");
    let shared = env(seq as u8, EnvelopeType::Message, None, "shared comet");
    put_message(
        &alice,
        &MLS_GROUP,
        seq,
        (bob.user, bob.device),
        &shared,
        2,
        Some(SHARER),
    );
    let (chunk_seq, stored) = built(
        &alice
            .core
            .archive_chunk_build(4 << 20)
            .expect("build")
            .expect("a chunk"),
    );
    alice.sync(&relay);
    assert_eq!(
        held_row(&alice, &MLS_GROUP, seq).expect("row").provenance,
        0,
        "live replaced the shared copy"
    );
    let mut w = Writer::new();
    w.list.push((alice.device, chunk_seq, sha256(&stored)));
    w.publish(&mut alice);
    alice
        .core
        .archive_chunk_uploaded(chunk_seq)
        .expect("uploaded");
    assert_eq!(
        held_row(&alice, &MLS_GROUP, seq).expect("row").archived,
        0,
        "not confirmed under the shared rank"
    );
    // The next chunk takes it as live content, and its confirmation (same state, same rank)
    // marks it.
    w.chunk(&mut alice);
    let row = held_row(&alice, &MLS_GROUP, seq).expect("row");
    assert_eq!((row.status, row.provenance, row.archived), (0, 0, 1));
}

// ---- Releases channel (Task 12, protocol/04 § Envelope limits) ----
//
// A restored entry carries no credential, so a type-0 body over 4 000 bytes is shown only from an
// account the instance attests as a Bot. Without an attestation the entry waits, never shown,
// until the sender's kind is known: then it is restored (a Bot) or dropped (anyone else).

/// The restoring device with the instance key pinned, as an enrolled device pins it from its
/// authenticated session, and `posts` restored from one chunk: `(import outcome, device)`.
fn restored_from(posts: &[(u64, &str)], attest: Option<u8>) -> (Outcome, Core) {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    add_group(&a);
    for (seq, body) in posts {
        let post = env(*seq as u8, EnvelopeType::Message, None, body);
        put_message(&a, &GROUP, *seq, (PEER, PEER_DEVICE), &post, 0, None);
    }
    let mut w = Writer::new();
    let (stored, blob) = w.chunk(&mut a);
    let mut b = restorer(&a, &rk, &w);
    b.core
        .instance_signer_key_pin(&INSTANCE, &INSTANCE_SIGNER_PUB)
        .expect("pinned");
    if let Some(kind) = attest {
        attest_peer(&mut b, kind);
    }
    (import(&mut b, &stored, &blob), b)
}

fn attest_peer(b: &mut Core, kind: u8) {
    b.core
        .account_kind_ingest(&PEER, &account_kind_attestation(&PEER, kind))
        .expect("attested");
}

/// Entries waiting for their sender's attested kind.
fn awaiting(core: &Core) -> i64 {
    core.probe
        .lock()
        .expect("lock")
        .query_row("SELECT COUNT(*) FROM app_awaiting_kind", [], |r| r.get(0))
        .expect("count")
}

/// A long post whose seq this device holds as deleted does not wait for the attestation: its text would be in the store
/// again, for as long as no attestation comes. One whose seq is not held still waits.
#[test]
fn a_long_post_that_is_deleted_here_does_not_wait() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    add_group(&a);
    let sender = (PEER, PEER_DEVICE);
    let long = "a".repeat(16_000);
    for seq in [1, 2] {
        let post = env(seq as u8, EnvelopeType::Message, None, &long);
        put_message(&a, &GROUP, seq, sender, &post, 0, None);
    }
    let mut w = Writer::new();
    let (stored, blob) = w.chunk(&mut a);
    let mut b = restorer(&a, &rk, &w);
    let post = env(1, EnvelopeType::Message, None, "short");
    put_message(&b, &GROUP, 1, sender, &post, 0, None);
    b.core.message_deleted(&GROUP, 1).expect("op 21");
    let deleted = held_row(&b, &GROUP, 1);
    assert_eq!(deleted.as_ref().expect("the row").status, 2);

    assert_eq!(import(&mut b, &stored, &blob), (0, 2, 0, None));
    let waiting: Vec<i64> = b
        .probe
        .lock()
        .expect("lock")
        .prepare("SELECT seq FROM app_awaiting_kind")
        .and_then(|mut q| q.query_map([], |r| r.get(0))?.collect())
        .expect("waiting");
    assert_eq!(waiting, [2], "only the post that is not held waits");
    assert_eq!(held_row(&b, &GROUP, 1), deleted);
}

/// The other order: the long post waits, and a later chunk says that it was deleted. The waiting copy goes, and an
/// attestation that comes after it has nothing to show.
#[test]
fn the_archives_deletion_takes_a_long_post_that_waits() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    add_group(&a);
    let post = env(1, EnvelopeType::Message, None, &"a".repeat(16_000));
    put_message(&a, &GROUP, 1, (PEER, PEER_DEVICE), &post, 0, None);
    let mut w = Writer::new();
    let content = w.chunk(&mut a);
    a.core.message_deleted(&GROUP, 1).expect("op 21");
    let deletion = w.chunk(&mut a);
    let mut b = restorer(&a, &rk, &w);
    b.core
        .instance_signer_key_pin(&INSTANCE, &INSTANCE_SIGNER_PUB)
        .expect("pinned");
    assert_eq!(import(&mut b, &content.0, &content.1), (0, 1, 0, None));
    assert_eq!(awaiting(&b), 1);
    assert_eq!(import(&mut b, &deletion.0, &deletion.1), (1, 0, 0, None));
    assert_eq!(awaiting(&b), 0, "the deleted text waits no more");
    attest_peer(&mut b, 1);
    let marker = held_row(&b, &GROUP, 1).expect("the deleted marker");
    assert_eq!((marker.status, marker.body.as_str()), (2, ""));
}

#[test]
fn a_restored_bot_post_waits_for_the_attestation_then_shows() {
    let long = "a".repeat(16_000);
    let (outcome, mut b) = restored_from(&[(1, "short comet"), (2, &long)], None);
    assert_eq!(
        outcome,
        (1, 1, 0, None),
        "the long post is not restored yet"
    );
    assert_eq!(
        held_row(&b, &GROUP, 2),
        None,
        "never shown while unattested"
    );
    assert_eq!(awaiting(&b), 1, "it waits for its sender's kind");
    attest_peer(&mut b, 1);
    let row = held_row(&b, &GROUP, 2).expect("restored once attested");
    assert_eq!(
        (row.status, row.body.as_str(), row.provenance, row.archived),
        (0, long.as_str(), 1, 1)
    );
    assert_eq!(awaiting(&b), 0);
}

#[test]
fn a_restored_long_post_from_an_attested_member_is_dropped() {
    let long = "a".repeat(4_001);
    let (outcome, b) = restored_from(&[(1, "short comet"), (2, &long)], Some(0));
    assert_eq!(outcome, (1, 1, 0, None));
    assert_eq!(held_row(&b, &GROUP, 2), None, "never stored");
    assert_eq!(awaiting(&b), 0, "refused for good, nothing waits");

    // Unattested at the restore, then attested as a person: it waited, and is dropped for good.
    let (outcome, mut b) = restored_from(&[(1, "short comet"), (2, &long)], None);
    assert_eq!(outcome, (1, 1, 0, None));
    assert_eq!(awaiting(&b), 1);
    attest_peer(&mut b, 0);
    assert_eq!(held_row(&b, &GROUP, 2), None, "never shown");
    assert_eq!(awaiting(&b), 0, "dropped once the kind is known");
}

/// The Bot's long post, attested as the Bot's at the restoring device, is restored at once.
#[test]
fn a_restored_entry_of_16000_from_the_bot_is_imported() {
    let long = "a".repeat(16_000);
    let (outcome, b) = restored_from(&[(1, &long)], Some(1));
    assert_eq!(outcome, (1, 0, 0, None));
    assert_eq!(held_row(&b, &GROUP, 1).expect("restored").body, long);
    assert_eq!(awaiting(&b), 0);
}

/// Fix round 2 (R1): a removal takes the waiting copy of its seq with it, as it takes the held
/// evidence (`app_pending_history`): nothing decrypted outlives a moderator's removal.
#[test]
fn a_removal_clears_a_waiting_restored_post() {
    let (_instance, mut relay, mut alice, mut bob) = alice_and_bob_trusted();
    let (_, seq) = bob.send(&mut relay, &MLS_GROUP, "live comet", NOW + 1);
    let mut w = Writer::new();
    let long = "a".repeat(16_000);
    assert_eq!(
        archive_into(&mut alice, &mut w, seq, (bob.user, bob.device), &long),
        (0, 1, 0, None),
        "waiting, counted as skipped"
    );
    assert_eq!(awaiting(&alice), 1);
    let entry = signed_removal(&mut bob, 1, seq);
    assert_eq!(
        alice
            .core
            .ingest_removals(&MLS_GROUP, &[entry])
            .expect("remove"),
        1
    );
    assert_eq!(awaiting(&alice), 0, "the removal took the waiting copy");
}

/// Fix round 3 (N1): "Delete wins" reaches a copy still waiting for its sender's kind. A
/// deletion the server reports (op 21) between the wait and the attestation leaves nothing to
/// release.
#[test]
fn a_post_deleted_while_it_waits_is_never_shown() {
    let long = "a".repeat(16_000);
    let (outcome, mut b) = restored_from(&[(1, "short comet"), (2, &long)], None);
    assert_eq!(outcome, (1, 1, 0, None));
    assert_eq!(awaiting(&b), 1);
    b.core.message_deleted(&GROUP, 2).expect("op 21");
    attest_peer(&mut b, 1);
    let row = held_row(&b, &GROUP, 2);
    assert!(
        row.as_ref()
            .is_none_or(|r| r.status == 2 && r.body.is_empty()),
        "never shown"
    );
    assert_eq!(awaiting(&b), 0);
}

/// `message.deleted` names a message this device does not hold. An older chunk still has its text and does not bring it
/// back. The deletion goes into this device's own chunk, so the next device does not show the message either, in
/// whichever order it reads the two.
#[test]
fn a_deletion_of_an_unheld_message_keeps_its_archive_copy_out() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    add_group(&a);
    for seq in [1, 2] {
        let post = env(seq as u8, EnvelopeType::Message, None, "first comet");
        put_message(&a, &GROUP, seq, (PEER, PEER_DEVICE), &post, 0, None);
    }
    let mut w = Writer::new();
    let (stored, blob) = w.chunk(&mut a);
    let mut b = restorer(&a, &rk, &w);
    b.core.message_deleted(&GROUP, 1).expect("op 21");
    assert!(b.timeline(&GROUP).is_empty(), "no row is made up for it");
    assert_eq!(import(&mut b, &stored, &blob), (1, 1, 0, None));
    let marker = held_row(&b, &GROUP, 1).expect("the deletion");
    assert_eq!(
        (marker.status, marker.body.as_str(), marker.archived),
        (2, "", 0)
    );
    assert_eq!(
        held_row(&b, &GROUP, 2).expect("the other post").body,
        "first comet"
    );

    let deletion = w.chunk(&mut b);
    assert_eq!(held_row(&b, &GROUP, 1).expect("the deletion").archived, 1);
    assert_eq!(b.core.archive_pending_bytes().expect("pending"), 0);
    for deletion_first in [false, true] {
        let mut next = restorer(&b, &rk, &w);
        let mut chunks = [(&stored, &blob), (&deletion.0, &deletion.1)];
        if deletion_first {
            chunks.reverse();
        }
        for (stored, blob) in chunks {
            import(&mut next, stored, blob);
        }
        let row = held_row(&next, &GROUP, 1).expect("a deleted row");
        assert_eq!((row.status, row.body.as_str()), (2, ""));
        assert_eq!(held_row(&next, &GROUP, 2).expect("the post").status, 0);
    }
}

/// The archive's copy of a message whose answer never came shows that the instance has it, when this device sent the copy.
/// The outbox entry goes, whether the message is still there or was deleted, and the files of a deleted one with it. The
/// same envelope from another device of the account, or from another member, settles nothing.
#[test]
fn a_restored_copy_settles_its_upload() {
    for sender in 0..3 {
        for deleted in [false, true] {
            let (mut a, rk) = ready_core_with_key(0x42, "alice");
            add_group(&a);
            let earlier = env(3, EnvelopeType::Message, None, "earlier");
            put_message(&a, &GROUP, 1, (PEER, PEER_DEVICE), &earlier, 0, None);
            let mut w = Writer::new();
            w.chunk(&mut a);
            let mut b = restorer(&a, &rk, &w);
            let own = sender == 0;
            let sender = [(b.user, b.device), (a.user, a.device), (PEER, PEER_DEVICE)][sender];
            let mut post = env(1, EnvelopeType::Message, None, "first comet");
            post.attachments = vec![attachment(0x41)];
            put_message(&a, &GROUP, 2, sender, &post, 0, None);
            let (stored, blob) = w.chunk(&mut a);
            b.core
                .archive_manifest_open(&w.manifest, w.version)
                .expect("the new manifest");
            b.sent_without_an_answer(&GROUP, &post);
            let other = env(2, EnvelopeType::Message, None, "first comet");
            b.sent_without_an_answer(&GROUP, &other);
            if deleted {
                b.core.message_deleted(&GROUP, 2).expect("op 21");
            }
            import(&mut b, &stored, &blob);
            let left: Vec<_> = b.outbox(&GROUP).iter().map(|r| r.msg_id).collect();
            let want = if own {
                vec![[2; 16]]
            } else {
                vec![[1; 16], [2; 16]]
            };
            assert_eq!(left, want, "own {own}, deleted {deleted}");
            let row = held_row(&b, &GROUP, 2).expect("the row");
            assert_eq!(row.status, if deleted { 2 } else { 0 });
            let files: Vec<_> = b.purges().into_iter().flat_map(|p| p.blob_ids).collect();
            assert_eq!(files, vec![[0x41; 32]; usize::from(own && deleted)]);
        }
    }
}

/// The instance deleted an edit and a reaction that this device does not hold. No device shows a deleted message in their
/// place, whichever chunk it reads first.
#[test]
fn a_deleted_edit_or_reaction_shows_as_no_deleted_message() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    add_group(&a);
    let sender = (PEER, PEER_DEVICE);
    let rows = [
        env(1, EnvelopeType::Message, None, "first comet"),
        env(2, EnvelopeType::Edit, Some(1), "edited comet"),
        env(3, EnvelopeType::ReactionAdd, Some(1), "\u{1f44d}"),
    ];
    for (seq, row) in (1..).zip(&rows) {
        put_message(&a, &GROUP, seq, sender, row, 0, None);
    }
    let mut w = Writer::new();
    let (stored, blob) = w.chunk(&mut a);
    let mut b = restorer(&a, &rk, &w);
    for seq in [2, 3] {
        b.core.message_deleted(&GROUP, seq).expect("op 21");
    }
    assert_eq!(import(&mut b, &stored, &blob), (1, 2, 0, None));
    assert_eq!(b.timeline(&GROUP).len(), 1);
    let deletion = w.chunk(&mut b);
    for deletion_first in [false, true] {
        let mut next = restorer(&b, &rk, &w);
        let mut chunks = [(&stored, &blob), (&deletion.0, &deletion.1)];
        if deletion_first {
            chunks.reverse();
        }
        for (stored, blob) in chunks {
            import(&mut next, stored, blob);
        }
        assert_eq!(next.timeline(&GROUP).len(), 1, "{deletion_first}");
    }
}

/// Fix round 3 (N1): the same through catch-up, which serves the deleted row.
#[test]
fn a_post_deleted_while_it_waits_is_never_shown_after_catch_up() {
    let (_instance, mut relay, mut alice, mut bob) = alice_and_raw_bob(true);
    let seq = bob.send(&mut relay, "live comet");
    relay.delete_message(seq);
    let mut w = Writer::new();
    let long = "a".repeat(16_000);
    let pair = (bob.user, bob.device);
    assert_eq!(
        archive_into(&mut alice, &mut w, seq, pair, &long),
        (0, 1, 0, None),
        "waiting"
    );
    assert_eq!(awaiting(&alice), 1);
    alice.sync(&relay);
    alice
        .core
        .account_kind_ingest(&bob.user, &account_kind_attestation(&bob.user, 1))
        .expect("attested");
    let row = held_row(&alice, &MLS_GROUP, seq);
    assert!(
        row.as_ref()
            .is_none_or(|r| r.status == 2 && r.body.is_empty()),
        "never shown"
    );
    assert_eq!(awaiting(&alice), 0);
}

/// An older client archived an edit without its message, or the message's chunk cannot be read. The edit is stored as it
/// lands, since its message may come next, and goes when the restore is over. A live one stays.
#[test]
fn a_finished_restore_keeps_no_copied_edit_without_its_message() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    add_group(&a);
    let sender = (PEER, PEER_DEVICE);
    let mut w = Writer::new();
    put_message(
        &a,
        &GROUP,
        1,
        sender,
        &env(1, EnvelopeType::Message, None, "first comet"),
        0,
        None,
    );
    let (message, message_blob) = w.chunk(&mut a);
    put_message(
        &a,
        &GROUP,
        2,
        sender,
        &env(2, EnvelopeType::Edit, Some(1), "edited comet"),
        0,
        None,
    );
    let (edit, edit_blob) = w.chunk(&mut a);

    let mut b = restorer(&a, &rk, &w);
    put_message(
        &b,
        &GROUP,
        9,
        sender,
        &env(9, EnvelopeType::Edit, Some(8), "live comet"),
        0,
        None,
    );
    assert_eq!(import(&mut b, &edit, &edit_blob), (1, 0, 0, None));
    let settled = settle(&mut b);
    assert_eq!((settled.dropped, settled.kept), (1, 1));
    assert_eq!(held_row(&b, &GROUP, 2), None);
    assert_eq!(
        held_row(&b, &GROUP, 9).expect("the live edit").body,
        "live comet"
    );

    // The row is gone, not marked deleted: both chunks restore it whole.
    assert_eq!(import(&mut b, &edit, &edit_blob), (1, 0, 0, None));
    assert_eq!(import(&mut b, &message, &message_blob), (1, 0, 0, None));
    assert_eq!(settle(&mut b).dropped, 0);
    assert_eq!(b.row_at(&GROUP, 1).body, "edited comet");
}

/// Every step of the pass over the copied edits that is owed, added up.
fn settle(core: &mut Core) -> dilla_core::client::UnlinkedEdits {
    let mut all = dilla_core::client::UnlinkedEdits::default();
    while let Some(step) = core.core.drop_unlinked_step().expect("step") {
        all.dropped += step.dropped;
        all.kept += step.kept;
        if !step.more {
            break;
        }
    }
    all
}

/// A pass over many edits is under way when a chunk brings one that lies behind it. The pass is owed again, and finds it;
/// an import after the pass owes a new one.
#[test]
fn an_import_between_two_steps_leaves_the_pass_owed() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    add_group(&a);
    let sender = (PEER, PEER_DEVICE);
    let mut w = Writer::new();
    let message = env(1, EnvelopeType::Message, None, "a message of another chunk");
    put_message(&a, &GROUP, 1, sender, &message, 0, None);
    w.chunk(&mut a);
    let edit = env(2, EnvelopeType::Edit, Some(1), "edited comet");
    put_message(&a, &GROUP, 5_000, sender, &edit, 0, None);
    let (chunk, blob) = w.chunk(&mut a);

    let mut b = restorer(&a, &rk, &w);
    let message = env(3, EnvelopeType::Message, None, "first comet");
    put_message(&b, &GROUP, 1, sender, &message, 1, None);
    for seq in 2..=400u64 {
        let mut edit = env(4, EnvelopeType::Edit, Some(3), "edited comet");
        let mut id = [4; 16];
        id[..8].copy_from_slice(&seq.to_be_bytes());
        edit.msg_id = dilla_core::ids::MsgId::from_bytes(id);
        put_message(&b, &GROUP, seq, sender, &edit, 1, None);
    }
    let step = b.core.drop_unlinked_step().expect("step").expect("owed");
    assert_eq!((step.dropped, step.more), (0, true));
    assert_eq!(import(&mut b, &chunk, &blob), (1, 0, 0, None));
    assert_eq!(settle(&mut b).dropped, 1);
    assert_eq!(held_row(&b, &GROUP, 5_000), None);
    assert_eq!(b.core.drop_unlinked_step().expect("step"), None);

    // Also when another member's message has the id that the edit names.
    let message = env(1, EnvelopeType::Message, None, "another comet");
    let other = ([0x71; 16], [0x72; 16]);
    put_message(&b, &GROUP, 4_000, other, &message, 1, None);
    assert_eq!(import(&mut b, &chunk, &blob), (1, 0, 0, None));
    assert_eq!(settle(&mut b).dropped, 1);
    assert_eq!(b.core.drop_unlinked_step().expect("step"), None);
}

/// The search index of a store of an older version is cleaned a step at a time between the chunks of a restore. The
/// restored rows are found, the deleted word is gone, and the index is sound.
#[test]
fn a_restore_and_the_cleaning_of_the_index_do_not_disturb_each_other() {
    const OLD: [u8; 16] = [0x77; 16];
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    add_group(&a);
    let mut w = Writer::new();
    let mut chunks = Vec::new();
    for id in 1..=30 {
        let body = format!("comet number{id}");
        let env = env(id, EnvelopeType::Message, None, &body);
        put_message(
            &a,
            &GROUP,
            u64::from(id),
            (PEER, PEER_DEVICE),
            &env,
            0,
            None,
        );
        chunks.push(w.chunk(&mut a));
    }
    let mut b = restorer(&a, &rk, &w);
    let sql = |b: &Core, sql: &str| b.probe.lock().expect("lock").execute_batch(sql).expect(sql);
    let left = |b: &Core| -> i64 {
        b.probe
            .lock()
            .expect("lock")
            .query_row(
                "SELECT count(*) FROM app_search_data WHERE instr(block,CAST('lantern' AS BLOB))",
                [],
                |r| r.get(0),
            )
            .expect("blocks")
    };
    // Small pages, so the merge takes many steps; rows of an older version, one of them deleted.
    sql(
        &b,
        "INSERT INTO app_search(app_search,rank) VALUES('secure-delete',0);
         INSERT INTO app_search(app_search,rank) VALUES('pgsz',32);
         DELETE FROM app_meta WHERE k='search_owed';",
    );
    for n in 0..20_000 {
        let word = if n == 1_500 {
            "lantern".to_owned()
        } else {
            format!("w{}x{n}", n * 7919 % 3_001)
        };
        b.probe
            .lock()
            .expect("lock")
            .execute(
                "INSERT INTO app_search_rows(group_id,seq,user_id,device_id,body,terms) VALUES(?1,?2,?1,?1,?3,' '||?3)",
                rusqlite::params![OLD.as_slice(), n, word],
            )
            .expect("an older row");
    }
    sql(&b, "DELETE FROM app_search_rows WHERE body='lantern'");
    assert!(left(&b) > 0, "the older version left it");

    let mut between = 0;
    for (stored, blob) in &chunks {
        between += u64::from(b.core.refill_search_step().expect("step"));
        assert_eq!(import(&mut b, stored, blob), (1, 0, 0, None));
    }
    assert!(between > 5, "{between} steps came between the chunks");
    while b.core.refill_search_step().expect("step") {}

    assert_eq!(left(&b), 0);
    sql(
        &b,
        "INSERT INTO app_search(app_search) VALUES('integrity-check')",
    );
    let found = |query: &str| {
        let page = b
            .core
            .search(2, None, None, query, None, 50)
            .expect("search");
        search_page(&page).1.len()
    };
    assert_eq!(found("comet"), 30);
    for id in 1..=30 {
        assert!(found(&format!("number{id}")) >= 1, "number{id}");
        let row = held_row(&b, &GROUP, id).expect("restored");
        assert_eq!((row.status, row.body), (0, format!("comet number{id}")));
    }
}
