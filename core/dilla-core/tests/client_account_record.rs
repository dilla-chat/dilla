// Native only: every test opens a real SQLite connection through rusqlite.
#![cfg(not(target_arch = "wasm32"))]

//! Part C wave 2, Task 5: the signed, padded account-record sections (protocol/06 § Account
//! record): the bucket padding, the per-kind rollback floor, the writer check against the newest
//! own device list this device accepted, and the hybrid logical clock.

use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
use dilla_core::cbor::{Encoder, decode_strict};
use dilla_core::client::ClientError;
use dilla_core::identity::{k_backup, recovery_key_from_base32};
use ed25519_dalek::{Signer as _, SigningKey};

mod client_support;
use client_support::{Core, NOW, enrolled_core, list_of, ready_core_with_key};
use dilla_core::ids::DeviceId;
use dilla_core::mls::{CIPHERSUITE, DillaStorage};
use openmls_basic_credential::SignatureKeyPair;
use openmls_traits::signatures::Signer as _;

const SETTINGS: u8 = 4;
const READ: u8 = 5;
const NOW_MS: u64 = 1_790_000_000_000;
const DOMAIN: &[u8] = b"dilla account v1";

fn kb(rk: &str) -> [u8; 32] {
    k_backup(&recovery_key_from_base32(rk).expect("rk"))
}

fn aad(kind: u8) -> Vec<u8> {
    let mut a = DOMAIN.to_vec();
    a.push(kind);
    a
}

/// The plaintext of a stored section, opened with the test's own AES-GCM.
fn plaintext(key: &[u8; 32], kind: u8, stored: &[u8]) -> Vec<u8> {
    let (nonce, ct) = decode_strict(stored, |d| {
        d.array(3)?;
        assert_eq!(d.uint()?, 1);
        Ok((d.bytes_exact::<12>()?, d.bytes()?.to_vec()))
    })
    .expect("[1, nonce, ciphertext]");
    Aes256Gcm::new_from_slice(key)
        .expect("key")
        .decrypt(
            &Nonce::from(nonce),
            Payload {
                msg: &ct,
                aad: &aad(kind),
            },
        )
        .expect("the section opens under K_backup and its kind")
}

fn reseal(key: &[u8; 32], aad_kind: u8, plain: &[u8]) -> Vec<u8> {
    let nonce = [0x5a; 12];
    let ct = Aes256Gcm::new_from_slice(key)
        .expect("key")
        .encrypt(
            &Nonce::from(nonce),
            Payload {
                msg: plain,
                aad: &aad(aad_kind),
            },
        )
        .expect("encrypt");
    let mut e = Encoder::new();
    e.array(3).uint(1).bytes(&nonce).bytes(&ct);
    e.into_vec()
}

#[derive(Debug, Clone, PartialEq)]
struct Section {
    kind: u64,
    version: u64,
    writer: [u8; 16],
    wall: u64,
    counter: u64,
    body: Vec<u8>,
    pad: Vec<u8>,
    sig: [u8; 64],
}

fn parts(plain: &[u8]) -> Section {
    decode_strict(plain, |d| {
        d.array(9)?;
        assert_eq!(d.uint()?, 1, "v = 1");
        Ok(Section {
            kind: d.uint()?,
            version: d.uint()?,
            writer: d.bytes_exact()?,
            wall: d.uint()?,
            counter: d.uint()?,
            body: d.bytes()?.to_vec(),
            pad: d.bytes()?.to_vec(),
            sig: d.bytes_exact()?,
        })
    })
    .expect("[v, kind, version, writer_device, wall, counter, body, pad, sig]")
}

fn signed_part(s: &Section) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(7)
        .uint(1)
        .uint(s.kind)
        .uint(s.version)
        .bytes(&s.writer)
        .uint(s.wall)
        .uint(s.counter)
        .bytes(&s.body);
    let mut m = DOMAIN.to_vec();
    m.extend_from_slice(e.as_slice());
    m
}

/// A section plaintext, re-signed by `dsk`, padded to the 4 KiB bucket.
fn encode(s: &Section, dsk: &SigningKey) -> Vec<u8> {
    let sig = dsk.sign(&signed_part(s)).to_bytes();
    let build = |pad: usize| {
        let mut e = Encoder::new();
        e.array(9)
            .uint(1)
            .uint(s.kind)
            .uint(s.version)
            .bytes(&s.writer)
            .uint(s.wall)
            .uint(s.counter)
            .bytes(&s.body)
            .bytes(&vec![0; pad])
            .bytes(&sig);
        e.into_vec()
    };
    let base = build(0).len();
    let plain = build(4096 - base - 2);
    assert_eq!(plain.len(), 4096);
    plain
}

fn code<T>(r: Result<T, ClientError>) -> &'static str {
    match r {
        Ok(_) => panic!("expected a refusal"),
        Err(e) => e.code,
    }
}

/// The sync tables as they stand: (floor rows, clock rows).
type SyncRows = (Vec<(i64, i64, i64, i64)>, Vec<(String, i64, i64)>);

fn sync_rows(core: &Core) -> SyncRows {
    let c = core.probe.lock().expect("lock");
    let floors = c
        .prepare("SELECT kind, version, hlc_wall_ms, hlc_counter FROM app_sync_floor ORDER BY kind")
        .expect("prepare")
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("floors");
    let clock = c
        .prepare("SELECT k, wall_ms, counter FROM app_sync_clock ORDER BY k")
        .expect("prepare")
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("clock");
    (floors, clock)
}

fn floor_version(core: &Core, kind: u8) -> Option<i64> {
    sync_rows(core)
        .0
        .into_iter()
        .find(|r| r.0 == i64::from(kind))
        .map(|r| r.1)
}

#[test]
fn a_section_round_trips_and_pads_to_a_bucket() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    let key = kb(&rk);
    let small = a
        .core
        .account_section_seal(SETTINGS, 1, &[7; 10], NOW_MS)
        .expect("seal");
    let plain = plaintext(&key, SETTINGS, &small);
    assert_eq!(plain.len(), 4096, "a 10-byte body pads to 4 KiB");
    let s = parts(&plain);
    assert_eq!(
        (s.kind, s.version, s.writer, s.body.as_slice()),
        (4, 1, a.device, &[7u8; 10][..])
    );
    assert!(s.pad.iter().all(|b| *b == 0), "the pad is zeros");
    assert_eq!(
        a.core
            .account_section_open(SETTINGS, &small, 1, NOW_MS)
            .expect("open"),
        Some(vec![7; 10])
    );

    let big = vec![0xab; 5000];
    let stored = a
        .core
        .account_section_seal(READ, 1, &big, NOW_MS)
        .expect("seal");
    assert_eq!(
        plaintext(&key, READ, &stored).len(),
        16_384,
        "a 5000-byte body pads to 16 KiB"
    );
    assert_eq!(
        a.core
            .account_section_open(READ, &stored, 1, NOW_MS)
            .expect("open"),
        Some(big)
    );

    let largest = vec![1; 256 * 1024 - 200];
    let stored = a
        .core
        .account_section_seal(6, 1, &largest, NOW_MS)
        .expect("a body that fits 256 KiB");
    assert_eq!(plaintext(&key, 6, &stored).len(), 256 * 1024);
    assert_eq!(
        code(
            a.core
                .account_section_seal(SETTINGS, 2, &vec![1; 256 * 1024], NOW_MS)
        ),
        "E_CORE_INPUT",
        "a body that does not fit 256 KiB"
    );
    for kind in [0, 3, 8] {
        assert_eq!(
            code(a.core.account_section_seal(kind, 1, &[1], NOW_MS)),
            "E_CORE_INPUT",
            "kind {kind} is not an account section"
        );
    }
}

/// Review Focus 3: the floor refuses a rollback, and moves nothing.
#[test]
fn an_older_section_is_refused_by_the_floor() {
    let (mut a, _rk) = ready_core_with_key(0x42, "alice");
    let v2 = a
        .core
        .account_section_seal(SETTINGS, 2, b"two", NOW_MS)
        .expect("seal");
    let v3 = a
        .core
        .account_section_seal(SETTINGS, 3, b"three", NOW_MS)
        .expect("seal");
    assert_eq!(
        a.core
            .account_section_open(SETTINGS, &v3, 3, NOW_MS)
            .expect("open"),
        Some(b"three".to_vec())
    );
    assert_eq!(floor_version(&a, SETTINGS), Some(3));
    let before = sync_rows(&a);
    assert_eq!(
        a.core
            .account_section_open(SETTINGS, &v2, 2, NOW_MS)
            .expect("open"),
        None,
        "an older section is below the floor"
    );
    assert_eq!(
        a.core
            .account_section_open(SETTINGS, &v3, 3, NOW_MS)
            .expect("open"),
        None,
        "the same section again is at the floor"
    );
    assert_eq!(floor_version(&a, SETTINGS), Some(3), "the floor stays 3");
    assert_eq!(sync_rows(&a), before, "nothing moved");
    // The floor is per kind.
    let other = a
        .core
        .account_section_seal(READ, 1, b"read", NOW_MS)
        .expect("seal");
    assert_eq!(
        a.core
            .account_section_open(READ, &other, 1, NOW_MS)
            .expect("open"),
        Some(b"read".to_vec())
    );
    let v4 = a
        .core
        .account_section_seal(SETTINGS, 4, b"four", NOW_MS)
        .expect("seal");
    assert_eq!(
        a.core
            .account_section_open(SETTINGS, &v4, 4, NOW_MS)
            .expect("open"),
        Some(b"four".to_vec())
    );
    assert_eq!(floor_version(&a, SETTINGS), Some(4));
    // The floor survives a reload.
    let mut a = a.reopen();
    assert_eq!(
        a.core
            .account_section_open(SETTINGS, &v3, 3, NOW_MS)
            .expect("open"),
        None
    );
}

fn history(put_body: &[u8]) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(1).raw(put_body);
    e.into_vec()
}

/// Review Focus 3: a section written by a device this device's accepted list revoked is refused,
/// though it opens and its signature verifies.
#[test]
fn a_revoked_writer_is_refused() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    let mut b = enrolled_core(&a, &rk, NOW + 60);
    let first = b
        .core
        .account_section_seal(SETTINGS, 1, b"from b", NOW_MS)
        .expect("B seals");
    assert_eq!(
        code(a.core.account_section_open(SETTINGS, &first, 1, NOW_MS)),
        "E_CORE_INPUT",
        "B is not in the list A accepted yet"
    );
    let put_v2 = b.core.device_list_body().expect("B's list");
    a.core
        .own_device_list_update(&history(&put_v2))
        .expect("A adopts v2");
    assert_eq!(
        a.core
            .account_section_open(SETTINGS, &first, 1, NOW_MS)
            .expect("open"),
        Some(b"from b".to_vec()),
        "B listed and unrevoked"
    );

    let sealed = b.core.sealed_objects().expect("B's sealed objects");
    let (root, state) = decode_strict(&sealed, |d| {
        d.array(3)?;
        let root = d.bytes()?.to_vec();
        let state = d.bytes()?.to_vec();
        d.uint()?;
        Ok((root, state))
    })
    .expect("[root, state, uploaded]");
    // Sealed while B was listed, served only after the revocation: a fresh kind, so no floor masks it.
    let before_revocation = b
        .core
        .account_section_seal(6, 1, b"sealed before", NOW_MS + 1)
        .expect("B seals");
    a.core
        .device_list_revoke(&rk, &root, &state, &put_v2, &b.device, NOW + 120)
        .expect("A revokes B");
    a.core.device_list_published().expect("published");

    let second = b
        .core
        .account_section_seal(SETTINGS, 2, b"after revocation", NOW_MS + 5)
        .expect("B still seals");
    let before = sync_rows(&a);
    assert_eq!(
        code(a.core.account_section_open(SETTINGS, &second, 2, NOW_MS)),
        "E_CORE_WRITER_REVOKED",
        "a revoked writer"
    );
    assert_eq!(
        code(
            a.core
                .account_section_open(6, &before_revocation, 1, NOW_MS)
        ),
        "E_CORE_WRITER_REVOKED",
        "a section B sealed before its revocation, served after it"
    );
    assert_eq!(sync_rows(&a), before, "the refusals moved nothing");
    assert_eq!(floor_version(&a, SETTINGS), Some(1));
    assert_eq!(floor_version(&a, 6), None);
}

/// Ruling R16: a genuine section of a device the accepted own list revoked is refused with its own
/// code, so a client can write over a copy no listed device will reopen. An unlisted writer, a
/// signature that does not verify, or a stamp out of bounds stays `E_CORE_INPUT`, even under the
/// revoked device's id. Nothing moves either way.
#[test]
fn a_section_written_by_a_revoked_device_is_refused_distinctly() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    let key = kb(&rk);
    let mut b = enrolled_core(&a, &rk, NOW + 60);
    let put_v2 = b.core.device_list_body().expect("B's list");
    a.core
        .own_device_list_update(&history(&put_v2))
        .expect("A adopts v2");
    let sealed = b.core.sealed_objects().expect("B's sealed objects");
    let (root, state) = decode_strict(&sealed, |d| {
        d.array(3)?;
        let root = d.bytes()?.to_vec();
        let state = d.bytes()?.to_vec();
        d.uint()?;
        Ok((root, state))
    })
    .expect("[root, state, uploaded]");
    a.core
        .device_list_revoke(&rk, &root, &state, &put_v2, &b.device, NOW + 120)
        .expect("A revokes B");
    a.core.device_list_published().expect("published");

    let body = b.core.account_section_body(BLOCKS).expect("B's body");
    let genuine = b
        .core
        .account_section_seal(BLOCKS, 1, &body, NOW_MS)
        .expect("B still seals");
    let before = sync_rows(&a);
    assert_eq!(
        code(a.core.account_section_apply(BLOCKS, &genuine, 1, NOW_MS)),
        "E_CORE_WRITER_REVOKED",
        "a section its revoked writer signed"
    );

    let ahead = b
        .core
        .account_section_seal(BLOCKS, 1, &body, NOW_MS + 25 * 3600 * 1000)
        .expect("B seals ahead");
    assert_eq!(
        code(a.core.account_section_apply(BLOCKS, &ahead, 1, NOW_MS)),
        "E_CORE_INPUT",
        "a stamp out of bounds, from the revoked writer"
    );

    let mut s = parts(&plaintext(&key, BLOCKS, &genuine));
    let stranger = SigningKey::from_bytes(&[0x3c; 32]);
    let forged = reseal(&key, BLOCKS, &encode(&s, &stranger));
    assert_eq!(
        code(a.core.account_section_apply(BLOCKS, &forged, 1, NOW_MS)),
        "E_CORE_INPUT",
        "another key under the revoked device's id"
    );
    s.writer = [0x99; 16];
    let unlisted = reseal(&key, BLOCKS, &encode(&s, &stranger));
    assert_eq!(
        code(a.core.account_section_apply(BLOCKS, &unlisted, 1, NOW_MS)),
        "E_CORE_INPUT",
        "an unlisted writer"
    );
    assert_eq!(sync_rows(&a), before, "the refusals moved nothing");
    assert_eq!(floor_version(&a, BLOCKS), None);
}

