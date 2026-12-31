// Native only, like tests/client_sync.rs: every test opens an in-memory SQLite connection.
#![cfg(not(target_arch = "wasm32"))]

//! Files that a moderator removed from a message (protocol/10 § Removing files of a message), as a device shows them.
//! The orders in which the entry and the copies of a message can come are in `src/client/file_removals.rs`.

mod client_support;
mod copies_support;

use client_support::*;
use copies_support::{restored_copy, shared_copy};
use dilla_core::bot::{FileRemovalProof, RemovalProof};
use dilla_core::client::RemovalFeedEntry;
use dilla_core::envelope::{Envelope, EnvelopeType, Preview};
use dilla_core::identity::{DeviceEntry, DeviceList, Tier};
use dilla_core::ids::{CommunityId, DeviceId, MsgId, UserId};
use ed25519_dalek::{Signer, SigningKey};
use rusqlite::params;

/// A device of the moderator that only the tests' lists name.
const PHONE: [u8; 16] = [0xb7; 16];
/// The files of the first message.
const ONE: u8 = 0x41;
const TWO: u8 = 0x42;

/// Alice, who reads, and Mod, who writes and moderates.
struct Lab {
    _instance: Instance,
    relay: Relay,
    a: Core,
    recovery_key: String,
    m: RawPeer,
    phone: SigningKey,
    /// Mod's message with two files, and their next one with the first of them.
    seqs: [u64; 2],
}

fn message(id: u8, body: &str, files: &[u8]) -> Envelope {
    let mut env = fold_envelope([id; 16], EnvelopeType::Message, None, body);
    env.attachments = files.iter().map(|n| attachment(*n)).collect();
    env
}

fn lab() -> Lab {
    let instance = Instance::generate();
    let mut relay = Relay::new(GROUP);
    let (mut a, recovery_key) = ready_core_with_key(0xa1, "alice");
    a.create_and_register(&mut relay, &instance);
    let mut m = RawPeer::new(0xe5, 0xe6);
    m.join_external(&mut relay);
    a.sync(&relay);
    ingest_list_body(&mut a, &relay, m.user, m.device, &m.device_list_body());
    let own = a.core.device_list_body().expect("her own list");
    let (user, device) = (a.user, a.device);
    ingest_list_body(&mut a, &relay, user, device, &own);
    let seqs = [
        m.send_envelope(&mut relay, &message(1, "zebra crossing", &[ONE, TWO])),
        m.send_envelope(&mut relay, &message(2, "another zebra", &[ONE])),
    ];
    a.sync(&relay);
    Lab {
        _instance: instance,
        relay,
        a,
        recovery_key,
        m,
        phone: SigningKey::from_bytes(&[0xc7; 32]),
        seqs,
    }
}

/// A lab whose Alice can check what Mod's phone signs.
fn checked() -> Lab {
    let lab = lab();
    lab.list_phone(&lab.a, &lab.phone, NOW, None);
    lab
}

