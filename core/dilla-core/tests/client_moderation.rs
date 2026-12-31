#![cfg(not(target_arch = "wasm32"))]

use dilla_core::bot::RemovalProof;
use dilla_core::cbor::decode_strict;
use dilla_core::client::{ClientCore, ClientError, ManualCase, ManualFileRemoval};
use dilla_core::ids::{CommunityId, DeviceId, MsgId, UserId};
use dilla_core::mls::ConnHandle;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use std::sync::{Arc, Mutex};

mod client_support;
use client_support::{COMMUNITY, Instance, ready_core_with_key};

/// Ten seconds after the device was added.
const NOW: u64 = client_support::NOW + 10;

const GROUP: [u8; 16] = [0x61; 16];
const CHANNEL: [u8; 16] = [0x62; 16];
const DM_GROUP: [u8; 16] = [0x63; 16];
const DM_CHANNEL: [u8; 16] = [0x64; 16];
const REQUEST: [u8; 16] = [0x71; 16];
const TARGET_SEQUENCE: u64 = 41;

fn conn() -> ConnHandle {
    Arc::new(Mutex::new(
        rusqlite::Connection::open_in_memory().expect("sqlite"),
    ))
}

fn parts(body: &[u8]) -> (Vec<u8>, [u8; 64]) {
    decode_strict(body, |d| {
        d.array(2)?;
        Ok((d.bytes()?.to_vec(), d.bytes_exact()?))
    })
    .expect("[proof, signature]")
}

fn dsk(core: &client_support::Core) -> [u8; 32] {
    let guard = core.probe.lock().expect("connection lock");
    let raw: Vec<u8> = guard
        .query_row("SELECT v FROM app_meta WHERE k='identity'", [], |r| {
            r.get(0)
        })
        .expect("identity record");
    decode_strict(&raw, |d| {
        d.array(13)?;
        d.uint()?;
        d.bytes_exact::<16>()?;
        d.bytes_exact::<16>()?;
        d.bytes_exact::<16>()?;
        let dsk = d.bytes_exact::<32>()?;
        for _ in 0..8 {
            d.skip()?;
        }
        Ok(dsk)
    })
    .expect("identity dsk")
}

fn err<T: core::fmt::Debug>(r: Result<T, ClientError>) -> ClientError {
    r.expect_err("operation should be refused")
}

#[test]
fn removal_proof_derives_actor_and_signs_exact_domain_for_active_community_group() {
    let (mut core, _) = ready_core_with_key(0x41, "moderator");
    let instance = Instance::generate();
    core.core
        .group_create(&GROUP, Some(&COMMUNITY), &CHANNEL, 1, &instance.public())
        .expect("create group");
    core.core.group_registered(&GROUP, 1).expect("active group");

    let body = core
        .core
        .sign_removal(&REQUEST, &GROUP, TARGET_SEQUENCE, NOW + 30, NOW)
        .expect("sign removal");
    let (proof_bytes, signature) = parts(&body);
    let proof = RemovalProof::decode(&proof_bytes).expect("proof");
    assert_eq!(proof.request_id, MsgId::from_bytes(REQUEST));
    assert_eq!(proof.actor_user, UserId::from_bytes(core.user));
    assert_eq!(proof.actor_device, DeviceId::from_bytes(core.device));
    assert_eq!(proof.community_id, CommunityId::from_bytes(COMMUNITY));
    assert_eq!(proof.group_id, MsgId::from_bytes(GROUP));
    assert_eq!(proof.target_seq, TARGET_SEQUENCE);
    assert_eq!(proof.expires, NOW + 30);
    let verifying = VerifyingKey::from_bytes(&dsk(&core)).expect("device public key");
    verifying
        .verify(
            &proof.signature_preimage().expect("domain preimage"),
            &Signature::from_bytes(&signature),
        )
        .expect("signature uses the registered device key");
}