#[test]
fn a_served_version_that_disagrees_is_refused() {
    let (mut a, _rk) = ready_core_with_key(0x42, "alice");
    let stored = a
        .core
        .account_section_seal(SETTINGS, 2, b"v2", NOW_MS)
        .expect("seal");
    let before = sync_rows(&a);
    for served in [1, 3] {
        assert_eq!(
            code(
                a.core
                    .account_section_open(SETTINGS, &stored, served, NOW_MS)
            ),
            "E_CORE_INPUT",
            "served {served}"
        );
    }
    assert_eq!(sync_rows(&a), before, "nothing moved");
    assert_eq!(
        a.core
            .account_section_open(SETTINGS, &stored, 2, NOW_MS)
            .expect("open"),
        Some(b"v2".to_vec())
    );
}

#[test]
fn a_section_sealed_for_another_kind_is_refused() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    let key = kb(&rk);
    let stored = a
        .core
        .account_section_seal(SETTINGS, 1, b"settings", NOW_MS)
        .expect("seal");
    let before = sync_rows(&a);
    assert_eq!(
        code(a.core.account_section_open(READ, &stored, 1, NOW_MS)),
        "E_CORE_INPUT",
        "the kind is bound in the aad"
    );
    // The same plaintext re-sealed under the other kind's aad: the inner kind still differs.
    let moved = reseal(&key, READ, &plaintext(&key, SETTINGS, &stored));
    assert_eq!(
        code(a.core.account_section_open(READ, &moved, 1, NOW_MS)),
        "E_CORE_INPUT",
        "the inner kind differs"
    );
    assert_eq!(
        code(
            a.core
                .account_section_open(SETTINGS, &[0x83, 0x01], 1, NOW_MS)
        ),
        "E_CORE_INPUT",
        "a malformed object"
    );
    assert_eq!(sync_rows(&a), before, "nothing moved");
}

#[test]
fn a_forged_signature_or_unlisted_writer_is_refused() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    let key = kb(&rk);
    let stored = a
        .core
        .account_section_seal(SETTINGS, 1, b"genuine", NOW_MS)
        .expect("seal");
    let mut s = parts(&plaintext(&key, SETTINGS, &stored));
    let before = sync_rows(&a);
    // A changed body under the original signature.
    let mut forged = s.clone();
    forged.body = b"forged!".to_vec();
    let plain = {
        let mut e = Encoder::new();
        e.array(9)
            .uint(1)
            .uint(forged.kind)
            .uint(forged.version)
            .bytes(&forged.writer)
            .uint(forged.wall)
            .uint(forged.counter)
            .bytes(&forged.body);
        let base = e.as_slice().len() + 2 + 64 + 1;
        e.bytes(&vec![0; 4096 - base - 2]).bytes(&forged.sig);
        e.into_vec()
    };
    assert_eq!(plain.len(), 4096);
    assert_eq!(
        code(
            a.core
                .account_section_open(SETTINGS, &reseal(&key, SETTINGS, &plain), 1, NOW_MS)
        ),
        "E_CORE_INPUT",
        "a signature that does not cover the body"
    );
    // Signed by a key the list does not name for this device.
    let stranger = SigningKey::from_bytes(&[0x3c; 32]);
    let plain = encode(&s, &stranger);
    assert_eq!(
        code(
            a.core
                .account_section_open(SETTINGS, &reseal(&key, SETTINGS, &plain), 1, NOW_MS)
        ),
        "E_CORE_INPUT",
        "another key under this device's id"
    );
    // A writer device the list does not name at all.
    s.writer = [0x99; 16];
    let plain = encode(&s, &stranger);
    assert_eq!(
        code(
            a.core
                .account_section_open(SETTINGS, &reseal(&key, SETTINGS, &plain), 1, NOW_MS)
        ),
        "E_CORE_INPUT",
        "an unlisted writer"
    );
    assert_eq!(sync_rows(&a), before, "nothing moved");
}

#[test]
fn the_clock_never_goes_backwards() {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    let key = kb(&rk);
    let clock = |core: &mut Core, now: u64| {
        let stored = core
            .core
            .account_section_seal(SETTINGS, 1, b"x", now)
            .expect("seal");
        let s = parts(&plaintext(&key, SETTINGS, &stored));
        (s.wall, s.counter)
    };
    assert_eq!(clock(&mut a, 2000), (2000, 0));
    assert_eq!(clock(&mut a, 1000), (2000, 1), "wall time went backwards");
    assert_eq!(clock(&mut a, 2000), (2000, 2), "the same wall time");
    assert_eq!(clock(&mut a, 3000), (3000, 0));

    // Opening a section from a clock ahead merges it.
    let mut b = enrolled_core(&a, &rk, NOW + 60);
    a.core
        .own_device_list_update(&history(&b.core.device_list_body().expect("list")))
        .expect("A adopts v2");
    let ahead = b
        .core
        .account_section_seal(READ, 1, b"ahead", 9000)
        .expect("B seals");
    a.core
        .account_section_open(READ, &ahead, 1, NOW_MS)
        .expect("open")
        .expect("a newer section");
    assert_eq!(clock(&mut a, 4000), (9000, 1), "merged with B's clock");
    let mut a = a.reopen();
    assert_eq!(
        clock(&mut a, 4000),
        (9000, 2),
        "the clock survives a reload"
    );
}

/// The skew rule's window, as in `account_record::MAX_SKEW_MS`.
const MAX_SKEW_MS: u64 = 24 * 60 * 60 * 1000;
const COUNTER_MAX: u64 = u32::MAX as u64;

/// A section of `kind` at `version`, stamped `(wall, counter)` and validly signed by `signer`
/// for `writer`, sealed under `key`.
#[allow(clippy::too_many_arguments)]
fn forged_by(
    signer: &SignatureKeyPair,
    writer: [u8; 16],
    key: &[u8; 32],
    kind: u8,
    version: u64,
    wall: u64,
    counter: u64,
    body: &[u8],
) -> Vec<u8> {
    let s = Section {
        kind: u64::from(kind),
        version,
        writer,
        wall,
        counter,
        body: body.to_vec(),
        pad: Vec::new(),
        sig: [0; 64],
    };
    let sig: [u8; 64] = signer
        .sign(&signed_part(&s))
        .expect("sign")
        .try_into()
        .expect("64 bytes");
    let mut e = Encoder::new();
    e.array(9)
        .uint(1)
        .uint(s.kind)
        .uint(s.version)
        .bytes(&s.writer)
        .uint(s.wall)
        .uint(s.counter)
        .bytes(&s.body);
    let rest = e.as_slice().len() + 2 + 64;
    e.bytes(&vec![0; 4096 - rest - 3]).bytes(&sig);
    let plain = e.into_vec();
    assert_eq!(plain.len(), 4096);
    reseal(key, kind, &plain)
}

/// A (adopted B's list), B, K_backup, the recovery key and B's device key for forging B's sections.
fn a_and_b() -> (Core, Core, [u8; 32], String, SignatureKeyPair) {
    let (mut a, rk) = ready_core_with_key(0x42, "alice");
    let key = kb(&rk);
    let b = enrolled_core(&a, &rk, NOW + 60);
    let put_v2 = b.core.device_list_body().expect("B's list");
    a.core
        .own_device_list_update(&history(&put_v2))
        .expect("A adopts v2");
    let dsk_pub = list_of(&put_v2)
        .lookup(&DeviceId::from_bytes(b.device))
        .expect("B listed")
        .dsk_pub;
    let b_dsk = SignatureKeyPair::read(
        &DillaStorage::new(b.probe.clone()),
        &dsk_pub,
        CIPHERSUITE.signature_algorithm(),
    )
    .expect("B's device key");
    (a, b, key, rk, b_dsk)
}

fn clock_row(core: &Core) -> (i64, i64) {
    let rows = sync_rows(core).1;
    assert_eq!(rows.len(), 1, "one clock row");
    (rows[0].1, rows[0].2)
}

/// Review fix round 2 (a, c): a stamp further ahead of the reader's time than `MAX_SKEW_MS`, a
/// counter above u32::MAX, or a wall above 2^53 is refused, validly signed by a listed device or
/// not, and moves nothing. A refused section opens on a later fetch once real time catches up.
#[test]
fn a_section_stamped_beyond_the_clock_bounds_is_refused() {
    let (mut a, b, key, _rk, b_dsk) = a_and_b();
    let before = sync_rows(&a);
    for (wall, counter, now, what) in [
        (
            NOW_MS + MAX_SKEW_MS + 1,
            0,
            NOW_MS,
            "a wall beyond the skew",
        ),
        (NOW_MS, COUNTER_MAX + 1, NOW_MS, "a counter above u32::MAX"),
        (
            NOW_MS,
            i64::MAX as u64 - 1,
            NOW_MS,
            "a counter near the end of i64",
        ),
        (
            1 << 53,
            COUNTER_MAX,
            NOW_MS,
            "the absolute caps at a realistic now",
        ),
        (
            (1 << 53) + 1,
            0,
            u64::MAX,
            "a wall above 2^53, whatever the time",
        ),
    ] {
        let stored = forged_by(&b_dsk, b.device, &key, READ, 1, wall, counter, b"x");
        assert_eq!(
            code(a.core.account_section_open(READ, &stored, 1, now)),
            "E_CORE_INPUT",
            "{what}"
        );
        assert_eq!(sync_rows(&a), before, "{what}: nothing moved");
    }
    let ahead = forged_by(
        &b_dsk,
        b.device,
        &key,
        READ,
        1,
        NOW_MS + MAX_SKEW_MS + 1,
        0,
        b"ahead",
    );
    assert_eq!(
        a.core
            .account_section_open(READ, &ahead, 1, NOW_MS + 1)
            .expect("open"),
        Some(b"ahead".to_vec()),
        "the refused section opens once the reader's time catches up"
    );
}

/// Review fix round 2 (b): the most a listed device can plant, `(now + MAX_SKEW_MS, u32::MAX)`, is
/// accepted; it stalls this device's writes only until real time passes the planted wall, and
/// what this device then writes opens on a third device.
#[test]
fn a_planted_stamp_at_the_skew_stalls_writes_only_until_its_wall() {
    let (mut a, b, key, rk, b_dsk) = a_and_b();
    let planted = NOW_MS + MAX_SKEW_MS;
    let stored = forged_by(
        &b_dsk,
        b.device,
        &key,
        READ,
        1,
        planted,
        COUNTER_MAX,
        b"planted",
    );
    assert_eq!(
        a.core
            .account_section_open(READ, &stored, 1, NOW_MS)
            .expect("open"),
        Some(b"planted".to_vec())
    );
    assert_eq!(clock_row(&a), (planted as i64, COUNTER_MAX as i64));
    assert_eq!(
        a.core
            .account_section_seal(SETTINGS, 1, b"stalled", NOW_MS)
            .expect_err("the counter is at its cap")
            .code,
        "E_CORE_STATE",
        "until real time passes the planted wall"
    );
    assert_eq!(clock_row(&a), (planted as i64, COUNTER_MAX as i64));
    let sealed = a
        .core
        .account_section_seal(SETTINGS, 1, b"after", planted + 1)
        .expect("real time passed the planted wall");
    let s = parts(&plaintext(&key, SETTINGS, &sealed));
    assert_eq!((s.wall, s.counter), (planted + 1, 0), "the counter resets");
    // A third device, enrolled after B, lists A.
    let mut c = enrolled_core(&b, &rk, NOW + 90);
    assert_eq!(
        c.core
            .account_section_open(SETTINGS, &sealed, 1, planted + 1)
            .expect("open"),
        Some(b"after".to_vec())
    );
}

/// Review fix round 2 (d): after an accepted merge, a thousand seals all succeed and all open on
/// another reader: the first half at the device's own time, below the merged wall (the counter
/// ticks on the merged wall), the rest at later walls.
#[test]
fn a_merged_clock_keeps_sealing_and_every_section_opens_elsewhere() {
    let (mut a, mut b, key, _rk, b_dsk) = a_and_b();
    let merged = forged_by(&b_dsk, b.device, &key, READ, 1, NOW_MS + 1000, 7, b"m");
    a.core
        .account_section_open(READ, &merged, 1, NOW_MS)
        .expect("open")
        .expect("accepted");
    assert_eq!(clock_row(&a), ((NOW_MS + 1000) as i64, 7));
    let at = |v: u64| if v <= 500 { NOW_MS } else { NOW_MS + 2000 + v };
    let sealed: Vec<Vec<u8>> = (1..=1000u64)
        .map(|v| {
            a.core
                .account_section_seal(SETTINGS, v, b"later", at(v))
                .expect("A seals")
        })
        .collect();
    let s = parts(&plaintext(&key, SETTINGS, &sealed[499]));
    assert_eq!(
        (s.wall, s.counter),
        (NOW_MS + 1000, 7 + 500),
        "a seal below the merged wall ticks the counter on it"
    );
    for (i, stored) in sealed.iter().enumerate() {
        let v = i as u64 + 1;
        assert_eq!(
            b.core
                .account_section_open(SETTINGS, stored, v, at(v))
                .expect("B opens"),
            Some(b"later".to_vec()),
            "version {v}"
        );
    }
}

// ---- Task 6: section merges ----

const BLOCKS: u8 = 6;
const VERIFIED: u8 = 7;
const GROUP_A: [u8; 16] = [0x61; 16];
const ROOT_A: [u8; 16] = [0x62; 16];
const PEER: [u8; 16] = [0x77; 16];

/// A READ body: `[[group, seq, at]…]` and `[[group, root, seq, at]…]`.
fn read_body(
    groups: &[([u8; 16], u64, u64)],
    threads: &[([u8; 16], [u8; 16], u64, u64)],
) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(2).array(groups.len());
    for (g, seq, at) in groups {
        e.array(3).bytes(g).uint(*seq).uint(*at);
    }
    e.array(threads.len());
    for (g, r, seq, at) in threads {
        e.array(4).bytes(g).bytes(r).uint(*seq).uint(*at);
    }
    e.into_vec()
}

/// A BLOCKS body: `[[user, wall, counter, since|null]…]`.
fn blocks_body(rows: &[([u8; 16], u64, u64, Option<u64>)]) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(rows.len());
    for (u, w, n, since) in rows {
        e.array(4).bytes(u).uint(*w).uint(*n).opt_uint(*since);
    }
    e.into_vec()
}

