// Native only, like tests/client_sync.rs: every test opens an in-memory SQLite connection.
#![cfg(not(target_arch = "wasm32"))]

//! The removal feed's reader (protocol/10): an entry whose signer this device cannot check hides only its own message
//! and the feed moves on; the feed's own shape fails closed. A verified removal is in `client_sync.rs`.

mod client_support;

use client_support::*;
use dilla_core::bot::RemovalProof;
use dilla_core::cbor::decode_strict;
use dilla_core::client::RemovalFeedEntry;
use dilla_core::envelope::EnvelopeType;
use dilla_core::identity::{DeviceEntry, DeviceList, Tier};
use dilla_core::ids::{CommunityId, DeviceId, MsgId, UserId};
use ed25519_dalek::{Signer, SigningKey};
use rusqlite::params;

const BODY: &str = "zebra crossing";
const EDITED: &str = "zebra finch";
const PEER_EDIT: &str = "peer finch";
const UNVERIFIED: &str = "E_REMOVAL_UNVERIFIED";
/// A device of the moderator that only the tests' lists name.
const PHONE: [u8; 16] = [0xb7; 16];

/// Alice, who wrote two messages with a file each (the first one edited), and Mod, a moderator whose list she holds.
struct Lab {
    relay: Relay,
    a: Core,
    m: RawPeer,
    /// The two messages.
    seqs: [u64; 2],
    phone: SigningKey,
}

fn lab() -> Lab {
    let instance = Instance::generate();
    let mut relay = Relay::new(GROUP);
    let mut a = ready_core(0xa1, "alice");
    a.create_and_register(&mut relay, &instance);
    let mut m = RawPeer::new(0xb2, 0xb3);
    m.join_external(&mut relay);
    a.sync(&relay);
    ingest_list_body(&mut a, &relay, m.user, m.device, &m.device_list_body());
    let own = a.core.device_list_body().expect("her own list");
    let (user, device) = (a.user, a.device);
    ingest_list_body(&mut a, &relay, user, device, &own);
    let mut write = |body: &str, file: u8| {
        let req = request(0, None, body, &[attachment(file)]);
        a.send_request(&mut relay, &GROUP, &req, NOW + 1)
    };
    let ((first, one), (_, two)) = (write(BODY, 0x41), write("another zebra", 0x42));
    a.send_request(
        &mut relay,
        &GROUP,
        &request(1, Some(&first), EDITED, &[]),
        NOW + 2,
    );
    Lab {
        relay,
        a,
        m,
        seqs: [one, two],
        phone: SigningKey::from_bytes(&[0xc7; 32]),
    }
}

impl Lab {
    /// Mod's removal of `seq` from the phone, signed with `key`, as `change` makes the proof.
    fn entry(
        &self,
        revision: u64,
        seq: u64,
        key: &SigningKey,
        change: impl FnOnce(&mut RemovalProof),
    ) -> RemovalFeedEntry {
        let mut proof = RemovalProof {
            request_id: MsgId::from_bytes([0xd0 + revision as u8; 16]),
            actor_user: UserId::from_bytes(self.m.user),
            actor_device: DeviceId::from_bytes(PHONE),
            community_id: CommunityId::from_bytes(COMMUNITY),
            group_id: MsgId::from_bytes(GROUP),
            target_seq: seq,
            expires: NOW + 30,
        };
        change(&mut proof);
        RemovalFeedEntry {
            revision,
            proof: proof.encode().expect("proof"),
            signature: key
                .sign(&proof.signature_preimage().expect("preimage"))
                .to_bytes(),
            accepted_at: NOW + 1,
        }
    }

    /// Alice's cached list of Mod names the phone too, with these times.
    fn list_phone(&self, dsk: &SigningKey, added_at: u64, revoked_at: Option<u64>) {
        let old: DeviceList = list_of(&self.m.device_list_body());
        let mut entries = old.unsigned.entries.clone();
        entries.push(DeviceEntry {
            device_id: DeviceId::from_bytes(PHONE),
            dsk_pub: dsk.verifying_key().to_bytes(),
            tier: Tier::Native,
            added_at,
            revoked_at,
        });
        let next = sec_next(&old, entries, self.m.user[0].wrapping_add(0x40));
        self.sql(
            "UPDATE app_device_lists SET version=2,list=?2 WHERE user_id=?1",
            params![self.m.user.as_slice(), next.encode()],
        );
    }