/// A device whose clock was ahead when it signed up signs no removal before the time its list gives it: the members would
/// refuse the entry the instance accepts, and read the group no more. `client_sync.rs` has their side.
#[test]
fn no_removal_is_signed_from_before_the_device_was_added() {
    const ADDED: u64 = client_support::NOW;
    let (mut core, _) = ready_core_with_key(0x4a, "moderator");
    let instance = Instance::generate();
    core.core
        .group_create(&GROUP, Some(&COMMUNITY), &CHANNEL, 1, &instance.public())
        .expect("create group");
    core.core.group_registered(&GROUP, 1).expect("active group");
    let mut prepare = |at: u64| {
        core.core
            .prepare_manual_removal_evidence(
                &REQUEST,
                &[0x72; 16],
                &COMMUNITY,
                &GROUP,
                &CHANNEL,
                &[0x73; 16],
                TARGET_SEQUENCE,
                Some("reason"),
                at,
                at + 25,
                at,
            )
            .map(|_| core.core.manual_removal_evidence().unwrap().len())
            .map_err(|e| (e.code, core.core.manual_removal_evidence().unwrap().len()))
    };
    // The instance may be up to the margin behind the caller's clock: until then nothing is signed or kept.
    for at in [ADDED - 3600, ADDED - 60, ADDED, ADDED + 4] {
        assert_eq!(prepare(at), Err(("E_REMOVAL_CLOCK", 0)), "at {at}");
    }
    assert_eq!(prepare(ADDED + 5), Ok(1));
    // Without evidence too, by the members' own rule.
    let mut sign = |at| core.core.sign_removal(&REQUEST, &GROUP, 1, at + 30, at);
    assert_eq!(err(sign(ADDED - 1)).code, "E_REMOVAL_CLOCK");
    assert!(sign(ADDED).is_ok());
}

#[test]
fn manual_removal_evidence_is_durable_and_follows_the_acceptance_state() {
    let (mut core, _) = ready_core_with_key(0x49, "moderator");
    let instance = Instance::generate();
    core.core
        .group_create(&GROUP, Some(&COMMUNITY), &CHANNEL, 1, &instance.public())
        .expect("create group");
    core.core.group_registered(&GROUP, 1).expect("active group");

    let evidence_id = [0x72; 16];
    let body = core
        .core
        .prepare_manual_removal_evidence(
            &REQUEST,
            &evidence_id,
            &COMMUNITY,
            &GROUP,
            &CHANNEL,
            &[0x73; 16],
            TARGET_SEQUENCE,
            Some("reviewed by moderator"),
            NOW,
            NOW + 30,
            NOW,
        )
        .expect("persist signed evidence before POST");
    let pending = core
        .core
        .manual_removal_evidence()
        .expect("read durable evidence");
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].proof_request_id, REQUEST);
    assert_eq!(pending[0].evidence_request_id, evidence_id);
    assert_eq!(pending[0].signed_body, body);
    assert_eq!(pending[0].reason, "reviewed by moderator");
    assert_eq!(pending[0].state, 0);

    core.core
        .mark_manual_removal_submitted(&REQUEST)
        .expect("mark before POST");
    assert_eq!(core.core.manual_removal_evidence().unwrap()[0].state, 1);
    core.core
        .mark_manual_removal_accepted(&REQUEST)
        .expect("authoritative acceptance");
    assert_eq!(core.core.manual_removal_evidence().unwrap()[0].state, 2);
    let first = core
        .core
        .reserve_manual_evidence(ManualCase::Removal, &REQUEST, &[0x74; 16], NOW)
        .unwrap();
    assert_eq!(first, (evidence_id, NOW + 30));
    let rotated = core
        .core
        .reserve_manual_evidence(ManualCase::Removal, &REQUEST, &[0x75; 16], NOW + 31)
        .unwrap();
    assert_eq!(rotated, ([0x75; 16], NOW + 61));
    let persisted = &core.core.manual_removal_evidence().unwrap()[0];
    assert_eq!(persisted.evidence_request_id, [0x75; 16]);
    assert_eq!(persisted.evidence_expires, NOW + 61);
    let stable = core
        .core
        .reserve_manual_evidence(ManualCase::Removal, &REQUEST, &[0x76; 16], NOW + 32)
        .unwrap();
    assert_eq!(stable, rotated);
    core.core
        .complete_manual_removal_evidence(&REQUEST, NOW + 1)
        .expect("evidence accepted");
    assert!(core.core.manual_removal_evidence().unwrap().is_empty());

    let refused = [0x81; 16];
    core.core
        .prepare_manual_removal_evidence(
            &refused,
            &[0x82; 16],
            &COMMUNITY,
            &GROUP,
            &CHANNEL,
            &[0x83; 16],
            TARGET_SEQUENCE + 1,
            Some("refused request"),
            NOW + 2,
            NOW + 32,
            NOW + 2,
        )
        .expect("persist the next proof before POST");
    core.core.mark_manual_removal_submitted(&refused).unwrap();
    core.core.reject_manual_removal(&refused, NOW + 3).unwrap();
    assert!(core.core.manual_removal_evidence().unwrap().is_empty());
}