/// A VERIFIED body: `[[user, umk_pub, verified, wall, counter]…]`.
fn verified_body(rows: &[VerifiedRow]) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(rows.len());
    for (u, k, v, w, n) in rows {
        e.array(5).bytes(u).bytes(k).uint(*v).uint(*w).uint(*n);
    }
    e.into_vec()
}

/// A one-entry SETTINGS body.
fn setting_body(key: &str, wall: u64, counter: u64, value: &str) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(1)
        .array(4)
        .text(key)
        .uint(wall)
        .uint(counter)
        .text(value);
    e.into_vec()
}

type SettingRow = (String, u64, u64, Option<String>);

fn opt_text(
    d: &mut dilla_core::cbor::Decoder<'_>,
) -> Result<Option<String>, dilla_core::cbor::CborError> {
    if d.try_null()? {
        Ok(None)
    } else {
        Ok(Some(d.text()?.to_owned()))
    }
}

fn settings_rows(body: &[u8]) -> Vec<SettingRow> {
    decode_strict(body, |d| {
        let n = d.array_len()?;
        let mut out = Vec::new();
        for _ in 0..n {
            d.array(4)?;
            let k = d.text()?.to_owned();
            let (w, c) = (d.uint()?, d.uint()?);
            out.push((k, w, c, opt_text(d)?));
        }
        Ok(out)
    })
    .expect("settings body")
}

fn changed_settings(answer: &[u8]) -> Vec<(String, Option<String>)> {
    decode_strict(answer, |d| {
        let n = d.array_len()?;
        let mut out = Vec::new();
        for _ in 0..n {
            d.array(2)?;
            let k = d.text()?.to_owned();
            out.push((k, opt_text(d)?));
        }
        Ok(out)
    })
    .expect("changed settings")
}

fn blocks_rows(body: &[u8]) -> Vec<([u8; 16], u64, u64, Option<u64>)> {
    decode_strict(body, |d| {
        let n = d.array_len()?;
        let mut out = Vec::new();
        for _ in 0..n {
            d.array(4)?;
            out.push((d.bytes_exact()?, d.uint()?, d.uint()?, d.opt_uint()?));
        }
        Ok(out)
    })
    .expect("blocks body")
}

type VerifiedRow = ([u8; 16], [u8; 32], u64, u64, u64);

fn verified_rows(body: &[u8]) -> Vec<VerifiedRow> {
    decode_strict(body, |d| {
        let n = d.array_len()?;
        let mut out = Vec::new();
        for _ in 0..n {
            d.array(5)?;
            out.push((
                d.bytes_exact()?,
                d.bytes_exact()?,
                d.uint()?,
                d.uint()?,
                d.uint()?,
            ));
        }
        Ok(out)
    })
    .expect("verified body")
}

fn blocked(core: &Core) -> Vec<[u8; 16]> {
    decode_strict(&core.core.blocked_users().expect("blocked"), |d| {
        let n = d.array_len()?;
        let mut out = Vec::new();
        for _ in 0..n {
            d.array(2)?;
            out.push(d.bytes_exact()?);
            d.uint()?;
        }
        Ok(out)
    })
    .expect("blocked users")
}

/// Gives `core` an active group row for `group` with 100 rows, as a joined group has.
fn hold(core: &Core, group: &[u8; 16]) {
    let mut target = *group;
    target[15] ^= 0x5a;
    hold_channel(core, group, &target);
}

/// Gives `core` an active group row for `group` whose target is `channel`.
fn hold_channel(core: &Core, group: &[u8; 16], channel: &[u8; 16]) {
    core.probe
        .lock()
        .expect("lock")
        .execute(
            "INSERT INTO app_groups (group_id, kind, target_id, state, next_seq) \
             VALUES (?1, 1, ?2, 2, 101)",
            rusqlite::params![group.as_slice(), channel.as_slice()],
        )
        .expect("a held group");
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The READ body's groups and threads.
type ReadRows = (
    Vec<([u8; 16], u64, u64)>,
    Vec<([u8; 16], [u8; 16], u64, u64)>,
);

fn read_rows(body: &[u8]) -> ReadRows {
    decode_strict(body, |d| {
        d.array(2)?;
        let mut groups = Vec::new();
        for _ in 0..d.array_len()? {
            d.array(3)?;
            groups.push((d.bytes_exact()?, d.uint()?, d.uint()?));
        }
        let mut threads = Vec::new();
        for _ in 0..d.array_len()? {
            d.array(4)?;
            threads.push((d.bytes_exact()?, d.bytes_exact()?, d.uint()?, d.uint()?));
        }
        Ok((groups, threads))
    })
    .expect("read body")
}

fn sync_key_count(core: &Core, kind: u8) -> i64 {
    core.probe
        .lock()
        .expect("lock")
        .query_row(
            "SELECT count(*) FROM app_sync_keys WHERE kind = ?1",
            [i64::from(kind)],
            |r| r.get(0),
        )
        .expect("count")
}

/// `writer` seals `body` as `kind` at `version` and `reader` applies it, at `now_ms`.
fn ship(
    writer: &mut Core,
    reader: &mut Core,
    kind: u8,
    version: u64,
    body: &[u8],
    now_ms: u64,
) -> Result<Option<Vec<u8>>, ClientError> {
    let stored = writer
        .core
        .account_section_seal(kind, version, body, now_ms)
        .expect("seal");
    reader
        .core
        .account_section_apply(kind, &stored, version, now_ms)
}

#[test]
fn read_markers_merge_to_the_maximum() {
    let (mut a, _rk) = ready_core_with_key(0x42, "alice");
    hold(&a, &GROUP_A);
    let merge = |a: &mut Core, g: u64, t: u64| {
        a.core
            .account_section_merge(
                READ,
                &read_body(&[(GROUP_A, g, 100)], &[(GROUP_A, ROOT_A, t, 100)]),
                NOW_MS,
            )
            .expect("merge")
    };
    let markers = |a: &Core| {
        (
            a.core.read_marker(&GROUP_A).expect("marker"),
            a.core
                .thread_read_marker(&GROUP_A, &ROOT_A)
                .expect("thread marker"),
        )
    };
    merge(&mut a, 5, 7);
    assert_eq!(markers(&a), (5, 7));
    merge(&mut a, 3, 2);
    assert_eq!(
        markers(&a),
        (5, 7),
        "a marker never moves back through sync"
    );
    merge(&mut a, 9, 8);
    assert_eq!(markers(&a), (9, 8));
    assert_eq!(
        a.core.account_section_body(READ).expect("body"),
        read_body(&[(GROUP_A, 9, 100)], &[(GROUP_A, ROOT_A, 8, 100)]),
        "the body carries the maximum"
    );
}

#[test]
fn an_unblock_on_one_device_beats_an_older_block() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    pin_peer(&mut a);
    a.core.block_user(&PEER, NOW).expect("A blocks");
    assert_eq!(
        blocks_rows(&a.core.account_section_body(BLOCKS).expect("body")),
        vec![(PEER, NOW_MS, 0, Some(NOW))],
        "the block is stamped with the device's real time"
    );
    b.core.block_user(&PEER, NOW + 1).expect("B blocks");
    b.core
        .unblock_user(&PEER, NOW + 5)
        .expect("B unblocks later");
    let body = b.core.account_section_body(BLOCKS).expect("B's body");
    assert_eq!(blocks_rows(&body), vec![(PEER, NOW_MS + 5000, 0, None)]);
    ship(&mut b, &mut a, BLOCKS, 1, &body, NOW_MS + 6000)
        .expect("apply")
        .expect("above the floor");
    assert_eq!(
        blocked(&a),
        Vec::<[u8; 16]>::new(),
        "the newer unblock wins"
    );
    // An older block changes nothing.
    let older = blocks_body(&[(PEER, NOW_MS + 4000, 9, Some(NOW))]);
    a.core
        .account_section_merge(BLOCKS, &older, NOW_MS + 6000)
        .expect("merge");
    assert_eq!(blocked(&a), Vec::<[u8; 16]>::new());
    assert_eq!(
        blocks_rows(&a.core.account_section_body(BLOCKS).expect("body")),
        vec![(PEER, NOW_MS + 5000, 0, None)]
    );
    // B's newer block wins back.
    b.core.block_user(&PEER, NOW + 7).expect("B blocks again");
    let body = b.core.account_section_body(BLOCKS).expect("B's body");
    ship(&mut b, &mut a, BLOCKS, 2, &body, NOW_MS + 8000)
        .expect("apply")
        .expect("above the floor");
    assert_eq!(blocked(&a), vec![PEER]);
}

#[test]
fn settings_merge_by_the_newest_writer() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    hold_channel(&a, &[0x6d; 16], &[0x6c; 16]);
    a.core
        .sync_setting_record("density", Some("compact"), NOW_MS)
        .expect("A records");
    b.core
        .sync_setting_record("density", Some("cozy"), NOW_MS + 10)
        .expect("B records");
    b.core
        .sync_setting_record(
            "notify.mute.channel.6c6c6c6c6c6c6c6c6c6c6c6c6c6c6c6c",
            Some("1"),
            NOW_MS + 11,
        )
        .expect("B records a mute");
    let body = b.core.account_section_body(SETTINGS).expect("B's body");
    let changed = ship(&mut b, &mut a, SETTINGS, 1, &body, NOW_MS + 20)
        .expect("apply")
        .expect("above the floor");
    assert_eq!(
        changed_settings(&changed),
        vec![
            ("density".to_owned(), Some("cozy".to_owned())),
            (
                "notify.mute.channel.6c6c6c6c6c6c6c6c6c6c6c6c6c6c6c6c".to_owned(),
                Some("1".to_owned())
            )
        ]
    );
    // An older writer loses, and nothing changes.
    let changed = a
        .core
        .account_section_merge(
            SETTINGS,
            &setting_body("density", NOW_MS + 5, 3, "roomy"),
            NOW_MS + 20,
        )
        .expect("merge");
    assert_eq!(changed_settings(&changed), vec![]);
    // A newer local write wins on the next merge into B.
    a.core
        .sync_setting_record("density", None, NOW_MS + 30)
        .expect("A clears it");
    let body = a.core.account_section_body(SETTINGS).expect("A's body");
    assert_eq!(
        settings_rows(&body)[0],
        ("density".to_owned(), NOW_MS + 30, 0, None)
    );
    let changed = ship(&mut a, &mut b, SETTINGS, 2, &body, NOW_MS + 40)
        .expect("apply")
        .expect("above the floor");
    assert_eq!(
        changed_settings(&changed),
        vec![("density".to_owned(), None)]
    );
}

/// Wire 10: `emoji.tone` and `emoji.recent` follow the account, bounded as every synced value
/// (1024 bytes); a tone's tombstone is "no tone" (plan rulings R3, R4).
#[test]
fn emoji_settings_sync() {
    let (mut a, _rk) = ready_core_with_key(0x42, "alice");
    for key in ["emoji.tone", "emoji.recent"] {
        assert!(dilla_core::client::synced_setting(key), "{key}");
        assert!(dilla_core::client::SYNCED_SETTINGS.contains(&key), "{key}");
    }
    a.core
        .sync_setting_record("emoji.tone", Some("3"), NOW_MS)
        .expect("a tone");
    assert_eq!(
        a.core.sync_setting_value("emoji.tone").expect("value"),
        Some("3".to_owned())
    );
    a.core
        .sync_setting_record("emoji.tone", None, NOW_MS + 1)
        .expect("no tone");
    assert_eq!(
        a.core.sync_setting_value("emoji.tone").expect("value"),
        None
    );

    let at_cap = "A".repeat(1024);
    a.core
        .sync_setting_record("emoji.recent", Some(&at_cap), NOW_MS + 2)
        .expect("1024 bytes");
    assert_eq!(
        code(
            a.core
                .sync_setting_record("emoji.recent", Some(&"A".repeat(1025)), NOW_MS + 3)
        ),
        "E_CORE_INPUT"
    );
    assert_eq!(
        a.core.sync_setting_value("emoji.recent").expect("value"),
        Some(at_cap),
        "the refused value changed nothing"
    );
}

#[test]
fn per_device_settings_are_refused() {
    let (mut a, _rk) = ready_core_with_key(0x42, "alice");
    for key in [
        "voice.input",
        "layout.sidebarWidth",
        "keys.globalMute",
        "notify.desktop",
        "drafts.x",
        "notify.mute.channel.",
    ] {
        assert_eq!(
            code(a.core.sync_setting_record(key, Some("1"), NOW_MS)),
            "E_CORE_INPUT",
            "{key}"
        );
    }
    for key in [
        "density",
        "keys.mute",
        "voice.pttChord",
        "notify.mute.community.c1",
        // The two sound switches that replaced `notify.sounds` (Task 8).
        "notify.sound.voice",
        "notify.sound.ring",
    ] {
        a.core
            .sync_setting_record(key, Some("1"), NOW_MS)
            .expect(key);
    }
    // A per-device key in a section is never taken.
    let changed = a
        .core
        .account_section_merge(
            SETTINGS,
            &setting_body("voice.input", NOW_MS + 1, 0, "mic"),
            NOW_MS + 2,
        )
        .expect("merge");
    assert_eq!(changed_settings(&changed), vec![]);
    assert!(
        settings_rows(&a.core.account_section_body(SETTINGS).expect("body"))
            .iter()
            .all(|r| r.0 != "voice.input")
    );
}

/// A block held before account sync is seeded once at stamp (0, 0), so it syncs and any later
/// change on any device orders after it.
#[test]
fn a_block_held_before_sync_is_seeded_once() {
    let (mut a, _rk) = ready_core_with_key(0x42, "alice");
    a.core.block_user(&PEER, NOW).expect("block");
    {
        let c = a.probe.lock().expect("lock");
        c.execute_batch(
            "DELETE FROM app_sync_keys; DELETE FROM app_sync_dirty; \
             DELETE FROM app_meta WHERE k = 'sync_keys_v1';",
        )
        .expect("a store from before account sync");
    }
    let a = a.reopen();
    assert_eq!(
        blocks_rows(&a.core.account_section_body(BLOCKS).expect("body")),
        vec![(PEER, 0, 0, Some(NOW))]
    );
    assert_eq!(a.core.account_section_dirty().expect("dirty"), vec![BLOCKS]);
}

