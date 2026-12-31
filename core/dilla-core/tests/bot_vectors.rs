use dilla_core::bot::device_list_push::DeviceListPush;
use dilla_core::bot::group_registration::{
    Receipt as GroupRegistrationReceipt, Request as GroupRegistrationRequest,
};
use dilla_core::bot::keypackage::{
    Intent, IntentResult, Publication, PublicationReceipt, Resolution,
};
use dilla_core::bot::{
    Event, FILE_REMOVAL_MAX_FILES, FILE_REMOVAL_PROOF_MAX, FileRemovalProof, HelperRequest,
    HelperResponse, OriginalSendResponse, Receipt, RemovalProof, Response, SendOutcome,
};
use dilla_core::bot::{Request, RequestArgs};
use dilla_core::cbor::Encoder;
use dilla_core::ids::{ChannelId, CommunityId, DeviceId, MsgId, UserId};
use serde_json::Value;
use std::collections::BTreeSet;

#[test]
fn overview_request_body_round_trips_canonically() {
    let request = Request {
        request_id: MsgId::from_bytes([1; 16]),
        community_id: CommunityId::from_bytes([2; 16]),
        channel_id: None,
        operation: 0,
        revision: None,
        expires: None,
        args: RequestArgs::None,
    };
    let body = request.encode_body().expect("valid overview request");
    assert!(body.starts_with("dilla.bot/1:"));
    assert!(Request::decode_body(body.as_bytes()).unwrap() == request);
}

#[test]
fn application_context_is_checked_explicitly() {
    let request = Request {
        request_id: MsgId::from_bytes([1; 16]),
        community_id: CommunityId::from_bytes([2; 16]),
        channel_id: None,
        operation: 0,
        revision: None,
        expires: None,
        args: RequestArgs::None,
    };
    assert!(
        request
            .validate_context(CommunityId::from_bytes([2; 16]), 100)
            .is_ok()
    );
    assert!(
        request
            .validate_context(CommunityId::from_bytes([3; 16]), 100)
            .is_err()
    );
}

#[test]
fn role_panel_publish_request_round_trips_and_requires_a_bounded_mapping_array() {
    let mut mappings = Encoder::new();
    mappings
        .array(1)
        .array(3)
        .text("📚")
        .bytes(&[5; 16])
        .text("Readers");
    let request = Request {
        request_id: MsgId::from_bytes([1; 16]),
        community_id: CommunityId::from_bytes([2; 16]),
        channel_id: None,
        operation: 31,
        revision: Some(0),
        expires: Some(120),
        args: RequestArgs::RolePanel {
            channel: ChannelId::from_bytes([4; 16]),
            mappings: mappings.into_vec(),
        },
    };
    let encoded = request
        .encode_cbor()
        .expect("role-panel publish is a valid mutation");
    assert!(Request::decode_cbor(&encoded).unwrap() == request);
    assert!(
        request
            .validate_context(CommunityId::from_bytes([2; 16]), 100)
            .is_ok()
    );

    let mut nonzero_revision = request.clone();
    nonzero_revision.revision = Some(1);
    assert!(nonzero_revision.encode_cbor().is_err());

    let mut missing_expiry = request.clone();
    missing_expiry.expires = None;
    assert!(missing_expiry.encode_cbor().is_err());
    let mut empty_mappings = request;
    if let RequestArgs::RolePanel { mappings, .. } = &mut empty_mappings.args {
        *mappings = vec![0x80];
    }
    assert!(empty_mappings.encode_cbor().is_err());
}