    fn sql(&self, statement: &str, values: &[&dyn rusqlite::ToSql]) {
        let changed = self.a.probe.lock().unwrap().execute(statement, values);
        assert!(changed.expect(statement) > 0, "{statement}");
    }

    fn count(&self, what: &str) -> i64 {
        let c = self.a.probe.lock().unwrap();
        c.query_row(&format!("SELECT COUNT(*) FROM {what}"), [], |r| r.get(0))
            .expect(what)
    }

    /// Evidence owed for `entry`, as the device that signed it holds.
    fn owe_evidence(&self, entry: &RemovalFeedEntry) {
        let p = RemovalProof::decode(&entry.proof).unwrap();
        self.sql(
            "INSERT INTO app_manual_removal_evidence(proof_request_id,evidence_request_id,actor_user_id,actor_device_id, \
             community_id,group_id,channel_id,message_id,target_sequence,reason,excerpt,signed_body,state,created_at,expires) \
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,'why','',x'01',0,1,2)",
            params![
                p.request_id.as_bytes().as_slice(),
                [revision_id(entry); 16].as_slice(),
                p.actor_user.as_bytes().as_slice(),
                p.actor_device.as_bytes().as_slice(),
                p.community_id.as_bytes().as_slice(),
                p.group_id.as_bytes().as_slice(),
                CHANNEL.as_slice(),
                [0x77u8; 16].as_slice(),
                p.target_seq as i64
            ],
        );
    }

    fn evidence_settled(&self, entry: &RemovalFeedEntry) -> bool {
        let id = RemovalProof::decode(&entry.proof).unwrap().request_id;
        let rows = self.a.core.manual_removal_evidence().unwrap();
        let row = rows.iter().find(|r| r.proof_request_id == *id.as_bytes());
        row.expect("the evidence").state == 2
    }