#[test]
fn blocking_marks_the_blocks_section_dirty() {
    let (mut a, _rk) = ready_core_with_key(0x42, "alice");
    assert_eq!(
        a.core.account_section_dirty().expect("dirty"),
        Vec::<u8>::new()
    );
    a.core.block_user(&PEER, NOW).expect("block");
    assert_eq!(a.core.account_section_dirty().expect("dirty"), vec![BLOCKS]);
    let body = a.core.account_section_body(BLOCKS).expect("body");
    a.core
        .account_section_seal(BLOCKS, 1, &body, NOW_MS)
        .expect("seal");
    // A change after the seal keeps the kind dirty past its upload.
    a.core.block_user(&[0x78; 16], NOW).expect("block");
    a.core
        .account_section_uploaded(BLOCKS, 1)
        .expect("uploaded");
    assert_eq!(a.core.account_section_dirty().expect("dirty"), vec![BLOCKS]);
    let body = a.core.account_section_body(BLOCKS).expect("body");
    a.core
        .account_section_seal(BLOCKS, 2, &body, NOW_MS + 1)
        .expect("seal");
    a.core
        .account_section_uploaded(BLOCKS, 2)
        .expect("uploaded");
    assert_eq!(
        a.core.account_section_dirty().expect("dirty"),
        Vec::<u8>::new()
    );
}

/// A user whose device lists A ingests by push: their UMK and SSK.
struct Keys {
    umk: dilla_core::identity::UmkSigner,
    ssk: dilla_core::identity::SskSigner,
}

impl Keys {
    fn new(seed: u8) -> Self {
        Self {
            umk: dilla_core::identity::UmkSigner::from_bytes(&[seed; 32]),
            ssk: dilla_core::identity::SskSigner::from_bytes(&[seed ^ 0x5a; 32]),
        }
    }

    fn umk(&self) -> [u8; 32] {
        self.umk.public()
    }

    /// The push of a one-device v1 list for `user`.
    fn push(&self, user: [u8; 16]) -> Vec<u8> {
        use dilla_core::bot::device_list_push::{DeviceListPush, DeviceListRow};
        use dilla_core::identity::{DeviceEntry, DeviceList, DeviceListUnsigned, Tier};
        use dilla_core::ids::UserId;
        let unsigned = DeviceListUnsigned {
            v: 1,
            user_id: UserId::from_bytes(user),
            version: 1,
            prev_hash: [0; 32],
            entries: vec![DeviceEntry {
                device_id: DeviceId::from_bytes([0x79; 16]),
                dsk_pub: dilla_core::identity::SskSigner::from_bytes(&[0x66; 32]).public(),
                tier: Tier::Native,
                added_at: 100,
                revoked_at: None,
            }],
        };
        let sig_ssk = self.ssk.sign_device_list(&unsigned);
        let list = DeviceList { unsigned, sig_ssk };
        let ssk_pub = self.ssk.public();
        DeviceListPush {
            umk_pub: self.umk.public(),
            ssk_pub,
            sig_umk_ssk: self.umk.sign_ssk(&ssk_pub),
            history: vec![DeviceListRow {
                version: 1,
                blob: list.encode(),
                ssk_signature: list.sig_ssk,
                prev_hash: [0; 32],
            }],
        }
        .encode()
    }
}

/// The pin of `user` in the trust state: (umk, verified, changed).
fn pin(core: &Core, user: &[u8; 16]) -> ([u8; 32], u64, Option<[u8; 32]>) {
    decode_strict(&core.core.trust_state().expect("trust state"), |d| {
        let n = d.array_len()?;
        let mut found = None;
        for _ in 0..n {
            d.array(6)?;
            let candidate = d.bytes_exact::<16>()?;
            let umk = d.bytes_exact::<32>()?;
            d.uint()?;
            let verified = d.uint()?;
            let changed = d.opt_bytes_exact::<32>()?;
            d.skip()?;
            if candidate == *user {
                found = Some((umk, verified, changed));
            }
        }
        Ok(found)
    })
    .expect("trust state shape")
    .expect("pinned")
}

/// Review Focus 3: A has a pending change from K1 to K2. B's newer `verified = 1` for K1 does
/// not cross it: A stays unverified, and A's next body carries `verified = 0` for K2.
#[test]
fn verified_never_crosses_a_key_change() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    let (k1, k2) = (Keys::new(0x31), Keys::new(0x32));
    a.core
        .ingest_device_list(&PEER, &k1.push(PEER), NOW)
        .expect("K1 pinned");
    a.core
        .ingest_device_list(&PEER, &k2.push(PEER), NOW + 1)
        .expect("K2 held");
    assert_eq!(pin(&a, &PEER), (k1.umk(), 0, Some(k2.umk())));
    let own_row = vec![(PEER, k2.umk(), 0, (NOW + 1) * 1000, 0)];
    assert_eq!(
        verified_rows(&a.core.account_section_body(VERIFIED).expect("body")),
        own_row,
        "the key change un-verifies with the device's real time"
    );
    let body = verified_body(&[(PEER, k1.umk(), 1, NOW_MS + 10_000, 0)]);
    ship(&mut b, &mut a, VERIFIED, 1, &body, NOW_MS + 20_000)
        .expect("apply")
        .expect("above the floor");
    assert_eq!(
        pin(&a, &PEER),
        (k1.umk(), 0, Some(k2.umk())),
        "A stays unverified"
    );
    // The pending change is asserted again above B's stamp: the clock rose to it, and the
    // re-assertion ticks at A's time.
    assert_eq!(
        verified_rows(&a.core.account_section_body(VERIFIED).expect("body")),
        vec![(PEER, k2.umk(), 0, NOW_MS + 20_000, 1)],
        "A's next body carries verified = 0 for K2, newer than B's verification"
    );
    assert_eq!(
        a.core.account_section_dirty().expect("dirty"),
        vec![VERIFIED]
    );
}

/// Review fix round 1: a verification for a key other than the one pinned now is never taken,
/// though newer.
#[test]
fn a_verification_of_another_key_than_the_pinned_one_is_refused() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    let (k1, k2) = (Keys::new(0x31), Keys::new(0x32));
    a.core
        .ingest_device_list(&PEER, &k2.push(PEER), NOW)
        .expect("K2 pinned on first sight");
    let body = verified_body(&[(PEER, k1.umk(), 1, NOW_MS + 10_000, 0)]);
    ship(&mut b, &mut a, VERIFIED, 1, &body, NOW_MS + 20_000)
        .expect("apply")
        .expect("above the floor");
    assert_eq!(pin(&a, &PEER), (k2.umk(), 0, None), "K2 stays unverified");
}

/// Review fix round 1: a verification for a contact this device has not pinned is kept, and
/// applies once the contact is pinned under that key.
#[test]
fn a_verification_for_a_contact_pinned_later_applies_on_pinning() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    let k1 = Keys::new(0x31);
    let body = verified_body(&[(PEER, k1.umk(), 1, NOW_MS + 10, 0)]);
    ship(&mut b, &mut a, VERIFIED, 1, &body, NOW_MS + 20)
        .expect("apply")
        .expect("above the floor");
    a.core
        .ingest_device_list(&PEER, &k1.push(PEER), NOW + 1)
        .expect("K1 pinned");
    assert_eq!(pin(&a, &PEER), (k1.umk(), 1, None), "verified on pinning");
}

/// Review fix round 1: entries this device cannot apply travel on in its next upload, so a new
/// device's first upload never erases the account's verifications.
#[test]
fn an_upload_relays_entries_this_device_cannot_apply() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    let rows = vec![
        ([0x71; 16], [0x11; 32], 1, NOW_MS + 10, 0),
        ([0x72; 16], [0x12; 32], 0, NOW_MS + 11, 2),
    ];
    ship(
        &mut b,
        &mut a,
        VERIFIED,
        1,
        &verified_body(&rows),
        NOW_MS + 20,
    )
    .expect("apply")
    .expect("above the floor");
    assert_eq!(
        verified_rows(&a.core.account_section_body(VERIFIED).expect("body")),
        rows
    );
}

/// Review fix round 1: a synced-looking key this release does not know is relayed but not
/// handed to the client; a per-device key is neither.
#[test]
fn an_unknown_synced_key_is_relayed_but_not_applied() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    let mut e = Encoder::new();
    e.array(2);
    e.array(4)
        .text("theme.future")
        .uint(NOW_MS)
        .uint(0)
        .text("dusk");
    e.array(4)
        .text("voice.input")
        .uint(NOW_MS)
        .uint(0)
        .text("mic");
    let changed = ship(&mut b, &mut a, SETTINGS, 1, &e.into_vec(), NOW_MS + 1)
        .expect("apply")
        .expect("above the floor");
    assert_eq!(
        changed_settings(&changed),
        vec![],
        "nothing the client applies"
    );
    assert_eq!(
        settings_rows(&a.core.account_section_body(SETTINGS).expect("body")),
        vec![(
            "theme.future".to_owned(),
            NOW_MS,
            0,
            Some("dusk".to_owned())
        )]
    );
}

/// Review fix round 1: a marker moved back stays on this device when the old maximum arrives
/// again; a newer one moves it.
#[test]
fn a_marker_moved_back_stays_local_across_a_merge() {
    let (mut a, _rk) = ready_core_with_key(0x42, "alice");
    {
        let c = a.probe.lock().expect("lock");
        c.execute(
            "INSERT INTO app_groups (group_id, kind, target_id, state, next_seq) \
             VALUES (?1, 1, ?2, 2, 101)",
            rusqlite::params![GROUP_A.as_slice(), [0x63u8; 16].as_slice()],
        )
        .expect("a group with 100 rows");
    }
    a.core.mark_read(&GROUP_A, 50, 10).expect("read to 50");
    a.core
        .set_read_marker(&GROUP_A, 40, 11)
        .expect("mark unread");
    assert_eq!(a.core.read_marker(&GROUP_A).expect("marker"), 40);
    a.core
        .account_section_merge(READ, &read_body(&[(GROUP_A, 50, 10)], &[]), NOW_MS)
        .expect("merge");
    assert_eq!(
        a.core.read_marker(&GROUP_A).expect("marker"),
        40,
        "stays local"
    );
    a.core
        .account_section_merge(READ, &read_body(&[(GROUP_A, 60, 12)], &[]), NOW_MS)
        .expect("merge");
    assert_eq!(a.core.read_marker(&GROUP_A).expect("marker"), 60);
}

/// Review fix round 1: two devices that hold the same entries at an equal stamp settle on the same
/// one, whichever order they merge in.
#[test]
fn equal_stamps_converge_in_either_order() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    let x = setting_body("density", NOW_MS, 4, "cozy");
    let y = setting_body("density", NOW_MS, 4, "compact");
    let bx = blocks_body(&[(PEER, NOW_MS, 4, None)]);
    let by = blocks_body(&[(PEER, NOW_MS, 4, Some(NOW))]);
    for (kind, first, second) in [(SETTINGS, &x, &y), (BLOCKS, &bx, &by)] {
        a.core
            .account_section_merge(kind, first, NOW_MS)
            .expect("A");
        a.core
            .account_section_merge(kind, second, NOW_MS)
            .expect("A");
        b.core
            .account_section_merge(kind, second, NOW_MS)
            .expect("B");
        b.core
            .account_section_merge(kind, first, NOW_MS)
            .expect("B");
        assert_eq!(
            a.core.account_section_body(kind).expect("A"),
            b.core.account_section_body(kind).expect("B"),
            "kind {kind}"
        );
    }
    assert_eq!(blocked(&a), blocked(&b));
}

/// Review fix round 1 (minor 2): a local change made after a merge orders after the merged entry,
/// even when the device's time is behind it.
#[test]
fn a_local_change_after_a_merge_orders_after_it() {
    let (mut a, _rk) = ready_core_with_key(0x42, "alice");
    a.core
        .account_section_merge(
            SETTINGS,
            &setting_body("density", NOW_MS + 50_000, 3, "cozy"),
            NOW_MS + 60_000,
        )
        .expect("merge");
    a.core
        .sync_setting_record("density", Some("compact"), NOW_MS)
        .expect("record");
    assert_eq!(
        settings_rows(&a.core.account_section_body(SETTINGS).expect("body")),
        vec![(
            "density".to_owned(),
            NOW_MS + 50_000,
            4,
            Some("compact".to_owned())
        )]
    );
}

/// Review fix round 1: turning sync on seeds the device's settings below every stamp, so the
/// account's existing settings win.
#[test]
fn turning_sync_on_does_not_overwrite_the_accounts_settings() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    a.core
        .sync_setting_record("density", Some("cozy"), NOW_MS)
        .expect("A records");
    b.core
        .sync_setting_seed("density", "compact")
        .expect("B seeds");
    b.core
        .sync_setting_seed("reduceMotion", "1")
        .expect("B seeds");
    assert_eq!(
        b.core.account_section_dirty().expect("dirty"),
        vec![SETTINGS]
    );
    assert_eq!(
        code(b.core.sync_setting_seed("voice.input", "mic")),
        "E_CORE_INPUT"
    );
    let body = a.core.account_section_body(SETTINGS).expect("A's body");
    let changed = ship(&mut a, &mut b, SETTINGS, 1, &body, NOW_MS + 1)
        .expect("apply")
        .expect("above the floor");
    assert_eq!(
        changed_settings(&changed),
        vec![("density".to_owned(), Some("cozy".to_owned()))]
    );
    // A seed never replaces an entry.
    b.core.sync_setting_seed("density", "roomy").expect("no-op");
    assert_eq!(
        settings_rows(&b.core.account_section_body(SETTINGS).expect("body")),
        vec![
            ("density".to_owned(), NOW_MS, 0, Some("cozy".to_owned())),
            ("reduceMotion".to_owned(), 0, 0, Some("1".to_owned())),
        ]
    );
}

/// Review fix round 1: a heavy reader's READ body is a bounded subset, newest first, so it still
/// seals, and the newest markers sync.
#[test]
fn a_heavy_reader_still_seals_its_read_markers() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    {
        let mut c = a.probe.lock().expect("lock");
        let tx = c.transaction().expect("tx");
        for i in 0..20_000u32 {
            let mut g = [0u8; 16];
            g[..4].copy_from_slice(&i.to_be_bytes());
            tx.execute(
                "INSERT INTO app_read_state (group_id, last_read_seq, last_read_at) VALUES (?1, ?2, ?3)",
                rusqlite::params![g.as_slice(), 1000 + i64::from(i), 1_000_000 + i64::from(i)],
            )
            .expect("group marker");
            let mut r = [0xffu8; 16];
            r[..4].copy_from_slice(&i.to_be_bytes());
            tx.execute(
                "INSERT INTO app_thread_read_state (group_id, root, last_read_seq, last_read_at) \
                 VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![
                    g.as_slice(),
                    r.as_slice(),
                    2000 + i64::from(i),
                    1_000_000 + i64::from(i)
                ],
            )
            .expect("thread marker");
        }
        tx.commit().expect("commit");
    }
    let body = a.core.account_section_body(READ).expect("body");
    assert!(body.len() <= 192 << 10, "within the budget: {}", body.len());
    let stored = a
        .core
        .account_section_seal(READ, 1, &body, NOW_MS)
        .expect("a heavy reader still seals");
    let newest = 19_999u32.to_be_bytes();
    let mut g = [0u8; 16];
    g[..4].copy_from_slice(&newest);
    let mut r = [0xffu8; 16];
    r[..4].copy_from_slice(&newest);
    hold(&b, &g);
    hold(&b, &[0u8; 16]);
    b.core
        .account_section_apply(READ, &stored, 1, NOW_MS)
        .expect("apply")
        .expect("above the floor");
    assert_eq!(b.core.read_marker(&g).expect("marker"), 1000 + 19_999);
    assert_eq!(
        b.core.thread_read_marker(&g, &r).expect("thread"),
        2000 + 19_999
    );
    let oldest = [0u8; 16];
    assert_eq!(
        b.core.read_marker(&oldest).expect("marker"),
        0,
        "the oldest stay local"
    );
}