/// The settled rows of a busy month never refuse a new removal: at the total limit the oldest settled one goes. Rows the
/// instance has not answered are never dropped, and 32 of them still refuse the next.
#[test]
fn settled_removals_make_room_and_unanswered_ones_do_not() {
    let (mut core, _) = ready_core_with_key(0x49, "moderator");
    let instance = Instance::generate();
    core.core
        .group_create(&GROUP, Some(&COMMUNITY), &CHANNEL, 1, &instance.public())
        .expect("create group");
    core.core.group_registered(&GROUP, 1).expect("active group");
    let id = |n: u16| {
        let mut id = [0x90; 16];
        id[..2].copy_from_slice(&n.to_be_bytes());
        id
    };
    let mut prepare = |n: u16, reason: &str| {
        let at = NOW + u64::from(n);
        core.core
            .prepare_manual_removal_evidence(
                &id(n),
                &[0x91; 16],
                &COMMUNITY,
                &GROUP,
                &CHANNEL,
                &[0x92; 16],
                TARGET_SEQUENCE,
                Some(reason),
                at,
                at + 30,
                at,
            )
            .map(|_| ())
            .map_err(|e| e.code)?;
        if reason == "settled" {
            core.core.mark_manual_removal_submitted(&id(n)).unwrap();
            core.core.reject_manual_removal(&id(n), at).unwrap();
        }
        Ok::<_, &str>(())
    };
    // Unsettled first, so they are the oldest rows of all.
    for n in 0..31 {
        prepare(n, "waiting").unwrap();
    }
    for n in 31..300 {
        assert_eq!(prepare(n, "settled"), Ok(()), "removal {n}");
    }
    // A row still held refuses its proof id for other evidence: the newest settled one is, the oldest is gone.
    assert_eq!(prepare(299, "other"), Err("E_CORE_STATE"));
    // It comes back as the 32nd unsettled, the 33rd is refused, and no unsettled one was dropped for room.
    assert_eq!(prepare(31, "waiting"), Ok(()));
    assert_eq!(prepare(300, "waiting"), Err("E_CORE_LIMIT"));
    let held = core.core.manual_removal_evidence().unwrap();
    assert_eq!(held.len(), 32);
    assert!((0..31).all(|n| held.iter().any(|r| r.proof_request_id == id(n))));
}

/// 32 removals without an answer refuse the next one; the pass after a ready asks again, and one verdict frees a place.
#[test]
fn a_verdict_on_one_removal_makes_room_for_the_next() {
    for accepted in [false, true] {
        let (mut core, _) = ready_core_with_key(0x52, "moderator");
        let instance = Instance::generate();
        core.core
            .group_create(&GROUP, Some(&COMMUNITY), &CHANNEL, 1, &instance.public())
            .expect("create group");
        core.core.group_registered(&GROUP, 1).expect("active group");
        let prepare = |core: &mut client_support::Core, n: u8| {
            let at = NOW + u64::from(n);
            let member = [0x92; 16];
            let core = &mut core.core;
            core.prepare_manual_removal_evidence(
                &[n; 16],
                &[0x91; 16],
                &COMMUNITY,
                &GROUP,
                &CHANNEL,
                &member,
                TARGET_SEQUENCE,
                Some("reason"),
                at,
                at + 30,
                at,
            )
            .map_err(|e| e.code)?;
            core.mark_manual_removal_submitted(&[n; 16]).unwrap();
            Ok::<_, &str>(())
        };
        for n in 1..=32 {
            assert_eq!(prepare(&mut core, n), Ok(()), "removal {n}");
        }
        assert_eq!(prepare(&mut core, 33), Err("E_CORE_LIMIT"));
        if accepted {
            core.core.mark_manual_removal_accepted(&[7; 16]).unwrap();
        } else {
            core.core
                .reject_manual_removal(&[7; 16], NOW + 100)
                .unwrap();
        }
        assert_eq!(prepare(&mut core, 33), Ok(()));
        let held = core.core.manual_removal_evidence().unwrap();
        let held: Vec<_> = held.iter().map(|r| r.proof_request_id[0]).collect();
        let kept: Vec<_> = (1..=33).filter(|n| *n != 7).collect();
        assert_eq!(held, kept);
    }
}

