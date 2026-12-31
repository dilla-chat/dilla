// Native only, like tests/client_sync.rs: every test opens an in-memory SQLite connection.
#![cfg(not(target_arch = "wasm32"))]

//! What a report hands over (protocol/04 § Franking, protocol/09 § Reports): the envelope of one message and the key
//! that opens its commitment, for a message this device shows and for no other; and the memory that it was filed.
//! `host_finds` is the instance's side, by its own rules.

mod client_support;
mod copies_support;

use client_support::*;
use copies_support::{restored_copy, shared_copy};
use dilla_core::cbor::{Encoder, decode_strict};
use dilla_core::client::{ClientCore, ClientError, RemovalFeedEntry, ReportBodies, ReportedHere};
use dilla_core::envelope::{
    Envelope, EnvelopeType, FrankingTagInput, Preview, franking_tag, verify_franking_tag,
};
use dilla_core::identity::{hmac_sha256, sha256};
use dilla_core::ids::{DeviceId, MsgId};
use rusqlite::params;
use rusqlite::types::Value as Sql;

const LINK: &str = "https://example.org/a";
/// The instance's franking key.
const K_FRANK: [u8; 32] = [0x4b; 32];

// --- The instance. ---

/// The stored tuple of a row, with `c` for the commitment.
fn tuple(group_id: [u8; 16], row: &MsgRow, c: [u8; 32]) -> FrankingTagInput {
    FrankingTagInput {
        group_id,
        epoch: row.epoch,
        seq: row.seq,
        uploader_device: DeviceId::from_bytes(row.uploader),
        commitment: c,
        recv_ts: row.recv_ts,
    }
}

/// `internal/api/franking.go` `Commitment`: from the submitted bytes, with element 9 replaced by an empty string.
fn commitment(envelope: &[u8], k_f: &[u8; 32]) -> Option<[u8; 32]> {
    let kept = decode_strict(envelope, |d| {
        d.array(9)?;
        let start = d.position();
        for _ in 0..8 {
            d.skip()?;
        }
        let end = d.position();
        d.skip()?;
        Ok(start..end)
    })
    .ok()?;
    let mut data = b"dilla frank v1\x89".to_vec();
    data.extend_from_slice(&envelope[kept]);
    data.push(0x40);
    Some(hmac_sha256(k_f, &data))
}

/// `[group_id, seq, envelope, k_f]`, and nothing after it.
fn parts(body: &[u8]) -> ([u8; 16], u64, Vec<u8>, [u8; 32]) {
    decode_strict(body, |d| {
        d.array(4)?;
        Ok((
            d.bytes_exact()?,
            d.uint()?,
            d.bytes()?.to_vec(),
            d.bytes_exact()?,
        ))
    })
    .expect("[group_id, seq, envelope, k_f]")
}

/// `POST /v1/reports`: its finding by `internal/api/reports.go` `verify`, against the row the instance stores.
fn host_finds(relay: &Relay, body: &[u8]) -> &'static str {
    let (group, seq, envelope, k_f) = parts(body);
    let row = relay.messages.iter().find(|m| m.seq == seq);
    let Some(row) = row.filter(|_| group == relay.group_id) else {
        return "not found";
    };
    let Some(c) = commitment(&envelope, &k_f) else {
        return "envelope_malformed";
    };
    if row.commitment != Some(c) {
        return "commitment_mismatch";
    }
    if !verify_franking_tag(&K_FRANK, &tuple(group, row, c), &row.franking_tag) {
        return "tag_mismatch";
    }
    "verified"
}

// --- The room. ---

/// A message with its own id and franking key.
fn message(id: u8, body: &str) -> Envelope {
    typed(id, EnvelopeType::Message, None, body)
}

fn typed(id: u8, kind: EnvelopeType, target: Option<u8>, body: &str) -> Envelope {
    let mut env = fold_envelope([id; 16], kind, target.map(|t| [t; 16]), body);
    env.k_f = [0x80 + id; 32];
    env
}

