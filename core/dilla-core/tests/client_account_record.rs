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
            .account_section_open(SETTINGS, &small, 1)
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
        a.core.account_section_open(READ, &stored, 1).expect("open"),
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
        a.core.account_section_open(SETTINGS, &v3, 3).expect("open"),
        Some(b"three".to_vec())
    );
    assert_eq!(floor_version(&a, SETTINGS), Some(3));
    let before = sync_rows(&a);
    assert_eq!(
        a.core.account_section_open(SETTINGS, &v2, 2).expect("open"),
        None,
        "an older section is below the floor"
    );
    assert_eq!(
        a.core.account_section_open(SETTINGS, &v3, 3).expect("open"),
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
        a.core.account_section_open(READ, &other, 1).expect("open"),
        Some(b"read".to_vec())
    );
    let v4 = a
        .core
        .account_section_seal(SETTINGS, 4, b"four", NOW_MS)
        .expect("seal");
    assert_eq!(
        a.core.account_section_open(SETTINGS, &v4, 4).expect("open"),
        Some(b"four".to_vec())
    );
    assert_eq!(floor_version(&a, SETTINGS), Some(4));
    // The floor survives a reload.
    let mut a = a.reopen();
    assert_eq!(
        a.core.account_section_open(SETTINGS, &v3, 3).expect("open"),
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
        code(a.core.account_section_open(SETTINGS, &first, 1)),
        "E_CORE_INPUT",
        "B is not in the list A accepted yet"
    );
    let put_v2 = b.core.device_list_body().expect("B's list");
    a.core
        .own_device_list_update(&history(&put_v2))
        .expect("A adopts v2");
    assert_eq!(
        a.core
            .account_section_open(SETTINGS, &first, 1)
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
        code(a.core.account_section_open(SETTINGS, &second, 2)),
        "E_CORE_INPUT",
        "a revoked writer"
    );
    assert_eq!(
        code(a.core.account_section_open(6, &before_revocation, 1)),
        "E_CORE_INPUT",
        "a section B sealed before its revocation, served after it"
    );
    assert_eq!(sync_rows(&a), before, "the refusals moved nothing");
    assert_eq!(floor_version(&a, SETTINGS), Some(1));
    assert_eq!(floor_version(&a, 6), None);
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
            code(a.core.account_section_open(SETTINGS, &stored, served)),
            "E_CORE_INPUT",
            "served {served}"
        );
    }
    assert_eq!(sync_rows(&a), before, "nothing moved");
    assert_eq!(
        a.core
            .account_section_open(SETTINGS, &stored, 2)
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
        code(a.core.account_section_open(READ, &stored, 1)),
        "E_CORE_INPUT",
        "the kind is bound in the aad"
    );
    // The same plaintext re-sealed under the other kind's aad: the inner kind still differs.
    let moved = reseal(&key, READ, &plaintext(&key, SETTINGS, &stored));
    assert_eq!(
        code(a.core.account_section_open(READ, &moved, 1)),
        "E_CORE_INPUT",
        "the inner kind differs"
    );
    assert_eq!(
        code(a.core.account_section_open(SETTINGS, &[0x83, 0x01], 1)),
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
                .account_section_open(SETTINGS, &reseal(&key, SETTINGS, &plain), 1)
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
                .account_section_open(SETTINGS, &reseal(&key, SETTINGS, &plain), 1)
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
                .account_section_open(SETTINGS, &reseal(&key, SETTINGS, &plain), 1)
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
        .account_section_open(READ, &ahead, 1)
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

/// Review fix round 1: a listed device that stamps a section near the end of the clock would
/// otherwise move every reader's clock there, and every later seal would fail for good. Such a
/// section is refused before anything moves, though validly signed by a listed, unrevoked device.
#[test]
fn a_section_stamped_beyond_the_clock_bounds_is_refused() {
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
    let seal_as_b = |wall: u64, counter: u64| {
        let s = Section {
            kind: u64::from(READ),
            version: 1,
            writer: b.device,
            wall,
            counter,
            body: b"stamped".to_vec(),
            pad: Vec::new(),
            sig: [0; 64],
        };
        let sig: [u8; 64] = b_dsk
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
        reseal(&key, READ, &plain)
    };
    let before = sync_rows(&a);
    for (wall, counter, what) in [
        (NOW_MS, i64::MAX as u64 - 1, "a counter near the end of i64"),
        (NOW_MS, u64::from(u32::MAX) + 1, "a counter above u32::MAX"),
        ((1 << 53) + 1, 0, "a wall time above 2^53"),
    ] {
        assert_eq!(
            code(
                a.core
                    .account_section_open(READ, &seal_as_b(wall, counter), 1)
            ),
            "E_CORE_INPUT",
            "{what}"
        );
        assert_eq!(sync_rows(&a), before, "{what}: nothing moved");
    }
    assert_eq!(
        a.core
            .account_section_open(READ, &seal_as_b(1 << 53, u64::from(u32::MAX)), 1)
            .expect("open"),
        Some(b"stamped".to_vec()),
        "the bounds themselves are accepted"
    );
    assert_eq!(
        code(
            a.core
                .account_section_seal(SETTINGS, 1, b"x", (1 << 53) + 1)
        ),
        "E_CORE_INPUT",
        "a wall time above 2^53 is not sealed either"
    );
}