/// The same for warnings at the total limit: settled ones make room, oldest first, and no unanswered one goes for them.
#[test]
fn settled_warnings_make_room_before_unanswered_ones() {
    let (mut core, _) = ready_core_with_key(0x4b, "moderator");
    let id = |n: u16| {
        let mut id = [0x90; 16];
        id[..2].copy_from_slice(&n.to_be_bytes());
        id
    };
    let mut prepare = |n: u16, reason: &str| {
        let at = NOW + u64::from(n);
        let member = [0x73; 16];
        core.core
            .prepare_manual_warning_evidence(
                &id(n),
                &[0x91; 16],
                &COMMUNITY,
                &member,
                Some(reason),
                at,
                at,
            )
            .map_err(|e| e.code)?;
        if reason != "asked" {
            core.core
                .mark_manual_warning_accepted(&id(n), &[0x74; 16], 9, at)
                .unwrap();
        }
        if reason == "settled" {
            core.core
                .complete_manual_warning_evidence(&id(n), at)
                .unwrap();
        }
        Ok::<_, &str>(())
    };
    // Unsettled first, so they are the oldest rows of all.
    for n in 0..31 {
        prepare(n, "asked").unwrap();
    }
    for n in 31..300 {
        assert_eq!(prepare(n, "settled"), Ok(()), "warning {n}");
    }
    // A row still held refuses its request id for another reason: the newest settled one is, the oldest is gone.
    assert_eq!(prepare(299, "other"), Err("E_CORE_STATE"));
    // It comes back as the 32nd unsettled, and no unsettled one was dropped for room.
    assert_eq!(prepare(31, "asked"), Ok(()));
    let held = core.core.manual_warning_evidence().unwrap();
    assert_eq!(held.len(), 32);
    assert!((0..31).all(|n| held.iter().any(|r| r.request_id == id(n))));
}

/// 32 accepted removals whose evidence nobody took (a server without a Bot) do not block the next: the oldest gives way.
/// One without an answer never does, however old.
#[test]
fn an_accepted_removal_whose_evidence_is_owed_makes_room() {
    let (mut core, _) = ready_core_with_key(0x4f, "moderator");
    let instance = Instance::generate();
    core.core
        .group_create(&GROUP, Some(&COMMUNITY), &CHANNEL, 1, &instance.public())
        .expect("create group");
    core.core.group_registered(&GROUP, 1).expect("active group");
    let mut prepare = |n: u8| {
        let at = NOW + u64::from(n);
        let core = &mut core.core;
        core.prepare_manual_removal_evidence(
            &[n; 16],
            &[0x91; 16],
            &COMMUNITY,
            &GROUP,
            &CHANNEL,
            &[0x92; 16],
            TARGET_SEQUENCE,
            Some("reason"),
            at,
            at + 30,
            at,
        )
        .map_err(|e| e.code)?;
        core.mark_manual_removal_submitted(&[n; 16]).unwrap();
        if n > 1 {
            core.mark_manual_removal_accepted(&[n; 16]).unwrap();
        }
        Ok::<_, &str>(())
    };
    for n in 1..=34 {
        assert_eq!(prepare(n), Ok(()), "removal {n}");
    }
    let held = core.core.manual_removal_evidence().unwrap();
    let held: Vec<_> = held.iter().map(|r| r.proof_request_id[0]).collect();
    assert_eq!(held, [vec![1], (4..=34).collect()].concat());
}

/// A warning is never refused for a full outbox: among 32 that all lack an answer, the oldest gives way.
#[test]
fn the_oldest_unanswered_warning_makes_room() {
    let (mut core, _) = ready_core_with_key(0x53, "moderator");
    stage_warnings(&mut core, &(1..=33).map(|n| (n, None)).collect::<Vec<_>>());
    assert_eq!(warning_ids(&core), (2..=33).collect::<Vec<u8>>());
}

/// An accepted warning gives way before any without an answer, however new it is.
#[test]
fn an_accepted_warning_makes_room_before_an_unanswered_one() {
    let (mut core, _) = ready_core_with_key(0x54, "moderator");
    stage_warnings(&mut core, &(1..=31).map(|n| (n, None)).collect::<Vec<_>>());
    stage_warnings(&mut core, &[(32, Some(NOW + 100)), (33, None)]);
    let left = (1..=31).chain([33]).collect::<Vec<u8>>();
    assert_eq!(warning_ids(&core), left);
    stage_warnings(&mut core, &[(34, None)]);
    let left = (2..=31).chain([33, 34]).collect::<Vec<u8>>();
    assert_eq!(warning_ids(&core), left);
}

/// The same for warnings, whose rows carry the instance's own time of acceptance: the one it accepted first gives way, not
/// the one staged first.
#[test]
fn the_warning_accepted_first_makes_room() {
    let (mut core, _) = ready_core_with_key(0x50, "moderator");
    let rows: Vec<_> = (1..=32u8)
        .map(|n| (n, (n > 1).then(|| NOW + 100 - u64::from(n))))
        .collect();
    stage_warnings(&mut core, &rows);
    stage_warnings(&mut core, &[(33, Some(NOW + 200)), (34, None)]);
    let expected: Vec<u8> = (1..=30).chain([33, 34]).collect();
    assert_eq!(warning_ids(&core), expected);
}