#[test]
fn send_receipt_encoder_rejects_invalid_typed_values() {
    let base = Receipt {
        operation_id: MsgId::from_bytes([1; 16]),
        attempt_id: MsgId::from_bytes([2; 16]),
        predecessor_attempt_id: None,
        community_id: CommunityId::from_bytes([3; 16]),
        group_id: MsgId::from_bytes([4; 16]),
        expected_generation: 0,
        ciphertext_sha256: [0; 32],
        class: 0,
        outcome: SendOutcome::ClosedNotAccepted,
        epoch: 0,
        send_response: None,
    };
    assert!(base.encode().is_ok());

    let mut response = Encoder::new();
    response.array(3).uint(1).bytes(&[0; 32]).uint(0);
    let response = OriginalSendResponse {
        sequence: 1,
        franking_tag: [0; 32],
        receive_timestamp: 0,
        body: response.into_vec(),
    };
    let mut accepted = base.clone();
    accepted.outcome = SendOutcome::Accepted;
    accepted.send_response = Some(response.clone());
    assert!(accepted.encode().is_ok());

    let mut invalid = base.clone();
    invalid.class = 2;
    assert!(invalid.encode().is_err());
    invalid = base.clone();
    invalid.expected_generation = i64::MAX as u64 + 1;
    assert!(invalid.encode().is_err());
    invalid = base.clone();
    invalid.outcome = SendOutcome::Accepted;
    assert!(invalid.encode().is_err());
    invalid = base.clone();
    invalid.send_response = Some(response.clone());
    assert!(invalid.encode().is_err());
    invalid = accepted;
    invalid.send_response.as_mut().unwrap().sequence = 2;
    assert!(invalid.encode().is_err());
}

#[test]
fn keypackage_result_worst_case_fits_helper_payload_by_45_bytes() {
    use dilla_core::bot::keypackage::{
        HELPER_PAYLOAD_MAX, Intent, IntentResult, MAX_UPLOAD_BODY, Publication, Resolution,
    };
    use dilla_core::bot::{HELPER_MAX, HelperResponse};
    // [upload_bstr, refs_array, greatest_expiry]: a 5-byte bstr head, a
    // 2-byte array head plus 33*(2-byte bstr head + 32 bytes), and a 9-byte uint.
    let encoded = 1 + 5 + MAX_UPLOAD_BODY + 2 + 33 * 34 + 9;
    assert_eq!(encoded, 1_048_435);
    assert_eq!(HELPER_PAYLOAD_MAX - encoded, 45);
    assert!(
        Intent {
            operation_id: MsgId::from_bytes([1; 16]),
            count: 33,
            last_resort: 0,
            expected_generation: 0,
        }
        .encode()
        .is_err()
    );
    assert!(
        Resolution {
            operation_id: MsgId::from_bytes([1; 16]),
            package_refs: vec![[7; 32], [7; 32]],
            outcome: 0,
            now: 0,
            current_generation: 0,
        }
        .encode()
        .is_err()
    );

    let upload = canonical_keypackage_upload(MAX_UPLOAD_BODY);
    assert_eq!(upload.len(), MAX_UPLOAD_BODY);
    let package_refs: Vec<[u8; 32]> = (1..=33).map(|value| [value; 32]).collect();
    let result = IntentResult {
        upload_body: upload.clone(),
        package_refs,
        greatest_expiry: i64::MAX as u64,
    };
    let encoded_result = result.encode().expect("maximum op5 result encodes");
    assert_eq!(encoded_result.len(), encoded);
    assert!(encoded_result.len() <= HELPER_PAYLOAD_MAX);
    let decoded_result = IntentResult::decode(&encoded_result).unwrap();
    assert_eq!(decoded_result, result);
    assert_eq!(decoded_result.encode().unwrap(), encoded_result);

    let publication = Publication {
        operation_id: MsgId::from_bytes([0x96; 16]),
        expected_generation: i64::MAX as u64,
        upload_body: upload.clone(),
    };
    let encoded_publication = publication.encode().expect("maximum publication encodes");
    let decoded_publication = Publication::decode(&encoded_publication).unwrap();
    assert_eq!(decoded_publication, publication);
    assert_eq!(decoded_publication.encode().unwrap(), encoded_publication);

    let helper = HelperResponse {
        request_id: MsgId::from_bytes([0x97; 16]),
        status: 0,
        payload: encoded_result.clone(),
    };
    let helper_bytes = helper.encode().expect("maximum helper response encodes");
    assert_eq!(helper_bytes.len(), 1_048_460);
    assert!(helper_bytes.len() <= HELPER_MAX);
    let decoded_helper = HelperResponse::decode(&helper_bytes).unwrap();
    assert_eq!(decoded_helper.request_id, helper.request_id);
    assert_eq!(decoded_helper.status, helper.status);
    assert_eq!(decoded_helper.payload, helper.payload);

    let oversized_upload = canonical_keypackage_upload(MAX_UPLOAD_BODY + 1);
    assert_eq!(oversized_upload.len(), MAX_UPLOAD_BODY + 1);
    let oversized_publication = Publication {
        upload_body: oversized_upload.clone(),
        ..publication
    };
    assert!(oversized_publication.encode().is_err());
    let mut publication_cbor = Encoder::new();
    publication_cbor
        .array(3)
        .bytes(oversized_publication.operation_id.as_bytes())
        .uint(oversized_publication.expected_generation)
        .bytes(&oversized_upload);
    assert!(Publication::decode(&publication_cbor.into_vec()).is_err());

    let oversized_result = IntentResult {
        upload_body: oversized_upload.clone(),
        package_refs: (1..=33).map(|value| [value; 32]).collect(),
        greatest_expiry: i64::MAX as u64,
    };
    assert!(oversized_result.encode().is_err());
    let mut result_cbor = Encoder::new();
    result_cbor.array(3).bytes(&oversized_upload).array(33);
    for value in 1..=33 {
        result_cbor.bytes(&[value; 32]);
    }
    result_cbor.uint(i64::MAX as u64);
    assert!(IntentResult::decode(&result_cbor.into_vec()).is_err());
}