#[test]
fn a_newer_unverify_wins() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    let k1 = Keys::new(0x31);
    a.core
        .ingest_device_list(&PEER, &k1.push(PEER), NOW)
        .expect("K1 pinned");
    assert_eq!(pin(&a, &PEER).1, 0);
    let mut send = |v: u64, verified: u64, wall: u64| {
        let body = verified_body(&[(PEER, k1.umk(), verified, wall, 0)]);
        ship(&mut b, &mut a, VERIFIED, v, &body, NOW_MS + 100_000)
            .expect("apply")
            .expect("above the floor");
        pin(&a, &PEER).1
    };
    assert_eq!(send(1, 1, NOW_MS + 10), 1, "B's verification applies");
    assert_eq!(send(2, 0, NOW_MS + 20), 0, "a newer unverify wins");
    assert_eq!(send(3, 1, NOW_MS + 15), 0, "an older verify does not");
    assert_eq!(
        send(4, 1, NOW_MS + 30),
        1,
        "a newer verify of the same key does"
    );
    // Un-verifying is always safe: a newer unverify of any key clears the flag.
    let body = verified_body(&[(PEER, [0x99; 32], 0, NOW_MS + 40, 0)]);
    ship(&mut b, &mut a, VERIFIED, 5, &body, NOW_MS + 100_000)
        .expect("apply")
        .expect("above the floor");
    assert_eq!(pin(&a, &PEER).1, 0, "a newer unverify of another key");
}

/// Controller ruling A: the floor raise and the merge are one write unit. A section that opens
/// and verifies but whose body does not merge leaves the floor where it was.
#[test]
fn a_section_that_does_not_merge_leaves_the_floor_unmoved() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    pin_peer(&mut a);
    let before = sync_rows(&a);
    assert_eq!(
        code(ship(
            &mut b,
            &mut a,
            BLOCKS,
            1,
            b"not a blocks body",
            NOW_MS
        )),
        "E_CORE_INPUT"
    );
    assert_eq!(sync_rows(&a), before, "nothing moved");
    assert_eq!(floor_version(&a, BLOCKS), None);
    let body = blocks_body(&[(PEER, NOW_MS, 0, Some(NOW))]);
    ship(&mut b, &mut a, BLOCKS, 1, &body, NOW_MS)
        .expect("apply")
        .expect("version 1 still applies");
    assert_eq!(blocked(&a), vec![PEER]);
    assert_eq!(floor_version(&a, BLOCKS), Some(1));
}

/// Controller ruling B: an entry stamped beyond the clock bounds refuses the whole section.
#[test]
fn an_entry_stamped_beyond_the_skew_refuses_the_section() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    let before = sync_rows(&a);
    let body = blocks_body(&[
        (PEER, NOW_MS, 0, Some(NOW)),
        ([0x78; 16], NOW_MS + MAX_SKEW_MS + 1, 0, Some(NOW)),
    ]);
    assert_eq!(
        code(ship(&mut b, &mut a, BLOCKS, 1, &body, NOW_MS)),
        "E_CORE_INPUT"
    );
    assert_eq!(sync_rows(&a), before, "nothing moved");
    assert_eq!(blocked(&a), Vec::<[u8; 16]>::new());
    for (kind, body) in [
        (
            VERIFIED,
            verified_body(&[(PEER, [1; 32], 0, NOW_MS, COUNTER_MAX + 1)]),
        ),
        (SETTINGS, setting_body("density", (1 << 53) + 1, 0, "x")),
    ] {
        assert_eq!(
            code(a.core.account_section_merge(kind, &body, u64::MAX)),
            "E_CORE_INPUT",
            "kind {kind}"
        );
    }
    assert_eq!(sync_rows(&a), before);
}

/// Controller ruling C: this device's own upload raises its floor to the sealed stamp, so a
/// stale copy the instance serves later is not applied below it.
#[test]
fn an_own_upload_raises_the_floor() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    let stale_body = blocks_body(&[(PEER, NOW_MS, 0, Some(NOW))]);
    let stale = b
        .core
        .account_section_seal(BLOCKS, 1, &stale_body, NOW_MS)
        .expect("B seals");
    let body = a.core.account_section_body(BLOCKS).expect("body");
    let own = a
        .core
        .account_section_seal(BLOCKS, 2, &body, NOW_MS + 1)
        .expect("A seals");
    assert_eq!(
        floor_version(&a, BLOCKS),
        None,
        "sealing alone moves no floor"
    );
    a.core
        .account_section_uploaded(BLOCKS, 2)
        .expect("uploaded");
    assert_eq!(floor_version(&a, BLOCKS), Some(2));
    assert_eq!(
        code(a.core.account_section_apply(BLOCKS, &stale, 1, NOW_MS + 2)),
        "E_CORE_ROLLBACK",
        "an older copy than its own is a rollback"
    );
    assert_eq!(
        a.core
            .account_section_apply(BLOCKS, &own, 2, NOW_MS + 2)
            .expect("apply"),
        None,
        "its own section served back is at the floor"
    );
    assert_eq!(blocked(&a), Vec::<[u8; 16]>::new());
    a.core
        .account_section_uploaded(BLOCKS, 2)
        .expect("a repeat for a version at the floor is a no-op");
    a.core
        .account_section_uploaded(BLOCKS, 1)
        .expect("and so is one below it");
    assert_eq!(floor_version(&a, BLOCKS), Some(2));
    assert_eq!(
        code(a.core.account_section_uploaded(BLOCKS, 9)),
        "E_CORE_INPUT",
        "no section was sealed at that version"
    );
}

// ---- Task 6 review fix round 2 ----

/// `from` uploads its `kind` body at `version` (sealed and confirmed), and `to` applies it.
fn exchange(from: &mut Core, to: &mut Core, kind: u8, version: u64, now_ms: u64) {
    let body = from.core.account_section_body(kind).expect("body");
    let stored = from
        .core
        .account_section_seal(kind, version, &body, now_ms)
        .expect("seal");
    from.core
        .account_section_uploaded(kind, version)
        .expect("uploaded");
    to.core
        .account_section_apply(kind, &stored, version, now_ms)
        .expect("apply")
        .expect("above the floor");
}

/// Fix round 2 (A): two devices with different pending keys for one contact do not answer each
/// other's unverify: after one exchange each way nothing is dirty, and three rounds change
/// nothing.
#[test]
fn two_devices_with_different_pending_keys_settle() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    let (k1, k2, k3) = (Keys::new(0x31), Keys::new(0x32), Keys::new(0x33));
    a.core
        .ingest_device_list(&PEER, &k1.push(PEER), NOW)
        .expect("A pins K1");
    a.core
        .ingest_device_list(&PEER, &k2.push(PEER), NOW + 1)
        .expect("A holds K2");
    b.core
        .ingest_device_list(&PEER, &k1.push(PEER), NOW)
        .expect("B pins K1");
    b.core
        .ingest_device_list(&PEER, &k3.push(PEER), NOW + 2)
        .expect("B holds K3");
    let mut version = 0;
    for round in 0..3u64 {
        let now = NOW_MS + 10_000 * (round + 1);
        version += 1;
        exchange(&mut a, &mut b, VERIFIED, version, now);
        if round > 0 {
            assert_eq!(
                b.core.account_section_dirty().expect("dirty"),
                Vec::<u8>::new(),
                "B, round {round}"
            );
        }
        version += 1;
        exchange(&mut b, &mut a, VERIFIED, version, now + 1);
        assert_eq!(
            a.core.account_section_dirty().expect("dirty"),
            Vec::<u8>::new(),
            "A, round {round}"
        );
        assert_eq!(
            b.core.account_section_dirty().expect("dirty"),
            Vec::<u8>::new(),
            "B, round {round}"
        );
    }
    assert_eq!(pin(&a, &PEER), (k1.umk(), 0, Some(k2.umk())));
    assert_eq!(pin(&b, &PEER), (k1.umk(), 0, Some(k3.umk())));
    assert_eq!(
        a.core.account_section_body(VERIFIED).expect("A"),
        b.core.account_section_body(VERIFIED).expect("B"),
        "both carry the newer unverify"
    );
}

/// Fix round 2 (A): another device's newer verification of the very key pending here is relayed
/// as it is, not overridden, and has no effect here while the change is pending.
#[test]
fn a_verification_of_the_new_key_elsewhere_is_relayed_not_overridden() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    let (k1, k2) = (Keys::new(0x31), Keys::new(0x32));
    a.core
        .ingest_device_list(&PEER, &k1.push(PEER), NOW)
        .expect("K1 pinned");
    a.core
        .ingest_device_list(&PEER, &k2.push(PEER), NOW + 1)
        .expect("K2 held");
    let body = a.core.account_section_body(VERIFIED).expect("body");
    a.core
        .account_section_seal(VERIFIED, 1, &body, NOW_MS + 5_000)
        .expect("seal");
    a.core
        .account_section_uploaded(VERIFIED, 1)
        .expect("uploaded");
    let approved = vec![(PEER, k2.umk(), 1, NOW_MS + 10_000, 0)];
    ship(
        &mut b,
        &mut a,
        VERIFIED,
        2,
        &verified_body(&approved),
        NOW_MS + 20_000,
    )
    .expect("apply")
    .expect("above the floor");
    assert_eq!(
        pin(&a, &PEER),
        (k1.umk(), 0, Some(k2.umk())),
        "no effect while pending"
    );
    assert_eq!(
        verified_rows(&a.core.account_section_body(VERIFIED).expect("body")),
        approved,
        "relayed as it is"
    );
    assert_eq!(
        a.core.account_section_dirty().expect("dirty"),
        Vec::<u8>::new()
    );
}

/// Fix round 2 (B): relayed settings beyond the budget are pruned, so the body still seals, and
/// the synced keys stay.
#[test]
fn an_oversized_settings_relay_still_seals() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    a.core
        .sync_setting_record("density", Some("cozy"), NOW_MS)
        .expect("A records");
    let value = "v".repeat(1000);
    for v in 1..=3u64 {
        let mut e = Encoder::new();
        e.array(200);
        for i in 0..200u64 {
            e.array(4)
                .text(&format!("x.future.{v}.{i:03}"))
                .uint(NOW_MS + v * 1000 + i)
                .uint(0)
                .text(&value);
        }
        ship(&mut b, &mut a, SETTINGS, v, &e.into_vec(), NOW_MS + 10_000)
            .expect("apply")
            .expect("above the floor");
    }
    let rows = sync_key_count(&a, SETTINGS);
    assert!(rows <= 200, "the store stays bounded: {rows}");
    let body = a.core.account_section_body(SETTINGS).expect("body");
    assert!(body.len() <= 192 << 10, "{}", body.len());
    assert!(settings_rows(&body).iter().any(|r| r.0 == "density"));
    a.core
        .account_section_seal(SETTINGS, 4, &body, NOW_MS + 10_000)
        .expect("still seals");
}

/// Fix round 2 (B): relayed verifications for contacts not pinned here are bounded the same way;
/// the pinned contact's entry stays.
#[test]
fn an_oversized_verified_relay_still_seals() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    let (k1, k2) = (Keys::new(0x31), Keys::new(0x32));
    a.core
        .ingest_device_list(&PEER, &k1.push(PEER), NOW)
        .expect("K1 pinned");
    a.core
        .ingest_device_list(&PEER, &k2.push(PEER), NOW + 1)
        .expect("K2 held");
    for v in 1..=3u64 {
        let rows: Vec<VerifiedRow> = (0..1500u64)
            .map(|i| {
                let mut user = [0u8; 16];
                user[0] = v as u8;
                user[1..3].copy_from_slice(&(i as u16).to_be_bytes());
                (user, [0x11; 32], 1, NOW_MS + 100 + i, 0)
            })
            .collect();
        ship(
            &mut b,
            &mut a,
            VERIFIED,
            v,
            &verified_body(&rows),
            NOW_MS + 10_000,
        )
        .expect("apply")
        .expect("above the floor");
    }
    let rows = sync_key_count(&a, VERIFIED);
    assert!(rows <= 3200, "the store stays bounded: {rows}");
    let body = a.core.account_section_body(VERIFIED).expect("body");
    assert!(
        verified_rows(&body)
            .iter()
            .any(|r| r.0 == PEER && r.1 == k2.umk() && r.2 == 0)
    );
    a.core
        .account_section_seal(VERIFIED, 4, &body, NOW_MS + 10_000)
        .expect("still seals");
}

/// Fix round 2 (C): markers of groups this device holds outrank markers it only relays, a relayed
/// read time is never ahead of the reader's time, and the relayed markers are bounded.
#[test]
fn held_read_markers_outrank_relayed_ones() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    hold(&a, &GROUP_A);
    a.core.mark_read(&GROUP_A, 50, 10).expect("read");
    for v in 1..=2u64 {
        let junk: Vec<([u8; 16], u64, u64)> = (0..6000u64)
            .map(|i| {
                let mut g = [0u8; 16];
                g[0] = 0x80 | v as u8;
                g[1..3].copy_from_slice(&(i as u16).to_be_bytes());
                (g, 1, i64::MAX as u64 - i)
            })
            .collect();
        ship(&mut b, &mut a, READ, v, &read_body(&junk, &[]), NOW_MS)
            .expect("apply")
            .expect("above the floor");
    }
    let rows = sync_key_count(&a, READ);
    // 192 KiB of 24-byte markers (a read time capped at the reader's seconds is 5 bytes).
    assert!(rows <= 8200, "the relayed markers stay bounded: {rows}");
    let body = a.core.account_section_body(READ).expect("body");
    let (groups, _) = read_rows(&body);
    assert!(groups.contains(&(GROUP_A, 50, 10)), "the held marker stays");
    assert!(
        groups.iter().all(|g| g.2 <= NOW_MS / 1000),
        "no read time ahead of the reader's (in seconds)"
    );
    assert_eq!(a.core.read_marker(&[0x81; 16]).expect("marker"), 0);
    a.core
        .account_section_seal(READ, 3, &body, NOW_MS)
        .expect("still seals");
}