    /// Alice's own removal of `seq`: she is a moderator her device can check.
    fn verified(&mut self, revision: u64, seq: u64) -> RemovalFeedEntry {
        let id = [0x50 + revision as u8; 16];
        let signed = self
            .a
            .core
            .sign_removal(&id, &GROUP, seq, NOW + 29, NOW)
            .expect("sign");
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

    fn finds(&self, word: &str) -> usize {
        let page = self
            .a
            .core
            .search(0, Some(&CHANNEL), None, word, None, 10)
            .expect("search");
        search_page(&page).1.len()
    }

    /// The message at `seq` is hidden, and everything of it is still in the store.
    fn hidden_and_kept(&self, seq: u64) {
        let row = self.a.row_at(&GROUP, seq);
        assert_eq!((row.status, row.reason.as_str()), (2, UNVERIFIED));
        assert!(row.body.is_empty());
        let c = self.a.probe.lock().unwrap();
        let (body, envelope): (String, Vec<u8>) = c
            .query_row(
                "SELECT body,envelope FROM app_removal_held WHERE group_id=?1 AND seq=?2",
                params![GROUP.as_slice(), seq as i64],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .expect("the message is kept");
        assert_eq!(body, BODY);
        assert!(envelope.windows(32).any(|w| w == [0x41; 32]), "its file");
        let edit: String = c
            .query_row(
                "SELECT body FROM app_removal_held WHERE target=?1 AND seq<>?1",
                [seq as i64],
                |r| r.get(0),
            )
            .expect("its edit is kept");
        assert_eq!(edit, EDITED);
        let archive: i64 = c
            .query_row(
                "SELECT COUNT(*) FROM app_messages WHERE archived=0 AND seq IN \
                 (SELECT seq FROM app_removal_held WHERE target=?1)",
                [seq as i64],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(archive, 0, "the archive hears of no deletion");
    }

    fn purged(&self) -> Vec<u64> {
        self.a.purges().iter().map(|p| p.seq).collect()
    }
}

fn revision_id(entry: &RemovalFeedEntry) -> u8 {
    0x90 + entry.revision as u8
}

/// `entry`, the first of a page, cannot be checked: it hides its message and no more, the page's second and verified entry
/// applies in full, and all of it is so after the store was closed and opened.
fn only_hides(mut lab: Lab, entry: &RemovalFeedEntry) {
    let [one, two] = lab.seqs;
    assert_eq!(lab.finds("zebra"), 2);
    lab.owe_evidence(entry);
    assert!(!lab.a.core.removal_verifies(&GROUP, entry).unwrap());
    let next = lab.verified(2, two);
    assert!(lab.a.core.removal_verifies(&GROUP, &next).unwrap());
    let page = [entry.clone(), next];
    assert_eq!(lab.a.core.ingest_removals(&GROUP, &page).unwrap(), 2);
    for reopened in [false, true] {
        if reopened {
            lab.a = lab.a.reopen();
        }
        lab.hidden_and_kept(one);
        assert_eq!(lab.finds("zebra"), 0);
        assert_eq!(
            lab.purged(),
            [two],
            "only the verified removal deletes files"
        );
        assert!(!lab.evidence_settled(entry));
        let other = lab.a.row_at(&GROUP, two);
        assert_eq!((other.status, other.reason.as_str()), (2, ""));
        assert_eq!(lab.count("app_removal_unverified"), 1);
        assert_eq!(lab.count("app_removal_held WHERE body LIKE 'another%'"), 0);
        assert_eq!(lab.a.core.ingest_removals(&GROUP, &page).unwrap(), 2);
    }
}

#[test]
fn no_pinned_user_key() {
    let lab = lab();
    lab.list_phone(&lab.phone, NOW, None);
    lab.sql(
        "DELETE FROM app_trust_pins WHERE user_id=?1",
        params![lab.m.user.as_slice()],
    );
    let entry = lab.entry(1, lab.seqs[0], &lab.phone, |_| ());
    only_hides(lab, &entry);
}

#[test]
fn no_list_with_a_credential() {
    let lab = lab();
    lab.list_phone(&lab.phone, NOW, None);
    lab.sql(
        "UPDATE app_device_lists SET credential=NULL WHERE user_id=?1",
        params![lab.m.user.as_slice()],
    );
    let entry = lab.entry(1, lab.seqs[0], &lab.phone, |_| ());
    only_hides(lab, &entry);
}

#[test]
fn a_device_the_list_does_not_name() {
    let lab = lab();
    let entry = lab.entry(1, lab.seqs[0], &lab.phone, |_| ());
    only_hides(lab, &entry);
}

#[test]
fn a_device_listed_under_another_key() {
    let lab = lab();
    lab.list_phone(&SigningKey::from_bytes(&[0xc8; 32]), NOW, None);
    let entry = lab.entry(1, lab.seqs[0], &lab.phone, |_| ());
    only_hides(lab, &entry);
}

#[test]
fn a_device_added_after_the_acceptance() {
    let lab = lab();
    lab.list_phone(&lab.phone, NOW + 2, None);
    let entry = lab.entry(1, lab.seqs[0], &lab.phone, |_| ());
    only_hides(lab, &entry);
}

#[test]
fn a_device_revoked_at_the_acceptance() {
    let lab = lab();
    lab.list_phone(&lab.phone, NOW, Some(NOW + 1));
    let entry = lab.entry(1, lab.seqs[0], &lab.phone, |_| ());
    only_hides(lab, &entry);
}

#[test]
fn a_signature_that_does_not_verify() {
    let lab = lab();
    lab.list_phone(&lab.phone, NOW, None);
    let mut entry = lab.entry(1, lab.seqs[0], &lab.phone, |_| ());
    entry.signature[0] ^= 1;
    only_hides(lab, &entry);
}

#[test]
fn a_proof_outside_its_window() {
    for (expires, accepted_at) in [(NOW + 30, NOW + 30), (NOW + 32, NOW + 1)] {
        let lab = lab();
        lab.list_phone(&lab.phone, NOW, None);
        let mut entry = lab.entry(1, lab.seqs[0], &lab.phone, |p| p.expires = expires);
        entry.accepted_at = accepted_at;
        only_hides(lab, &entry);
    }
}

#[test]
fn a_proof_for_another_group_or_community() {
    for other_group in [true, false] {
        let lab = lab();
        lab.list_phone(&lab.phone, NOW, None);
        let entry = lab.entry(1, lab.seqs[0], &lab.phone, |p| {
            if other_group {
                p.group_id = MsgId::from_bytes([0x99; 16]);
            } else {
                p.community_id = CommunityId::from_bytes([0x99; 16]);
            }
        });
        only_hides(lab, &entry);
    }
}

/// The same entries with nothing wrong are verified: what each test above changes is what makes its entry unverified.
#[test]
fn the_same_removal_with_nothing_wrong_is_verified() {
    let mut lab = lab();
    lab.list_phone(&lab.phone, NOW, None);
    let entry = lab.entry(1, lab.seqs[0], &lab.phone, |_| ());
    lab.owe_evidence(&entry);
    let page = std::slice::from_ref(&entry);
    assert_eq!(lab.a.core.ingest_removals(&GROUP, page).unwrap(), 1);
    assert_eq!(lab.a.row_at(&GROUP, lab.seqs[0]).reason, "");
    assert_eq!(lab.purged(), [lab.seqs[0]]);
    assert!(lab.evidence_settled(&entry));
    assert_eq!(lab.count("app_removal_held"), 0);
}

/// A page the feed itself gets wrong stores nothing, not even the good entry before the fault.
fn stays_closed(fault: impl FnOnce(&mut RemovalFeedEntry)) {
    let mut lab = lab();
    let good = lab.verified(1, lab.seqs[0]);
    let mut bad = lab.entry(2, lab.seqs[1], &lab.phone, |_| ());
    fault(&mut bad);
    let refused = lab.a.core.ingest_removals(&GROUP, &[good, bad]);
    assert_eq!(code(refused), "E_CORE_INPUT");
    assert_eq!(lab.a.core.ingest_removals(&GROUP, &[]).unwrap(), 0);
    for seq in lab.seqs {
        assert_eq!(lab.a.row_at(&GROUP, seq).status, 0);
    }
}

#[test]
fn an_entry_that_does_not_decode_closes_the_feed() {
    stays_closed(|e| e.proof.truncate(20));
}

#[test]
fn a_revision_gap_closes_the_feed() {
    stays_closed(|e| e.revision = 3);
}

#[test]
fn a_step_back_closes_the_feed() {
    stays_closed(|e| e.revision = 1);
}

#[test]
fn a_target_out_of_range_closes_the_feed() {
    let lab = lab();
    let far = lab.entry(2, i64::MAX as u64 + 1, &lab.phone, |_| ()).proof;
    stays_closed(|e| e.proof = far);
}

#[test]
fn an_acceptance_time_out_of_range_closes_the_feed() {
    stays_closed(|e| e.accepted_at = 0);
    stays_closed(|e| e.accepted_at = i64::MAX as u64 + 1);
}

/// Hides the first message without a check, and answers the lab.
fn hidden() -> Lab {
    let mut lab = lab();
    let entry = lab.entry(1, lab.seqs[0], &lab.phone, |_| ());
    lab.a.core.ingest_removals(&GROUP, &[entry]).unwrap();
    lab.hidden_and_kept(lab.seqs[0]);
    lab
}

/// The first message is deleted as any other, with nothing of it left.
fn gone(lab: &Lab, reason: &str) {
    let row = lab.a.row_at(&GROUP, lab.seqs[0]);
    assert_eq!((row.status, row.reason.as_str()), (2, reason));
    assert_eq!(lab.count("app_removal_held"), 0);
    let left = "app_messages WHERE body LIKE 'zebra%' OR edit_body IS NOT NULL OR status=2 AND envelope IS NOT NULL";
    assert_eq!(lab.count(left), 0);
    assert_eq!(lab.purged(), [lab.seqs[0]]);
}

#[test]
fn a_verified_removal_of_a_hidden_message_applies_in_full() {
    let mut lab = hidden();
    let entry = lab.verified(2, lab.seqs[0]);
    lab.owe_evidence(&entry);
    let page = std::slice::from_ref(&entry);
    assert_eq!(lab.a.core.ingest_removals(&GROUP, page).unwrap(), 2);
    gone(&lab, "");
    assert!(lab.evidence_settled(&entry));
    assert_eq!(lab.count("app_removal_unverified"), 0);
}

/// An unverified entry for a message a verified one removed changes nothing.
#[test]
fn a_verified_removal_stays_verified() {
    let mut lab = lab();
    let entry = lab.verified(1, lab.seqs[0]);
    lab.a.core.ingest_removals(&GROUP, &[entry]).unwrap();
    let again = lab.entry(2, lab.seqs[0], &lab.phone, |_| ());
    assert_eq!(lab.a.core.ingest_removals(&GROUP, &[again]).unwrap(), 2);
    gone(&lab, "");
}

/// The author deletes their hidden message: that deletion is one this device can check.
#[test]
fn the_authors_own_delete_of_a_hidden_message_applies_in_full() {
    let mut lab = lab();
    let seq = lab.m.send(&mut lab.relay, "peer zebra");
    lab.a.sync(&lab.relay);
    let entry = lab.entry(1, seq, &lab.phone, |_| ());
    lab.a.core.ingest_removals(&GROUP, &[entry]).unwrap();
    assert_eq!(lab.a.row_at(&GROUP, seq).reason, UNVERIFIED);
    assert_eq!(lab.count("app_removal_held WHERE body='peer zebra'"), 1);
    let delete = fold_envelope([0x5c; 16], EnvelopeType::Delete, Some([0x5a; 16]), "");
    lab.m.send_envelope(&mut lab.relay, &delete);
    lab.a.sync(&lab.relay);
    let row = lab.a.row_at(&GROUP, seq);
    assert_eq!((row.status, row.reason.as_str()), (2, ""));
    assert_eq!(lab.count("app_removal_held"), 0);
}

/// `message.deleted` wipes a message as it always did, hidden or not. Who removed it is still unknown.
#[test]
fn the_instances_own_frame_wipes_a_hidden_message() {
    let mut lab = hidden();
    lab.a.core.message_deleted(&GROUP, lab.seqs[0]).unwrap();
    gone(&lab, UNVERIFIED);
}

/// Alice holds Mod's message and Mod's edit of it; an entry she cannot check names `hidden`, 0 for the message and 1 for the
/// edit. Answers the lab, and the seqs of both.
fn hidden_of_mods(hidden: usize) -> (Lab, [u64; 2]) {
    let mut lab = lab();
    let seq = lab.m.send(&mut lab.relay, "peer zebra");
    let edit = fold_envelope([0x5d; 16], EnvelopeType::Edit, Some([0x5a; 16]), PEER_EDIT);
    let edit = lab.m.send_envelope(&mut lab.relay, &edit);
    lab.a.sync(&lab.relay);
    assert_eq!(lab.a.row_at(&GROUP, seq).body, PEER_EDIT);
    let seqs = [seq, edit];
    let entry = lab.entry(1, seqs[hidden], &lab.phone, |_| ());
    lab.a.core.ingest_removals(&GROUP, &[entry]).unwrap();
    (lab, seqs)
}

/// How many places of the store hold `word`: a row, what is set aside, or a copy that an edit left on its message.
fn holds(lab: &Lab, word: &str) -> i64 {
    ["app_messages", "app_removal_held"]
        .iter()
        .flat_map(|t| ["body", "edit_body"].map(|c| format!("{t} WHERE {c}='{word}'")))
        .map(|q| lab.count(&q))
        .sum()
}

/// An entry that cannot be checked names a message, whose text and edit are set aside, or its edit, which stays as it is.
/// The message is then deleted for good: no text of either is left.
#[test]
fn a_deleted_message_takes_the_text_of_its_edits() {
    for (hidden, path) in [0, 1]
        .into_iter()
        .flat_map(|h| ["verified", "author", "instance"].map(|p| (h, p)))
    {
        let what = format!("{path}, the entry names {hidden}");
        let (mut lab, [seq, _]) = hidden_of_mods(hidden);
        // The edit's own row, and the copy on its message.
        assert_eq!(holds(&lab, PEER_EDIT), 2, "{what}");
        if hidden == 1 {
            assert_eq!(lab.a.row_at(&GROUP, seq).body, PEER_EDIT, "{what}");
            assert_eq!(lab.count("app_removal_held"), 0, "{what}");
        }
        match path {
            "verified" => {
                let entry = lab.verified(2, seq);
                lab.a.core.ingest_removals(&GROUP, &[entry]).unwrap();
            }
            "author" => {
                let delete = fold_envelope([0x5c; 16], EnvelopeType::Delete, Some([0x5a; 16]), "");
                lab.m.send_envelope(&mut lab.relay, &delete);
                lab.a.sync(&lab.relay);
            }
            _ => {
                lab.a.core.message_deleted(&GROUP, seq).unwrap();
            }
        }
        assert_eq!(lab.a.row_at(&GROUP, seq).status, 2, "{what}");
        assert_eq!(lab.count("app_removal_held"), 0, "{what}");
        assert_eq!(
            holds(&lab, PEER_EDIT) + holds(&lab, "peer zebra"),
            0,
            "{what}"
        );
    }
}

/// The other way round: the message is hidden, and its edit is deleted for good. The message's own text stays set aside.
#[test]
fn a_deleted_edit_of_a_hidden_message_leaves_no_text() {
    for verified in [true, false] {
        let (mut lab, [seq, edit]) = hidden_of_mods(0);
        assert_eq!(holds(&lab, PEER_EDIT), 2);
        if verified {
            let entry = lab.verified(2, edit);
            lab.a.core.ingest_removals(&GROUP, &[entry]).unwrap();
        } else {
            lab.a.core.message_deleted(&GROUP, edit).unwrap();
        }
        assert_eq!(holds(&lab, PEER_EDIT), 0);
        assert_eq!(holds(&lab, "peer zebra"), 1);
        assert_eq!(lab.a.row_at(&GROUP, seq).reason, UNVERIFIED);
    }
}

/// Alice's own delete that the instance dropped again: its row counts for nothing, so the message stays hidden.
#[test]
fn a_delete_the_instance_dropped_releases_nothing() {
    let mut lab = lab();
    let (id, seq) = lab.a.send(&mut lab.relay, &GROUP, "own zebra", NOW + 3);
    let delete = request(2, Some(&id), "", &[]);
    let (_, dropped) = lab.a.post_request(&mut lab.relay, &GROUP, &delete, NOW + 4);
    let entry = lab.entry(1, seq, &lab.phone, |_| ());
    lab.a.core.ingest_removals(&GROUP, &[entry]).unwrap();
    lab.relay.delete_message(dropped);
    lab.a.sync(&lab.relay);
    let row = lab.a.row_at(&GROUP, seq);
    assert_eq!((row.status, row.reason.as_str()), (2, UNVERIFIED));
    assert!(row.body.is_empty());
    assert_eq!(lab.count("app_removal_held WHERE body='own zebra'"), 1);
}

/// Mod's message `late zebra` waits at the relay, and Alice's store has Mod's edit of it already, as the archive brings
/// it. Answers the lab, and the seqs of both.
fn edit_first() -> (Lab, u64, u64) {
    const EDIT: u64 = 900;
    let mut lab = lab();
    let seq = lab.m.send(&mut lab.relay, "late zebra");
    lab.sql(
        "INSERT INTO app_messages(group_id,seq,epoch,recv_ts,status,sender_user,sender_device,msg_id,type,body, \
         franking_tag,reply_to,provenance,archived) VALUES(?1,?7,0,0,0,?2,?3,?4,1,?5,zeroblob(32),?6,1,1)",
        params![
            GROUP.as_slice(),
            lab.m.user.as_slice(),
            lab.m.device.as_slice(),
            [0x5du8; 16].as_slice(),
            PEER_EDIT,
            [0x5au8; 16].as_slice(),
            EDIT as i64
        ],
    );
    (lab, seq, EDIT)
}

/// An edit held before its message arrives, and the message's removal cannot be checked: both texts are set aside. The
/// instance's `message.deleted` then takes both.
#[test]
fn an_edit_that_came_before_its_hidden_message_is_kept() {
    let (mut lab, seq, _) = edit_first();
    let entry = lab.entry(1, seq, &lab.phone, |_| ());
    lab.a.core.ingest_removals(&GROUP, &[entry]).unwrap();
    lab.a.sync(&lab.relay);
    assert_eq!(lab.a.row_at(&GROUP, seq).reason, UNVERIFIED);
    for text in ["late zebra", PEER_EDIT] {
        assert_eq!(
            lab.count(&format!("app_removal_held WHERE body='{text}'")),
            1
        );
        assert_eq!(lab.count(&format!("app_messages WHERE body='{text}'")), 0);
    }
    lab.a.core.message_deleted(&GROUP, seq).unwrap();
    assert_eq!(holds(&lab, "late zebra") + holds(&lab, PEER_EDIT), 0);
}

/// An entry that cannot be checked names an edit, before the message, whose removal is verified, arrives: the edit's text
/// goes too.
#[test]
fn a_removed_message_that_comes_late_takes_the_text_of_its_edit() {
    let (mut lab, seq, edit) = edit_first();
    let page = [lab.entry(1, edit, &lab.phone, |_| ()), lab.verified(2, seq)];
    lab.a.core.ingest_removals(&GROUP, &page).unwrap();
    assert_eq!(holds(&lab, PEER_EDIT), 1);
    lab.a.sync(&lab.relay);
    assert_eq!(lab.a.row_at(&GROUP, seq).status, 2);
    assert_eq!(holds(&lab, "late zebra") + holds(&lab, PEER_EDIT), 0);
}

/// An edit that comes after its message was hidden is set aside too, not lost.
#[test]
fn an_edit_of_a_hidden_message_is_kept() {
    let mut lab = lab();
    let seq = lab.m.send(&mut lab.relay, "peer zebra");
    lab.a.sync(&lab.relay);
    let entry = lab.entry(1, seq, &lab.phone, |_| ());
    lab.a.core.ingest_removals(&GROUP, &[entry]).unwrap();
    let edit = fold_envelope([0x5d; 16], EnvelopeType::Edit, Some([0x5a; 16]), PEER_EDIT);
    lab.m.send_envelope(&mut lab.relay, &edit);
    lab.a.sync(&lab.relay);
    let kept = format!("app_removal_held WHERE body='{PEER_EDIT}'");
    assert_eq!(lab.count(&kept), 1);
    assert_eq!(
        lab.count(&format!("app_messages WHERE body='{PEER_EDIT}'")),
        0
    );
}

/// A message that comes after its unverified removal is a deleted one, and stays out of the archive.
#[test]
fn a_message_after_its_unverified_removal_is_hidden() {
    let mut lab = lab();
    let seq = lab.m.send(&mut lab.relay, "late zebra");
    let entry = lab.entry(1, seq, &lab.phone, |_| ());
    lab.a.core.ingest_removals(&GROUP, &[entry]).unwrap();
    lab.a.sync(&lab.relay);
    let row = lab.a.row_at(&GROUP, seq);
    assert_eq!((row.status, row.reason.as_str()), (2, UNVERIFIED));
    assert_eq!(lab.finds("late"), 0);
    assert_eq!(lab.count("app_messages WHERE archived=0 AND status=2"), 0);
}

/// Every column of every table of Alice's store that holds `word`.
fn places(lab: &Lab, word: &str) -> Vec<String> {
    lab.a.places(word)
}

/// A peer whose device list Alice does not have writes a message, which waits for that list, and an entry she cannot check
/// hides it. Answers the lab, the peer and the message's seq.
fn hidden_while_waiting() -> (Lab, RawPeer, u64) {
    let mut lab = lab();
    let mut peer = RawPeer::new(0xe5, 0xe6);
    peer.join_external(&mut lab.relay);
    let seq = peer.send(&mut lab.relay, "waiting zebra");
    lab.a.sync(&lab.relay);
    assert_eq!(lab.a.row_at(&GROUP, seq).reason, "E_DEVICE_LIST_STALE");
    let entry = lab.entry(1, seq, &lab.phone, |_| ());
    lab.a.core.ingest_removals(&GROUP, &[entry]).unwrap();
    assert_eq!(lab.a.row_at(&GROUP, seq).reason, UNVERIFIED);
    assert_eq!(
        places(&lab, "waiting zebra"),
        ["app_pending_history.envelope"]
    );
    (lab, peer, seq)
}

/// The peer's list arrives, and what waited for it is read.
fn list_arrives(lab: &mut Lab, peer: &RawPeer) {
    let list = peer.device_list_body();
    ingest_list_body(&mut lab.a, &lab.relay, peer.user, peer.device, &list);
    let leaf = lab.relay.leaf_of(peer.device);
    lab.a.core.revalidate_pending(&GROUP, leaf, 256).unwrap();
}

/// A message hidden while it waits for its sender's list is still hidden when the list arrives, and its text is kept.
#[test]
fn a_waiting_message_that_was_hidden_stays_hidden() {
    let (mut lab, peer, seq) = hidden_while_waiting();
    list_arrives(&mut lab, &peer);
    let row = lab.a.row_at(&GROUP, seq);
    assert_eq!((row.status, row.reason.as_str()), (2, UNVERIFIED));
    assert_eq!(lab.finds("waiting"), 0);
    assert_eq!(
        places(&lab, "waiting zebra"),
        ["app_removal_held.body", "app_removal_held.envelope"]
    );
}

/// The same message is then deleted for good, before the list arrives or after it: no table keeps its text.
#[test]
fn a_deletion_takes_the_waiting_copy_of_a_hidden_message() {
    for path in ["author", "verified", "instance"] {
        for list_first in [false, true] {
            let (mut lab, mut peer, seq) = hidden_while_waiting();
            if list_first {
                list_arrives(&mut lab, &peer);
            }
            match path {
                "author" => {
                    let delete =
                        fold_envelope([0x5c; 16], EnvelopeType::Delete, Some([0x5a; 16]), "");
                    peer.send_envelope(&mut lab.relay, &delete);
                    lab.a.sync(&lab.relay);
                }
                "verified" => {
                    let entry = lab.verified(2, seq);
                    lab.a.core.ingest_removals(&GROUP, &[entry]).unwrap();
                }
                _ => {
                    lab.a.core.message_deleted(&GROUP, seq).unwrap();
                }
            }
            if !list_first {
                list_arrives(&mut lab, &peer);
            }
            let what = format!("{path}, list first {list_first}");
            assert_eq!(lab.a.row_at(&GROUP, seq).status, 2, "{what}");
            assert!(
                places(&lab, "waiting zebra").is_empty(),
                "{what}: {:?}",
                places(&lab, "waiting zebra")
            );
        }
    }
}

/// A store of today's released client, which has neither table: it opens, keeps its verified removal, and reads on.
#[test]
fn an_older_store_opens_and_reads_past_an_unverified_entry() {
    let mut lab = lab();
    let entry = lab.verified(1, lab.seqs[1]);
    lab.a.core.ingest_removals(&GROUP, &[entry]).unwrap();
    {
        let c = lab.a.probe.lock().unwrap();
        c.execute_batch("DROP TABLE app_removal_unverified; DROP TABLE app_removal_held;")
            .unwrap();
    }
    lab.a = lab.a.reopen();
    let kept = lab.a.row_at(&GROUP, lab.seqs[1]);
    assert_eq!((kept.status, kept.reason.as_str()), (2, ""));
    assert_eq!(lab.a.core.ingest_removals(&GROUP, &[]).unwrap(), 1);
    let next = lab.entry(2, lab.seqs[0], &lab.phone, |_| ());
    assert_eq!(lab.a.core.ingest_removals(&GROUP, &[next]).unwrap(), 2);
    lab.hidden_and_kept(lab.seqs[0]);
}

/// What alpha.48 leaves of the author's delete of a hidden message: the delete's row, and nothing done.
fn older_client_took_a_delete(lab: &Lab) {
    lab.sql(
        "INSERT INTO app_messages(group_id,seq,epoch,recv_ts,status,sender_user,sender_device,msg_id,type,franking_tag,reply_to) \
         SELECT group_id,900,0,0,0,sender_user,?2,zeroblob(16),2,zeroblob(32),msg_id FROM app_messages WHERE seq=?1",
        params![lab.seqs[0] as i64, lab.a.device.as_slice()],
    );
}

#[test]
fn a_delete_an_older_client_stored_applies_at_the_next_open() {
    let mut lab = hidden();
    older_client_took_a_delete(&lab);
    lab.a = lab.a.reopen();
    // No text left, and the files of this account's own message are owed their delete.
    gone(&lab, "");
    assert_eq!(lab.count("app_removal_unverified"), 0);
}

/// Nothing else ends an unchecked removal at open. A later entry was perhaps refused on purpose: the list at hand vouches
/// for its signer, but the client could not learn whether a newer one does.
#[test]
fn a_hidden_message_stays_hidden_and_kept_at_open() {
    let mut lab = hidden();
    lab.a = lab.a.reopen();
    lab.hidden_and_kept(lab.seqs[0]);
    let entry = lab.verified(2, lab.seqs[0]);
    assert_eq!(
        lab.a.core.ingest_unchecked_removal(&GROUP, &entry).unwrap(),
        2
    );
    assert!(lab.a.core.removal_verifies(&GROUP, &entry).unwrap());
    lab.a = lab.a.reopen();
    lab.hidden_and_kept(lab.seqs[0]);
}