fn canonical_keypackage_upload(target_len: usize) -> Vec<u8> {
    use dilla_core::cbor::Encoder;
    let mut encoder = Encoder::new();
    encoder
        .array(2)
        .array(32)
        .bytes(&vec![0x11; target_len - 72]);
    for _ in 0..31 {
        encoder.bytes(&[0x22]);
    }
    encoder.bytes(&[0x33]);
    encoder.into_vec()
}

#[test]
fn request_encoders_enforce_document_byte_limits() {
    for (limit, operation) in [(2400, 2), (2200, 51)] {
        let exact = document_of_encoded_len(limit);
        let over = document_of_encoded_len(limit + 1);
        let exact_request = document_request(operation, exact);
        let over_request = document_request(operation, over);
        assert!(
            exact_request.encode_cbor().is_ok(),
            "operation {operation} at limit"
        );
        assert!(
            over_request.encode_cbor().is_err(),
            "operation {operation} over limit"
        );
    }
}

fn document_of_encoded_len(size: usize) -> Vec<u8> {
    // One definite array containing a bstr; the bstr head is 3 bytes at these lengths.
    let mut e = Encoder::new();
    e.array(1).bytes(&vec![0; size - 4]);
    e.into_vec()
}

fn document_request(operation: u64, document: Vec<u8>) -> Request {
    Request {
        request_id: MsgId::from_bytes([1; 16]),
        community_id: CommunityId::from_bytes([2; 16]),
        channel_id: None,
        operation,
        revision: Some(1),
        expires: Some(120),
        args: if operation == 2 {
            RequestArgs::SettingsPut {
                section: 0,
                document,
            }
        } else {
            RequestArgs::AnnouncementPut {
                schedule: None,
                document,
            }
        },
    }
}

