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
const MODERATOR: &str = "E_REMOVED_BY_MODERATOR";
/// A device of the moderator that only the tests' lists name.
const PHONE: [u8; 16] = [0xb7; 16];

/// Alice, who wrote two messages with a file each (the first one edited), and Mod and Eir, moderators whose lists she holds.
struct Lab {
    relay: Relay,
    a: Core,
    m: RawPeer,
    eir: RawPeer,
    /// The two messages.
    seqs: [u64; 2],
    phone: SigningKey,
}

fn lab() -> Lab {
    let instance = Instance::generate();
    let mut relay = Relay::new(GROUP);
    let mut a = ready_core(0xa1, "alice");
    a.create_and_register(&mut relay, &instance);
    // Eir first: they send nothing, so they need not follow Mod's join.
    let mut eir = RawPeer::new(0xe1, 0xe2);
    eir.join_external(&mut relay);
    let mut m = RawPeer::new(0xb2, 0xb3);
    m.join_external(&mut relay);
    a.sync(&relay);
    for of in [&m, &eir] {
        ingest_list_body(&mut a, &relay, of.user, of.device, &of.device_list_body());
    }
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
        eir,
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

    /// Eir's removal of `seq`, whom Alice's device can check.
    fn verified(&self, revision: u64, seq: u64) -> RemovalFeedEntry {
        let proof = RemovalProof {
            request_id: MsgId::from_bytes([0x50 + revision as u8; 16]),
            actor_user: UserId::from_bytes(self.eir.user),
            actor_device: DeviceId::from_bytes(self.eir.device),
            community_id: CommunityId::from_bytes(COMMUNITY),
            group_id: MsgId::from_bytes(GROUP),
            target_seq: seq,
            expires: NOW + 29,
        };
        let preimage = proof.signature_preimage().expect("preimage");
        let signature = openmls_traits::signatures::Signer::sign(&self.eir.signer, &preimage);
        RemovalFeedEntry {
            revision,
            proof: proof.encode().expect("proof"),
            signature: signature.expect("sign").try_into().expect("64 bytes"),
            accepted_at: NOW + 1,
        }
    }

    /// Alice's own removal of `seq`, which no honest instance accepts for a message of hers.
    fn signed_by_alice(&mut self, revision: u64, seq: u64) -> RemovalFeedEntry {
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
        assert_eq!((other.status, other.reason.as_str()), (2, MODERATOR));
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
    assert_eq!(lab.a.row_at(&GROUP, lab.seqs[0]).reason, MODERATOR);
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
    gone(&lab, MODERATOR);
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
    gone(&lab, MODERATOR);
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
    assert_eq!((kept.status, kept.reason.as_str()), (2, MODERATOR));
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

/// The message at `seq` as its row, and as a reply to it, says who removed it.
fn who(lab: &Lab, seq: u64, reply: u64) -> (String, u64) {
    let row = lab.a.row_at(&GROUP, seq);
    assert_eq!(row.status, 2);
    let reply = lab.a.row_at(&GROUP, reply).reply.expect("a reply");
    (row.reason, reply.state)
}

/// The row, and the quote over a reply to it, say the same, for each of the three; and a verified removal stays one when
/// the author deletes the message afterwards.
#[test]
fn an_author_who_deletes_after_the_moderator_changes_nothing() {
    let mut lab = lab();
    let mut send = |id: u8, to: Option<u8>, body: &str| {
        let kind = EnvelopeType::Message;
        let env = fold_envelope([id; 16], kind, to.map(|to| [to; 16]), body);
        lab.m.send_envelope(&mut lab.relay, &env)
    };
    let seqs = [0x61, 0x62, 0x63].map(|id| send(id, None, "peer zebra"));
    let replies = [0x61, 0x62, 0x63].map(|to| send(to + 0x10, Some(to), "yes"));
    lab.a.sync(&lab.relay);
    let state = |lab: &Lab, n: usize| who(lab, seqs[n], replies[n]);
    let removed = lab.verified(1, seqs[0]);
    let hidden = lab.entry(2, seqs[1], &lab.phone, |_| ());
    let feed = [removed, hidden];
    lab.a.core.ingest_removals(&GROUP, &feed).unwrap();
    let delete = |lab: &mut Lab, id: u8| {
        let kind = EnvelopeType::Delete;
        let env = fold_envelope([id + 0x20; 16], kind, Some([id; 16]), "");
        lab.m.send_envelope(&mut lab.relay, &env);
        lab.a.sync(&lab.relay);
    };
    delete(&mut lab, 0x63);
    assert_eq!(state(&lab, 0), (MODERATOR.into(), 3));
    assert_eq!(state(&lab, 1), (UNVERIFIED.into(), 4));
    assert_eq!(state(&lab, 2), (String::new(), 2));
    delete(&mut lab, 0x61);
    delete(&mut lab, 0x62);
    assert_eq!(state(&lab, 0), (MODERATOR.into(), 3));
    assert_eq!(state(&lab, 1), (String::new(), 2));
    lab.a = lab.a.reopen();
    assert_eq!(state(&lab, 0), (MODERATOR.into(), 3));
    assert_eq!(state(&lab, 1), (String::new(), 2));
}

/// The other way round: the author deletes the message, and a moderator's removal comes after. A device that gets the two
/// in the other order says the same.
#[test]
fn a_checked_removal_after_the_authors_delete_names_the_moderator() {
    let mut lab = lab();
    let mut send = |id: u8, kind: EnvelopeType, to: Option<u8>, body: &str| {
        let env = fold_envelope([id; 16], kind, to.map(|to| [to; 16]), body);
        lab.m.send_envelope(&mut lab.relay, &env)
    };
    let seqs = [0x61, 0x62].map(|id| send(id, EnvelopeType::Message, None, "peer zebra"));
    let replies = [0x61, 0x62].map(|to| send(to + 0x10, EnvelopeType::Message, Some(to), "yes"));
    for id in [0x61, 0x62] {
        send(id + 0x20, EnvelopeType::Delete, Some(id), "");
    }
    lab.a.sync(&lab.relay);
    for n in 0..2 {
        assert_eq!(who(&lab, seqs[n], replies[n]), (String::new(), 2));
    }
    let removed = lab.verified(1, seqs[0]);
    let unchecked = lab.entry(2, seqs[1], &lab.phone, |_| ());
    let feed = [removed, unchecked];
    lab.a.core.ingest_removals(&GROUP, &feed).unwrap();
    for _ in 0..2 {
        assert_eq!(who(&lab, seqs[0], replies[0]), (MODERATOR.into(), 3));
        let (said, _) = who(&lab, seqs[1], replies[1]);
        assert_ne!(said, MODERATOR);
        lab.a = lab.a.reopen();
    }
}

/// The remover must rank above the author, so an entry that the author signed names no moderator. Nothing of the message is
/// left all the same, and a moderator's own entry after it names one.
#[test]
fn an_entry_that_the_author_signed_names_no_moderator() {
    let mut lab = lab();
    let seq = lab.seqs[0];
    let own = lab.signed_by_alice(1, seq);
    lab.a.core.ingest_removals(&GROUP, &[own]).unwrap();
    gone(&lab, "");
    lab.a = lab.a.reopen();
    gone(&lab, "");
    let moderators = lab.verified(2, seq);
    lab.a.core.ingest_removals(&GROUP, &[moderators]).unwrap();
    gone(&lab, MODERATOR);
}

/// A store from before a tombstone said whether its removal was checked, and who signed it: it names nobody. One that is not checked stays
/// so, and a second look at it that finds it good names the moderator.
#[test]
fn an_older_stores_tombstones_name_nobody() {
    let mut lab = lab();
    let removed = lab.verified(1, lab.seqs[1]);
    let unchecked = lab.entry(2, lab.seqs[0], &lab.phone, |_| ());
    let feed = [removed, unchecked];
    lab.a.core.ingest_removals(&GROUP, &feed).unwrap();
    assert_eq!(lab.a.row_at(&GROUP, lab.seqs[1]).reason, MODERATOR);
    {
        let c = lab.a.probe.lock().unwrap();
        let older = "ALTER TABLE app_removal_tombstones DROP COLUMN signer;
                     ALTER TABLE app_removal_tombstones DROP COLUMN verified;";
        c.execute_batch(older).unwrap();
    }
    for _ in 0..2 {
        lab.a = lab.a.reopen();
        let said = |seq| lab.a.row_at(&GROUP, seq).reason;
        assert_eq!(said(lab.seqs[1]), "");
        assert_eq!(said(lab.seqs[0]), UNVERIFIED);
    }
    let removed = lab.verified(3, lab.seqs[0]);
    lab.a.core.ingest_removals(&GROUP, &[removed]).unwrap();
    assert_eq!(lab.a.row_at(&GROUP, lab.seqs[0]).reason, MODERATOR);
    assert_eq!(lab.a.row_at(&GROUP, lab.seqs[1]).reason, "");
}

/// Looks again at what Mod signed, and answers how many entries that settled.
fn recheck(lab: &mut Lab) -> u64 {
    let user = lab.m.user;
    let (mut settled, mut after) = (0, Some(0));
    while let Some(from) = after {
        let page = lab.a.core.recheck_removals(&GROUP, &user, from, u64::MAX);
        let page = page.unwrap();
        settled += page.settled;
        after = page.next;
    }
    settled
}

/// The hidden message is as if no entry had named it: shown with its edit and its file, found, and in the archive's queue
/// as it was.
fn back(lab: &Lab) {
    let row = lab.a.row_at(&GROUP, lab.seqs[0]);
    assert_eq!((row.status, row.reason.as_str()), (0, ""));
    assert_eq!(row.body, EDITED);
    assert_eq!(lab.finds("finch"), 1);
    assert!(lab.a.core.attachment_get(&GROUP, lab.seqs[0], 0).is_ok());
    assert!(lab.purged().is_empty(), "no file is deleted");
    for table in [
        "app_removal_held",
        "app_removal_unverified",
        "app_removal_tombstones",
    ] {
        assert_eq!(lab.count(table), 0, "{table}");
    }
}

/// The signer's list arrives and vouches: the message is deleted as by any other removal, once.
#[test]
fn a_hidden_message_is_removed_once_its_entry_proves_valid() {
    let mut lab = lab();
    let entry = lab.entry(1, lab.seqs[0], &lab.phone, |_| ());
    lab.owe_evidence(&entry);
    lab.a
        .core
        .ingest_removals(&GROUP, std::slice::from_ref(&entry))
        .unwrap();
    lab.list_phone(&lab.phone, NOW, None);
    assert_eq!(recheck(&mut lab), 1);
    gone(&lab, MODERATOR);
    assert!(lab.evidence_settled(&entry));
    assert_eq!(lab.count("app_removal_unverified"), 0);
    assert_eq!(recheck(&mut lab), 0);
    lab.a = lab.a.reopen();
    gone(&lab, MODERATOR);
}

/// What proves that Mod did not sign it: the list names the phone, and the signature is not by its key. The message comes
/// back, and stays when the page is read again and the store is opened again.
#[test]
fn a_hidden_message_comes_back_once_its_entry_proves_invalid() {
    let other = SigningKey::from_bytes(&[0xc8; 32]);
    for (what, revoked) in [("a phone in use", None), ("a revoked one", Some(NOW + 1))] {
        let mut lab = lab();
        let before = lab.count("app_messages WHERE archived=0");
        let entry = lab.entry(1, lab.seqs[0], &other, |_| ());
        lab.owe_evidence(&entry);
        lab.a
            .core
            .ingest_removals(&GROUP, std::slice::from_ref(&entry))
            .unwrap();
        lab.hidden_and_kept(lab.seqs[0]);
        assert_eq!(recheck(&mut lab), 0, "{what}: no list names the phone yet");
        lab.list_phone(&lab.phone, NOW, revoked);
        assert_eq!(recheck(&mut lab), 1, "{what}");
        back(&lab);
        assert_eq!(lab.count("app_messages WHERE archived=0"), before, "{what}");
        assert!(!lab.evidence_settled(&entry), "{what}");
        assert_eq!(recheck(&mut lab), 0, "{what}: settled");
        assert_eq!(lab.a.core.ingest_removals(&GROUP, &[entry]), Ok(1));
        lab.a = lab.a.reopen();
        back(&lab);
        // The feed goes on, and a removal that can be checked still applies.
        let next = lab.verified(2, lab.seqs[0]);
        lab.a.core.ingest_removals(&GROUP, &[next]).unwrap();
        gone(&lab, MODERATOR);
    }
}

/// What a list does not settle: it says that the phone was added after the removal, or revoked before it. No one but the
/// phone can have signed it, the instance took it, and the times in a list are written unchecked: a rightful removal is
/// not undone, and nothing is wiped.
#[test]
fn an_entry_that_still_cannot_be_checked_stays_hidden() {
    let mut lab = hidden();
    for (added, revoked) in [
        (NOW + 2, None),
        (NOW, Some(NOW + 1)),
        (NOW - 9, Some(NOW - 1)),
    ] {
        lab.list_phone(&lab.phone, added, revoked);
        assert_eq!(recheck(&mut lab), 0, "{added} {revoked:?}");
        lab.hidden_and_kept(lab.seqs[0]);
    }
    // Nor does somebody else's list, or one of a person whose key is no longer pinned.
    lab.list_phone(&lab.phone, NOW, None);
    let alice = lab.a.user;
    let other = lab.a.core.recheck_removals(&GROUP, &alice, 0, 9).unwrap();
    assert_eq!((other.settled, other.next), (0, None));
    lab.sql(
        "DELETE FROM app_trust_pins WHERE user_id=?1",
        params![lab.m.user.as_slice()],
    );
    assert_eq!(recheck(&mut lab), 0);
    lab.hidden_and_kept(lab.seqs[0]);
}

/// A proof for another place or time that the phone did sign says nothing against Mod: the message stays hidden.
#[test]
fn a_good_signature_for_another_place_or_time_brings_nothing_back() {
    type Change = fn(&mut RemovalProof);
    let cases: [(&str, Change); 3] = [
        ("another group", |p| {
            p.group_id = MsgId::from_bytes(OTHER_GROUP);
        }),
        ("another community", |p| {
            p.community_id = CommunityId::from_bytes([0x99; 16]);
        }),
        ("out of time", |p| p.expires = NOW + 1),
    ];
    for (what, change) in cases {
        let mut lab = lab();
        let entry = lab.entry(1, lab.seqs[0], &lab.phone, change);
        lab.a.core.ingest_removals(&GROUP, &[entry]).unwrap();
        lab.list_phone(&lab.phone, NOW, None);
        assert_eq!(recheck(&mut lab), 0, "{what}");
        lab.hidden_and_kept(lab.seqs[0]);
    }
}

/// A list can drop a device instead of revoking it, and only the newest one is kept. So a device it does not name may have
/// been Mod's: nothing that a moderator removed comes back because their account went or was made anew.
#[test]
fn a_list_that_does_not_name_the_device_brings_nothing_back() {
    let other = SigningKey::from_bytes(&[0xc8; 32]);
    type Then = fn(&Lab, &SigningKey);
    let cases: [(&str, Then); 5] = [
        ("a device that no list ever named", |_, _| ()),
        ("the account was deleted, and no list is left", |lab, _| {
            lab.sql(
                "DELETE FROM app_device_lists WHERE user_id=?1",
                params![lab.m.user.as_slice()],
            );
        }),
        ("another root waits to be verified", |lab, key| {
            lab.list_phone(key, NOW, None);
            lab.sql(
                "UPDATE app_trust_pins SET changed_umk=zeroblob(32) WHERE user_id=?1",
                params![lab.m.user.as_slice()],
            );
        }),
        ("another root was verified", |lab, key| {
            lab.list_phone(key, NOW, None);
            lab.sql(
                "UPDATE app_trust_pins SET umk_pub=zeroblob(32) WHERE user_id=?1",
                params![lab.m.user.as_slice()],
            );
        }),
        ("a list that does not continue the known one", |lab, _| {
            let old: DeviceList = list_of(&lab.m.device_list_body());
            let seed = lab.m.user[0].wrapping_add(0x40);
            let skipped = sec_next(&old, Vec::new(), seed);
            let next = sec_next(&skipped, old.unsigned.entries.clone(), seed);
            lab.sql(
                "UPDATE app_device_lists SET version=3,list=?2 WHERE user_id=?1",
                params![lab.m.user.as_slice(), next.encode()],
            );
        }),
    ];
    for (what, then) in cases {
        let mut lab = hidden();
        then(&lab, &other);
        assert_eq!(recheck(&mut lab), 0, "{what}");
        lab.hidden_and_kept(lab.seqs[0]);
    }
}

/// One call judges one page and says where to go on, and never an entry past the one the caller read before it asked for
/// the list.
#[test]
fn a_second_look_goes_page_by_page_and_no_further_than_asked() {
    let other = SigningKey::from_bytes(&[0xc8; 32]);
    let mut lab = lab();
    let page: Vec<_> = (1..=300)
        .map(|revision| RemovalFeedEntry {
            revision,
            ..lab.entry(1, 10_000 + revision, &other, |_| ())
        })
        .collect();
    lab.a.core.ingest_removals(&GROUP, &page).unwrap();
    lab.list_phone(&lab.phone, NOW, None);
    let user = lab.m.user;
    let mut look = |after, upto| {
        let done = lab.a.core.recheck_removals(&GROUP, &user, after, upto);
        let done = done.unwrap();
        (done.settled, done.next)
    };
    assert_eq!(look(0, 2), (2, None));
    assert_eq!(look(2, 2), (0, None));
    // 298 are left.
    assert_eq!(look(0, 299), (256, Some(258)));
    assert_eq!(look(258, 299), (41, None));
    assert_eq!(look(0, u64::MAX), (1, None));
}

/// A newer list of Mod's is here that this device cannot anchor. The older one, which would vouch, settles nothing.
#[test]
fn a_list_older_than_the_newest_one_held_settles_nothing() {
    for revoked in [None, Some(NOW + 1)] {
        let mut lab = hidden();
        lab.list_phone(&lab.phone, NOW, revoked);
        lab.sql(
            "INSERT INTO app_removal_actor_lists(user_id,version,list,credential) \
             SELECT user_id,version,list,credential FROM app_device_lists WHERE user_id=?1",
            params![lab.m.user.as_slice()],
        );
        lab.sql(
            "UPDATE app_device_lists SET version=3,credential=NULL WHERE user_id=?1",
            params![lab.m.user.as_slice()],
        );
        assert_eq!(recheck(&mut lab), 0);
        lab.hidden_and_kept(lab.seqs[0]);
    }
}

/// Two entries hide one message. It comes back only when both prove invalid, and one that proves valid removes it,
/// whatever the other is.
#[test]
fn a_message_that_two_entries_hide_waits_for_both() {
    let other = SigningKey::from_bytes(&[0xc8; 32]);
    for good_first in [false, true] {
        let mut lab = lab();
        let seq = lab.seqs[0];
        let keys = if good_first {
            [&lab.phone, &other]
        } else {
            [&other, &lab.phone]
        };
        let page = [
            lab.entry(1, seq, keys[0], |_| ()),
            lab.entry(2, seq, keys[1], |_| ()),
        ];
        lab.a.core.ingest_removals(&GROUP, &page).unwrap();
        lab.list_phone(&lab.phone, NOW, None);
        assert_eq!(recheck(&mut lab), 2);
        gone(&lab, MODERATOR);
    }
    // The second entry is by a person whose list never comes.
    for unknown_first in [false, true] {
        let mut lab = lab();
        let (seq, stranger) = (lab.seqs[0], UserId::from_bytes([0x77; 16]));
        let mut entries = Vec::new();
        for revision in 1..=2 {
            let unknown = (revision == 1) == unknown_first;
            entries.push(lab.entry(revision, seq, &other, |p| {
                if unknown {
                    p.actor_user = stranger;
                }
            }));
        }
        lab.a.core.ingest_removals(&GROUP, &entries).unwrap();
        lab.list_phone(&lab.phone, NOW, None);
        assert_eq!(recheck(&mut lab), 1);
        lab.hidden_and_kept(seq);
        assert_eq!(
            recheck(&mut lab),
            0,
            "the settled entry is not judged again"
        );
        let owed = lab.a.core.unverified_removals(&GROUP, 0, 9).unwrap();
        assert_eq!(owed, [entries[usize::from(!unknown_first)].clone()]);
    }
}

/// What came while the message was hidden is there when it comes back: a later edit, and the message itself.
#[test]
fn what_came_while_a_message_was_hidden_comes_back_with_it() {
    let other = SigningKey::from_bytes(&[0xc8; 32]);
    let mut lab = lab();
    let seq = lab.m.send(&mut lab.relay, "peer zebra");
    let entry = lab.entry(1, seq, &other, |_| ());
    lab.a.core.ingest_removals(&GROUP, &[entry]).unwrap();
    lab.a.sync(&lab.relay);
    let edit = fold_envelope([0x5d; 16], EnvelopeType::Edit, Some([0x5a; 16]), PEER_EDIT);
    lab.m.send_envelope(&mut lab.relay, &edit);
    lab.a.sync(&lab.relay);
    assert_eq!(lab.a.row_at(&GROUP, seq).reason, UNVERIFIED);
    lab.list_phone(&lab.phone, NOW, None);
    assert_eq!(recheck(&mut lab), 1);
    let row = lab.a.row_at(&GROUP, seq);
    assert_eq!((row.status, row.body.as_str()), (0, PEER_EDIT));
    assert_eq!(holds(&lab, "peer zebra"), 1);
}

/// A message that was deleted for good while it was hidden does not come back with an entry that proves invalid.
#[test]
fn a_message_deleted_meanwhile_does_not_come_back() {
    let other = SigningKey::from_bytes(&[0xc8; 32]);
    let mut lab = lab();
    let seq = lab.seqs[0];
    let entry = lab.entry(1, seq, &other, |_| ());
    lab.a.core.ingest_removals(&GROUP, &[entry]).unwrap();
    lab.a.core.message_deleted(&GROUP, seq).unwrap();
    lab.list_phone(&lab.phone, NOW, None);
    assert_eq!(recheck(&mut lab), 1);
    gone(&lab, "");
}

/// A message hidden while it waited for its sender's list waits on when its entry proves invalid.
#[test]
fn a_waiting_message_waits_on() {
    let (mut lab, peer, seq) = hidden_while_waiting();
    let forged = SigningKey::from_bytes(&[0xc8; 32]);
    lab.list_phone(&forged, NOW, None);
    assert_eq!(recheck(&mut lab), 1);
    assert_eq!(lab.a.row_at(&GROUP, seq).reason, "E_DEVICE_LIST_STALE");
    list_arrives(&mut lab, &peer);
    let row = lab.a.row_at(&GROUP, seq);
    assert_eq!((row.status, row.body.as_str()), (0, "waiting zebra"));
}

/// More entries than one page holds.
#[test]
fn every_entry_of_the_person_is_looked_at() {
    let mut lab = lab();
    let page: Vec<_> = (1..=600)
        .map(|revision| RemovalFeedEntry {
            revision,
            ..lab.entry(1, 1000 + revision, &lab.phone, |_| ())
        })
        .collect();
    lab.a.core.ingest_removals(&GROUP, &page).unwrap();
    lab.list_phone(&lab.phone, NOW, None);
    assert_eq!(recheck(&mut lab), 600);
    assert_eq!(lab.count("app_removal_unverified"), 0);
    assert_eq!(lab.count("app_removal_tombstones"), 600);
}

/// Whether the message `msg`, which somebody says is at `seq`, was removed.
fn was_removed(lab: &Lab, seq: u64, msg: [u8; 16]) -> bool {
    lab.a.core.was_removed(&GROUP, seq, &msg).unwrap()
}

/// A message that was removed before this device stored it has no row that names it: the feed's entry tells. A row that
/// comes later and names its message speaks of that one alone.
#[test]
fn a_message_removed_before_it_was_stored_was_removed() {
    let named = [0x77; 16];
    for checked in [true, false] {
        let mut lab = lab();
        let seq = lab.m.send(&mut lab.relay, "late zebra");
        assert!(!was_removed(&lab, seq, named), "nothing is known of it yet");
        let entry = match checked {
            true => lab.verified(1, seq),
            false => lab.entry(1, seq, &lab.phone, |_| ()),
        };
        lab.a.core.ingest_removals(&GROUP, &[entry]).unwrap();
        assert!(was_removed(&lab, seq, named), "by the feed, {checked}");
        lab.a.sync(&lab.relay);
        let row = lab.a.row_at(&GROUP, seq);
        assert_eq!(row.status, 2);
        let id = row.msg_id.expect("its id");
        assert!(was_removed(&lab, seq, id), "by the row, {checked}");
        assert!(!was_removed(&lab, seq, named), "of another, {checked}");
    }
}

/// The instance serves a deleted message as deleted, whoever deleted it: nothing of it came here.
#[test]
fn a_message_served_as_deleted_was_removed() {
    let mut lab = lab();
    let seq = lab.m.send(&mut lab.relay, "late zebra");
    lab.relay.delete_message(seq);
    lab.a.sync(&lab.relay);
    assert_eq!(lab.count("app_removal_tombstones"), 0);
    assert!(was_removed(&lab, seq, [0x77; 16]));
}

/// The seq is the instance's word: a row that names another message says nothing of the one that was asked for.
#[test]
fn another_message_at_the_place_says_nothing() {
    let mut lab = lab();
    let [one, two] = lab.seqs;
    let id = lab.a.row_at(&GROUP, one).msg_id.expect("its id");
    assert!(!was_removed(&lab, one, id), "it is there");
    let entry = lab.verified(1, one);
    lab.a.core.ingest_removals(&GROUP, &[entry]).unwrap();
    assert!(was_removed(&lab, one, id));
    assert!(!was_removed(&lab, one, [0x77; 16]), "another was removed");
    assert!(!was_removed(&lab, two, [0x77; 16]));
    assert!(!was_removed(&lab, 9_999, id), "nothing is there");
    assert!(lab.a.core.was_removed(&[9; 16], one, &id).is_ok_and(|r| !r));
}