/// Warnings staged for the retirement tests, `(id, accepted_at)`: `None` was never accepted.
fn stage_warnings(core: &mut client_support::Core, rows: &[(u8, Option<u64>)]) {
    for &(n, accepted_at) in rows {
        let at = NOW + u64::from(n);
        core.core
            .prepare_manual_warning_evidence(
                &[n; 16],
                &[0x91; 16],
                &COMMUNITY,
                &[0x73; 16],
                Some("reason"),
                at,
                at,
            )
            .unwrap();
        if let Some(accepted_at) = accepted_at {
            core.core
                .mark_manual_warning_accepted(&[n; 16], &[0x74; 16], 9, accepted_at)
                .unwrap();
        }
    }
}

fn warning_ids(core: &client_support::Core) -> Vec<u8> {
    let held = core.core.manual_warning_evidence().unwrap();
    held.iter().map(|r| r.request_id[0]).collect()
}

/// What an earlier session left: a warning it never saw accepted is dropped (it must not be issued late), and so is an
/// accepted one whose case the Bot no longer takes (90 days). This session's own waits for its answer.
#[test]
fn stale_warnings_are_retired_and_owed_ones_are_kept() {
    let (mut core, _) = ready_core_with_key(0x4c, "moderator");
    let now = NOW + 100 * 86_400;
    let limit = now - 90 * 86_400;
    let rows = [
        (1, None),
        (2, None),
        (3, Some(limit)),
        (4, Some(limit + 1)),
        (5, Some(now)),
    ];
    stage_warnings(&mut core, &rows);
    let retired = core.core.retire_stale_manual_warnings(&[[2; 16]], now);
    assert_eq!(retired, Ok(2));
    assert_eq!(warning_ids(&core), [2, 4, 5]);
    // Dropped, not settled: no reason of theirs is left on the device.
    let conn = core.probe.lock().unwrap();
    let rows: i64 = conn
        .query_row(
            "SELECT count(*) FROM app_manual_warning_evidence",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(rows, 3);
}

/// The retirement empties an outbox full of forgotten warnings.
#[test]
fn retired_warnings_empty_a_full_outbox() {
    let (mut core, _) = ready_core_with_key(0x4d, "moderator");
    let now = NOW + 100 * 86_400;
    stage_warnings(&mut core, &(1..=32).map(|n| (n, None)).collect::<Vec<_>>());
    core.core.retire_stale_manual_warnings(&[], now).unwrap();
    assert_eq!(warning_ids(&core), Vec::<u8>::new());
    stage_warnings(&mut core, &(33..=64).map(|n| (n, None)).collect::<Vec<_>>());
    assert_eq!(warning_ids(&core).len(), 32);
}

/// The instance's refusal of a warning drops it only while it is not known to be recorded: one it accepted before keeps its
/// case.
#[test]
fn a_late_refusal_leaves_a_recorded_warning() {
    let (mut core, _) = ready_core_with_key(0x51, "moderator");
    stage_warnings(&mut core, &[(1, None), (2, Some(NOW))]);
    for n in 1..=2 {
        core.core.reject_manual_warning(&[n; 16]).unwrap();
    }
    assert_eq!(warning_ids(&core), [2]);
}

/// A warning the instance or the Bot refused is dropped whole: its reason leaves the device and its request id may be used
/// again. One whose case is stored stays the local record it was.
#[test]
fn a_refused_warning_leaves_nothing_behind() {
    let (mut core, _) = ready_core_with_key(0x4e, "moderator");
    stage_warnings(&mut core, &[(1, None), (2, Some(NOW)), (3, Some(NOW))]);
    core.core
        .complete_manual_warning_evidence(&[3; 16], NOW)
        .unwrap();
    for n in 1..=3 {
        core.core.retire_manual_warning(&[n; 16]).unwrap();
    }
    assert!(warning_ids(&core).is_empty());
    stage_warnings(&mut core, &[(1, None), (2, None)]);
    let stored = core.core.prepare_manual_warning_evidence(
        &[3; 16],
        &[0x92; 16],
        &COMMUNITY,
        &[0x73; 16],
        Some("another reason"),
        NOW,
        NOW,
    );
    assert_eq!(err(stored).code, "E_CORE_STATE");
}

#[test]
fn manual_warning_reason_is_durable_before_action_and_follows_its_receipt() {
    let (mut core, _) = ready_core_with_key(0x4a, "moderator");
    let evidence_id = [0x72; 16];
    core.core
        .prepare_manual_warning_evidence(
            &REQUEST,
            &evidence_id,
            &COMMUNITY,
            &[0x73; 16],
            Some("reason saved before the action"),
            NOW,
            NOW,
        )
        .expect("persist the reason before requesting warning");
    let pending = core
        .core
        .manual_warning_evidence()
        .expect("read warning outbox");
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].request_id, REQUEST);
    assert_eq!(pending[0].target_user_id, [0x73; 16]);
    assert_eq!(pending[0].reason, "reason saved before the action");
    assert_eq!(pending[0].state, 0);

    core.core
        .mark_manual_warning_accepted(&REQUEST, &[0x74; 16], 9, NOW + 1)
        .expect("bind exact server receipt");
    let accepted = &core.core.manual_warning_evidence().unwrap()[0];
    assert_eq!(accepted.state, 1);
    assert_eq!(accepted.action_id, [0x74; 16]);
    assert_eq!(accepted.revision, 9);
    let (request, expires) = core
        .core
        .reserve_manual_evidence(ManualCase::Warning, &REQUEST, &[0x75; 16], NOW + 2)
        .unwrap();
    assert_eq!((request, expires), (evidence_id, NOW + 32));
    core.core
        .complete_manual_warning_evidence(&REQUEST, NOW + 3)
        .unwrap();
    assert!(core.core.manual_warning_evidence().unwrap().is_empty());
}