// ---- Task 6 review fix round 3 ----

/// A 16-byte id from a tag and an index.
fn id(tag: u8, i: u64) -> [u8; 16] {
    let mut v = [0u8; 16];
    v[0] = tag;
    v[1..9].copy_from_slice(&i.to_be_bytes());
    v
}

fn mute_key(channel: &[u8; 16]) -> String {
    format!("notify.mute.channel.{}", hex(channel))
}

/// A SETTINGS body of `(key, wall, value)` live entries, counter 0.
fn settings_body(rows: &[(String, u64, &str)]) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(rows.len());
    for (k, w, v) in rows {
        e.array(4).text(k).uint(*w).uint(0).text(v);
    }
    e.into_vec()
}

/// Fix round 3: an unblock pushed out of the store by a flood is not undone by an older relay of
/// the block.
#[test]
fn an_unblock_survives_pruning_against_a_stale_relay() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    // An unblock synced from another device (this device's own entries are never pruned).
    let unblock = blocks_body(&[(PEER, NOW_MS + 5000, 0, None)]);
    ship(&mut b, &mut a, BLOCKS, 1, &unblock, NOW_MS + 20_000)
        .expect("apply")
        .expect("above the floor");
    for v in 2..=3u64 {
        let flood: Vec<_> = (0..3000u64)
            .map(|i| {
                (
                    id(0x90 + v as u8, i),
                    NOW_MS + 10_000 + v * 3000 + i,
                    0,
                    Some(NOW),
                )
            })
            .collect();
        ship(
            &mut b,
            &mut a,
            BLOCKS,
            v,
            &blocks_body(&flood),
            NOW_MS + 20_000,
        )
        .expect("apply")
        .expect("above the floor");
    }
    assert!(
        blocks_rows(&a.core.account_section_body(BLOCKS).expect("body"))
            .iter()
            .all(|r| r.0 != PEER),
        "the unblock was pruned"
    );
    let stale = blocks_body(&[(PEER, NOW_MS + 1000, 0, Some(NOW))]);
    // Pinned now, an entry for them would rank above the flood and be kept.
    pin_peer(&mut a);
    ship(&mut b, &mut a, BLOCKS, 4, &stale, NOW_MS + 20_000)
        .expect("apply")
        .expect("above the floor");
    assert!(!blocked(&a).contains(&PEER), "the user stays unblocked");
}

/// Fix round 3: the same for an unmute of a channel this device knows.
#[test]
fn an_unmute_survives_pruning_against_a_stale_relay() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    {
        let mut c = a.probe.lock().expect("lock");
        let tx = c.transaction().expect("tx");
        for i in 0..3101u64 {
            tx.execute(
                "INSERT INTO app_groups (group_id, kind, target_id, state, next_seq) \
                 VALUES (?1, 1, ?2, 2, 1)",
                rusqlite::params![id(0x40, i).as_slice(), id(0x50, i).as_slice()],
            )
            .expect("a known channel");
        }
        tx.commit().expect("commit");
    }
    let muted = mute_key(&id(0x50, 0));
    a.core
        .sync_setting_record(&muted, Some("1"), NOW_MS)
        .expect("mute");
    a.core
        .sync_setting_record(&muted, None, NOW_MS + 5000)
        .expect("unmute");
    for v in 1..=2u64 {
        let flood: Vec<_> = (1 + (v - 1) * 1550..=v * 1550)
            .map(|i| (mute_key(&id(0x50, i)), NOW_MS + 10_000 + i, "1"))
            .collect();
        ship(
            &mut b,
            &mut a,
            SETTINGS,
            v,
            &settings_body(&flood),
            NOW_MS + 20_000,
        )
        .expect("apply")
        .expect("above the floor");
    }
    assert!(
        settings_rows(&a.core.account_section_body(SETTINGS).expect("body"))
            .iter()
            .all(|r| r.0 != muted),
        "the unmute was pruned"
    );
    let changed = ship(
        &mut b,
        &mut a,
        SETTINGS,
        3,
        &settings_body(&[(muted.clone(), NOW_MS + 1000, "1")]),
        NOW_MS + 20_000,
    )
    .expect("apply")
    .expect("above the floor");
    assert_eq!(
        changed_settings(&changed),
        vec![],
        "the stale mute is not handed out"
    );
    assert!(
        settings_rows(&a.core.account_section_body(SETTINGS).expect("body"))
            .iter()
            .all(|r| r.0 != muted)
    );
}

/// Fix round 3: an unverify pushed out of the store is not replaced by an older verification
/// that would apply on pinning.
#[test]
fn a_pruned_unverify_cannot_be_upgraded_by_a_stale_verify() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    let k1 = Keys::new(0x31);
    let unverify = verified_body(&[(PEER, k1.umk(), 0, NOW_MS + 5000, 0)]);
    ship(&mut b, &mut a, VERIFIED, 1, &unverify, NOW_MS + 20_000)
        .expect("apply")
        .expect("above the floor");
    for v in 2..=4u64 {
        let flood: Vec<VerifiedRow> = (0..1500u64)
            .map(|i| {
                (
                    id(0xa0 + v as u8, i),
                    [0x11; 32],
                    1,
                    NOW_MS + 10_000 + v * 1500 + i,
                    0,
                )
            })
            .collect();
        ship(
            &mut b,
            &mut a,
            VERIFIED,
            v,
            &verified_body(&flood),
            NOW_MS + 20_000,
        )
        .expect("apply")
        .expect("above the floor");
    }
    assert!(
        verified_rows(&a.core.account_section_body(VERIFIED).expect("body"))
            .iter()
            .all(|r| r.0 != PEER),
        "the unverify was pruned"
    );
    // The contact is pinned now, so an entry for it would be kept and take effect at once.
    a.core
        .ingest_device_list(&PEER, &k1.push(PEER), NOW + 30)
        .expect("K1 pinned");
    let stale = verified_body(&[(PEER, k1.umk(), 1, NOW_MS + 1000, 0)]);
    ship(&mut b, &mut a, VERIFIED, 5, &stale, NOW_MS + 20_000)
        .expect("apply")
        .expect("above the floor");
    assert_eq!(pin(&a, &PEER).1, 0, "never verified from stale data");
}

/// Fix round 3: floods of random mutes and blocks keep the stores bounded, and this device's own
/// newest entries stay.
#[test]
fn a_flood_of_random_mutes_and_blocks_keeps_the_store_bounded() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    let known = [0x6c; 16];
    hold_channel(&a, &[0x6d; 16], &known);
    let honest_user = [0x5e; 16];
    for v in 1..=3u64 {
        let mutes: Vec<_> = (0..2500u64)
            .map(|i| {
                (
                    mute_key(&id(0xc0 + v as u8, i)),
                    NOW_MS + v * 10_000 + i,
                    "1",
                )
            })
            .collect();
        ship(
            &mut b,
            &mut a,
            SETTINGS,
            v,
            &settings_body(&mutes),
            NOW_MS + 50_000,
        )
        .expect("apply")
        .expect("above the floor");
        let blocks: Vec<_> = (0..4000u64)
            .map(|i| (id(0xd0 + v as u8, i), NOW_MS + v * 10_000 + i, 0, Some(NOW)))
            .collect();
        ship(
            &mut b,
            &mut a,
            BLOCKS,
            v,
            &blocks_body(&blocks),
            NOW_MS + 50_000,
        )
        .expect("apply")
        .expect("above the floor");
        if v == 1 {
            a.core.block_user(&honest_user, NOW + 200).expect("block");
            a.core
                .sync_setting_record(&mute_key(&known), Some("1"), NOW_MS + 200_000)
                .expect("mute");
        }
    }
    let settings = sync_key_count(&a, SETTINGS);
    let blocks = sync_key_count(&a, BLOCKS);
    assert!(settings <= 3000, "settings stay bounded: {settings}");
    assert!(blocks <= 5400, "blocks stay bounded: {blocks}");
    assert!(
        settings_rows(&a.core.account_section_body(SETTINGS).expect("body"))
            .iter()
            .any(|r| r.0 == mute_key(&known)),
        "the own newest mute stays"
    );
    assert!(
        blocks_rows(&a.core.account_section_body(BLOCKS).expect("body"))
            .iter()
            .any(|r| r.0 == honest_user),
        "the own newest block stays"
    );
}

// ---- Task 6 review fix round 4 ----

/// Pins PEER under K1 on `core`, as a device that has met them.
fn pin_peer(core: &mut Core) {
    core.core
        .ingest_device_list(&PEER, &Keys::new(0x31).push(PEER), NOW)
        .expect("PEER pinned");
}

/// Fix round 4: a synced block for a user this device has not met is kept, and takes effect in
/// the unit that pins them.
#[test]
fn a_synced_block_for_an_unknown_user_applies_when_they_are_pinned() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    let body = blocks_body(&[(PEER, NOW_MS, 0, Some(NOW))]);
    ship(&mut b, &mut a, BLOCKS, 1, &body, NOW_MS + 1)
        .expect("apply")
        .expect("above the floor");
    assert_eq!(
        local_blocks(&a),
        Vec::<[u8; 16]>::new(),
        "not applied for an unknown user"
    );
    assert_eq!(
        blocks_rows(&a.core.account_section_body(BLOCKS).expect("body")),
        vec![(PEER, NOW_MS, 0, Some(NOW))],
        "kept and relayed"
    );
    pin_peer(&mut a);
    assert_eq!(local_blocks(&a), vec![PEER], "applied on pinning");
}

/// Fix round 4: a flood of blocks for users this device has not met leaves its block list as it
/// was.
#[test]
fn a_flood_of_unknown_blocks_leaves_the_local_block_list_unchanged() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    let honest = [0x5e; 16];
    a.core.block_user(&honest, NOW).expect("block");
    for v in 1..=2u64 {
        let flood: Vec<_> = (0..4000u64)
            .map(|i| (id(0xe0 + v as u8, i), NOW_MS + v * 10_000 + i, 0, Some(NOW)))
            .collect();
        ship(
            &mut b,
            &mut a,
            BLOCKS,
            v,
            &blocks_body(&flood),
            NOW_MS + 30_000,
        )
        .expect("apply")
        .expect("above the floor");
    }
    assert_eq!(local_blocks(&a), vec![honest]);
}

/// Fix round 4: a mute synced before its channel is known is handed to the client once a group of
/// that channel appears, once.
#[test]
fn a_mute_synced_before_the_channel_is_known_is_delivered_when_it_appears() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    let channel = [0x6c; 16];
    let muted = mute_key(&channel);
    let changed = ship(
        &mut b,
        &mut a,
        SETTINGS,
        1,
        &settings_body(&[(muted.clone(), NOW_MS, "1")]),
        NOW_MS + 1,
    )
    .expect("apply")
    .expect("above the floor");
    assert_eq!(
        changed_settings(&changed),
        vec![],
        "not yet: the channel is unknown"
    );
    assert_eq!(
        changed_settings(&a.core.account_sync_take_applied().expect("take")),
        vec![]
    );
    hold_channel(&a, &[0x6d; 16], &channel);
    assert_eq!(
        changed_settings(&a.core.account_sync_take_applied().expect("take")),
        vec![(muted, Some("1".to_owned()))],
        "delivered when the channel appears"
    );
    assert_eq!(
        changed_settings(&a.core.account_sync_take_applied().expect("take")),
        vec![],
        "once"
    );
}

/// Fix round 4: a read marker synced before its group is joined applies when the group appears.
#[test]
fn a_read_marker_synced_before_the_group_is_joined_applies_on_join() {
    let (mut a, _rk) = ready_core_with_key(0x42, "alice");
    a.core
        .account_section_merge(
            READ,
            &read_body(&[(GROUP_A, 9, 100)], &[(GROUP_A, ROOT_A, 7, 100)]),
            NOW_MS,
        )
        .expect("merge");
    assert_eq!(
        a.core.read_marker(&GROUP_A).expect("marker"),
        0,
        "not joined yet"
    );
    hold(&a, &GROUP_A);
    assert_eq!(a.core.read_marker(&GROUP_A).expect("marker"), 9);
    assert_eq!(
        a.core
            .thread_read_marker(&GROUP_A, &ROOT_A)
            .expect("thread"),
        7
    );
}

// ---- Task 6 review fix round 5 ----

/// The device-local block table, ordered by user id.
fn local_blocks(core: &Core) -> Vec<[u8; 16]> {
    core.probe
        .lock()
        .expect("lock")
        .prepare("SELECT user_id FROM app_blocked_users ORDER BY user_id")
        .expect("prepare")
        .query_map([], |r| r.get(0))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("local blocks")
}

/// Fix round 5 (N1): a mute queued when its channel appeared is drained with the value the entry
/// holds at drain time, so a newer unmute is not reverted.
#[test]
fn a_queued_mute_reverted_by_a_newer_unmute_is_delivered_as_unmuted() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    let channel = [0x6c; 16];
    let muted = mute_key(&channel);
    ship(
        &mut b,
        &mut a,
        SETTINGS,
        1,
        &settings_body(&[(muted.clone(), NOW_MS, "1")]),
        NOW_MS + 1,
    )
    .expect("apply")
    .expect("above the floor");
    hold_channel(&a, &[0x6d; 16], &channel);
    a.core
        .sync_setting_record(&muted, None, NOW_MS + 10)
        .expect("unmute");
    assert_eq!(
        changed_settings(&a.core.account_sync_take_applied().expect("take")),
        vec![(muted, None)],
        "the current value, not the one queued"
    );
}

/// Fix round 5 (N3): a synced block gates at once, before the user is pinned, while the local
/// table stays bounded.
#[test]
fn a_synced_block_for_an_unpinned_user_is_effective_immediately() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    ship(
        &mut b,
        &mut a,
        BLOCKS,
        1,
        &blocks_body(&[(PEER, NOW_MS, 0, Some(NOW))]),
        NOW_MS + 1,
    )
    .expect("apply")
    .expect("above the floor");
    assert_eq!(blocked(&a), vec![PEER], "effective before any pin");
    assert_eq!(
        local_blocks(&a),
        Vec::<[u8; 16]>::new(),
        "the local table is unchanged"
    );
    // A newer unblock lifts it at once too.
    ship(
        &mut b,
        &mut a,
        BLOCKS,
        2,
        &blocks_body(&[(PEER, NOW_MS + 5, 0, None)]),
        NOW_MS + 6,
    )
    .expect("apply")
    .expect("above the floor");
    assert_eq!(blocked(&a), Vec::<[u8; 16]>::new());
}