/// Alice, who reports, and the author, whose list she holds.
struct Room {
    _instance: Instance,
    relay: Relay,
    alice: Core,
    recovery_key: String,
    author: RawPeer,
    /// Every envelope posted, by its seq.
    sent: Vec<(u64, Envelope)>,
}

/// A message, and the bodies a report of it is: their seqs and texts.
type Reported = (u64, Vec<(u64, &'static str)>);

fn room() -> Room {
    let instance = Instance::generate();
    let mut relay = Relay::new(GROUP);
    let (mut alice, recovery_key) = ready_core_with_key(0xa1, "alice");
    alice.create_and_register(&mut relay, &instance);
    let mut author = RawPeer::new(0xe5, 0xe6);
    author.join_external(&mut relay);
    alice.sync(&relay);
    let list = author.device_list_body();
    ingest_list_body(&mut alice, &relay, author.user, author.device, &list);
    let own = alice.core.device_list_body().expect("her own list");
    let (user, device) = (alice.user, alice.device);
    ingest_list_body(&mut alice, &relay, user, device, &own);
    Room {
        _instance: instance,
        relay,
        alice,
        recovery_key,
        author,
        sent: Vec::new(),
    }
}

/// `from` uploads `env`; the instance stores it with its tag.
fn upload(from: &mut RawPeer, relay: &mut Relay, env: &Envelope) -> u64 {
    let seq = from.send_envelope(relay, env);
    let group = relay.group_id;
    let row = relay.messages.last_mut().expect("the upload");
    row.class = Some(u64::from(env.kind != EnvelopeType::Message));
    let c = row.commitment.expect("a commitment");
    row.franking_tag = franking_tag(&K_FRANK, &tuple(group, row, c));
    seq
}

impl Room {
    fn post(&mut self, env: Envelope) -> u64 {
        let seq = upload(&mut self.author, &mut self.relay, &env);
        self.sent.push((seq, env));
        seq
    }

    fn sync(&mut self) {
        self.alice.sync(&self.relay);
    }

    /// One message of every kind a report treats differently, among messages and edits that are not reported.
    fn posts(&mut self) -> Vec<Reported> {
        let plain = self.post(message(0x01, "plain words"));
        let twice = self.post(message(0x02, "before all edits"));
        self.post(typed(
            0x03,
            EnvelopeType::Edit,
            Some(0x02),
            "between the edits",
        ));
        let last = self.post(typed(
            0x04,
            EnvelopeType::Edit,
            Some(0x02),
            "after all edits",
        ));
        let mut env = message(0x05, "a whole file");
        env.attachments = vec![attachment(0x41)];
        let file = self.post(env);
        let mut env = message(0x06, "caption at first");
        env.attachments = vec![attachment(0x51), attachment(0x61)];
        let caption = self.post(env);
        let recaption = self.post(typed(
            0x07,
            EnvelopeType::Edit,
            Some(0x06),
            "innocent caption",
        ));
        let mut env = message(0x08, LINK);
        env.previews = vec![Preview {
            url: LINK.to_owned(),
            title: "the linked page".to_owned(),
            description: String::new(),
            image: None,
        }];
        let link = self.post(env);
        let relink = self.post(typed(0x09, EnvelopeType::Edit, Some(0x08), "no link now"));
        vec![
            (plain, vec![(plain, "plain words")]),
            (twice, vec![(last, "after all edits")]),
            (file, vec![(file, "a whole file")]),
            (
                caption,
                vec![
                    (recaption, "innocent caption"),
                    (caption, "caption at first"),
                ],
            ),
            (link, vec![(relink, "no link now"), (link, LINK)]),
        ]
    }

    /// `core`'s report of each message is taken by the instance, holds exactly what it should, and nothing of any other
    /// message or edit.
    fn takes_reports_of(&self, core: &ClientCore, messages: &[Reported]) {
        for (seq, want) in messages {
            let bodies = core.report_bodies(&GROUP, *seq).expect("a report").bodies;
            let got: Vec<(u64, String)> = bodies
                .iter()
                .map(|body| {
                    assert_eq!(host_finds(&self.relay, body), "verified");
                    let (_, seq, envelope, _) = parts(body);
                    (seq, Envelope::decode(&envelope).expect("envelope").body)
                })
                .collect();
            let want: Vec<(u64, String)> = want.iter().map(|(s, b)| (*s, b.to_string())).collect();
            assert_eq!(got, want);
            for (body, (reported, _)) in bodies.iter().zip(&want) {
                for (_, other) in self.sent.iter().filter(|(s, _)| s != reported) {
                    assert!(!has(body, &other.k_f), "another message's key");
                    assert!(!has(body, other.body.as_bytes()), "another message's text");
                    for file in &other.attachments {
                        assert!(!has(body, &file.key), "another message's file");
                    }
                }
            }
        }
    }

    /// The first body is the message that shows, by its id and its text: an app holds every report to both.
    fn reports_read_as_shown(&self, core: &ClientCore, messages: &[Reported]) {
        let rows = decode_timeline(&core.timeline(&GROUP, 0, 200).expect("timeline"));
        for (seq, _) in messages {
            let row = rows.iter().find(|r| r.seq == *seq).expect("it shows");
            let bodies = core.report_bodies(&GROUP, *seq).expect("a report").bodies;
            let first = Envelope::decode(&parts(&bodies[0]).2).expect("envelope");
            let id = match first.kind {
                EnvelopeType::Edit => first.reply_to.expect("an edit's message"),
                _ => first.msg_id,
            };
            assert_eq!((row.msg_id, &row.body), (Some(*id.as_bytes()), &first.body));
        }
    }

    /// Alice's own signed removal of `seq`: a moderator her device can check.
    fn removal(&mut self, seq: u64) -> RemovalFeedEntry {
        let signed = self
            .alice
            .core
            .sign_removal(&[0x51; 16], &GROUP, seq, NOW + 29, NOW)
            .expect("sign");
        let (proof, signature) = decode_strict(&signed, |d| {
            d.array(2)?;
            Ok((d.bytes()?.to_vec(), d.bytes_exact::<64>()?))
        })
        .expect("[proof, signature]");
        RemovalFeedEntry {
            revision: 1,
            proof,
            signature,
            accepted_at: NOW + 1,
        }
    }
}

fn has(bytes: &[u8], part: &[u8]) -> bool {
    // A delete, a pin: no text to look for.
    !part.is_empty() && bytes.windows(part.len()).any(|w| w == part)
}

fn stored_envelope(core: &Core, seq: u64) -> Vec<u8> {
    let c = core.probe.lock().unwrap();
    c.query_row(
        "SELECT envelope FROM app_messages WHERE group_id=?1 AND seq=?2",
        params![GROUP.as_slice(), seq as i64],
        |r| r.get(0),
    )
    .expect("a stored envelope")
}

/// Refused as a message that is not there, in words that name nothing.
fn nothing_to_report(core: &Core, seq: u64) {
    let refused = core
        .core
        .report_bodies(&GROUP, seq)
        .expect_err("nothing to report");
    is_not_found(&refused);
}

fn is_not_found(e: &ClientError) {
    assert_eq!(e.to_string(), "E_CORE_NOT_FOUND: no such message");
    assert_eq!(
        format!("{e:?}"),
        r#"ClientError { code: "E_CORE_NOT_FOUND", detail: "no such message" }"#
    );
}

// --- What a report hands over. ---

#[test]
fn a_report_carries_exactly_the_stored_envelope_and_its_key() {
    let mut room = room();
    let posts = room.posts();
    room.sync();
    let seq = posts[0].0;
    let bodies = room
        .alice
        .core
        .report_bodies(&GROUP, seq)
        .expect("a report")
        .bodies;
    assert_eq!(bodies.len(), 1);
    let (group, at, envelope, k_f) = parts(&bodies[0]);
    assert_eq!((group, at), (GROUP, seq));
    assert_eq!(envelope, stored_envelope(&room.alice, seq));
    let row = room.relay.messages.iter().find(|m| m.seq == seq).unwrap();
    assert_eq!(commitment(&envelope, &k_f), row.commitment);

    room.takes_reports_of(&room.alice.core, &posts);

    // The key opens this message and no other: under a neighbour's seq the same body proves nothing.
    let mut moved = Encoder::new();
    moved
        .array(4)
        .bytes(&GROUP)
        .uint(posts[1].0)
        .bytes(&envelope)
        .bytes(&k_f);
    let moved = moved.into_vec();
    assert_eq!(host_finds(&room.relay, &moved), "commitment_mismatch");
}

#[test]
fn an_edited_message_is_reported_as_it_reads_now() {
    let mut room = room();
    let posts = room.posts();
    room.sync();
    let (seq, want) = posts[1].clone();
    assert_eq!(room.alice.row_at(&GROUP, seq).body, want[0].1);
    room.takes_reports_of(&room.alice.core, &[(seq, want.clone())]);

    // The instance deletes the last edit: the one before it shows again, and is what a report holds.
    room.alice
        .core
        .message_deleted(&GROUP, want[0].0)
        .expect("message_deleted");
    assert_eq!(room.alice.row_at(&GROUP, seq).body, "between the edits");
    room.takes_reports_of(
        &room.alice.core,
        &[(seq, vec![(want[0].0 - 1, "between the edits")])],
    );

    // A store without the edit's row hands over the message itself.
    room.alice
        .probe
        .lock()
        .unwrap()
        .execute(
            "DELETE FROM app_messages WHERE seq=?1",
            [want[0].0 as i64 - 1],
        )
        .expect("drop the edit");
    room.takes_reports_of(&room.alice.core, &[(seq, vec![(seq, "before all edits")])]);
}

/// The row the fold points at goes out only as an edit of this message, by its author, that still reads: whatever else it
/// is, the message itself is all there is to hand over.
#[test]
fn a_row_that_is_no_edit_of_the_message_is_never_handed_over() {
    let mut room = room();
    let posts = room.posts();
    room.sync();
    let (seq, want) = posts[1].clone();
    let edit = want[0].0 as i64;
    for (column, other) in [
        ("group_id", Sql::Blob(OTHER_GROUP.to_vec())),
        ("type", Sql::Integer(0)),
        ("status", Sql::Integer(2)),
        ("envelope", Sql::Null),
        ("reply_to", Sql::Blob(vec![0x01; 16])),
        ("sender_user", Sql::Blob(vec![0xc5; 16])),
    ] {
        room.takes_reports_of(&room.alice.core, &[(seq, want.clone())]);
        let was: Sql = {
            let c = room.alice.probe.lock().unwrap();
            let read = format!("SELECT {column} FROM app_messages WHERE seq=?1");
            c.query_row(&read, [edit], |r| r.get(0)).expect("the edit")
        };
        let set = |to: &Sql| {
            let c = room.alice.probe.lock().unwrap();
            let write = format!("UPDATE app_messages SET {column}=?2 WHERE seq=?1");
            assert_eq!(c.execute(&write, params![edit, to]).expect("set"), 1);
        };
        set(&other);
        let bodies = room.alice.core.report_bodies(&GROUP, seq).unwrap().bodies;
        let seqs: Vec<u64> = bodies.iter().map(|b| parts(b).1).collect();
        assert_eq!(seqs, [seq], "an edit with another {column}");
        room.takes_reports_of(&room.alice.core, &[(seq, vec![(seq, "before all edits")])]);
        set(&was);
    }
}

#[test]
fn an_edited_message_with_a_file_hands_over_the_original_too() {
    let mut room = room();
    let posts = room.posts();
    room.sync();
    for (seq, want) in [&posts[3], &posts[4]] {
        assert_eq!(want.len(), 2);
        assert_eq!(want[1].0, *seq, "the edit is first");
        assert_eq!(room.alice.row_at(&GROUP, *seq).body, want[0].1);
        room.takes_reports_of(&room.alice.core, &[(*seq, want.clone())]);
    }
    let bodies = room
        .alice
        .core
        .report_bodies(&GROUP, posts[3].0)
        .unwrap()
        .bodies;
    let original = Envelope::decode(&parts(&bodies[1]).2).unwrap();
    assert_eq!(original.attachments, [attachment(0x51), attachment(0x61)]);
}

/// An edit that this device does not show is in no report: another member's, and one that waits for its sender's list.
#[test]
fn an_edit_that_does_not_show_is_never_handed_over() {
    let mut room = room();
    let seq = room.post(message(0x01, "as the author wrote it"));
    let mut mallory = RawPeer::new(0xc5, 0xc6);
    // A second device of the author, which the list Alice holds does not name.
    let mut second = RawPeer::new_with_keys(0xe5, 0xd4, 0xe5, 0x25);
    for peer in [&mut mallory, &mut second] {
        let join = peer.join_external(&mut room.relay);
        room.author.apply_commit(&room.relay, join);
        if peer.user == [0xe5; 16] {
            continue;
        }
        room.sync();
        let list = peer.device_list_body();
        ingest_list_body(&mut room.alice, &room.relay, peer.user, peer.device, &list);
    }
    let join = room.relay.handshakes.last().unwrap().seq;
    mallory.apply_commit(&room.relay, join);
    for (id, peer) in [(0x02, &mut mallory), (0x03, &mut second)] {
        let edit = typed(id, EnvelopeType::Edit, Some(0x01), "words put in a mouth");
        let at = upload(peer, &mut room.relay, &edit);
        room.sent.push((at, edit));
    }
    room.sync();
    assert_eq!(
        room.alice.row_at(&GROUP, seq).body,
        "as the author wrote it"
    );
    room.takes_reports_of(
        &room.alice.core,
        &[(seq, vec![(seq, "as the author wrote it")])],
    );
}

#[test]
fn a_removed_message_has_nothing_to_report() {
    for way in ["author", "instance", "moderator", "unverified"] {
        let mut room = room();
        let posts = room.posts();
        room.sync();
        let (seq, bodies) = posts[3].clone();
        room.takes_reports_of(&room.alice.core, &posts);
        match way {
            "author" => {
                room.post(typed(0x0a, EnvelopeType::Delete, Some(0x06), ""));
                room.sync();
            }
            "instance" => {
                room.relay.delete_message(seq);
                room.alice
                    .core
                    .message_deleted(&GROUP, seq)
                    .expect("message_deleted");
            }
            "moderator" => {
                let entry = room.removal(seq);
                let core = &mut room.alice.core;
                assert_eq!(core.ingest_removals(&GROUP, &[entry]).unwrap(), 1);
            }
            _ => {
                let entry = room.removal(seq);
                let core = &mut room.alice.core;
                assert_eq!(core.ingest_unchecked_removal(&GROUP, &entry).unwrap(), 1);
            }
        }
        for reopened in [false, true] {
            if reopened {
                room.alice = room.alice.reopen();
            }
            assert_eq!(room.alice.row_at(&GROUP, seq).status, 2, "{way}");
            for (body, _) in &bodies {
                nothing_to_report(&room.alice, *body);
            }
            // The others are as they were.
            let others: Vec<Reported> = posts.iter().filter(|p| p.0 != seq).cloned().collect();
            room.takes_reports_of(&room.alice.core, &others);
        }
    }
}

/// A message that waits for its sender's list is not shown yet, and is not handed over until it is.
#[test]
fn a_message_that_waits_has_nothing_to_report() {
    let mut room = room();
    let mut late = RawPeer::new(0xc5, 0xc6);
    let join = late.join_external(&mut room.relay);
    room.author.apply_commit(&room.relay, join);
    room.sync();
    let env = message(0x01, "waiting words");
    let seq = upload(&mut late, &mut room.relay, &env);
    room.sent.push((seq, env));
    room.sync();
    assert_eq!(room.alice.row_at(&GROUP, seq).status, 1);
    nothing_to_report(&room.alice, seq);
    let list = late.device_list_body();
    ingest_list_body(&mut room.alice, &room.relay, late.user, late.device, &list);
    let released = room
        .alice
        .core
        .revalidate_pending(&GROUP, room.relay.leaf_of(late.device), 256)
        .expect("revalidate_pending");
    assert_eq!(released, 1);
    room.takes_reports_of(&room.alice.core, &[(seq, vec![(seq, "waiting words")])]);
}

#[test]
fn only_a_message_can_be_named() {
    let mut room = room();
    let seq = room.post(message(0x01, "words"));
    let others = [
        typed(0x02, EnvelopeType::Edit, Some(0x01), "edited"),
        typed(0x03, EnvelopeType::ReactionAdd, Some(0x01), "x"),
        typed(0x04, EnvelopeType::Pin, Some(0x01), ""),
        typed(0x05, EnvelopeType::Delete, Some(0x7f), ""),
    ]
    .map(|env| room.post(env));
    room.sync();
    for other in others.into_iter().chain([0, seq + 100]) {
        nothing_to_report(&room.alice, other);
        is_not_found(
            &room
                .alice
                .core
                .report_filed(&GROUP, other, NOW)
                .unwrap_err(),
        );
    }
    let core = &room.alice.core;
    is_not_found(&core.report_bodies(&OTHER_GROUP, seq).unwrap_err());
    let far = core.report_bodies(&GROUP, u64::MAX).unwrap_err();
    assert_eq!(far.to_string(), "E_CORE_INPUT: seq out of range");

    // An envelope this build cannot read has no key to hand over.
    room.alice
        .probe
        .lock()
        .unwrap()
        .execute(
            "UPDATE app_messages SET envelope=?1,edit_seq=0 WHERE seq=?2",
            params![
                legacy_eight_element_envelope(&[0x01; 16], "words"),
                seq as i64
            ],
        )
        .unwrap();
    let unread = room.alice.core.report_bodies(&GROUP, seq).unwrap_err();
    assert_eq!(
        unread.to_string(),
        "E_CORE_STORAGE: app_messages envelope does not decode"
    );

    let mut fresh = ClientCore::open(memory()).expect("open");
    assert_eq!(code(fresh.report_bodies(&GROUP, 1)), "E_CORE_NO_IDENTITY");
    assert_eq!(code(fresh.report_filed(&GROUP, 1, 1)), "E_CORE_NO_IDENTITY");
    assert_eq!(code(fresh.report_filed_at(&GROUP, 1)), "E_CORE_NO_IDENTITY");
}

// --- Copies that did not come live. ---

fn restore(room: &mut Room) -> Core {
    restored_copy(&mut room.relay, &mut room.alice, &room.recovery_key)
}

fn share(room: &mut Room) -> Core {
    let seqs: Vec<u64> = room.sent.iter().map(|(seq, _)| *seq).collect();
    shared_copy(&mut room.relay, &mut room.alice, &room.author, &seqs)
}

/// The other device's copies are reported like the live ones, and it hears nothing of the reports this one filed.
#[test]
fn restored_and_shared_messages_can_be_reported() {
    type Copied = fn(&mut Room) -> Core;
    for (provenance, copied) in [(1, restore as Copied), (2, share as Copied)] {
        let mut room = room();
        let posts = room.posts();
        room.sync();
        for (seq, _) in &posts {
            room.alice.core.report_filed(&GROUP, *seq, NOW).unwrap();
        }
        let other = copied(&mut room);
        for (seq, _) in &posts {
            assert_eq!(other.row_at(&GROUP, *seq).provenance, provenance);
            assert_eq!(other.core.report_filed_at(&GROUP, *seq).unwrap(), None);
        }
        room.takes_reports_of(&other.core, &posts);
        room.reports_read_as_shown(&other.core, &posts);
        room.reports_read_as_shown(&room.alice.core, &posts);
    }
}

// --- The memory that a report was filed. ---

/// Every row of every table but the reports' own.
fn everything_else(core: &Core) -> Vec<String> {
    let c = core.probe.lock().unwrap();
    let mut names = c
        .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name<>'app_reports_filed' ORDER BY name")
        .unwrap();
    let names = names.query_map([], |r| r.get::<_, String>(0)).unwrap();
    let mut out = Vec::new();
    for name in names.map(Result::unwrap) {
        let mut rows = c.prepare(&format!("SELECT * FROM \"{name}\"")).unwrap();
        let columns = rows.column_count();
        let mut rows = rows.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            let cells: Vec<rusqlite::types::Value> =
                (0..columns).map(|i| row.get_unwrap(i)).collect();
            out.push(format!("{name} {cells:?}"));
        }
    }
    out
}

#[test]
fn a_filed_report_is_remembered_by_the_original() {
    let mut room = room();
    let posts = room.posts();
    room.sync();
    let (seq, bodies) = posts[3].clone();
    let edit = bodies[0].0;
    let before = everything_else(&room.alice);
    let core = &mut room.alice.core;
    assert_eq!(core.report_filed_at(&GROUP, seq).unwrap(), None);
    core.report_filed(&GROUP, seq, NOW + 5).expect("filed");
    // The dialog says when the first one was filed.
    core.report_filed(&GROUP, seq, NOW + 9)
        .expect("filed again");
    is_not_found(&core.report_filed(&GROUP, edit, NOW).unwrap_err());
    let late = core.report_filed(&GROUP, posts[0].0, u64::MAX).unwrap_err();
    assert_eq!(late.to_string(), "E_CORE_INPUT: at out of range");
    // What the archive, a bundle, the account's record and a snapshot are made from is as it was.
    assert_eq!(everything_else(&room.alice), before);

    // The answer to a report can come after the message went.
    let gone = posts[4].0;
    room.alice.core.message_deleted(&GROUP, seq).unwrap();
    room.alice.core.message_deleted(&GROUP, gone).unwrap();
    room.alice.core.report_filed(&GROUP, gone, NOW + 7).unwrap();
    for reopened in [false, true] {
        if reopened {
            room.alice = room.alice.reopen();
        }
        let core = &room.alice.core;
        for (at, want) in [
            (seq, Some(NOW + 5)),
            (gone, Some(NOW + 7)),
            (edit, None),
            (posts[0].0, None),
        ] {
            assert_eq!(core.report_filed_at(&GROUP, at).unwrap(), want);
        }
        assert_eq!(core.report_filed_at(&OTHER_GROUP, seq).unwrap(), None);
    }
}

#[test]
fn an_older_store_gains_the_table() {
    let mut room = room();
    let seq = room.post(message(0x01, "words"));
    room.sync();
    let schema = |core: &Core| -> Vec<u8> {
        let c = core.probe.lock().unwrap();
        c.query_row("SELECT v FROM app_meta WHERE k='schema'", [], |r| r.get(0))
            .unwrap()
    };
    let version = schema(&room.alice);
    room.alice
        .probe
        .lock()
        .unwrap()
        .execute_batch("DROP TABLE app_reports_filed")
        .expect("the table");
    let mut alice = room.alice.reopen();
    assert_eq!(
        schema(&alice),
        version,
        "an older client still opens the store"
    );
    alice.core.report_filed(&GROUP, seq, NOW).expect("filed");
    assert_eq!(
        alice.core.report_filed_at(&GROUP, seq).unwrap(),
        Some(NOW),
        "remembered"
    );
    // The table holds only what it should.
    let c = alice.probe.lock().unwrap();
    for bad in [
        "x'01', 1, 1",
        "zeroblob(16), 0, 1",
        "zeroblob(16), 1, -1",
        "zeroblob(16), 1, NULL",
    ] {
        let row = format!("INSERT INTO app_reports_filed (group_id, seq, at) VALUES ({bad})");
        assert!(c.execute(&row, []).is_err(), "{bad}");
    }
}

#[test]
fn report_bodies_debug_prints_only_a_count() {
    let mut room = room();
    let posts = room.posts();
    room.sync();
    let real: ReportBodies = room.alice.core.report_bodies(&GROUP, posts[3].0).unwrap();
    assert_eq!(real.bodies.len(), 2);
    for text in [format!("{real:?}"), format!("{real:#?}")] {
        let text: String = text.split_whitespace().collect();
        assert!(
            ["ReportBodies{bodies:2}", "ReportBodies{bodies:2,}"].contains(&text.as_str()),
            "it prints more than a count"
        );
    }
}

/// A report names a place, an id and words. This device calls it the message there only when all of them are.
#[test]
fn a_report_is_compared_with_the_row_at_its_place() {
    let mut room = room();
    let first = room.post(message(1, "first"));
    let again = room.post(message(1, "again"));
    let edit = room.post(typed(2, EnvelopeType::Edit, Some(1), "edited"));
    let nobodys = room.post(typed(3, EnvelopeType::Edit, Some(9), "of nothing"));
    let mut reply = message(5, "in a thread");
    reply.thread_id = Some(MsgId::from_bytes([0x77; 16]));
    let orphan = room.post(reply);
    let orphans = room.post(typed(6, EnvelopeType::Edit, Some(5), "still there"));
    let mut other = RawPeer::new(0xc5, 0xc6);
    other.join_external(&mut room.relay);
    room.sync();
    let list = other.device_list_body();
    ingest_list_body(
        &mut room.alice,
        &room.relay,
        other.user,
        other.device,
        &list,
    );
    let theirs = typed(4, EnvelopeType::Edit, Some(1), "not mine");
    let foreign = upload(&mut other, &mut room.relay, &theirs);
    room.sync();
    let envelopes: Vec<(u64, Vec<u8>)> = [first, again, edit, nobodys, foreign]
        .into_iter()
        .map(|seq| (seq, stored_envelope(&room.alice, seq)))
        .collect();
    let digest = |seq| sha256(&envelopes.iter().find(|(s, _)| *s == seq).unwrap().1);
    let ask = |room: &Room, seq, id: u8, is_edit, digest: [u8; 32]| {
        let core = &room.alice.core;
        core.reported_here(&GROUP, seq, &[id; 16], is_edit, &digest)
            .expect("an answer")
    };
    let same = |seq, edited| ReportedHere::Same {
        seq,
        thread: None,
        edited,
    };
    // Each of two messages under one id is itself, and the words of the one are not those of the other.
    let answers = [first, again].map(|seq| ask(&room, seq, 1, false, digest(seq)));
    let of = answers.map(|a| match a {
        ReportedHere::Same { seq, edited, .. } => (seq, edited),
        other => panic!("{other:?}"),
    });
    assert_eq!(of.map(|(seq, _)| seq), [first, again]);
    assert_eq!(of.iter().filter(|(_, edited)| *edited).count(), 1);
    let (shown, _) = *of.iter().find(|(_, edited)| *edited).unwrap();
    assert_eq!(
        ask(&room, first, 1, false, digest(again)),
        ReportedHere::Differs
    );
    assert_eq!(
        ask(&room, first, 2, false, digest(first)),
        ReportedHere::Differs
    );
    assert_eq!(
        ask(&room, first, 1, true, digest(first)),
        ReportedHere::Differs
    );
    assert_eq!(
        ask(&room, edit, 2, false, digest(edit)),
        ReportedHere::Differs
    );
    // An edit is at the message it changed, and only its author's edit changed it.
    assert_eq!(ask(&room, edit, 1, true, digest(edit)), same(shown, false));
    assert_eq!(
        ask(&room, edit, 1, true, digest(first)),
        ReportedHere::Differs
    );
    assert_eq!(
        ask(&room, foreign, 1, true, digest(foreign)),
        ReportedHere::Differs
    );
    assert_eq!(
        ask(&room, nobodys, 9, true, digest(nobodys)),
        ReportedHere::Absent
    );
    // A reply shows in the conversation itself where the message it answers in a thread is not held, and so does its edit.
    let of = |seq| sha256(&stored_envelope(&room.alice, seq));
    let (first_words, now) = (of(orphan), of(orphans));
    assert_eq!(
        ask(&room, orphan, 5, false, first_words),
        same(orphan, true)
    );
    assert_eq!(ask(&room, orphans, 5, true, now), same(orphan, false));
    // Nothing is there.
    for seq in [foreign + 1, u64::MAX] {
        for is_edit in [false, true] {
            assert_eq!(ask(&room, seq, 9, is_edit, [0; 32]), ReportedHere::Absent);
        }
    }
}