#[test]
fn removal_signing_rejects_invalid_window_unbound_and_interaction_groups() {
    let (mut core, _) = ready_core_with_key(0x42, "moderator");
    let instance = Instance::generate();
    core.core
        .group_create(&GROUP, Some(&COMMUNITY), &CHANNEL, 1, &instance.public())
        .expect("create community group");
    core.core.group_registered(&GROUP, 1).expect("active group");
    core.core
        .group_create(&DM_GROUP, None, &DM_CHANNEL, 1, &instance.public())
        .expect("create DM group");
    core.core.group_registered(&DM_GROUP, 1).expect("active DM");

    assert_eq!(
        err(core.core.sign_removal(&REQUEST, &GROUP, 0, NOW + 1, NOW)).code,
        "E_CORE_INPUT"
    );
    assert_eq!(
        err(core.core.sign_removal(&REQUEST, &GROUP, 1, NOW, NOW)).code,
        "E_CORE_INPUT"
    );
    assert_eq!(
        err(core.core.sign_removal(&REQUEST, &GROUP, 1, NOW + 31, NOW)).code,
        "E_CORE_INPUT"
    );
    assert_eq!(
        err(core.core.sign_removal(&REQUEST, &DM_GROUP, 1, NOW + 1, NOW)).code,
        "E_CORE_STATE"
    );

    let guard = core.probe.lock().expect("connection lock");
    guard.execute(
        "INSERT INTO app_groups(group_id,kind,community_id,target_id,state) VALUES(?1,3,NULL,?2,2)",
        rusqlite::params![[0x65u8; 16].as_slice(), [0x66u8; 16].as_slice()],
    ).expect("interaction row");
    drop(guard);
    assert_eq!(
        err(core
            .core
            .sign_removal(&REQUEST, &[0x65; 16], 1, NOW + 1, NOW))
        .code,
        "E_CORE_STATE"
    );
}

#[test]
fn bot_removal_signing_refuses_another_community() {
    let connection = conn();
    let mut core = ClientCore::open(connection.clone()).expect("open");
    let community = [0x22; 16];
    core.bot_bootstrap_begin(&[0x11; 16], &community, &[0x33; 16], &[0x77; 32])
        .expect("bot begin");
    core.bot_bootstrap_complete(&[0x44; 16], "bot", NOW)
        .expect("bot complete");
    let instance = Instance::generate();
    core.group_create(&GROUP, Some(&[0x55; 16]), &CHANNEL, 1, &instance.public())
        .expect("create other community group");
    core.group_registered(&GROUP, 1).expect("active group");
    assert_eq!(
        err(core.sign_removal(&REQUEST, &GROUP, 1, NOW + 1, NOW)).code,
        "E_CORE_STATE"
    );
}