#[test]
fn shared_bot_corpus_round_trips_and_rejects() {
    let corpus: Value = serde_json::from_str(include_str!("../../../protocol/vectors/bot.json"))
        .expect("shared bot corpus parses");
    let cases = corpus["cases"].as_array().unwrap();
    let rejects = corpus["rejects"].as_array().unwrap();
    assert!(!cases.is_empty());
    assert!(!rejects.is_empty());
    let mut operations = BTreeSet::new();
    let mut event_kinds = BTreeSet::new();
    let format_kinds: BTreeSet<&str> = cases
        .iter()
        .map(|case| case["kind"].as_str().unwrap())
        .collect();
    assert_eq!(
        format_kinds,
        [
            "request",
            "response",
            "removal",
            "event",
            "receipt",
            "helper_request",
            "helper_response",
            "keypackage_publication",
            "keypackage_publication_receipt",
            "keypackage_intent",
            "keypackage_intent_result",
            "keypackage_resolution",
            "group_registration_request",
            "group_registration_receipt",
            "device_list_push"
        ]
        .into_iter()
        .collect()
    );
    let reject_names: BTreeSet<&str> = rejects
        .iter()
        .filter_map(|case| case["name"].as_str())
        .collect();
    assert!(reject_names.contains("removal actor user mismatch"));
    assert!(reject_names.contains("removal actor device mismatch"));

    for case in cases {
        let kind = case["kind"].as_str().unwrap();
        let raw = hex::decode(case["hex"].as_str().unwrap()).unwrap();
        match kind {
            "request" => {
                let value = Request::decode_cbor(&raw).unwrap();
                operations.insert(value.operation);
                assert_eq!(value.encode_cbor().unwrap(), raw, "{}", case["name"]);
                if let Some(body) = case["body"].as_str() {
                    assert!(Request::decode_body(body.as_bytes()).unwrap() == value);
                    assert_eq!(value.encode_body().unwrap(), body);
                }
                context(case, |c, now, _g, _u, _d| {
                    value.validate_context(c, now).is_ok()
                });
            }
            "response" => {
                let value = Response::decode_cbor(&raw).unwrap();
                assert_eq!(value.encode_cbor().unwrap(), raw, "{}", case["name"]);
                if let Some(body) = case["body"].as_str() {
                    assert_eq!(
                        Response::decode_body(body.as_bytes())
                            .unwrap()
                            .encode_body()
                            .unwrap(),
                        body
                    );
                }
                context(case, |c, _now, _g, _u, _d| {
                    value.validate_context(c).is_ok()
                });
            }
            "removal" => {
                let value = RemovalProof::decode(&raw).unwrap();
                assert_eq!(value.encode().unwrap(), raw, "{}", case["name"]);
                assert_eq!(
                    hex::encode(value.signature_preimage().unwrap()),
                    case["preimage_hex"].as_str().unwrap()
                );
                context(case, |c, now, g, u, d| {
                    value.validate_context(c, g, u, d, now).is_ok()
                });
            }
            "event" => {
                let value = Event::decode(&raw).unwrap();
                event_kinds.insert(value.kind);
                assert_eq!(value.encode().unwrap(), raw, "{}", case["name"]);
                context(case, |c, _now, _g, _u, _d| {
                    value.validate_context(c).is_ok()
                });
            }
            "receipt" => {
                let value = Receipt::decode(&raw).unwrap();
                assert_eq!(value.encode().unwrap(), raw, "{}", case["name"]);
                context(case, |c, _now, g, _u, _d| {
                    value.validate_context(c, g).is_ok()
                });
            }
            "helper_request" => {
                let value = HelperRequest::decode(&raw).unwrap();
                assert_eq!(value.encode().unwrap(), raw, "{}", case["name"]);
                let frame = value.encode_frame().unwrap();
                assert_eq!(
                    HelperRequest::decode_frame(&frame)
                        .unwrap()
                        .encode()
                        .unwrap(),
                    raw
                );
            }
            "helper_response" => {
                let value = HelperResponse::decode(&raw).unwrap();
                assert_eq!(value.encode().unwrap(), raw, "{}", case["name"]);
                let frame = value.encode_frame().unwrap();
                assert_eq!(
                    HelperResponse::decode_frame(&frame)
                        .unwrap()
                        .encode()
                        .unwrap(),
                    raw
                );
            }
            "keypackage_publication" => {
                let value = Publication::decode(&raw).unwrap();
                assert_eq!(value.encode().unwrap(), raw, "{}", case["name"]);
            }
            "keypackage_publication_receipt" => {
                let value = PublicationReceipt::decode(&raw).unwrap();
                assert_eq!(value.encode().unwrap(), raw, "{}", case["name"]);
            }
            "keypackage_intent" => {
                let value = Intent::decode(&raw).unwrap();
                assert_eq!(value.encode().unwrap(), raw, "{}", case["name"]);
            }
            "keypackage_intent_result" => {
                let value = IntentResult::decode(&raw).unwrap();
                assert_eq!(value.encode().unwrap(), raw, "{}", case["name"]);
            }
            "keypackage_resolution" => {
                let value = Resolution::decode(&raw).unwrap();
                assert_eq!(value.encode().unwrap(), raw, "{}", case["name"]);
            }
            "group_registration_request" => {
                let value = GroupRegistrationRequest::decode(&raw).unwrap();
                assert_eq!(value.encode().unwrap(), raw, "{}", case["name"]);
                assert_eq!(
                    hex::encode(&value.registration_body),
                    case["registration_body_hex"].as_str().unwrap()
                );
            }
            "group_registration_receipt" => {
                let value = GroupRegistrationReceipt::decode(&raw).unwrap();
                assert_eq!(value.encode().unwrap(), raw, "{}", case["name"]);
            }
            "device_list_push" => {
                let value = DeviceListPush::decode(&raw).unwrap();
                assert_eq!(value.encode(), raw, "{}", case["name"]);
            }
            other => panic!("unknown bot vector kind: {other}"),
        }
    }

    assert_eq!(
        operations,
        [
            0, 1, 2, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 30, 31, 40, 50,
            51, 52, 60, 61, 64, 70, 71, 72, 73, 74, 75, 80, 81, 82, 83
        ]
        .into_iter()
        .collect()
    );
    assert_eq!(event_kinds, [1, 2, 3, 4, 5, 6, 7, 8].into_iter().collect());

    for case in rejects {
        let kind = case["kind"].as_str().unwrap();
        let raw = case["hex"].as_str().map(hex::decode).transpose().unwrap();
        let body = case["body"].as_str();
        let accepted = match kind {
            "request" => {
                let parsed = body
                    .map(|s| Request::decode_body(s.as_bytes()))
                    .unwrap_or_else(|| Request::decode_cbor(raw.as_ref().unwrap()));
                match parsed {
                    Err(_) => false,
                    Ok(value) => context_result(case, |c, now, _g, _u, _d| {
                        value.validate_context(c, now).is_ok()
                    }),
                }
            }
            "response" => raw.as_ref().is_some_and(|r| {
                Response::decode_cbor(r).is_ok_and(|value| {
                    context_result(case, |c, _now, _g, _u, _d| {
                        value.validate_context(c).is_ok()
                    })
                })
            }),
            "removal" => raw.as_ref().is_some_and(|r| {
                RemovalProof::decode(r).is_ok_and(|value| {
                    context_result(case, |c, now, g, u, d| {
                        value.validate_context(c, g, u, d, now).is_ok()
                    })
                })
            }),
            "event" => raw.as_ref().is_some_and(|r| {
                Event::decode(r).is_ok_and(|value| {
                    context_result(case, |c, _now, _g, _u, _d| {
                        value.validate_context(c).is_ok()
                    })
                })
            }),
            "receipt" => raw.as_ref().is_some_and(|r| {
                Receipt::decode(r).is_ok_and(|value| {
                    context_result(case, |c, _now, g, _u, _d| {
                        value.validate_context(c, g).is_ok()
                    })
                })
            }),
            "helper_request" if case["name"].as_str() == Some("helper malformed length prefix") => {
                raw.as_ref()
                    .is_some_and(|r| dilla_core::bot::parse_frame(r).is_ok())
            }
            "helper_request" => raw
                .as_ref()
                .is_some_and(|r| HelperRequest::decode(r).is_ok()),
            "helper_response" => raw
                .as_ref()
                .is_some_and(|r| HelperResponse::decode(r).is_ok()),
            "keypackage_publication" => {
                raw.as_ref().is_some_and(|r| Publication::decode(r).is_ok())
            }
            "keypackage_publication_receipt" => raw
                .as_ref()
                .is_some_and(|r| PublicationReceipt::decode(r).is_ok()),
            "keypackage_intent" => raw.as_ref().is_some_and(|r| Intent::decode(r).is_ok()),
            "keypackage_intent_result" => raw
                .as_ref()
                .is_some_and(|r| IntentResult::decode(r).is_ok()),
            "keypackage_resolution" => raw.as_ref().is_some_and(|r| Resolution::decode(r).is_ok()),
            "group_registration_request" => raw
                .as_ref()
                .is_some_and(|r| GroupRegistrationRequest::decode(r).is_ok()),
            "group_registration_receipt" => raw
                .as_ref()
                .is_some_and(|r| GroupRegistrationReceipt::decode(r).is_ok()),
            "device_list_push" => raw
                .as_ref()
                .is_some_and(|r| DeviceListPush::decode(r).is_ok()),
            other => panic!("unknown bot reject kind: {other}"),
        };
        assert!(!accepted, "reject vector accepted: {}", case["name"]);
    }
}

