//! The native leg of the cross-target conformance check. The other leg is the Go wazero test
//! (Plan B task 4), which runs the same vector module in the WASI core; the browser (wasm32-unknown-unknown) leg was
//! removed with the browser core.

#![cfg(feature = "vectors")]

use dilla_core::cbor::decode_strict;
use dilla_core::vectors::{
    run_all, run_assets, run_attachment, run_envelope, run_frames, run_franking, run_identity,
    run_rejects, run_sframe,
};

#[test]
fn every_suite_passes() {
    let report = run_all();
    assert!(report.is_ok(), "{}", report.to_text());
    assert_eq!(report.failed, 0);
    assert!(report.passed > 0);
    assert_eq!(report.suites.len(), 8);
}

#[test]
fn each_suite_reports_the_expected_number_of_cases() {
    // 5 envelope cases x 3 fields; the franking file's own `envelope_cbor` -> commitment, plus
    // 3 franking cases x 1 field; sframe: 4 key-schedule cases x 6 fields, 34 RFC 9605 C.1 headers
    // x 2, the C.3 frame x 5, 10 media frames x 3, 8 escapes x 2 and the 33 `decrypt` steps of the
    // 11 `receiver` scripts (24 + 68 + 5 + 30 + 16 + 33 = 176; CRYPTO-2 added 6 H.264 frames and
    // the scripts); 8 identity cases (5 identity fields,
    // the credential CBOR, and the two credential signatures checked separately - interfaces.md
    // section 2.9), plus 4 account-kind cases (a human and a Bot attestation, message and
    // signature each, Task S1 part 2) and fix round 1's 2 re-encode checks and 3 shape rejects;
    // the reject corpus.
    // Five envelopes, and Part C wave 4's history envelope and opt-in: cbor, length and
    // commitment each; and Task 12's five `sender_limits` rows, `accepted` each, and its type 0
    // of 16000 bytes (cbor, length and commitment); and wire 9's avatar record (type 9: cbor,
    // length and commitment); and wire 10's custom token reaction (cbor, length and commitment).
    assert_eq!(run_envelope().cases.len(), 35);
    assert_eq!(run_franking().cases.len(), 4);
    assert_eq!(run_sframe().cases.len(), 176);
    assert_eq!(run_identity().cases.len(), 17);
    // The gateway frame corpus: one case per opcode of protocol/02's catalogue plus the second
    // `mls.handshake` (instance-sent, `sender = null`), plus task-1's `typing_set` and
    // `voice_self` cases, web-3 task 1's three `call_ring` cases (op 53, states 1, 0 and 2), and
    // web-3.1's `community_changed` (op 54) and web3.7's `message.ct with a null class` (op 19's
    // 7th element) and AW3's two `afk_away` cases (op 55, set and cleared) and Bot v2's socket
    // `request` (op 59, with and without an idem) and `response` (op 60), checked as one
    // `frame` field each, and Bot v2 task 9's `bot_catalog` (op 61) and task 10's `bot_reply`
    // (op 62), `bot_state_changed` (op 63) and `bot_command` (op 64), task 12's `bot_event` (op 65)
    // and task 13's `bot_webhook` and `bot_webhook_ack` (ops 66, 67). Pinned exactly, for the
    // same reason the reject suite is.
    assert_eq!(run_frames().cases.len(), 46);
    // protocol/04 § Attachments (web-2b task 1): four cases, `stored`, `blob_id` and `open` each,
    // plus `thumb` and `thumb_open` for the one with a thumbnail: 3 + 3 + 5 + 3
    assert_eq!(run_attachment().cases.len(), 14);
    // The reject suite is pinned exactly, not `>=`: 33 deterministic-CBOR corpus inputs, 3
    // envelope decode refusals, 2 body-limit refusals, every `rejects` entry of envelope.json
    // (9 today: interfaces.md §2.8's tightened per-field limits, one case per bound plus the
    // pre-existing delete tombstone with a non-empty body), the short `authenticated_data`, and
    // sframe.json's 37 `rejects` (13 non-minimal or truncated headers, 3 headers with a KID of
    // 2^24 or more, 5 AEAD, 1 codec prefix, 1 frame sealed under a non-canonical KID, and
    // CRYPTO-2's 14 H.264 prefix refusals) and its 7 `sender_rejects`. web-2b task 1 adds
    // envelope.json's four new rejects and attachment.json's six (92 + 4 + 6). Part C wave 4
    // adds envelope.json's history envelope with a `reply_to` and its opt-in that is neither on
    // nor off (102 + 2). Task 12 adds its message body one byte over 16000 (104 + 1). Wire 9
    // adds three avatar records: a `reply_to`, a padded body, 1025 bytes (105 + 3). Wire 10 adds
    // four reaction bodies: 69 bytes, upper-case hex, a one-byte name, empty (108 + 4).
    // A `>=` here would let a vector-file reject case silently stop being run.
    let rejects = run_rejects();
    assert_eq!(rejects.cases.len(), 112);
    // Wire 8's assets.json (soundboard Task 2): the kind-4 binding (cbor, decode), 3 signed
    // records x 6 fields (record_cbor, asset_id, signing_bytes, dsk_pub, sig, verify), 4 envelopes
    // x 2 (cbor, length), 2 plays x 2 (cbor, class), the sound blob x 4 (stored, blob_id, open,
    // aad), the 2 MLS authenticated_data strings and its 25 rejects, one of them the receiver's
    // asset_id check (2 + 18 + 8 + 4 + 4 + 2 + 25 = 63). Wire 9 adds 2 records (a kind-1 icon and
    // a kind-2 profile picture) x 6, 3 envelopes (a kind-2 remove, op 4, op 5) x 2, 2 picture
    // blobs x 4 (stored, blob_id, open, open under the other aad) and 9 rejects (63 + 12 + 6 + 8
    // + 9 = 98). Wire 10 adds 2 kind-3 records (a still and an animated custom emoji) x 6, the
    // emoji picture blob x 4 and 3 rejects (an emoji named "a", 129 x 128, a JPEG), its kind-4
    // record taking the place of the kind-3 one (98 + 12 + 4 + 3 = 117). Its call state (share
    // quality badge Task 1b fix round 1) adds one call state x 2 (cbor, class), the third MLS
    // authenticated_data string and 6 call-state rejects (117 + 2 + 1 + 6 = 126). Its watched set
    // (Task 3, kind 2) adds one call state x 2 and 6 rejects: 17 streams, a repeat, out of order,
    // a 15-byte stream, five elements and kind 3 (126 + 2 + 6 = 134). The final fix wave adds a
    // share quality of seven elements (S6): 135. The asset edits (voice room Task 2.2) add two
    // edits x 4 (signing_bytes, sig, open, sealed) and 4 edit rejects (135 + 8 + 4 = 147).
    // A line of a call's chat (Task 3.1, call-state kind 3) adds two call states x 2 and 6 rejects
    // (147 + 4 + 6 = 157); a line of invisible characters only is one more (158).
    assert_eq!(run_assets().cases.len(), 158);
    for (name, code) in [
        (
            "sframe sender reject: h264 sps a libwebrtc receiver would rewrite",
            "E_SFRAME_NON_CANONICAL_SPS",
        ),
        (
            "sframe sender reject: sequence number 2^52",
            "E_SFRAME_COUNTER_EXHAUSTED",
        ),
        (
            "sframe reject: h264 pic_parameter_set_id 256",
            "E_SFRAME_MALFORMED_PREFIX",
        ),
    ] {
        assert!(
            rejects
                .cases
                .iter()
                .any(|c| c.case == name && c.actual == code),
            "{name} must be refused with {code}"
        );
    }
    for (name, code) in [
        (
            "envelope reject: an edit with no reply_to",
            "E_ENVELOPE_SHAPE",
        ),
        (
            "envelope reject: a reaction carrying an attachment",
            "E_ENVELOPE_SHAPE",
        ),
        (
            "envelope reject: an attachment of eight elements",
            "E_ENVELOPE_SHAPE",
        ),
        (
            "envelope reject: an attachment name one byte over 255",
            "E_ENVELOPE_LIMIT",
        ),
        (
            "envelope reject: a history envelope with a reply_to",
            "E_ENVELOPE_SHAPE",
        ),
        (
            "envelope reject: a history opt-in that is neither on nor off",
            "E_ENVELOPE_SHAPE",
        ),
        (
            "envelope reject: a message body one byte over 16000",
            "E_ENVELOPE_LIMIT",
        ),
        (
            "envelope reject: an avatar record with a reply_to",
            "E_ENVELOPE_SHAPE",
        ),
        (
            "envelope reject: an avatar record whose body is padded",
            "E_ENVELOPE_SHAPE",
        ),
        (
            "envelope reject: an avatar record body one byte over 1024",
            "E_ENVELOPE_LIMIT",
        ),
        (
            "envelope reject: a reaction body of 69 bytes",
            "E_ENVELOPE_LIMIT",
        ),
        (
            "envelope reject: a reaction token with upper-case hex",
            "E_ENVELOPE_SHAPE",
        ),
        (
            "envelope reject: a reaction token with a one-byte name",
            "E_ENVELOPE_SHAPE",
        ),
        (
            "envelope reject: a reaction with an empty body",
            "E_ENVELOPE_SHAPE",
        ),
        ("attachment reject: blob_id does not match", "E_BLOB_HASH"),
        ("attachment reject: tag bit flipped", "E_BLOB_OPEN"),
        (
            "attachment reject: sealed under the thumbnail AAD",
            "E_BLOB_OPEN",
        ),
        ("attachment reject: size disagrees", "E_BLOB_OPEN"),
        (
            "attachment reject: thumbnail sealed under the file's own nonce",
            "E_BLOB_OPEN",
        ),
        ("attachment reject: truncated below the tag", "E_BLOB_OPEN"),
    ] {
        assert!(
            rejects
                .cases
                .iter()
                .any(|c| c.case == name && c.actual == code && c.ok),
            "{name} must be refused with {code}"
        );
    }
    let attachment = run_attachment();
    let fields = |case: &str| -> Vec<&'static str> {
        attachment
            .cases
            .iter()
            .filter(|c| c.case == case)
            .map(|c| c.field)
            .collect()
    };
    assert_eq!(fields("empty file"), ["stored", "blob_id", "open"]);
    assert_eq!(
        fields("a 1000-byte file with a thumbnail"),
        ["stored", "blob_id", "open", "thumb", "thumb_open"]
    );
    assert_eq!(fields("a 300-byte file"), ["stored", "blob_id", "open"]);
    let sframe = run_sframe();
    assert!(
        sframe.cases.iter().any(
            |c| c.case == "receiver a member the newest epoch removed step 2"
                && c.actual == "E_SFRAME_SENDER_MISMATCH"
        ),
        "sframe.json's receiver scripts must be driven by the runner"
    );
    for name in [
        "sframe reject: non-canonical kid 2^24",
        "sframe reject: non-canonical kid: leaf 1 epoch 41 with bit 24 set",
        "sframe reject: non-canonical kid 2^64 - 1",
        "sframe reject: opus frame sealed under a non-canonical kid",
    ] {
        assert!(
            rejects
                .cases
                .iter()
                .any(|c| c.case == name && c.actual == "E_SFRAME_NON_CANONICAL_KID"),
            "{name} must be refused as non-canonical"
        );
    }
    assert!(
        rejects
            .cases
            .iter()
            .any(|c| c.case == "envelope reject: delete tombstone with a non-empty body"),
        "envelope.json's reject vectors must be driven by the runner"
    );
    assert!(
        rejects
            .cases
            .iter()
            .any(|c| c.case == "sframe reject: prefix byte changed" && c.actual == "E_SFRAME_AUTH"),
        "sframe.json's reject vectors must be driven by the runner"
    );
    for suite in [
        run_envelope(),
        run_franking(),
        run_sframe(),
        run_identity(),
        run_frames(),
        run_attachment(),
        run_rejects(),
        run_assets(),
    ] {
        for case in &suite.cases {
            assert!(
                case.ok,
                "{}: {} expected {} got {}",
                suite.name, case.case, case.expected, case.actual
            );
        }
    }
}