/// A reason that no log keeps is not on this device either, and the proof goes on without it.
#[test]
fn a_reason_that_no_log_keeps_is_not_stored() {
    let (mut core, _) = ready_core_with_key(0x53, "moderator");
    let instance = Instance::generate();
    core.core
        .group_create(&GROUP, Some(&COMMUNITY), &CHANNEL, 1, &instance.public())
        .expect("create group");
    core.core.group_registered(&GROUP, 1).expect("active group");
    let prepare = |core: &mut client_support::Core, n: u8, reason: Option<&str>| {
        core.core
            .prepare_manual_removal_evidence(
                &[n; 16],
                &[0x91; 16],
                &COMMUNITY,
                &GROUP,
                &CHANNEL,
                &[0x92; 16],
                TARGET_SEQUENCE,
                reason,
                NOW,
                NOW + 30,
                NOW,
            )
            .expect("a signed proof")
    };
    let stored = |core: &client_support::Core| -> Vec<(String, String)> {
        let c = core.probe.lock().unwrap();
        let mut q = c
            .prepare(
                "SELECT reason,excerpt FROM app_manual_removal_evidence ORDER BY proof_request_id",
            )
            .unwrap();
        let rows = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        rows.collect::<Result<_, _>>().unwrap()
    };
    let none = || ("-".to_owned(), String::new());
    let proof = prepare(&mut core, 1, None);
    assert_eq!(prepare(&mut core, 1, None), proof, "the same request again");
    prepare(&mut core, 2, Some("reason"));
    assert_eq!(
        stored(&core),
        [none(), ("reason".to_owned(), String::new())]
    );
    let held = core.core.manual_removal_evidence().unwrap();
    let said = |n: usize| (held[n].logged, held[n].reason.as_str());
    assert_eq!((said(0), said(1)), ((false, ""), (true, "reason")));

    core.core.mark_manual_removal_submitted(&[2; 16]).unwrap();
    core.core
        .say_manual_reason(ManualCase::Removal, &[2; 16], None)
        .unwrap();
    assert_eq!(stored(&core), [none(), none()]);
    let held = core.core.manual_removal_evidence().unwrap();
    assert_eq!((held[1].state, held[1].logged), (1, false));
}