fn context(case: &Value, check: impl FnOnce(CommunityId, u64, MsgId, UserId, DeviceId) -> bool) {
    if case.get("context").is_some() {
        assert!(
            context_result(case, check),
            "context validation failed: {}",
            case["name"]
        );
    }
}

fn context_result(
    case: &Value,
    check: impl FnOnce(CommunityId, u64, MsgId, UserId, DeviceId) -> bool,
) -> bool {
    let Some(ctx) = case.get("context") else {
        return true;
    };
    let community = CommunityId::from_hex(ctx["community"].as_str().unwrap()).unwrap();
    let now = ctx["now"]
        .as_str()
        .map(str::parse)
        .transpose()
        .unwrap()
        .unwrap_or(0);
    let group = ctx["group"]
        .as_str()
        .map(MsgId::from_hex)
        .transpose()
        .unwrap()
        .unwrap_or(MsgId::from_bytes([1; 16]));
    let user = ctx["actor_user"]
        .as_str()
        .map(UserId::from_hex)
        .transpose()
        .unwrap()
        .unwrap_or(UserId::from_bytes([1; 16]));
    let device = ctx["actor_device"]
        .as_str()
        .map(DeviceId::from_hex)
        .transpose()
        .unwrap()
        .unwrap_or(DeviceId::from_bytes([1; 16]));
    check(community, now, group, user, device)
}