/// Fix round 5 (N3): this device's own explicit blocks outrank any flood, pinned or not.
#[test]
fn own_blocks_survive_a_flood() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    let honest = [0x5e; 16];
    a.core.block_user(&honest, NOW).expect("block");
    for v in 1..=2u64 {
        let flood: Vec<_> = (0..4000u64)
            .map(|i| (id(0xe0 + v as u8, i), NOW_MS + v * 10_000 + i, 0, Some(NOW)))
            .collect();
        ship(
            &mut b,
            &mut a,
            BLOCKS,
            v,
            &blocks_body(&flood),
            NOW_MS + 30_000,
        )
        .expect("apply")
        .expect("above the floor");
    }
    assert!(
        blocks_rows(&a.core.account_section_body(BLOCKS).expect("body"))
            .iter()
            .any(|r| r.0 == honest),
        "the own block stays in the body and the store"
    );
}

/// Ruling R15: unblocking a synced-only block (a live synced entry for an unpinned user, no local
/// row) lifts it here and records the tombstone, so the unblock reaches the other devices.
#[test]
fn unblocking_a_synced_only_block_records_the_tombstone() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    ship(
        &mut b,
        &mut a,
        BLOCKS,
        1,
        &blocks_body(&[(PEER, NOW_MS, 0, Some(NOW))]),
        NOW_MS + 1,
    )
    .expect("apply")
    .expect("above the floor");
    assert_eq!(blocked(&a), vec![PEER], "the synced block gates");
    assert_eq!(local_blocks(&a), Vec::<[u8; 16]>::new(), "no local row");
    a.core.unblock_user(&PEER, NOW + 5).expect("unblock");
    assert_eq!(blocked(&a), Vec::<[u8; 16]>::new(), "the block is lifted");
    assert_eq!(
        blocks_rows(&a.core.account_section_body(BLOCKS).expect("body")),
        vec![(PEER, NOW_MS + 5000, 0, None)],
        "the body carries the tombstone"
    );
    // Unblocking someone blocked neither here nor by sync records nothing.
    let stranger = [0x78; 16];
    a.core.unblock_user(&stranger, NOW + 6).expect("unblock");
    assert!(
        blocks_rows(&a.core.account_section_body(BLOCKS).expect("body"))
            .iter()
            .all(|r| r.0 != stranger),
        "no tombstone for a user who was not blocked"
    );
}

// ---- Task 8 review fix round 1 (ruling R19): notification modes sync ----

/// A notification mode for a channel and a server this device does not know yet (the channel's
/// mode, the server's mode, the server's @everyone switch) is kept, not handed out; when a group of
/// that channel in that server appears, each is handed to the client once. For a known channel
/// and server the merge hands them out at once.
#[test]
fn a_mode_for_an_unknown_channel_is_held_then_applied() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    let channel = [0x6c; 16];
    let community = [0x6e; 16];
    let modes = vec![
        (
            format!("notify.channel.{}", hex(&channel)),
            NOW_MS,
            "mentions",
        ),
        (
            format!("notify.community.{}", hex(&community)),
            NOW_MS,
            "nothing",
        ),
        (
            format!("notify.everyone.community.{}", hex(&community)),
            NOW_MS,
            "1",
        ),
    ];
    let body: Vec<(String, u64, &str)> = modes.clone();
    let changed = ship(
        &mut b,
        &mut a,
        SETTINGS,
        1,
        &settings_body(&body),
        NOW_MS + 1,
    )
    .expect("apply")
    .expect("above the floor");
    assert_eq!(changed_settings(&changed), vec![], "not yet: both unknown");
    a.probe
        .lock()
        .expect("lock")
        .execute(
            "INSERT INTO app_groups (group_id, kind, target_id, community_id, state, next_seq) \
             VALUES (?1, 1, ?2, ?3, 2, 101)",
            rusqlite::params![
                [0x6du8; 16].as_slice(),
                channel.as_slice(),
                community.as_slice()
            ],
        )
        .expect("a held group");
    let mut want: Vec<(String, Option<String>)> = modes
        .iter()
        .map(|(k, _, v)| (k.clone(), Some((*v).to_owned())))
        .collect();
    want.sort();
    assert_eq!(
        changed_settings(&a.core.account_sync_take_applied().expect("take")),
        want,
        "delivered when the channel and its server appear"
    );
    // Known now: a newer mode is handed out by the merge itself.
    let newer = vec![(
        format!("notify.channel.{}", hex(&channel)),
        NOW_MS + 5,
        "all",
    )];
    let changed = ship(
        &mut b,
        &mut a,
        SETTINGS,
        2,
        &settings_body(&newer),
        NOW_MS + 6,
    )
    .expect("apply")
    .expect("above the floor");
    assert_eq!(
        changed_settings(&changed),
        vec![(
            format!("notify.channel.{}", hex(&channel)),
            Some("all".to_owned())
        )]
    );
}

/// Task 8 review round 2 (minor 4): the update trigger. A mode synced while this device had left the channel's only
/// group (state 4) is held, and is handed to the client once when the group is active again (a rejoin).
#[test]
fn a_mode_held_while_the_channel_was_left_is_applied_on_rejoin() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    let channel = [0x6cu8; 16];
    let community = [0x6eu8; 16];
    let group = [0x6du8; 16];
    a.probe
        .lock()
        .expect("lock")
        .execute(
            "INSERT INTO app_groups (group_id, kind, target_id, community_id, state, next_seq) \
             VALUES (?1, 1, ?2, ?3, 4, 101)",
            rusqlite::params![group.as_slice(), channel.as_slice(), community.as_slice()],
        )
        .expect("a left group");
    let mode = format!("notify.community.{}", hex(&community));
    let changed = ship(
        &mut b,
        &mut a,
        SETTINGS,
        1,
        &settings_body(&[(mode.clone(), NOW_MS, "mentions")]),
        NOW_MS + 1,
    )
    .expect("apply")
    .expect("above the floor");
    assert_eq!(
        changed_settings(&changed),
        vec![],
        "held: only a left group"
    );
    assert_eq!(
        changed_settings(&a.core.account_sync_take_applied().expect("take")),
        vec![]
    );
    a.probe
        .lock()
        .expect("lock")
        .execute(
            "UPDATE app_groups SET state = 2 WHERE group_id = ?1",
            [group.as_slice()],
        )
        .expect("rejoined");
    assert_eq!(
        changed_settings(&a.core.account_sync_take_applied().expect("take")),
        vec![(mode, Some("mentions".to_owned()))],
        "delivered on rejoin"
    );
    assert_eq!(
        changed_settings(&a.core.account_sync_take_applied().expect("take")),
        vec![],
        "once"
    );
}

// ---- Final review fix wave ----

/// Final review C1 + I3: what a device held before sync (a block and a verification seeded when
/// the store opened, a setting seeded when sync started) is stamped `(0, 0)`, and a device that
/// holds none of it and never pruned takes all three.
#[test]
fn seeds_held_before_sync_reach_a_device_that_holds_none() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    let k1 = Keys::new(0x31);
    a.core.block_user(&PEER, NOW).expect("A blocks");
    let contact = [0x7a; 16];
    a.core
        .ingest_device_list(&contact, &k1.push(contact), NOW)
        .expect("contact pinned");
    {
        // A store from before account sync: the contact verified, nothing recorded.
        let c = a.probe.lock().expect("lock");
        c.execute(
            "UPDATE app_trust_pins SET verified = 1 WHERE user_id = ?1",
            [contact.as_slice()],
        )
        .expect("verified");
        c.execute_batch(
            "DELETE FROM app_sync_keys; DELETE FROM app_sync_dirty; \
             DELETE FROM app_meta WHERE k = 'sync_keys_v1';",
        )
        .expect("a store from before account sync");
    }
    let mut a = a.reopen();
    assert!(
        a.core
            .sync_settings_seed(&[("density".to_owned(), "compact".to_owned())], true)
            .expect("seed"),
        "seeded"
    );
    assert_eq!(
        a.core.account_section_dirty().expect("dirty"),
        vec![SETTINGS, BLOCKS, VERIFIED]
    );

    exchange(&mut a, &mut b, BLOCKS, 1, NOW_MS);
    exchange(&mut a, &mut b, VERIFIED, 1, NOW_MS);
    let body = a.core.account_section_body(SETTINGS).expect("body");
    let changed = ship(&mut a, &mut b, SETTINGS, 1, &body, NOW_MS)
        .expect("apply")
        .expect("above the floor");

    assert_eq!(
        changed_settings(&changed),
        vec![("density".to_owned(), Some("compact".to_owned()))],
        "the seeded setting applies on B"
    );
    assert_eq!(
        blocks_rows(&b.core.account_section_body(BLOCKS).expect("body")),
        vec![(PEER, 0, 0, Some(NOW))],
        "B holds the seeded block"
    );
    assert_eq!(blocked(&b), vec![PEER], "and it gates on B");
    assert_eq!(
        verified_rows(&b.core.account_section_body(VERIFIED).expect("body")),
        vec![(contact, k1.umk(), 1, 0, 0)],
        "B holds the seeded verification"
    );
    b.core
        .ingest_device_list(&contact, &k1.push(contact), NOW + 1)
        .expect("B pins the contact");
    assert_eq!(pin(&b, &contact), (k1.umk(), 1, None), "verified on B");
}

/// Final review I3: a store seeds its synced preferences once; turning sync on seeds again, and
/// neither ever replaces an entry.
#[test]
fn settings_are_seeded_once_per_store() {
    let (mut a, _rk) = ready_core_with_key(0x42, "alice");
    let rows = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    };
    assert!(
        a.core
            .sync_settings_seed(
                &rows(&[("density", "compact"), ("voice.input", "mic")]),
                true
            )
            .expect("first start")
    );
    assert!(
        !a.core
            .sync_settings_seed(&rows(&[("reduceMotion", "on")]), true)
            .expect("a later start")
    );
    let mut a = a.reopen();
    assert!(
        !a.core
            .sync_settings_seed(&rows(&[("reduceMotion", "on")]), true)
            .expect("after a reopen")
    );
    assert!(
        a.core
            .sync_settings_seed(
                &rows(&[("density", "roomy"), ("notify.default", "nothing")]),
                false
            )
            .expect("turning sync on")
    );
    assert_eq!(
        settings_rows(&a.core.account_section_body(SETTINGS).expect("body")),
        vec![
            ("density".to_owned(), 0, 0, Some("compact".to_owned())),
            (
                "notify.default".to_owned(),
                0,
                0,
                Some("nothing".to_owned())
            ),
        ],
        "only synced keys, never over an entry"
    );
}

/// Final review I1: a device that learns of a key change after the account verified the new key
/// records nothing, so the verification stands on every device.
#[test]
fn a_late_discovery_of_a_verified_key_change_does_not_unverify() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    let (k1, k2) = (Keys::new(0x31), Keys::new(0x32));
    a.core
        .ingest_device_list(&PEER, &k1.push(PEER), NOW)
        .expect("K1 pinned");
    let verified = vec![(PEER, k2.umk(), 1, NOW_MS + 10_000, 0)];
    ship(
        &mut b,
        &mut a,
        VERIFIED,
        1,
        &verified_body(&verified),
        NOW_MS + 20_000,
    )
    .expect("apply")
    .expect("above the floor");
    assert_eq!(pin(&a, &PEER), (k1.umk(), 0, None), "stored only");
    // A sees the change to K2 after the account verified K2.
    a.core
        .ingest_device_list(&PEER, &k2.push(PEER), NOW + 60)
        .expect("K2 held");
    assert_eq!(pin(&a, &PEER), (k1.umk(), 0, Some(k2.umk())));
    assert_eq!(
        verified_rows(&a.core.account_section_body(VERIFIED).expect("body")),
        verified,
        "the verification stands"
    );
    assert_eq!(
        a.core.account_section_dirty().expect("dirty"),
        Vec::<u8>::new(),
        "nothing recorded"
    );
}

/// Final review I2, ruling R28: a copy below the floor (a restored instance) is refused as a
/// rollback with nothing merged or moved, and a seal stored at or below the floor leaves the kind
/// dirty until one lands above it.
#[test]
fn a_rolled_back_section_is_refused_and_keeps_the_kind_dirty() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    let old_body = blocks_body(&[([0x71; 16], NOW_MS, 0, Some(NOW))]);
    let old = b
        .core
        .account_section_seal(BLOCKS, 3, &old_body, NOW_MS)
        .expect("B seals v3");
    let body = blocks_body(&[([0x72; 16], NOW_MS + 1, 0, Some(NOW))]);
    ship(&mut b, &mut a, BLOCKS, 10, &body, NOW_MS + 2)
        .expect("apply")
        .expect("above the floor");
    assert_eq!(
        a.core.account_section_floor(BLOCKS).expect("floor"),
        Some(10)
    );
    let before = (sync_rows(&a), blocked(&a));

    assert_eq!(
        code(a.core.account_section_apply(BLOCKS, &old, 3, NOW_MS + 3)),
        "E_CORE_ROLLBACK"
    );
    assert_eq!(
        (sync_rows(&a), blocked(&a)),
        before,
        "nothing merged or moved"
    );

    // A blocks someone, and the restored instance stores A's copy at v4: still below the floor.
    a.core.block_user(&PEER, NOW + 5).expect("A blocks");
    let body = a.core.account_section_body(BLOCKS).expect("body");
    a.core
        .account_section_seal(BLOCKS, 4, &body, NOW_MS + 6_000)
        .expect("seal v4");
    a.core
        .account_section_uploaded(BLOCKS, 4)
        .expect("uploaded v4");
    assert_eq!(
        a.core.account_section_dirty().expect("dirty"),
        vec![BLOCKS],
        "a copy below the floor uploads nothing"
    );
    assert_eq!(
        a.core.account_section_floor(BLOCKS).expect("floor"),
        Some(10)
    );

    let body = a.core.account_section_body(BLOCKS).expect("body");
    a.core
        .account_section_seal(BLOCKS, 11, &body, NOW_MS + 7_000)
        .expect("seal v11");
    a.core
        .account_section_uploaded(BLOCKS, 11)
        .expect("uploaded v11");
    assert_eq!(
        a.core.account_section_dirty().expect("dirty"),
        Vec::<u8>::new(),
        "above the floor, the change is uploaded"
    );
    assert_eq!(
        a.core.account_section_floor(BLOCKS).expect("floor"),
        Some(11)
    );
}