#[test]
fn the_report_encodes_as_deterministic_cbor_and_decodes_back() {
    let report = run_all();
    let bytes = report.encode();
    let decoded = decode_strict(&bytes, |d| {
        d.array(3)?;
        let passed = d.uint()?;
        let failed = d.uint()?;
        let suites = d.array_len()?;
        let mut names = Vec::with_capacity(suites);
        for _ in 0..suites {
            d.array(2)?;
            names.push(d.text()?.to_owned());
            let cases = d.array_len()?;
            for _ in 0..cases {
                d.array(5)?;
                let _case = d.text()?;
                let _field = d.text()?;
                let ok = d.uint()?;
                assert!(ok <= 1, "ok is encoded as 0 or 1");
                let _expected = d.text()?;
                let _actual = d.text()?;
            }
        }
        Ok((passed, failed, names))
    })
    .expect("the report must be strict deterministic CBOR");

    assert_eq!(decoded.0, u64::from(report.passed));
    assert_eq!(decoded.1, u64::from(report.failed));
    assert_eq!(
        decoded.2,
        vec![
            "envelope",
            "franking",
            "sframe",
            "identity",
            "frames",
            "attachment",
            "rejects",
            "assets"
        ]
    );
}

#[test]
fn a_corrupted_case_makes_the_report_fail() {
    let mut report = run_all();
    assert!(report.is_ok());
    report.suites[0].cases[0].ok = false;
    report.failed += 1;
    report.passed -= 1;
    assert!(!report.is_ok());
    assert!(report.to_text().contains("FAIL"));
}

#[test]
fn to_text_names_every_suite() {
    let text = run_all().to_text();
    for name in [
        "envelope",
        "franking",
        "sframe",
        "identity",
        "frames",
        "attachment",
        "rejects",
        "assets",
    ] {
        assert!(text.contains(name), "{text}");
    }
}