/// The proofs of removed files: each accepted one is read, written again and signed over as it stands there; the decoder
/// refuses those that it is to refuse, and no other. The feed's own checks are in `src/client/file_removals.rs`.
#[test]
fn the_proof_matches_the_vectors() {
    let corpus: Value = serde_json::from_str(include_str!("../../../protocol/vectors/bot.json"))
        .expect("shared bot corpus parses");
    let v = &corpus["file_removal"];
    let b = |x: &Value| hex::decode(x.as_str().unwrap()).unwrap();
    let number = |x: &Value| -> u64 { x.as_str().unwrap().parse().unwrap() };
    assert_eq!(v["max_files"], FILE_REMOVAL_MAX_FILES);
    assert_eq!(v["max_proof_bytes"], FILE_REMOVAL_PROOF_MAX);
    let mut longest = 0;
    for case in v["accepts"].as_array().unwrap() {
        let name = &case["name"];
        let bytes = b(&case["proof_hex"]);
        let proof = FileRemovalProof::decode(&bytes).unwrap_or_else(|_| panic!("{name}"));
        assert_eq!(
            proof.request_id.as_bytes(),
            &b(&v["request_id"])[..],
            "{name}"
        );
        assert_eq!(
            proof.actor_user.as_bytes(),
            &b(&v["actor_user"])[..],
            "{name}"
        );
        assert_eq!(
            proof.actor_device.as_bytes(),
            &b(&v["actor_device"])[..],
            "{name}"
        );
        assert_eq!(
            proof.community_id.as_bytes(),
            &b(&v["community_id"])[..],
            "{name}"
        );
        assert_eq!(proof.group_id.as_bytes(), &b(&v["group_id"])[..], "{name}");
        assert_eq!(proof.target_seq, number(&case["target_seq"]), "{name}");
        assert_eq!(proof.expires, number(&case["expires"]), "{name}");
        let files: Vec<[u8; 32]> = case["blob_ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|id| b(id).try_into().unwrap())
            .collect();
        assert_eq!(proof.blob_ids, files, "{name}");
        assert_eq!(proof.encode().unwrap(), bytes, "{name}");
        assert_eq!(
            proof.signature_preimage().unwrap(),
            b(&case["preimage_hex"]),
            "{name}"
        );
        longest = longest.max(bytes.len());
    }
    assert_eq!(longest, FILE_REMOVAL_PROOF_MAX);
    for case in v["rejects"].as_array().unwrap() {
        let refused = FileRemovalProof::decode(&b(&case["proof_hex"])).is_err();
        assert_eq!(refused, case["refused_by"] == "proof", "{}", case["name"]);
    }
}

/// Bot v2 task 7: the TypeScript generator's independent RFC 9180 implementation sealed these;
/// the core must open, verify and reproduce every byte.
#[test]
fn sealed_command_vectors_open_and_verify() {
    use dilla_core::bot::command::{
        CommandArg, CommandKeyPublication, CommandRefusal, ReplySecret, derive_key_pair,
        open_command, open_reply, seal_command_derand, seal_reply_derand, verify_command,
    };
    use dilla_core::identity::{DeviceList, SskSigner};
    use openmls::prelude::SignatureScheme;
    use openmls_basic_credential::SignatureKeyPair;

    let corpus: Value = serde_json::from_str(include_str!("../../../protocol/vectors/bot.json"))
        .expect("shared bot corpus parses");
    let v = &corpus["sealed_command"];
    let b = |x: &Value| hex::decode(x.as_str().unwrap()).unwrap();
    let a32 = |x: &Value| -> [u8; 32] { b(x).try_into().unwrap() };
    let a16 = |x: &Value| -> [u8; 16] { b(x).try_into().unwrap() };
    let now = v["now"].as_u64().unwrap();

    let list = |side: &Value| {
        let l = DeviceList::decode(&b(&side["list_hex"])).unwrap();
        l.verify(&a32(&side["ssk_pub"])).unwrap();
        assert_eq!(l.unsigned.user_id.as_bytes(), &a16(&side["user"]));
        l
    };
    let bot_list = list(&v["bot"]);
    let user_list = list(&v["user"]);

    let (sk, pk) = derive_key_pair(&a32(&v["command_key"]["ikm"])).unwrap();
    assert_eq!(*sk, a32(&v["command_key"]["sk"]));
    assert_eq!(pk, a32(&v["command_key"]["pk"]));

    let publication_bytes = b(&v["publication_hex"]);
    let publication = CommandKeyPublication::decode(&publication_bytes).unwrap();
    assert_eq!(publication.encode(), publication_bytes);
    assert_eq!(publication.public_key, pk);
    assert_eq!(publication.verify(&bot_list, now), Ok(()));
    assert!(publication.verify(&user_list, now).is_err());

    let user = UserId::from_bytes(a16(&v["user"]["user"]));
    let device = DeviceId::from_bytes(a16(&v["user"]["device"]));
    let sealed = b(&v["sealed_hex"]);
    let cmd = open_command(&sk, publication.community_id, &sealed).unwrap();
    assert_eq!(cmd.key_id, publication.key_id);
    assert_eq!(hex::encode(cmd.encode()), v["signed_hex"].as_str().unwrap());
    let req = verify_command(&cmd, &user_list, user, device, now).unwrap();
    let r = &v["request"];
    assert_eq!(req.request_id, a16(&r["request_id"]));
    assert_eq!(req.community_id.as_bytes(), &a16(&r["community_id"]));
    assert_eq!(
        req.channel_id.map(|c| *c.as_bytes()),
        Some(a16(&r["channel_id"]))
    );
    assert_eq!(req.operation, r["operation"].as_u64().unwrap());
    assert_eq!(req.sent_at, r["sent_at"].as_u64().unwrap());
    assert_eq!(req.reply_key, a32(&v["reply_key"]));
    let args: Vec<CommandArg> = r["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| {
            if let Some(t) = a.get("text") {
                CommandArg::Text(t.as_str().unwrap().into())
            } else if let Some(n) = a.get("uint") {
                CommandArg::Uint(n.as_u64().unwrap())
            } else if let Some(x) = a.get("bytes") {
                CommandArg::Bytes(b(x))
            } else {
                CommandArg::Null
            }
        })
        .collect();
    assert_eq!(req.args, args);

    // The core's own sealing reproduces the generator's bytes.
    let dsk_seed = a32(&v["user"]["dsk_seed"]);
    let dsk = SignatureKeyPair::from_raw(
        SignatureScheme::ED25519,
        dsk_seed.to_vec(),
        SskSigner::from_bytes(&dsk_seed).public().to_vec(),
    );
    let (resealed, secret) = seal_command_derand(
        &publication,
        &req,
        user,
        device,
        &dsk,
        &a32(&v["ephemeral_ikm"]),
        &a32(&v["reply_ikm"]),
    )
    .unwrap();
    assert_eq!(resealed, sealed);
    assert_eq!(secret.public_key(), req.reply_key);

    let reply_secret = ReplySecret::derive(&a32(&v["reply_ikm"])).unwrap();
    for reply in v["replies"].as_array().unwrap() {
        let seq = u32::try_from(reply["seq"].as_u64().unwrap()).unwrap();
        let body = b(&reply["body_hex"]);
        let sealed_reply = b(&reply["sealed_hex"]);
        assert_eq!(
            open_reply(&reply_secret, req.request_id, seq, &sealed_reply).unwrap(),
            body
        );
        assert_eq!(
            seal_reply_derand(
                &req.reply_key,
                req.request_id,
                seq,
                &body,
                &a32(&reply["ephemeral_ikm"])
            )
            .unwrap(),
            sealed_reply
        );
        assert!(open_reply(&reply_secret, req.request_id, seq + 1, &sealed_reply).is_err());
    }

    let rejects = v["rejects"].as_array().unwrap();
    assert!(!rejects.is_empty());
    for case in rejects {
        let name = case["name"].as_str().unwrap();
        let want = match case["refusal"].as_str().unwrap() {
            "WrongDevice" => CommandRefusal::WrongDevice,
            "Stale" => CommandRefusal::Stale,
            "Malformed" => CommandRefusal::Malformed,
            other => panic!("{name}: unknown refusal {other}"),
        };
        let got =
            open_command(&sk, publication.community_id, &b(&case["sealed_hex"])).and_then(|cmd| {
                verify_command(
                    &cmd,
                    &user_list,
                    user,
                    DeviceId::from_bytes(a16(&case["attached_device"])),
                    case["now"].as_u64().unwrap(),
                )
            });
        assert_eq!(got, Err(want), "{name}");
    }
}