/// Final review M1: a relayed read time is capped at the reader's own time in seconds (read times
/// are Unix seconds).
#[test]
fn a_relayed_read_time_is_capped_at_the_readers_seconds() {
    let (mut a, _rk) = ready_core_with_key(0x42, "alice");
    a.core
        .account_section_merge(READ, &read_body(&[(GROUP_A, 5, NOW_MS)], &[]), NOW_MS)
        .expect("merge");
    assert_eq!(
        a.core.account_section_body(READ).expect("body"),
        read_body(&[(GROUP_A, 5, NOW_MS / 1000)], &[]),
    );
}

/// Final review M2: a queued setting whose entry is gone is not handed out (a missing entry is not
/// a cleared setting); a tombstone is.
#[test]
fn a_queued_setting_without_an_entry_is_not_handed_out() {
    let (mut a, _rk) = ready_core_with_key(0x42, "alice");
    let (gone, cleared) = (mute_key(&[0x31; 16]), mute_key(&[0x32; 16]));
    a.core
        .sync_setting_record(&cleared, Some("1"), NOW_MS)
        .expect("a mute");
    a.core
        .sync_setting_record(&cleared, None, NOW_MS + 1)
        .expect("an unmute: a tombstone");
    {
        let c = a.probe.lock().expect("lock");
        for k in [&gone, &cleared] {
            c.execute("INSERT INTO app_sync_applied (k, v) VALUES (?1, NULL)", [k])
                .expect("queued");
        }
    }
    assert_eq!(
        changed_settings(&a.core.account_sync_take_applied().expect("take")),
        vec![(cleared, None)]
    );
}

// ---- Re-review round (ruling R33) ----

/// Ruling R33: a merged copy that lacks an entry this device holds (here A's block, which a
/// rolled-back instance lost and B's copy never had) makes the kind dirty again, so A sends it on
/// its next tick.
#[test]
fn a_merged_copy_lacking_an_entry_held_here_sends_the_kind_again() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    a.core.block_user(&PEER, NOW).expect("A blocks");
    let body = a.core.account_section_body(BLOCKS).expect("body");
    a.core
        .account_section_seal(BLOCKS, 1, &body, NOW_MS)
        .expect("seal");
    a.core
        .account_section_uploaded(BLOCKS, 1)
        .expect("uploaded");
    assert_eq!(
        a.core.account_section_dirty().expect("dirty"),
        Vec::<u8>::new()
    );
    b.core.block_user(&[0x78; 16], NOW).expect("B blocks");
    let body = b.core.account_section_body(BLOCKS).expect("B's body");
    ship(&mut b, &mut a, BLOCKS, 2, &body, NOW_MS + 1)
        .expect("apply")
        .expect("above the floor");
    assert_eq!(
        a.core.account_section_dirty().expect("dirty"),
        vec![BLOCKS],
        "A holds a block B's copy lacks"
    );
}

/// Ruling R33, steady state: a merged copy that holds everything this device would send leaves it
/// clean (no upload answers an upload).
#[test]
fn a_merged_copy_holding_everything_here_sends_nothing() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    hold(&a, &GROUP_A);
    hold(&b, &GROUP_A);
    a.core.block_user(&PEER, NOW).expect("A blocks");
    a.core.mark_read(&GROUP_A, 5, NOW).expect("A reads");
    a.core
        .sync_setting_record("density", Some("compact"), NOW_MS)
        .expect("A records");
    for kind in [SETTINGS, READ, BLOCKS] {
        exchange(&mut a, &mut b, kind, 1, NOW_MS + 1);
    }
    assert_eq!(
        b.core.account_section_dirty().expect("dirty"),
        Vec::<u8>::new(),
        "B held nothing more"
    );
    b.core.block_user(&[0x78; 16], NOW + 1).expect("B blocks");
    exchange(&mut b, &mut a, BLOCKS, 2, NOW_MS + 2);
    for kind in [SETTINGS, READ] {
        exchange(&mut b, &mut a, kind, 2, NOW_MS + 2);
    }
    assert_eq!(
        a.core.account_section_dirty().expect("dirty"),
        Vec::<u8>::new(),
        "B's copies hold all of A's: nothing is sent again"
    );
}

// ---- Round 3 (ruling R35) ----

/// Two devices take turns as an engine would: each uploads `kind` while it is dirty and the other
/// applies it. Returns the number of uploads over `rounds` turns each way, versions from
/// `version + 1` up.
fn settle(a: &mut Core, b: &mut Core, kind: u8, version: &mut u64, rounds: usize) -> usize {
    let mut uploads = 0;
    let mut turn = |from: &mut Core, to: &mut Core| {
        if from
            .core
            .account_section_dirty()
            .expect("dirty")
            .contains(&kind)
        {
            *version += 1;
            exchange(from, to, kind, *version, NOW_MS + 1);
            uploads += 1;
        }
    };
    for _ in 0..rounds {
        turn(a, b);
        turn(b, a);
    }
    uploads
}

/// Gives `core` `n` held groups tagged `tag`, each read to sequence number 3 at `NOW`.
fn hold_read(core: &Core, tag: u8, n: u64) {
    let mut c = core.probe.lock().expect("lock");
    let tx = c.transaction().expect("tx");
    for i in 0..n {
        let g = id(tag, i);
        tx.execute(
            "INSERT INTO app_groups (group_id, kind, target_id, state, next_seq) \
             VALUES (?1, 1, ?2, 2, 101)",
            rusqlite::params![g.as_slice(), id(tag ^ 0x5a, i).as_slice()],
        )
        .expect("a held group");
        tx.execute(
            "INSERT INTO app_read_state (group_id, last_read_seq, last_read_at) \
             VALUES (?1, 3, ?2)",
            rusqlite::params![g.as_slice(), NOW as i64],
        )
        .expect("a marker");
    }
    tx.commit().expect("commit");
}

/// Ruling R35 (a): two devices over the READ budget, each holding groups the other does not, each
/// prune the other's markers. Each sends what the other's copy lacks once; a next copy that still
/// lacks the same markers (its writer cannot keep them) is not answered again.
#[test]
fn two_devices_over_the_budget_with_different_groups_settle() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    hold_read(&a, 0xa1, 5000);
    hold_read(&b, 0xb1, 5000);
    let mut version = 1;
    exchange(&mut a, &mut b, READ, version, NOW_MS);
    let uploads = settle(&mut a, &mut b, READ, &mut version, 6);
    assert!(uploads <= 2, "settled after two more uploads: {uploads}");
    assert_eq!(
        a.core.account_section_dirty().expect("dirty"),
        Vec::<u8>::new()
    );
    assert_eq!(
        b.core.account_section_dirty().expect("dirty"),
        Vec::<u8>::new()
    );
    // A newer marker is still sent, once.
    b.core
        .mark_read(&id(0xb1, 4999), 9, NOW + 1)
        .expect("B reads");
    assert_eq!(settle(&mut a, &mut b, READ, &mut version, 6), 1);
}

/// Ruling R35 (b): A holds a block at or below B's pruned watermark and B one at or below A's, so
/// each refuses the other's. Each sends once more, and then they settle.
#[test]
fn two_devices_refusing_each_others_entries_settle() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    a.core.block_user(&PEER, NOW).expect("A blocks");
    b.core.block_user(&[0x78; 16], NOW).expect("B blocks");
    for core in [&a, &b] {
        core.probe
            .lock()
            .expect("lock")
            .execute(
                "INSERT OR REPLACE INTO app_meta (k, v) VALUES (?1, ?2)",
                rusqlite::params![format!("sync_pruned_{BLOCKS}"), [0xffu8; 16].as_slice()],
            )
            .expect("a pruned watermark above every stamp");
    }
    let mut version = 0;
    let uploads = settle(&mut a, &mut b, BLOCKS, &mut version, 6);
    assert!(uploads <= 3, "each sent, and one answer: {uploads}");
    assert_eq!(
        a.core.account_section_dirty().expect("dirty"),
        Vec::<u8>::new()
    );
    assert_eq!(
        b.core.account_section_dirty().expect("dirty"),
        Vec::<u8>::new()
    );
}

// ---- Round 4 (ruling R37) ----

/// A remembers that B's copy (version 1) lacked A's block X, then uploads X at version 2, which a
/// restore of the instance loses. Returns B's copy at 1 (what the restored instance serves) and
/// B's body.
fn remembered_then_rolled_back(a: &mut Core, b: &mut Core) -> (Vec<u8>, Vec<u8>) {
    a.core.block_user(&PEER, NOW).expect("A blocks X");
    b.core.block_user(&[0x78; 16], NOW).expect("B blocks");
    let body = b.core.account_section_body(BLOCKS).expect("B's body");
    let stored = b
        .core
        .account_section_seal(BLOCKS, 1, &body, NOW_MS)
        .expect("seal");
    b.core
        .account_section_uploaded(BLOCKS, 1)
        .expect("uploaded");
    a.core
        .account_section_apply(BLOCKS, &stored, 1, NOW_MS)
        .expect("apply")
        .expect("above the floor");
    let mine = a.core.account_section_body(BLOCKS).expect("A's body");
    a.core
        .account_section_seal(BLOCKS, 2, &mine, NOW_MS + 1)
        .expect("seal");
    a.core
        .account_section_uploaded(BLOCKS, 2)
        .expect("uploaded");
    assert_eq!(
        a.core.account_section_dirty().expect("dirty"),
        Vec::<u8>::new()
    );
    (stored, body)
}

/// Ruling R37: a device that meets the rollback (the restored copy is below its floor) forgets what
/// earlier copies lacked, so the copy B climbs to without X (B never saw A's) makes A send X again.
#[test]
fn after_a_rollback_seen_here_a_copy_lacking_x_sends_it_again() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    let (restored, body) = remembered_then_rolled_back(&mut a, &mut b);
    assert_eq!(
        code(
            a.core
                .account_section_apply(BLOCKS, &restored, 1, NOW_MS + 2)
        ),
        "E_CORE_ROLLBACK"
    );
    ship(&mut b, &mut a, BLOCKS, 3, &body, NOW_MS + 3)
        .expect("apply")
        .expect("above the floor");
    assert_eq!(
        a.core.account_section_dirty().expect("dirty"),
        vec![BLOCKS],
        "A sends X again"
    );
}

/// Ruling R37, the other way to meet the rollback: A's own climb write is stored below its floor.
#[test]
fn after_an_own_upload_below_the_floor_a_copy_lacking_x_sends_it_again() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    let (_, body) = remembered_then_rolled_back(&mut a, &mut b);
    let mine = a.core.account_section_body(BLOCKS).expect("A's body");
    a.core
        .account_section_seal(BLOCKS, 1, &mine, NOW_MS + 2)
        .expect("seal");
    a.core
        .account_section_uploaded(BLOCKS, 1)
        .expect("stored below the floor");
    ship(&mut b, &mut a, BLOCKS, 3, &body, NOW_MS + 3)
        .expect("apply")
        .expect("above the floor");
    assert_eq!(
        a.core.account_section_dirty().expect("dirty"),
        vec![BLOCKS],
        "A sends X again"
    );
}

// ---------------------------------------------------------------------------------------------
// Wire 8: soundboard favourites (spec § 6, protocol/06 § Section bodies).

fn fav_key(community: &[u8; 16], asset: &[u8; 16]) -> String {
    format!("soundboard.fav.{}.{}", hex(community), hex(asset))
}

/// Gives `core` an active assets group row (kind 4) of `community`, as a member holds.
fn hold_community(core: &Core, community: &[u8; 16]) {
    core.probe
        .lock()
        .expect("lock")
        .execute(
            "INSERT INTO app_groups (group_id, kind, target_id, community_id, state, next_seq) \
             VALUES (?1, 4, ?2, ?2, 2, 1)",
            rusqlite::params![[0x4au8; 16].as_slice(), community.as_slice()],
        )
        .expect("a held group");
}

/// A favourite syncs, and is applied (tier 1) once its community is known; until then it is
/// relayed and held. A malformed favourite of a known community is never applied.
#[test]
fn favourite_key_is_synced_tier1_for_a_known_community() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    let community = [0x6e; 16];
    let key = fav_key(&community, &[0x7a; 16]);
    let malformed = format!("soundboard.fav.{}.{}", hex(&community), "7A".repeat(16));
    assert!(dilla_core::client::synced_setting(&key));
    let body = settings_body(&[(malformed, NOW_MS, "1"), (key.clone(), NOW_MS, "1")]);
    let changed = ship(&mut b, &mut a, SETTINGS, 1, &body, NOW_MS + 1)
        .expect("apply")
        .expect("above the floor");
    assert_eq!(
        changed_settings(&changed),
        vec![],
        "the community is unknown"
    );
    hold_community(&a, &community);
    assert_eq!(
        changed_settings(&a.core.account_sync_take_applied().expect("take")),
        vec![(key, Some("1".to_owned()))],
        "delivered when the server appears"
    );
}

/// `"soundboard.fav." + 32 hex + "." + 32 hex` is 80 bytes, inside the 128-byte key cap.
#[test]
fn favourite_key_fits_128() {
    let (mut a, _rk) = ready_core_with_key(0x42, "alice");
    let key = fav_key(&[0xff; 16], &[0xee; 16]);
    assert_eq!(key.len(), 80);
    assert!(dilla_core::client::synced_setting(&key));
    a.core
        .sync_setting_record(&key, Some("1"), NOW_MS)
        .expect("a favourite is a synced key");
}

/// Unstarring writes a tombstone that wins over an older star, and loses to a newer one.
#[test]
fn favourite_tombstone_merges_lww() {
    let (mut a, mut b, _key, _rk, _b_dsk) = a_and_b();
    let community = [0x6e; 16];
    hold_community(&a, &community);
    hold_community(&b, &community);
    let key = fav_key(&community, &[0x7a; 16]);
    a.core
        .sync_setting_record(&key, Some("1"), NOW_MS)
        .expect("A stars it");
    b.core
        .sync_setting_record(&key, None, NOW_MS + 10)
        .expect("B unstars it");
    let body = b.core.account_section_body(SETTINGS).expect("B's body");
    let changed = ship(&mut b, &mut a, SETTINGS, 1, &body, NOW_MS + 20)
        .expect("apply")
        .expect("above the floor");
    assert_eq!(changed_settings(&changed), vec![(key.clone(), None)]);
    // An older star loses; a newer one wins.
    let changed = a
        .core
        .account_section_merge(
            SETTINGS,
            &setting_body(&key, NOW_MS + 5, 0, "1"),
            NOW_MS + 20,
        )
        .expect("merge");
    assert_eq!(changed_settings(&changed), vec![]);
    let changed = a
        .core
        .account_section_merge(
            SETTINGS,
            &setting_body(&key, NOW_MS + 30, 0, "1"),
            NOW_MS + 40,
        )
        .expect("merge");
    assert_eq!(
        changed_settings(&changed),
        vec![(key, Some("1".to_owned()))]
    );
}