/// The four things a person can be told one after the other, of a removal, a file and a warning: the last one holds, in the
/// table itself. A reason the log may have already is not replaced, as the log takes no other for the same action.
#[test]
fn what_was_said_last_of_a_reason_holds_for_every_case() {
    let (mut core, _) = ready_core_with_key(0x54, "moderator");
    let instance = Instance::generate();
    core.core
        .group_create(&GROUP, Some(&COMMUNITY), &CHANNEL, 1, &instance.public())
        .expect("create group");
    core.core.group_registered(&GROUP, 1).expect("active group");
    let prepare = |core: &mut client_support::Core, case, reason: Option<&str>| match case {
        ManualCase::Removal => {
            core.core
                .prepare_manual_removal_evidence(
                    &REQUEST,
                    &[0x91; 16],
                    &COMMUNITY,
                    &GROUP,
                    &CHANNEL,
                    &[0x92; 16],
                    TARGET_SEQUENCE,
                    reason,
                    NOW,
                    NOW + 30,
                    NOW,
                )
                .map(drop)
                .unwrap();
        }
        ManualCase::File => core
            .core
            .keep_file_removal(&file_removal(REQUEST, reason, NOW))
            .unwrap(),
        ManualCase::Warning => core
            .core
            .prepare_manual_warning_evidence(
                &REQUEST,
                &[0x91; 16],
                &COMMUNITY,
                &[0x73; 16],
                reason,
                NOW,
                NOW,
            )
            .unwrap(),
    };
    let accept = |core: &mut client_support::Core, case| {
        match case {
            ManualCase::Removal => core.core.mark_manual_removal_accepted(&REQUEST),
            ManualCase::File => core.core.mark_file_removal_accepted(&REQUEST),
            ManualCase::Warning => {
                let action = [0x74; 16];
                (core.core).mark_manual_warning_accepted(&REQUEST, &action, 9, NOW)
            }
        }
        .unwrap();
    };
    for (case, table) in [
        (ManualCase::Removal, "app_manual_removal_evidence"),
        (ManualCase::File, "app_manual_file_evidence"),
        (ManualCase::Warning, "app_manual_warning_evidence"),
    ] {
        let stored = |core: &client_support::Core| -> (String, bool) {
            let c = core.probe.lock().unwrap();
            let sql = format!("SELECT reason,logged FROM {table}");
            c.query_row(&sql, [], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
        };
        let is = |reason: &str, logged| (reason.to_owned(), logged);
        let say = |core: &mut client_support::Core, reason| {
            core.core.say_manual_reason(case, &REQUEST, reason).unwrap();
        };
        prepare(&mut core, case, None);
        assert_eq!(stored(&core), is("-", false), "{case:?}");
        say(&mut core, Some("first"));
        assert_eq!(stored(&core), is("first", true), "{case:?}");
        say(&mut core, None);
        assert_eq!(stored(&core), is("-", false), "{case:?}");
        say(&mut core, Some("second"));
        say(&mut core, Some("third"));
        assert_eq!(stored(&core), is("third", true), "{case:?}: not sent");
        accept(&mut core, case);
        let now = NOW + 1;
        let sent = core
            .core
            .reserve_manual_evidence(case, &REQUEST, &[0x75; 16], now)
            .unwrap();
        assert_eq!(sent, ([0x91; 16], now + 30), "{case:?}");
        say(&mut core, Some("fourth"));
        assert_eq!(stored(&core), is("third", true), "{case:?}: it may be sent");
        say(&mut core, None);
        assert_eq!(stored(&core), is("-", false), "{case:?}");
        for reason in ["", " ", &"x".repeat(1025)] {
            let refused = core.core.say_manual_reason(case, &REQUEST, Some(reason));
            assert_eq!(err(refused).code, "E_CORE_INPUT");
        }
    }
}

fn file_removal(proof: [u8; 16], reason: Option<&str>, created_at: u64) -> ManualFileRemoval {
    ManualFileRemoval {
        proof_request_id: proof,
        evidence_request_id: [0x91; 16],
        community_id: COMMUNITY,
        group_id: GROUP,
        target_sequence: TARGET_SEQUENCE,
        blob_id: [0x93; 32],
        reason: reason.map(str::to_owned),
        signed_body: vec![1, 2, 3],
        accepted: false,
        created_at,
    }
}

/// The dialog says that a file's reason is kept, so a restart does not lose it.
#[test]
fn a_files_removal_and_its_reason_outlive_a_restart() {
    let (mut core, _) = ready_core_with_key(0x55, "moderator");
    let kept = file_removal([1; 16], Some("reason"), NOW);
    let silent = file_removal([2; 16], None, NOW + 1);
    core.core.keep_file_removal(&kept).unwrap();
    core.core.keep_file_removal(&silent).unwrap();
    core.core.mark_file_removal_accepted(&[1; 16]).unwrap();
    let mut core = core.reopen();
    let accepted = ManualFileRemoval {
        accepted: true,
        ..kept
    };
    assert_eq!(
        core.core.file_removals_held().unwrap(),
        [accepted.clone(), silent]
    );
    let said = format!("{accepted:?}");
    assert_eq!(
        said,
        "ManualFileRemoval { logged: true, accepted: true, .. }"
    );
    core.core.drop_file_removal(&[1; 16]).unwrap();
    assert_eq!(core.core.file_removals_held().unwrap().len(), 1);
    // At the limit the one accepted first gives way, else the oldest.
    for n in 3..=33 {
        let next = file_removal([n; 16], Some("reason"), NOW + u64::from(n));
        core.core.keep_file_removal(&next).unwrap();
    }
    core.core.mark_file_removal_accepted(&[9; 16]).unwrap();
    for n in [34, 35] {
        let next = file_removal([n; 16], Some("reason"), NOW + u64::from(n));
        core.core.keep_file_removal(&next).unwrap();
    }
    let held = core.core.file_removals_held().unwrap();
    assert_eq!(held.len(), 32);
    let gone = |n: u8| !held.iter().any(|r| r.proof_request_id == [n; 16]);
    assert!(gone(9) && gone(2) && !gone(3) && !gone(35));
}

/// A store of an older app: what waits in it was meant for the log.
#[test]
fn a_reason_an_older_app_stored_is_still_for_the_log() {
    let (mut core, _) = ready_core_with_key(0x56, "moderator");
    let instance = Instance::generate();
    core.core
        .group_create(&GROUP, Some(&COMMUNITY), &CHANNEL, 1, &instance.public())
        .expect("create group");
    core.core.group_registered(&GROUP, 1).expect("active group");
    core.core
        .prepare_manual_removal_evidence(
            &REQUEST,
            &[0x91; 16],
            &COMMUNITY,
            &GROUP,
            &CHANNEL,
            &[0x73; 16],
            TARGET_SEQUENCE,
            Some("reason"),
            NOW,
            NOW + 25,
            NOW,
        )
        .unwrap();
    core.core
        .prepare_manual_warning_evidence(
            &REQUEST,
            &[0x91; 16],
            &COMMUNITY,
            &[0x73; 16],
            Some("reason"),
            NOW,
            NOW,
        )
        .unwrap();
    {
        let c = core.probe.lock().unwrap();
        for table in ["app_manual_removal_evidence", "app_manual_warning_evidence"] {
            c.execute_batch(&format!("ALTER TABLE {table} DROP COLUMN logged"))
                .unwrap();
        }
    }
    let core = core.reopen();
    let held = core.core.manual_warning_evidence().unwrap();
    assert_eq!((held[0].logged, held[0].reason.as_str()), (true, "reason"));
    let held = core.core.manual_removal_evidence().unwrap();
    assert_eq!((held[0].logged, held[0].reason.as_str()), (true, "reason"));
}