impl Lab {
    /// The removal of `files` from the message at `seq`, signed with `key`, as `change` makes the proof.
    fn signed(
        &self,
        (revision, seq): (u64, u64),
        files: &[u8],
        key: &SigningKey,
        change: impl FnOnce(&mut FileRemovalProof),
    ) -> RemovalFeedEntry {
        let mut proof = FileRemovalProof {
            request_id: MsgId::from_bytes([0xd0 + revision as u8; 16]),
            actor_user: UserId::from_bytes(self.m.user),
            actor_device: DeviceId::from_bytes(PHONE),
            community_id: CommunityId::from_bytes(COMMUNITY),
            group_id: MsgId::from_bytes(GROUP),
            target_seq: seq,
            blob_ids: files.iter().map(|n| [*n; 32]).collect(),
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

    fn entry(&self, revision: u64, seq: u64, files: &[u8]) -> RemovalFeedEntry {
        self.signed((revision, seq), files, &self.phone, |_| ())
    }

    /// Mod's list with the phone, with these times.
    fn list_with(&self, dsk: &SigningKey, added_at: u64, revoked_at: Option<u64>) -> DeviceList {
        let old = list_of(&self.m.device_list_body());
        let mut entries = old.unsigned.entries.clone();
        entries.push(DeviceEntry {
            device_id: DeviceId::from_bytes(PHONE),
            dsk_pub: dsk.verifying_key().to_bytes(),
            tier: Tier::Native,
            added_at,
            revoked_at,
        });
        sec_next(&old, entries, self.m.user[0].wrapping_add(0x40))
    }

    /// `core`'s cached list of Mod names the phone too.
    fn list_phone(&self, core: &Core, dsk: &SigningKey, added_at: u64, revoked_at: Option<u64>) {
        sql(
            core,
            "UPDATE app_device_lists SET version=2,list=?2 WHERE user_id=?1",
            params![
                self.m.user.as_slice(),
                self.list_with(dsk, added_at, revoked_at).encode()
            ],
        );
    }

    fn ingest(&mut self, entries: &[RemovalFeedEntry]) -> u64 {
        let cursor = self.a.core.ingest_file_removals(&GROUP, entries).unwrap();
        assert_eq!(self.a.core.file_removals_cursor(&GROUP), Ok(cursor));
        cursor
    }
}

fn sql(core: &Core, statement: &str, values: &[&dyn rusqlite::ToSql]) {
    let changed = core.probe.lock().unwrap().execute(statement, values);
    assert!(changed.expect(statement) > 0, "{statement}");
}

fn count(core: &Core, what: &str) -> i64 {
    let c = core.probe.lock().unwrap();
    c.query_row(&format!("SELECT COUNT(*) FROM {what}"), [], |r| r.get(0))
        .expect(what)
}

/// How each file of the message at `seq` stands, held to what the timeline and `attachment_get` say of it: a removed one
/// gives nothing away and is refused.
fn files(core: &Core, seq: u64) -> Vec<u64> {
    let row = core.row_at(&GROUP, seq);
    for file in &row.attachments {
        let got = core.core.attachment_get(&GROUP, seq, file.index as u32);
        if file.removed == 0 {
            let whole = decode_attachment(&got.expect("a file that is there"));
            assert_eq!((&whole.name, whole.size), (&file.name, file.size));
            continue;
        }
        let refused = got.expect_err("a removed file");
        assert_eq!(refused.code, "E_FILE_REMOVED");
        let empty = AttachmentSummary {
            index: file.index,
            size: 0,
            mime: String::new(),
            w: None,
            h: None,
            has_thumb: 0,
            name: String::new(),
            removed: file.removed,
        };
        assert_eq!(*file, empty);
    }
    row.attachments.iter().map(|f| f.removed).collect()
}

fn finds(core: &Core, word: &str) -> usize {
    let page = core
        .core
        .search(0, Some(&CHANNEL), None, word, None, 10)
        .expect("search");
    search_page(&page).1.len()
}

fn stored(core: &Core, seq: u64) -> Vec<u8> {
    let c = core.probe.lock().unwrap();
    c.query_row(
        "SELECT envelope FROM app_messages WHERE seq=?1",
        [seq as i64],
        |r| r.get(0),
    )
    .expect("a stored envelope")
}

/// One of two files goes, in the message the entry names and in no other; the message itself stays, and so it is after the
/// store was closed and opened. No name of a file is ever in the search index.
#[test]
fn a_removed_file_is_marked_and_not_handed_out() {
    let mut lab = checked();
    let [one, two] = lab.seqs;
    assert_eq!(files(&lab.a, one), [0, 0]);
    let entry = lab.entry(1, one, &[ONE]);
    assert_eq!(lab.a.core.file_removal_verifies(&GROUP, &entry), Ok(true));
    assert_eq!(lab.ingest(&[entry]), 1);
    for reopened in [false, true] {
        if reopened {
            lab.a = lab.a.reopen();
        }
        assert_eq!(files(&lab.a, one), [1, 0]);
        assert_eq!(files(&lab.a, two), [0]);
        assert_eq!(lab.a.row_at(&GROUP, one).body, "zebra crossing");
        assert_eq!(finds(&lab.a, "zebra"), 2);
        for word in ["file", "41", "png"] {
            assert_eq!(finds(&lab.a, word), 0, "{word}");
        }
        assert!(
            lab.a
                .core
                .unverified_file_removals(&GROUP, 0, 9)
                .unwrap()
                .is_empty()
        );
    }
}

/// A message of somebody else's with the same id and the same file keeps it, also when the entry names a file that its
/// target never had.
#[test]
fn a_mark_never_reaches_another_persons_file() {
    let mut lab = checked();
    let mut eve = RawPeer::new(0xb4, 0xb5);
    eve.join_external(&mut lab.relay);
    lab.a.sync(&lab.relay);
    ingest_list_body(
        &mut lab.a,
        &lab.relay,
        eve.user,
        eve.device,
        &eve.device_list_body(),
    );
    let hers = eve.send_envelope(&mut lab.relay, &message(1, "hers", &[ONE, 0x51]));
    lab.a.sync(&lab.relay);
    assert_eq!(files(&lab.a, hers), [0, 0]);
    lab.ingest(&[lab.entry(1, lab.seqs[0], &[ONE, 0x51])]);
    assert_eq!(files(&lab.a, lab.seqs[0]), [1, 0]);
    assert_eq!(files(&lab.a, hers), [0, 0]);
}

/// The other rows of the message, before and after the one that the entry names.
#[test]
fn a_repeat_loses_its_file_too() {
    for named in 0..3 {
        let mut lab = checked();
        let mut seqs = vec![lab.seqs[0]];
        for _ in 0..2 {
            let again = message(1, "zebra crossing", &[ONE, TWO]);
            seqs.push(lab.m.send_envelope(&mut lab.relay, &again));
        }
        lab.ingest(&[lab.entry(1, seqs[named], &[TWO])]);
        lab.a.sync(&lab.relay);
        for seq in seqs {
            assert_eq!(files(&lab.a, seq), [0, 1], "{named}");
        }
        assert_eq!(files(&lab.a, lab.seqs[1]), [0]);
    }
}

/// `entry` cannot be checked: its file is hidden and nothing else happens, whatever is asked again.
fn only_hides(lab: &mut Lab, entry: &RemovalFeedEntry) {
    let seq = lab.seqs[0];
    let before = stored(&lab.a, seq);
    assert_eq!(lab.a.core.file_removal_verifies(&GROUP, entry), Ok(false));
    for _ in 0..2 {
        assert_eq!(lab.ingest(std::slice::from_ref(entry)), 1);
        assert_eq!(files(&lab.a, seq), [2, 0]);
        assert_eq!(stored(&lab.a, seq), before);
        let copies = [[ONE; 32], [TWO; 32]];
        assert!(
            lab.a
                .core
                .removed_copies(&GROUP, &copies)
                .unwrap()
                .is_empty()
        );
        let owed = lab.a.core.unverified_file_removals(&GROUP, 0, 9).unwrap();
        assert_eq!(owed, std::slice::from_ref(entry));
    }
}

/// Every reason for which this device cannot check an entry, each alone.
#[test]
fn an_entry_with_any_fault_of_its_signer_only_hides() {
    type Fault = fn(&mut Lab) -> RemovalFeedEntry;
    let faults: [(&str, Fault); 10] = [
        ("no pinned user key", |lab| {
            sql(
                &lab.a,
                "DELETE FROM app_trust_pins WHERE user_id=?1",
                params![lab.m.user.as_slice()],
            );
            lab.entry(1, lab.seqs[0], &[ONE])
        }),
        ("an unlisted device", |lab| {
            lab.signed((1, lab.seqs[0]), &[ONE], &lab.phone, |p| {
                p.actor_device = DeviceId::from_bytes([0xb9; 16]);
            })
        }),
        ("another key", |lab| {
            let key = SigningKey::from_bytes(&[0xc8; 32]);
            lab.signed((1, lab.seqs[0]), &[ONE], &key, |_| ())
        }),
        ("a device added later", |lab| {
            lab.list_phone(&lab.a, &lab.phone, NOW + 2, None);
            lab.entry(1, lab.seqs[0], &[ONE])
        }),
        ("a device revoked before", |lab| {
            lab.list_phone(&lab.a, &lab.phone, NOW, Some(NOW + 1));
            lab.entry(1, lab.seqs[0], &[ONE])
        }),
        ("another group", |lab| {
            lab.signed((1, lab.seqs[0]), &[ONE], &lab.phone, |p| {
                p.group_id = MsgId::from_bytes(OTHER_GROUP);
            })
        }),
        ("another community", |lab| {
            lab.signed((1, lab.seqs[0]), &[ONE], &lab.phone, |p| {
                p.community_id = CommunityId::from_bytes([0x99; 16]);
            })
        }),
        ("accepted at the expiry", |lab| {
            lab.signed((1, lab.seqs[0]), &[ONE], &lab.phone, |p| {
                p.expires = NOW + 1;
            })
        }),
        ("accepted before the window", |lab| {
            lab.signed((1, lab.seqs[0]), &[ONE], &lab.phone, |p| {
                p.expires = NOW + 32;
            })
        }),
        ("the text of a message removal", |lab| {
            let mut entry = lab.entry(1, lab.seqs[0], &[ONE]);
            let text = [b"dilla moderation removal v1".as_slice(), &entry.proof].concat();
            entry.signature = lab.phone.sign(&text).to_bytes();
            entry
        }),
    ];
    for (what, fault) in faults {
        println!("{what}");
        let mut lab = checked();
        let entry = fault(&mut lab);
        only_hides(&mut lab, &entry);
    }
}

/// The signer's list comes later: until it says so, nothing applies, and then the same entry applies in full.
#[test]
fn an_unchecked_entry_hides_and_wipes_nothing() {
    let mut lab = lab();
    let entry = lab.entry(1, lab.seqs[0], &[ONE]);
    only_hides(&mut lab, &entry);

    // A list by which the device was revoked before the entry settles nothing.
    lab.list_phone(&lab.a, &lab.phone, NOW, Some(NOW + 1));
    only_hides(&mut lab, &entry);

    lab.list_phone(&lab.a, &lab.phone, NOW, None);
    // Nor does an entry the caller could not ask the list for, or a changed one that verifies.
    assert_eq!(
        lab.a.core.ingest_unchecked_file_removal(&GROUP, &entry),
        Ok(1)
    );
    assert_eq!(files(&lab.a, lab.seqs[0]), [2, 0]);
    let changed = lab.entry(1, lab.seqs[0], &[ONE, TWO]);
    let refused = lab.a.core.ingest_file_removals(&GROUP, &[changed]);
    assert_eq!(code(refused), "E_CORE_INPUT");
    assert_eq!(files(&lab.a, lab.seqs[0]), [2, 0]);

    assert_eq!(lab.ingest(std::slice::from_ref(&entry)), 1);
    assert_eq!(files(&lab.a, lab.seqs[0]), [1, 0]);
    let owed = lab.a.core.unverified_file_removals(&GROUP, 0, 9).unwrap();
    assert!(owed.is_empty());
    // A list that disowns the entry later takes nothing back.
    lab.list_phone(&lab.a, &lab.phone, NOW, Some(NOW + 1));
    assert_eq!(lab.ingest(&[entry]), 1);
    assert_eq!(files(&lab.a, lab.seqs[0]), [1, 0]);
}

/// A verified entry for a file outweighs one that could not be checked, whichever is read first.
#[test]
fn a_verified_entry_outweighs_an_unchecked_one() {
    for verified_first in [false, true] {
        let mut lab = checked();
        let other = SigningKey::from_bytes(&[0xc8; 32]);
        let revisions = if verified_first { (1, 2) } else { (2, 1) };
        let good = lab.entry(revisions.0, lab.seqs[0], &[ONE]);
        let forged = lab.signed((revisions.1, lab.seqs[0]), &[ONE, TWO], &other, |_| ());
        let mut page = [good, forged];
        page.sort_by_key(|e| e.revision);
        lab.ingest(&page);
        assert_eq!(files(&lab.a, lab.seqs[0]), [1, 2]);
    }
}

#[test]
fn unchecked_entries_come_in_pages() {
    let mut lab = lab();
    let page: Vec<_> = (1..=3)
        .map(|n| lab.entry(n, lab.seqs[0], &[ONE + n as u8]))
        .collect();
    assert_eq!(lab.ingest(&page), 3);
    let owed = |after, limit| {
        let found = lab
            .a
            .core
            .unverified_file_removals(&GROUP, after, limit)
            .unwrap();
        found.iter().map(|e| e.revision).collect::<Vec<_>>()
    };
    assert_eq!(owed(0, 2), [1, 2]);
    assert_eq!(owed(2, 2), [3]);
    assert!(owed(u64::MAX, 2).is_empty());
}

/// A list read for one entry of this feed serves the check of it, as in the message feed.
#[test]
fn the_signers_newer_list_is_read_for_an_entry() {
    let mut lab = lab();
    let entry = lab.entry(1, lab.seqs[0], &[ONE]);
    let core = &lab.a.core;
    assert_eq!(
        core.file_removal_actor_history_version(&GROUP, &entry),
        Ok(1)
    );
    let old = list_of(&lab.m.device_list_body());
    let newer = lab.list_with(&lab.phone, NOW, None);
    let elsewhere = lab.signed((1, lab.seqs[0]), &[ONE], &lab.phone, |p| {
        p.group_id = MsgId::from_bytes(OTHER_GROUP);
    });
    let history = sec_history(&[&old, &newer]);
    let core = &mut lab.a.core;
    let refused =
        core.refresh_file_removal_actor_history(&GROUP, &elsewhere, &history, &newer.encode());
    assert_eq!(code(refused), "E_CORE_INPUT");
    let version =
        core.refresh_file_removal_actor_history(&GROUP, &entry, &history, &newer.encode());
    assert_eq!(version, Ok(2));
    assert_eq!(core.file_removal_verifies(&GROUP, &entry), Ok(true));
}

/// A page the feed itself gets wrong stores nothing, not even the good entry before the fault.
#[test]
fn a_feed_that_does_not_hold_together_stores_nothing() {
    type Fault = fn(&Lab, &mut RemovalFeedEntry);
    let faults: [(&str, Fault); 8] = [
        ("a cut proof", |_, e| e.proof.truncate(20)),
        ("a trailing byte", |_, e| e.proof.push(0)),
        ("a message removal's proof", |lab, e| {
            let proof = RemovalProof {
                request_id: MsgId::from_bytes([1; 16]),
                actor_user: UserId::from_bytes(lab.m.user),
                actor_device: DeviceId::from_bytes(PHONE),
                community_id: CommunityId::from_bytes(COMMUNITY),
                group_id: MsgId::from_bytes(GROUP),
                target_seq: lab.seqs[0],
                expires: NOW + 30,
            };
            e.proof = proof.encode().unwrap();
        }),
        ("a gap", |_, e| e.revision = 3),
        ("a step back", |_, e| e.revision = 1),
        ("revision zero", |_, e| e.revision = 0),
        ("no acceptance time", |_, e| e.accepted_at = 0),
        ("a time out of range", |_, e| e.accepted_at = 1 << 63),
    ];
    for (what, fault) in faults {
        let mut lab = checked();
        let good = lab.entry(1, lab.seqs[0], &[ONE]);
        let mut bad = lab.entry(2, lab.seqs[0], &[TWO]);
        fault(&lab, &mut bad);
        let refused = lab.a.core.ingest_file_removals(&GROUP, &[good, bad]);
        assert_eq!(code(refused), "E_CORE_INPUT", "{what}");
        assert_eq!(lab.ingest(&[]), 0, "{what}");
        assert_eq!(files(&lab.a, lab.seqs[0]), [0, 0], "{what}");
    }
}

/// A revision says the same whenever it is served: any part of it changed is a fault of the feed, and the page's next
/// entry is not taken either.
#[test]
fn a_revision_served_again_with_other_content_is_refused() {
    type Change = fn(&Lab, &mut RemovalFeedEntry);
    let changes: [(&str, Change); 4] = [
        ("the files", |lab, e| {
            e.proof = lab.entry(1, lab.seqs[0], &[TWO]).proof;
        }),
        ("the message", |lab, e| {
            e.proof = lab.entry(1, lab.seqs[1], &[ONE]).proof;
        }),
        ("the signature", |_, e| e.signature[0] ^= 1),
        ("the time", |_, e| e.accepted_at += 1),
    ];
    for (what, change) in changes {
        let mut lab = checked();
        let entry = lab.entry(1, lab.seqs[0], &[ONE]);
        lab.ingest(std::slice::from_ref(&entry));
        let mut changed = entry.clone();
        change(&lab, &mut changed);
        let next = lab.entry(2, lab.seqs[0], &[TWO]);
        let refused = lab.a.core.ingest_file_removals(&GROUP, &[changed, next]);
        assert_eq!(code(refused), "E_CORE_INPUT", "{what}");
        assert_eq!(lab.ingest(&[entry]), 1, "{what}");
        assert_eq!(files(&lab.a, lab.seqs[0]), [1, 0], "{what}");
    }
}

/// Only the one page for its own group is taken: an entry another group's feed served is that group's.
#[test]
fn an_unknown_group_has_no_feed() {
    let mut lab = checked();
    let entry = lab.entry(1, lab.seqs[0], &[ONE]);
    let refused = lab.a.core.ingest_file_removals(&OTHER_GROUP, &[entry]);
    assert_eq!(code(refused), "E_CORE_NOT_FOUND");
    assert_eq!(lab.a.core.file_removals_cursor(&OTHER_GROUP), Ok(0));
    assert_eq!(files(&lab.a, lab.seqs[0]), [0, 0]);
}

/// The first entry of the message feed: Alice removes the message at `seq` whole.
fn alices_removal(lab: &mut Lab, seq: u64) -> RemovalFeedEntry {
    let signed = lab
        .a
        .core
        .sign_removal(&[0x51; 16], &GROUP, seq, NOW + 29, NOW)
        .expect("sign");
    let (proof, signature) = dilla_core::cbor::decode_strict(&signed, |d| {
        d.array(2)?;
        Ok((d.bytes()?.to_vec(), d.bytes_exact::<64>()?))
    })
    .unwrap();
    RemovalFeedEntry {
        revision: 1,
        proof,
        signature,
        accepted_at: NOW + 1,
    }
}

/// This device signs a removal that members can check, for the files in the proof's order whatever order it was asked in.
#[test]
fn a_signed_file_removal_verifies() {
    let mut lab = checked();
    let seq = lab.seqs[0];
    let mut sign = |id: u8, files: &[[u8; 32]], now: u64| {
        let core = &mut lab.a.core;
        core.sign_file_removal(&[id; 16], &GROUP, seq, files, now + 29, now)
    };
    let refused = |r: Result<Vec<u8>, _>| code(r.map(|_| 0));
    assert_eq!(refused(sign(0, &[[ONE; 32]], NOW)), "E_CORE_INPUT");
    assert_eq!(refused(sign(1, &[], NOW)), "E_CORE_INPUT");
    assert_eq!(refused(sign(1, &[[ONE; 32]], 1)), "E_REMOVAL_CLOCK");
    let signed = sign(1, &[[TWO; 32], [ONE; 32], [TWO; 32]], NOW).expect("signed");
    let (proof, signature) = dilla_core::cbor::decode_strict(&signed, |d| {
        d.array(2)?;
        Ok((d.bytes()?.to_vec(), d.bytes_exact::<64>()?))
    })
    .unwrap();
    let entry = RemovalFeedEntry {
        revision: 1,
        proof,
        signature,
        accepted_at: NOW + 1,
    };
    assert_eq!(lab.a.core.file_removal_verifies(&GROUP, &entry), Ok(true));
    lab.ingest(&[entry]);
    assert_eq!(files(&lab.a, seq), [1, 1]);
}

/// The two feeds share their reader and nothing they store.
#[test]
fn the_message_cursor_does_not_move() {
    let mut lab = checked();
    lab.ingest(&[lab.entry(1, lab.seqs[0], &[ONE])]);
    lab.ingest(&[lab.entry(2, lab.seqs[0], &[TWO])]);
    assert_eq!(lab.a.core.ingest_removals(&GROUP, &[]), Ok(0));
    for table in [
        "app_removal_cursor",
        "app_removal_entries",
        "app_removal_tombstones",
        "app_removal_unverified",
    ] {
        assert_eq!(count(&lab.a, table), 0, "{table}");
    }
    let second = lab.seqs[1];
    let removal = alices_removal(&mut lab, second);
    assert_eq!(lab.a.core.ingest_removals(&GROUP, &[removal]), Ok(1));
    assert_eq!(lab.a.core.file_removals_cursor(&GROUP), Ok(2));
    assert_eq!(files(&lab.a, lab.seqs[0]), [1, 1]);
}

/// What a report hands over is what it was, whether the entry could be checked or not.
#[test]
fn a_message_with_a_removed_file_can_still_be_reported() {
    for listed in [false, true] {
        let mut lab = if listed { checked() } else { lab() };
        let mut env = message(3, "https://example.org/a", &[0x61]);
        env.previews = vec![Preview {
            url: "https://example.org/a".to_owned(),
            title: "a page".to_owned(),
            description: String::new(),
            image: None,
        }];
        let linked = lab.m.send_envelope(&mut lab.relay, &env);
        lab.a.sync(&lab.relay);
        let bodies = |lab: &Lab| {
            [lab.seqs[0], linked].map(|seq| lab.a.core.report_bodies(&GROUP, seq).unwrap().bodies)
        };
        let before = bodies(&lab);
        let page = [
            lab.entry(1, lab.seqs[0], &[ONE, TWO]),
            lab.entry(2, linked, &[0x61]),
        ];
        lab.ingest(&page);
        let how = if listed { 1 } else { 2 };
        assert_eq!(files(&lab.a, linked), [how]);
        assert_eq!(lab.a.row_at(&GROUP, linked).previews.len(), 1);
        assert_eq!(bodies(&lab), before);
    }
}

/// Fetched copies go with the last shown message that has the file, and wait for the message as the mark does.
#[test]
fn the_copies_of_a_file_go_when_no_shown_message_has_it() {
    let held = [[ONE; 32], [TWO; 32], [0x77; 32]];
    let mut lab = checked();
    let [one, two] = lab.seqs;
    let late = two + 1;
    lab.ingest(&[lab.entry(1, one, &[ONE, TWO]), lab.entry(2, late, &[0x77])]);
    let gone = |lab: &Lab| lab.a.core.removed_copies(&GROUP, &held).unwrap();
    assert_eq!(
        gone(&lab),
        [[TWO; 32]],
        "the next message still has the first"
    );
    lab.ingest(&[lab.entry(3, two, &[ONE])]);
    assert_eq!(gone(&lab), [[ONE; 32], [TWO; 32]]);
    let seq = lab
        .m
        .send_envelope(&mut lab.relay, &message(3, "late", &[0x77]));
    assert_eq!(seq, late);
    lab.a.sync(&lab.relay);
    assert_eq!(gone(&lab), held);
    lab.m
        .send_envelope(&mut lab.relay, &message(4, "sent again", &[ONE]));
    lab.a.sync(&lab.relay);
    assert_eq!(gone(&lab), held[1..], "a new message is a new file");
}

/// An entry that could not be checked wipes no copy, not even when no message shows the file any more.
#[test]
fn an_unchecked_entry_wipes_no_copy_of_a_message_that_is_gone() {
    for listed in [false, true] {
        let mut lab = if listed { checked() } else { lab() };
        lab.ingest(&[lab.entry(1, lab.seqs[0], &[TWO])]);
        let first = lab.seqs[0];
        let removal = alices_removal(&mut lab, first);
        assert_eq!(lab.a.core.ingest_removals(&GROUP, &[removal]), Ok(1));
        assert_eq!(lab.a.row_at(&GROUP, lab.seqs[0]).status, 2);
        let gone = lab.a.core.removed_copies(&GROUP, &[[TWO; 32]]).unwrap();
        assert_eq!(gone.len(), usize::from(listed));
    }
}

/// Copies from the archive and from a member are marked as live rows are, whether they or the entries come first. What
/// this device hands on is the original envelope, so the reader checks its commitment and marks the file itself.
#[test]
fn restored_and_shared_copies_lose_the_file_too() {
    for shared in [false, true] {
        for marked_first in [false, true] {
            let what = format!("shared {shared} marked first {marked_first}");
            let mut lab = checked();
            let page = [lab.entry(1, lab.seqs[0], &[ONE])];
            if marked_first {
                lab.ingest(&page);
            }
            let before = stored(&lab.a, lab.seqs[0]);
            let mut other = if shared {
                shared_copy(&mut lab.relay, &mut lab.a, &lab.m, &lab.seqs)
            } else {
                restored_copy(&mut lab.relay, &mut lab.a, &lab.recovery_key)
            };
            assert_eq!(
                other.row_at(&GROUP, lab.seqs[0]).provenance,
                1 + u64::from(shared)
            );
            assert_eq!(stored(&other, lab.seqs[0]), before, "{what}");
            // The copy's own reader takes the feed. An account's new device may trust no list of Mod yet.
            other.core.ingest_file_removals(&GROUP, &page).unwrap();
            let marks = files(&other, lab.seqs[0]);
            assert!(marks[0] != 0 && marks[1] == 0, "{what}: {marks:?}");
            assert_eq!(files(&other, lab.seqs[1]), [0], "{what}");
        }
    }
}

/// A store of today's released client has none of the tables.
#[test]
fn an_older_store_gains_the_tables() {
    let mut lab = checked();
    let schema = |core: &Core| -> Vec<u8> {
        let c = core.probe.lock().unwrap();
        c.query_row("SELECT v FROM app_meta WHERE k='schema'", [], |r| r.get(0))
            .unwrap()
    };
    let version = schema(&lab.a);
    lab.a
        .probe
        .lock()
        .unwrap()
        .execute_batch(
            "DROP TABLE app_file_removals; DROP TABLE app_file_removal_entries; DROP TABLE app_file_removal_cursor; DROP TABLE app_file_removal_queue;",
        )
        .unwrap();
    lab.a = lab.a.reopen();
    assert_eq!(schema(&lab.a), version, "an older client still opens it");
    assert_eq!(files(&lab.a, lab.seqs[0]), [0, 0]);
    lab.ingest(&[lab.entry(1, lab.seqs[0], &[ONE])]);
    assert_eq!(files(&lab.a, lab.seqs[0]), [1, 0]);
}

/// The marks and the cursor go together with the group's messages, so the feed is read again from its start.
#[test]
fn a_discarded_group_forgets_its_removed_files() {
    let instance = Instance::generate();
    let mut a = ready_core(0xa1, "alice");
    a.core
        .group_create(
            &GROUP,
            Some(&COMMUNITY),
            &CHANNEL,
            POLICY,
            &instance.public(),
        )
        .expect("create");
    for group in [GROUP, OTHER_GROUP] {
        for row in [
            "app_file_removal_cursor(group_id,revision) VALUES(?1,1)",
            "app_file_removal_entries(group_id,revision,seq,proof,signature,accepted_at) VALUES(?1,1,1,x'01',zeroblob(64),1)",
            "app_file_removals(group_id,blob_id,target_seq,revision,verified) VALUES(?1,zeroblob(32),1,1,1)",
            "app_file_removal_queue(group_id,seq,blob_id,tries_from) VALUES(?1,1,zeroblob(32),1)",
        ] {
            sql(&a, &format!("INSERT INTO {row}"), params![group.as_slice()]);
        }
    }
    a.core.group_discard(&GROUP).expect("discard");
    assert_eq!(a.core.file_removals_cursor(&GROUP), Ok(0));
    assert_eq!(a.core.file_removals_cursor(&OTHER_GROUP), Ok(1));
    for table in [
        "app_file_removal_entries",
        "app_file_removals",
        "app_file_removal_queue",
    ] {
        assert_eq!(count(&a, table), 1, "{table}: only the other group's");
    }
}

/// Alice signs the removal of the whole message at `seq`, as her client keeps it until the instance answers.
fn prepare(lab: &mut Lab, id: u8, seq: u64) -> RemovalFeedEntry {
    let signed = lab
        .a
        .core
        .prepare_manual_removal_evidence(
            &[id; 16],
            &[id + 1; 16],
            &COMMUNITY,
            &GROUP,
            &CHANNEL,
            &[1; 16],
            seq,
            Some("reviewed"),
            NOW,
            NOW + 30,
            NOW + 5,
        )
        .expect("prepared");
    let (proof, signature) = dilla_core::cbor::decode_strict(&signed, |d| {
        d.array(2)?;
        Ok((d.bytes()?.to_vec(), d.bytes_exact::<64>()?))
    })
    .unwrap();
    RemovalFeedEntry {
        revision: 1,
        proof,
        signature,
        accepted_at: NOW + 1,
    }
}

/// The queue at `now`: each message's seq and the first byte of its files.
fn queue(lab: &mut Lab, now: u64) -> Vec<(u64, Vec<u8>)> {
    let rows = lab.a.core.files_to_remove(now).expect("the queue");
    assert!(rows.iter().all(|r| r.group_id == GROUP));
    rows.iter()
        .map(|r| (r.seq, r.files.iter().map(|f| f[0]).collect()))
        .collect()
}

/// The instance's word that the message is gone may come before its answer to the removal, and the feed may bring the
/// answer instead. Each way the files are due, once the removal is accepted.
#[test]
fn a_removed_messages_files_are_queued() {
    for (gone_first, by_feed) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut lab = checked();
        let seq = lab.seqs[0];
        let entry = prepare(&mut lab, 0x51, seq);
        if gone_first {
            lab.a.core.message_deleted(&GROUP, seq).unwrap();
        }
        assert_eq!(queue(&mut lab, NOW), [], "not accepted yet");
        if by_feed {
            lab.a.core.ingest_removals(&GROUP, &[entry]).unwrap();
        } else {
            let core = &mut lab.a.core;
            core.mark_manual_removal_accepted(&[0x51; 16]).unwrap();
        }
        // The next message shows the first file until it goes.
        let due = [(seq, vec![TWO])];
        assert_eq!(queue(&mut lab, NOW), due, "{gone_first} {by_feed}");
        lab.a = lab.a.reopen();
        assert_eq!(queue(&mut lab, NOW), due);
        let next = lab.seqs[1];
        lab.a.core.message_deleted(&GROUP, next).unwrap();
        assert_eq!(queue(&mut lab, NOW), [(seq, vec![ONE, TWO])]);
        // One is done, then the other.
        for (done, left) in [(ONE, vec![(seq, vec![TWO])]), (TWO, Vec::new())] {
            let core = &mut lab.a.core;
            core.files_removed(&GROUP, seq, &[[done; 32]]).unwrap();
            assert_eq!(queue(&mut lab, NOW), left);
        }
        assert_eq!(count(&lab.a, "app_file_removal_queue"), 0);
    }
}

/// A removal that the instance refused takes no file, also when somebody else removed the message.
#[test]
fn a_refused_removal_queues_nothing() {
    let mut lab = checked();
    let seq = lab.seqs[0];
    prepare(&mut lab, 0x51, seq);
    lab.a.core.message_deleted(&GROUP, seq).unwrap();
    assert_eq!(queue(&mut lab, NOW), []);
    assert_eq!(count(&lab.a, "app_file_removal_queue"), 2, "it may land");
    lab.a.core.reject_manual_removal(&[0x51; 16], NOW).unwrap();
    assert_eq!(queue(&mut lab, NOW), []);
    assert_eq!(count(&lab.a, "app_file_removal_queue"), 0);
}

/// The instance has one copy of a file for the channel. What another message of the same person shows waits for that one. A
/// message of anybody else holds nothing back: only an app that is not ours names another person's file.
#[test]
fn a_file_that_another_message_shows_is_not_asked_for() {
    let mut lab = checked();
    let mut eve = RawPeer::new(0xb4, 0xb5);
    eve.join_external(&mut lab.relay);
    lab.a.sync(&lab.relay);
    let list = eve.device_list_body();
    ingest_list_body(&mut lab.a, &lab.relay, eve.user, eve.device, &list);
    let hers = eve.send_envelope(&mut lab.relay, &message(9, "hers", &[TWO, 0x51]));
    lab.a.sync(&lab.relay);
    let [first, next] = lab.seqs;
    let elsewhere = |lab: &Lab, seq: u64, file: u8| {
        let core = &lab.a.core;
        core.file_shown_elsewhere(&GROUP, seq, &[file; 32]).unwrap()
    };
    for (seq, file, shown) in [
        (first, ONE, true),
        (next, ONE, true),
        (first, TWO, false),
        (hers, TWO, false),
        (hers, 0x51, false),
        (first, 0x77, false),
    ] {
        assert_eq!(elsewhere(&lab, seq, file), shown, "{seq} {file:x}");
    }
    prepare(&mut lab, 0x51, first);
    let core = &mut lab.a.core;
    core.mark_manual_removal_accepted(&[0x51; 16]).unwrap();
    let due = [(first, vec![TWO])];
    assert_eq!(queue(&mut lab, NOW), due, "hers does not count");
    let core = &mut lab.a.core;
    core.files_removed(&GROUP, first, &[[TWO; 32]]).unwrap();
    assert_eq!(queue(&mut lab, NOW), []);
    assert_eq!(count(&lab.a, "app_file_removal_queue"), 1, "one waits");
    let held = |lab: &Lab, seq| lab.a.core.files_held(&GROUP, seq).unwrap();
    assert!(held(&lab, first) && !held(&lab, next) && !held(&lab, 99));

    // An entry removed it from the next message. One that could not be checked would not count.
    lab.ingest(&[lab.entry(1, next, &[ONE])]);
    assert_eq!(queue(&mut lab, NOW), [(first, vec![ONE])]);
    assert!(!elsewhere(&lab, first, ONE));
    assert!(!held(&lab, first), "it is asked for now");
    let core = &mut lab.a.core;
    core.files_removed(&GROUP, first, &[[ONE; 32]]).unwrap();
    assert_eq!(core.files_removed(&GROUP, 99, &[[ONE; 32]]), Ok(()));
    assert_eq!(queue(&mut lab, NOW), []);
    assert_eq!(count(&lab.a, "app_file_removal_queue"), 0);
}

/// Nobody holds a file past its removal by leaving a second message up for a week: the seven days start when the last
/// message that shows it is gone, also when this app was closed meanwhile.
#[test]
fn the_seven_days_start_when_nothing_holds_the_file() {
    const DAY: u64 = 24 * 60 * 60;
    let mut lab = checked();
    let [first, next] = lab.seqs;
    prepare(&mut lab, 0x51, first);
    let core = &mut lab.a.core;
    core.mark_manual_removal_accepted(&[0x51; 16]).unwrap();
    // The other file has its own seven days.
    assert_eq!(queue(&mut lab, NOW + 7 * DAY), [(first, vec![TWO])]);
    for days in [8, 30] {
        assert_eq!(queue(&mut lab, NOW + days * DAY), []);
        assert_eq!(count(&lab.a, "app_file_removal_queue"), 1, "{days}");
        lab.a = lab.a.reopen();
    }
    lab.a.core.message_deleted(&GROUP, next).unwrap();
    let due = [(first, vec![ONE])];
    let gone = NOW + 60 * DAY;
    assert_eq!(queue(&mut lab, gone), due);
    assert_eq!(queue(&mut lab, gone + 7 * DAY), due);
    assert_eq!(queue(&mut lab, gone + 7 * DAY + 1), []);
    assert_eq!(count(&lab.a, "app_file_removal_queue"), 0);
}

/// A message that an unverified removal only hides may come back, with its files.
#[test]
fn a_hidden_message_keeps_its_file() {
    let mut lab = lab();
    let [first, next] = lab.seqs;
    let hides = alices_removal(&mut lab, next);
    let core = &mut lab.a.core;
    core.ingest_unchecked_removal(&GROUP, &hides).unwrap();
    assert_eq!(lab.a.row_at(&GROUP, next).status, 2);
    let shown = lab.a.core.file_shown_elsewhere(&GROUP, first, &[ONE; 32]);
    assert_eq!(shown, Ok(true));
    prepare(&mut lab, 0x61, first);
    let core = &mut lab.a.core;
    core.mark_manual_removal_accepted(&[0x61; 16]).unwrap();
    assert_eq!(queue(&mut lab, NOW), [(first, vec![TWO])]);
}

/// A removal takes one row of a message that is stored twice. The files that the other row still shows stay. The removal of
/// one file takes it from both, so there the other row does not count.
#[test]
fn the_files_of_a_shown_repeat_stay() {
    let mut lab = checked();
    let again = message(1, "zebra crossing", &[ONE, TWO]);
    let seqs = [lab.seqs[0], lab.m.send_envelope(&mut lab.relay, &again)];
    lab.a.sync(&lab.relay);
    let next = lab.seqs[1];
    lab.a.core.message_deleted(&GROUP, next).unwrap();
    for seq in seqs {
        let shown = lab.a.core.file_shown_elsewhere(&GROUP, seq, &[TWO; 32]);
        assert_eq!(shown, Ok(false));
    }
    let mut remove = |id: u8, seq: u64| {
        prepare(&mut lab, id, seq);
        let core = &mut lab.a.core;
        core.mark_manual_removal_accepted(&[id; 16]).unwrap();
        core.message_deleted(&GROUP, seq).unwrap();
        queue(&mut lab, NOW)
    };
    assert_eq!(remove(0x51, seqs[0]), []);
    let both = seqs.map(|seq| (seq, vec![ONE, TWO]));
    assert_eq!(remove(0x61, seqs[1]), both, "the first waited");
}

#[test]
fn what_was_asked_for_in_vain_is_dropped_after_seven_days() {
    const DAY: u64 = 24 * 60 * 60;
    let mut lab = checked();
    let seq = lab.seqs[0];
    prepare(&mut lab, 0x51, seq);
    let core = &mut lab.a.core;
    core.mark_manual_removal_accepted(&[0x51; 16]).unwrap();
    assert_eq!(queue(&mut lab, NOW + 7 * DAY).len(), 1);
    assert_eq!(queue(&mut lab, NOW + 7 * DAY + 1), []);
    assert_eq!(queue(&mut lab, NOW), [], "for good");
}

/// Neither a proof, nor an entry, nor a refusal names a person, a file or a place.
#[test]
fn nothing_printed_names_what_was_removed() {
    let mut lab = checked();
    let entry = lab.entry(1, lab.seqs[0], &[ONE, TWO]);
    let proof = FileRemovalProof::decode(&entry.proof).unwrap();
    assert_eq!(format!("{proof:?}"), "FileRemovalProof { files: 2 }");
    assert_eq!(format!("{entry:?}"), "RemovalFeedEntry { revision: 1, .. }");
    lab.ingest(&[entry]);
    let refused = lab.a.core.attachment_get(&GROUP, lab.seqs[0], 0);
    assert_eq!(refused.unwrap_err().to_string(), "E_FILE_REMOVED");
}

/// The second look for files goes by the rule of messages: an entry that proves valid applies in full,
/// one that proves invalid hides nothing any more, and one that still cannot be checked stays.
#[test]
fn a_second_look_settles_file_removals() {
    let mut lab = lab();
    let other = SigningKey::from_bytes(&[0xc8; 32]);
    let [first, second] = lab.seqs;
    let page = [
        lab.entry(1, first, &[ONE]),
        lab.signed((2, first), &[TWO], &other, |_| ()),
        lab.signed((3, second), &[ONE], &other, |p| {
            p.actor_device = DeviceId::from_bytes([0xb8; 16]);
        }),
    ];
    lab.ingest(&page);
    let mods = lab.m.user;
    let look = |lab: &mut Lab| {
        let core = &mut lab.a.core;
        let done = core.recheck_file_removals(&GROUP, &mods, 0, 9).unwrap();
        assert_eq!(done.next, None);
        done.settled
    };
    assert_eq!(files(&lab.a, first), [2, 2]);
    assert_eq!(look(&mut lab), 0, "no list names the phone yet");
    // The phone signed the first, whatever the list says of when it was Mod's.
    lab.list_phone(&lab.a, &lab.phone, NOW + 2, None);
    assert_eq!(look(&mut lab), 1, "only the other key is settled");
    lab.list_phone(&lab.a, &lab.phone, NOW - 9, Some(NOW - 1));
    assert_eq!(look(&mut lab), 0, "revoked by then");
    assert_eq!(files(&lab.a, first), [2, 0]);
    lab.list_phone(&lab.a, &lab.phone, NOW, None);
    for settled in [1, 0] {
        assert_eq!(look(&mut lab), settled);
        assert_eq!(files(&lab.a, first), [1, 0]);
        assert_eq!(files(&lab.a, second), [2], "a device not listed");
        lab.ingest(&page[..2]);
        let owed = lab.a.core.unverified_file_removals(&GROUP, 0, 9).unwrap();
        assert_eq!(owed, [page[2].clone()]);
    }
}
