// Native only: every test opens an in-memory SQLite connection.
#![cfg(not(target_arch = "wasm32"))]

//! Part C wave 4: new-member history. Task 22: the history envelope (type 7, upload class 2) and
//! the DM history opt-in (type 8, class 1) are accepted from the group but never shown, counted,
//! searched, folded or archived; the latest opt-in per member is what counts. Every peer row is a
//! real MLS application message. Task 23: the sharer builds a capped, depth-bounded bundle from
//! its store and queues the type 7 that points at it. Task 24: the joiner opens the bundle and
//! imports only the entries that match the instance's fingerprint rows, as shared history.

mod archive_support;
mod client_support;

use archive_support::archives;
use client_support::*;
use dilla_core::attachment::open_blob;
use dilla_core::bot::RemovalProof;
use dilla_core::cbor::{Encoder, decode_strict};
use dilla_core::client::ClientCore;
use dilla_core::client::RemovalFeedEntry;
use dilla_core::envelope::{Attachment, Envelope, EnvelopeType, HISTORY_MIME, HistoryBody};
use dilla_core::identity::DeviceList;
use dilla_core::ids::{CommunityId, DeviceId, MsgId, UserId};

/// "me" (alice, 0xa1) created and registered GROUP; the raw peer (user 0xe5, device 0xe6) joined
/// by external commit at seq 1; me applied it and ingested the peer's device list.
fn start() -> (Instance, Relay, Core, RawPeer) {
    start_with(RawPeer::new(0xe5, 0xe6), None)
}

/// The users `attest` stores attestations for: alice and the joiner (bob, 0xb2) as people.
const PEOPLE: [[u8; 16]; 2] = [[0xa1; 16], [0xb2; 16]];

/// Stores the instance's attestations in `me`: alice and bob as people, `peer` of `peer_kind`.
fn attest(me: &mut Core, peer: &[u8; 16], peer_kind: u8) {
    for (user, kind) in PEOPLE.iter().map(|u| (u, 0)).chain([(peer, peer_kind)]) {
        me.core
            .account_kind_ingest(user, &account_kind_attestation(user, kind))
            .expect("attested");
    }
}

/// `start` with `peer` for the raw peer; with `peer_kind`, me first stores the attestations
/// (`attest`).
fn start_with(mut peer: RawPeer, peer_kind: Option<u8>) -> (Instance, Relay, Core, RawPeer) {
    let instance = Instance::generate();
    let mut relay = Relay::new(GROUP);
    let mut me = ready_core(0xa1, "alice");
    if let Some(kind) = peer_kind {
        attest(&mut me, &peer.user, kind);
    }
    me.create_and_register(&mut relay, &instance);
    assert_eq!(peer.join_external(&mut relay), 1);
    me.sync(&relay);
    ingest_list_body(
        &mut me,
        &relay,
        peer.user,
        peer.device,
        &peer.device_list_body(),
    );
    (instance, relay, me, peer)
}

fn history_envelope(msg: u8, joiner_device: [u8; 16]) -> Envelope {
    Envelope {
        v: 1,
        msg_id: MsgId::from_bytes([msg; 16]),
        kind: EnvelopeType::History,
        thread_id: None,
        reply_to: None,
        body: HistoryBody {
            request_id: [0x0a; 16],
            joiner_device,
            group_id: GROUP,
            lo_seq: 2,
            hi_seq: 40,
            entries: 17,
        }
        .to_body(),
        attachments: vec![Attachment {
            blob_id: [0x0d; 32],
            key: [0x0e; 32],
            nonce: [0x0f; 12],
            size: 4_096,
            mime: HISTORY_MIME.to_owned(),
            w: None,
            h: None,
            thumb: None,
            name: String::new(),
        }],
        previews: Vec::new(),
        k_f: [0x06; 32],
    }
}

fn opt_in(msg: u8, on: bool) -> Envelope {
    let mut env = fold_envelope([msg; 16], EnvelopeType::HistoryOptIn, None, "");
    env.body = if on { "on" } else { "off" }.to_owned();
    env
}

/// Uploads `env` from `peer` with the upload class a wave-4 host relays; answers its seq.
fn post(peer: &mut RawPeer, relay: &mut Relay, env: &Envelope, class: u64) -> u64 {
    let seq = peer.send_envelope(relay, env);
    relay.messages.last_mut().expect("the upload").class = Some(class);
    seq
}

fn mine(me: &Core) -> Activity {
    activity(&me.core)
        .into_iter()
        .find(|a| a.group_id == GROUP)
        .expect("the group's activity row")
}

/// `(status, reason, type)` of the stored row at `seq`.
fn stored(me: &Core, seq: u64) -> (i64, String, Option<i64>) {
    me.probe
        .lock()
        .expect("lock")
        .query_row(
            "SELECT status, reason, type FROM app_messages WHERE group_id = ?1 AND seq = ?2",
            rusqlite::params![GROUP.as_slice(), seq as i64],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .expect("a stored row")
}

fn mention_count(me: &Core) -> usize {
    let bytes = me.core.mentions(0, &[0; 16], 0, 50).expect("mentions");
    decode_strict(&bytes, |d| {
        let n = d.array_len()?;
        for _ in 0..n {
            d.skip()?;
        }
        Ok(n)
    })
    .expect("mentions shape")
}

fn search_hits(me: &Core, query: &str) -> usize {
    let found = me.core.search(2, None, None, query, None, 50);
    search_page(&found.expect("search")).1.len()
}

/// `[[user_id, on, seq]]`, in user order. `on` is the uint 1 or 0: the core's CBOR subset has no
/// booleans (`cbor/mod.rs`).
fn opt_ins(me: &Core) -> Vec<([u8; 16], bool, u64)> {
    let bytes = me.core.history_opt_ins(&GROUP).expect("history_opt_ins");
    decode_strict(&bytes, |d| {
        let n = d.array_len()?;
        let mut rows = Vec::with_capacity(n);
        for _ in 0..n {
            d.array(3)?;
            let user = d.bytes_exact::<16>()?;
            let on = match d.uint()? {
                0 => false,
                1 => true,
                _ => panic!("on is 0 or 1"),
            };
            rows.push((user, on, d.uint()?));
        }
        Ok(rows)
    })
    .expect("history_opt_ins shape")
}

/// Review Focus 4: a member who receives a type 7 (and a type 8) sees nothing of either: no row in
/// the timeline, nothing unread, no mention, no search hit, and its body never reaches the index.
#[test]
fn a_history_envelope_is_invisible_to_old_members() {
    let (_i, mut relay, mut me, mut peer) = start();
    let h = post(
        &mut peer,
        &mut relay,
        &history_envelope(0x71, [0xb0; 16]),
        2,
    );
    let o = post(&mut peer, &mut relay, &opt_in(0x72, true), 1);
    me.sync(&relay);

    // Both were accepted (readable, typed), not dropped as a lie or an unreadable row.
    assert_eq!(stored(&me, h), (0, String::new(), Some(7)));
    assert_eq!(stored(&me, o), (0, String::new(), Some(8)));
    assert!(
        me.timeline(&GROUP).iter().all(|r| r.seq != h && r.seq != o),
        "neither shows in the timeline"
    );
    let a = mine(&me);
    assert_eq!((a.unread, a.mentions, a.last_seq), (0, 0, 0));
    assert_eq!(mention_count(&me), 0);
    assert_eq!(search_hits(&me, "v1"), 0);
    assert_eq!(search_hits(&me, "on"), 0);
    let indexed: i64 = me
        .probe
        .lock()
        .expect("lock")
        .query_row("SELECT COUNT(*) FROM app_search_rows", [], |r| r.get(0))
        .expect("search rows");
    assert_eq!(indexed, 0);

    // A fold naming either one finds no target: an edit, a reaction and a pin change nothing.
    let edit = fold_envelope([0x73; 16], EnvelopeType::Edit, Some([0x71; 16]), "x");
    post(&mut peer, &mut relay, &edit, 1);
    let pin = fold_envelope([0x74; 16], EnvelopeType::Pin, Some([0x72; 16]), "");
    post(&mut peer, &mut relay, &pin, 1);
    me.sync(&relay);
    assert!(me.timeline(&GROUP).is_empty(), "nothing shows");
    let pins = me.core.pins(&GROUP).expect("pins");
    assert_eq!(pins, vec![0x80], "nothing is pinned");
}

/// A type 7 whose sender's signed list has not arrived waits unreadable, as any row does, but
/// shows no "cannot be read" placeholder: it would be a history envelope made visible.
#[test]
fn a_held_history_envelope_shows_no_placeholder() {
    let (_i, mut relay, mut me, mut peer) = start();
    let mut late = RawPeer::new(0xc5, 0xc6);
    let join = late.join_external(&mut relay);
    peer.apply_commit(&relay, join);
    me.sync(&relay);
    let h = post(
        &mut late,
        &mut relay,
        &history_envelope(0x75, [0xb0; 16]),
        2,
    );
    let o = post(&mut late, &mut relay, &opt_in(0x76, true), 1);
    let m = post(
        &mut late,
        &mut relay,
        &fold_envelope([0x77; 16], EnvelopeType::Message, None, "post"),
        0,
    );
    me.sync(&relay);
    assert_eq!(stored(&me, h).0, 1, "held for the sender's list");
    assert_eq!(
        me.timeline(&GROUP)
            .iter()
            .map(|r| r.seq)
            .collect::<Vec<_>>(),
        vec![m],
        "the held post keeps its placeholder; the held type 7 and type 8 show nothing"
    );
    assert_eq!(stored(&me, o).0, 1);

    // The signed list releases all three; the history rows stay out of sight.
    ingest_list_body(
        &mut me,
        &relay,
        late.user,
        late.device,
        &late.device_list_body(),
    );
    assert_eq!(
        me.core
            .revalidate_pending(&GROUP, relay.leaf_of(late.device), 256)
            .expect("revalidate_pending"),
        3,
        "all three are released"
    );
    assert_eq!(stored(&me, h), (0, String::new(), Some(7)));
    assert_eq!(stored(&me, o), (0, String::new(), Some(8)));
    let shown = me.timeline(&GROUP);
    assert_eq!(shown.iter().map(|r| r.seq).collect::<Vec<_>>(), vec![m]);
    assert_eq!(shown[0].status, 0);
    assert_eq!(opt_ins(&me), vec![(late.user, true, o)]);
}

/// Class 2 is a history envelope's alone: a post or an opt-in declared class 2, or a history
/// envelope declared class 0 or 1, is the host lying and is dropped like any class lie.
#[test]
fn a_class_two_row_that_is_not_type_seven_is_dropped() {
    let (_i, mut relay, mut me, mut peer) = start();
    let post_two = post(
        &mut peer,
        &mut relay,
        &fold_envelope([0x81; 16], EnvelopeType::Message, None, "class two post"),
        2,
    );
    let opt_two = post(&mut peer, &mut relay, &opt_in(0x82, true), 2);
    let history_one = post(
        &mut peer,
        &mut relay,
        &history_envelope(0x83, [0xb0; 16]),
        1,
    );
    let history_zero = post(
        &mut peer,
        &mut relay,
        &history_envelope(0x84, [0xb0; 16]),
        0,
    );
    let fine = post(
        &mut peer,
        &mut relay,
        &history_envelope(0x85, [0xb0; 16]),
        2,
    );
    me.sync(&relay);
    for seq in [post_two, opt_two, history_one, history_zero] {
        assert_eq!(
            stored(&me, seq),
            (1, "E_CLASS_MISMATCH".to_owned(), Some(255)),
            "seq {seq}"
        );
    }
    assert_eq!(stored(&me, fine), (0, String::new(), Some(7)));
    assert!(me.timeline(&GROUP).is_empty());
    assert_eq!(opt_ins(&me), vec![], "a dropped opt-in never counts");
    assert_eq!(mine(&me).unread, 0);
}

/// The latest type 8 per member, by seq, is that member's opt-in. A deleted latest one reads as
/// off (fail closed): a server that deletes a withdrawal cannot revive an earlier "on".
#[test]
fn the_latest_opt_in_per_member_wins() {
    let (_i, mut relay, mut me, mut peer) = start();
    let mut other = RawPeer::new(0xc5, 0xc6);
    let join = other.join_external(&mut relay);
    peer.apply_commit(&relay, join);
    me.sync(&relay);
    ingest_list_body(
        &mut me,
        &relay,
        other.user,
        other.device,
        &other.device_list_body(),
    );
    assert_eq!(opt_ins(&me), vec![]);

    post(&mut peer, &mut relay, &opt_in(0x91, true), 1);
    let other_on = post(&mut other, &mut relay, &opt_in(0x92, true), 1);
    let peer_off = post(&mut peer, &mut relay, &opt_in(0x93, false), 1);
    me.sync(&relay);
    let mut want = vec![(peer.user, false, peer_off), (other.user, true, other_on)];
    want.sort();
    assert_eq!(opt_ins(&me), want);

    let peer_on = post(&mut peer, &mut relay, &opt_in(0x94, true), 1);
    me.sync(&relay);
    let mut want = vec![(peer.user, true, peer_on), (other.user, true, other_on)];
    want.sort();
    assert_eq!(opt_ins(&me), want);

    // The host deletes the peer's latest "on": the peer is off, never back to an older state.
    relay.delete_message(peer_on);
    me.core
        .message_deleted(&GROUP, peer_on)
        .expect("message_deleted");
    let mut want = vec![(peer.user, false, peer_on), (other.user, true, other_on)];
    want.sort();
    assert_eq!(opt_ins(&me), want);

    // Another group's opt-ins are not this group's; an unknown group is not found.
    assert_eq!(
        code(me.core.history_opt_ins(&[0x5e; 16])),
        "E_CORE_NOT_FOUND"
    );
}

/// The archive backs up what a member reads. A type 7 (a bundle key for one joiner, expiring in
/// 30 days) and a type 8 (an opt-in, which a restored copy must never stand in for) are not
/// archived: the pending size is the post's alone.
#[test]
fn history_and_opt_in_rows_are_never_archived() {
    let (_i, mut relay, mut me, mut peer) = start();
    post(
        &mut peer,
        &mut relay,
        &fold_envelope([0xa1; 16], EnvelopeType::Message, None, "keep me"),
        0,
    );
    me.sync(&relay);
    let post_only = me.core.archive_pending_bytes().expect("pending");
    assert!(post_only > 0);
    post(
        &mut peer,
        &mut relay,
        &history_envelope(0xa2, [0xb0; 16]),
        2,
    );
    post(&mut peer, &mut relay, &opt_in(0xa3, true), 1);
    me.sync(&relay);
    assert_eq!(me.core.archive_pending_bytes().expect("pending"), post_only);
}

// --- Fix round 1 (R70): the opt-in fails closed, and refused history rows stay hidden. ---

/// Bob (user 0xb2, device 0xb3, SSK seed 0xf2) is listed by v1; his second device 0xd4 (same UMK
/// and SSK) joined the group but is listed only by `v2`, which me has not ingested: its rows are
/// held for the list until `v2` arrives.
fn two_devices() -> (
    Instance,
    Relay,
    Core,
    RawPeer,
    RawPeer,
    DeviceList,
    DeviceList,
) {
    let instance = Instance::generate();
    let mut relay = Relay::new(GROUP);
    let mut me = ready_core(0xa1, "alice");
    me.create_and_register(&mut relay, &instance);
    let mut bob = RawPeer::new(0xb2, 0xb3);
    bob.join_external(&mut relay);
    me.sync(&relay);
    let body = bob.device_list_body();
    ingest_list_body(&mut me, &relay, bob.user, bob.device, &body);
    let blob = decode_strict(&body, |d| {
        d.array(4)?;
        d.uint()?;
        let blob = d.bytes()?.to_vec();
        d.skip()?;
        d.skip()?;
        Ok(blob)
    })
    .expect("list body");
    let v1 = DeviceList::decode(&blob).expect("v1");
    let mut second = RawPeer::new_with_keys(0xb2, 0xd4, 0xb2, 0xf2);
    let join = second.join_external(&mut relay);
    bob.apply_commit(&relay, join);
    me.sync(&relay);
    let v2 = sec_next(
        &v1,
        vec![v1.unsigned.entries[0].clone(), sec_entry(&second)],
        0xf2,
    );
    (instance, relay, me, bob, second, v1, v2)
}

/// Ingests `lists` and releases the second device's held rows; answers how many were released.
fn release(
    me: &mut Core,
    relay: &Relay,
    bob: &RawPeer,
    second: &RawPeer,
    lists: &[&DeviceList],
) -> u32 {
    sec_ingest(me, relay, &bob.user, second.device, lists);
    me.core
        .revalidate_pending(&GROUP, relay.leaf_of(second.device), 256)
        .expect("revalidate_pending")
}

/// Review 1: a withdrawal later retracted (its device dropped from the list) still reads as off;
/// the earlier "on" from the user's other device never counts again.
#[test]
fn a_retracted_withdrawal_reads_as_off() {
    let (_i, mut relay, mut me, mut bob, mut second, v1, v2) = two_devices();
    sec_ingest(&mut me, &relay, &bob.user, second.device, &[&v1, &v2]);
    post(&mut second, &mut relay, &opt_in(0xb1, true), 1);
    let off = post(&mut bob, &mut relay, &opt_in(0xb2, false), 1);
    me.sync(&relay);
    assert_eq!(opt_ins(&me), vec![(bob.user, false, off)]);

    // v3 drops 0xb3, so every row it signed is retracted.
    let v3 = sec_next(&v2, vec![sec_entry(&second)], 0xf2);
    sec_ingest(&mut me, &relay, &bob.user, second.device, &[&v2, &v3]);
    let (status, _, ty) = stored(&me, off);
    assert_eq!((status, ty), (1, Some(8)), "retracted, its type kept");
    assert_eq!(opt_ins(&me), vec![(bob.user, false, off)]);
}

/// Review 2: a withdrawal held for its device's signed list reads as off while held (its user is
/// the held row's claimed user) and after release.
#[test]
fn a_held_withdrawal_reads_as_off() {
    let (_i, mut relay, mut me, mut bob, mut second, v1, v2) = two_devices();
    post(&mut bob, &mut relay, &opt_in(0xb3, true), 1);
    let off = post(&mut second, &mut relay, &opt_in(0xb4, false), 1);
    me.sync(&relay);
    assert_eq!(stored(&me, off).0, 1, "held for the list");
    assert_eq!(opt_ins(&me), vec![(bob.user, false, off)]);
    assert_eq!(release(&mut me, &relay, &bob, &second, &[&v1, &v2]), 1);
    assert_eq!(stored(&me, off), (0, String::new(), Some(8)));
    assert_eq!(opt_ins(&me), vec![(bob.user, false, off)]);
}

/// Review 2, the reverse: a held "on" is not yet an "on"; it counts once released.
#[test]
fn a_held_opt_in_counts_only_once_released() {
    let (_i, mut relay, mut me, mut bob, mut second, v1, v2) = two_devices();
    post(&mut bob, &mut relay, &opt_in(0xb5, false), 1);
    let on = post(&mut second, &mut relay, &opt_in(0xb6, true), 1);
    me.sync(&relay);
    assert_eq!(opt_ins(&me), vec![(bob.user, false, on)]);
    assert_eq!(release(&mut me, &relay, &bob, &second, &[&v1, &v2]), 1);
    assert_eq!(opt_ins(&me), vec![(bob.user, true, on)]);
}

/// Review 3: a withdrawal the host relays at the wrong class is dropped without its type; the
/// member's earlier "on" no longer counts.
#[test]
fn a_class_lie_after_an_on_reads_as_off() {
    let (_i, mut relay, mut me, mut peer) = start();
    let on = post(&mut peer, &mut relay, &opt_in(0xc1, true), 1);
    me.sync(&relay);
    assert_eq!(opt_ins(&me), vec![(peer.user, true, on)]);
    let lie = post(&mut peer, &mut relay, &opt_in(0xc2, false), 2);
    me.sync(&relay);
    assert_eq!(stored(&me, lie).2, Some(255));
    assert_eq!(opt_ins(&me), vec![(peer.user, false, on)]);
}

/// A row whose type this device cannot know, uploaded by `peer`: 0 the host deleted before this
/// device synced it, 1 a corrupted blob, 2 an uploader the host lies about. Answers its seq.
fn undecidable(peer: &mut RawPeer, relay: &mut Relay, msg: u8, kind: usize) -> u64 {
    let env = fold_envelope([msg; 16], EnvelopeType::Message, None, "unknowable");
    let seq = post(peer, relay, &env, 0);
    match kind {
        0 => relay.delete_message(seq),
        1 => {
            let row = relay.messages.last_mut().expect("the row");
            let blob = row.blob.as_mut().expect("a blob");
            let last = blob.len() - 1;
            blob[last] ^= 0x01;
        }
        _ => relay.messages.last_mut().expect("the row").uploader = [0x99; 16],
    }
    seq
}

/// Review 4: a row of unknowable type after a member's "on" may have been that member's
/// withdrawal, so the "on" no longer counts (fail closed; R70). A fresh "on" after it counts
/// again: on, off, on.
#[test]
fn an_undecidable_row_after_an_on_reads_as_off() {
    let (_i, mut relay, mut me, mut peer) = start();
    for (kind, name) in ["deleted unseen", "corrupt", "lied uploader"]
        .into_iter()
        .enumerate()
    {
        let on = post(&mut peer, &mut relay, &opt_in(0xd0 + kind as u8, true), 1);
        me.sync(&relay);
        assert_eq!(opt_ins(&me), vec![(peer.user, true, on)], "{name}: on");
        let row = undecidable(&mut peer, &mut relay, 0xe0 + kind as u8, kind);
        me.sync(&relay);
        let (status, _, ty) = stored(&me, row);
        assert!(status == 1 || status == 2, "{name}: unreadable");
        assert_eq!(ty, None, "{name}: untyped");
        assert_eq!(opt_ins(&me), vec![(peer.user, false, on)], "{name}: off");
    }
}

/// Review 5, the control: the same rows before the "on" change nothing; the rule is ordered.
#[test]
fn an_undecidable_row_before_the_on_changes_nothing() {
    let (_i, mut relay, mut me, mut peer) = start();
    for kind in 0..3 {
        undecidable(&mut peer, &mut relay, 0xe0 + kind as u8, kind);
    }
    let on = post(&mut peer, &mut relay, &opt_in(0xd9, true), 1);
    me.sync(&relay);
    assert_eq!(opt_ins(&me), vec![(peer.user, true, on)]);
}

/// Review Minor 1: a decrypted type 7 or 8 refused as a sender mismatch keeps its type, so it never
/// shows a "cannot be read" row; a post refused alike does. A mis-attributed opt-in is no one's.
#[test]
fn a_mis_attributed_history_envelope_shows_no_placeholder() {
    let (_i, mut relay, mut me, mut peer) = start();
    let h = post(
        &mut peer,
        &mut relay,
        &history_envelope(0xf1, [0xb0; 16]),
        2,
    );
    relay.messages.last_mut().expect("type 7").uploader = [0x99; 16];
    let o = post(&mut peer, &mut relay, &opt_in(0xf2, true), 1);
    relay.messages.last_mut().expect("type 8").uploader = [0x99; 16];
    let m = post(
        &mut peer,
        &mut relay,
        &fold_envelope([0xf3; 16], EnvelopeType::Message, None, "lied"),
        0,
    );
    relay.messages.last_mut().expect("post").uploader = [0x99; 16];
    me.sync(&relay);
    let mismatch = "E_SENDER_MISMATCH".to_owned();
    assert_eq!(stored(&me, h), (1, mismatch.clone(), Some(7)));
    assert_eq!(stored(&me, o), (1, mismatch.clone(), Some(8)));
    assert_eq!(stored(&me, m), (1, mismatch, None));
    let shown: Vec<u64> = me.timeline(&GROUP).iter().map(|r| r.seq).collect();
    assert_eq!(shown, vec![m]);
    assert_eq!(opt_ins(&me), vec![]);
}

/// Review Minor 1, revoked: a revoked device's type 7 and 8 keep their type and show nothing. Its
/// opt-in has no attributable user, so it turns an earlier "on" off (fail closed).
#[test]
fn a_revoked_devices_history_envelope_shows_no_placeholder() {
    let (_i, mut relay, mut me, mut bob, mut second, v1, v2) = two_devices();
    sec_ingest(&mut me, &relay, &bob.user, second.device, &[&v1, &v2]);
    let on = post(&mut bob, &mut relay, &opt_in(0xf4, true), 1);
    me.sync(&relay);
    assert_eq!(opt_ins(&me), vec![(bob.user, true, on)]);
    let mut entries = v2.unsigned.entries.clone();
    entries[1].revoked_at = Some(NOW + 4);
    let v3 = sec_next(&v2, entries, 0xf2);
    sec_ingest(&mut me, &relay, &bob.user, bob.device, &[&v2, &v3]);

    let h = post(
        &mut second,
        &mut relay,
        &history_envelope(0xf5, [0xb0; 16]),
        2,
    );
    let o = post(&mut second, &mut relay, &opt_in(0xf6, false), 1);
    let m = post(
        &mut second,
        &mut relay,
        &fold_envelope([0xf7; 16], EnvelopeType::Message, None, "revoked"),
        0,
    );
    me.sync(&relay);
    let revoked = "E_DEVICE_REVOKED".to_owned();
    assert_eq!(stored(&me, h), (1, revoked.clone(), Some(7)));
    assert_eq!(stored(&me, o), (1, revoked.clone(), Some(8)));
    assert_eq!(stored(&me, m), (1, revoked, None));
    let shown: Vec<u64> = me.timeline(&GROUP).iter().map(|r| r.seq).collect();
    assert_eq!(shown, vec![m]);
    assert_eq!(opt_ins(&me), vec![(bob.user, false, on)]);
}

/// Review Minor 2: a thread never lists a type 7 or 8 (neither may carry a thread id), and the
/// desktop notifier, which reads only timeline items (`features/notify.rs` `observe`), never sees
/// one: the timeline holds the root alone.
#[test]
fn history_rows_never_reach_a_thread_or_the_notifier() {
    let (_i, mut relay, mut me, mut peer) = start();
    const ROOT: [u8; 16] = [0x31; 16];
    let root = post(
        &mut peer,
        &mut relay,
        &fold_envelope(ROOT, EnvelopeType::Message, None, "root"),
        0,
    );
    let mut reply = fold_envelope([0x32; 16], EnvelopeType::Message, None, "reply");
    reply.thread_id = Some(MsgId::from_bytes(ROOT));
    let reply = post(&mut peer, &mut relay, &reply, 0);
    let h = post(
        &mut peer,
        &mut relay,
        &history_envelope(0x33, [0xb0; 16]),
        2,
    );
    let o = post(&mut peer, &mut relay, &opt_in(0x34, true), 1);
    me.sync(&relay);
    assert_eq!(stored(&me, h).2, Some(7));
    assert_eq!(stored(&me, o).2, Some(8));
    let (_, rows) = decode_thread_timeline(
        &me.core
            .thread_timeline(&GROUP, &ROOT, 0, 50)
            .expect("thread_timeline"),
    );
    assert_eq!(rows.iter().map(|r| r.seq).collect::<Vec<_>>(), vec![reply]);
    let shown: Vec<u64> = me.timeline(&GROUP).iter().map(|r| r.seq).collect();
    assert_eq!(shown, vec![root]);
}

// --- Task 23: the sharer builds a capped, depth-bounded bundle (protocol/06 § History bundle). ---

/// A text group of `B_CHANNEL` that `holder` holds rows of, with no MLS state: a bundle reads only
/// the store.
const B_GROUP: [u8; 16] = [0x5a; 16];
const B_CHANNEL: [u8; 16] = [0x5b; 16];
const B_PEER: [u8; 16] = [0x5c; 16];
const B_PEER_DEVICE: [u8; 16] = [0x5d; 16];
const SHARER: [u8; 16] = [0x5f; 16];
const REQUEST: [u8; 16] = [0x0a; 16];
const JOINER: [u8; 16] = [0xb0; 16];
const DAY: u64 = 86_400;
const MIB: usize = 1 << 20;

fn holder() -> Core {
    let me = ready_core(0xa1, "alice");
    me.probe
        .lock()
        .expect("lock")
        .execute(
            "INSERT INTO app_groups (group_id, kind, target_id, state) VALUES (?1, 0, ?2, 2)",
            rusqlite::params![B_GROUP.as_slice(), B_CHANNEL.as_slice()],
        )
        .expect("group row");
    me
}

/// One stored row of `B_GROUP`, as `insert_message` and the archive restore leave it.
struct Seed {
    seq: u64,
    recv_ts: u64,
    ty: Option<i64>,
    status: i64,
    envelope: Option<Vec<u8>>,
    provenance: i64,
    shared_by: Option<[u8; 16]>,
}

/// A live, readable type-0 row at `seq`, received at `NOW - 100_000 + seq`, with an opaque
/// `len`-byte envelope (a bundle copies the stored bytes; it never decodes them).
fn seed(seq: u64, len: usize) -> Seed {
    Seed {
        seq,
        recv_ts: NOW - 100_000 + seq,
        ty: Some(0),
        status: 0,
        envelope: Some(vec![seq as u8; len]),
        provenance: 0,
        shared_by: None,
    }
}

fn plant(me: &Core, rows: &[Seed]) {
    let c = me.probe.lock().expect("lock");
    c.execute_batch("BEGIN").expect("begin");
    for s in rows {
        c.execute(
            "INSERT INTO app_messages (group_id, seq, epoch, recv_ts, status, sender_user, \
             sender_device, msg_id, type, envelope, franking_tag, provenance, shared_by, archived) \
             VALUES (?1, ?2, 3, ?3, ?4, ?5, ?6, ?7, ?8, ?9, x'00', ?10, ?11, ?12)",
            rusqlite::params![
                B_GROUP.as_slice(),
                s.seq as i64,
                s.recv_ts as i64,
                s.status,
                B_PEER.as_slice(),
                B_PEER_DEVICE.as_slice(),
                (s.seq as u128).to_be_bytes().as_slice(),
                s.ty,
                s.envelope,
                s.provenance,
                s.shared_by.as_ref().map(<[u8; 16]>::as_slice),
                i64::from(s.provenance == 1),
            ],
        )
        .expect("message row");
    }
    c.execute_batch("COMMIT").expect("commit");
}

fn channel_groups(ids: &[[u8; 16]]) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(ids.len());
    for id in ids {
        e.bytes(id);
    }
    e.into_vec()
}

struct Part {
    stored: Vec<u8>,
    blob_id: [u8; 32],
    key: [u8; 32],
    nonce: [u8; 12],
    size: u64,
}

/// `[[part_stored, blob_id, key, nonce, size]…], lo, hi, entries]`.
struct Built {
    raw: Vec<u8>,
    parts: Vec<Part>,
    lo: u64,
    hi: u64,
    entries: u64,
}

fn decode_built(raw: Vec<u8>) -> Built {
    let (parts, lo, hi, entries) = decode_strict(&raw, |d| {
        d.array(4)?;
        let n = d.array_len()?;
        let mut parts = Vec::with_capacity(n);
        for _ in 0..n {
            d.array(5)?;
            parts.push(Part {
                stored: d.bytes()?.to_vec(),
                blob_id: d.bytes_exact()?,
                key: d.bytes_exact()?,
                nonce: d.bytes_exact()?,
                size: d.uint()?,
            });
        }
        Ok((parts, d.uint()?, d.uint()?, d.uint()?))
    })
    .expect("[parts, lo, hi, entries]");
    Built {
        raw,
        parts,
        lo,
        hi,
        entries,
    }
}

fn try_build(
    me: &mut Core,
    groups: &[[u8; 16]],
    depth_days: i64,
    max_part: u64,
) -> Result<Built, dilla_core::client::ClientError> {
    me.core
        .history_bundle_build(&REQUEST, &channel_groups(groups), depth_days, NOW, max_part)
        .map(decode_built)
}

fn build(me: &mut Core, depth_days: i64, max_part: u64) -> Built {
    try_build(me, &[B_GROUP], depth_days, max_part).expect("history_bundle_build")
}

/// Every part opens (`04` § Attachments: blob id, key, nonce, size); their plaintexts in order.
fn plaintext(b: &Built) -> Vec<u8> {
    let mut plain = Vec::new();
    for p in &b.parts {
        plain.extend(
            open_blob(&p.key, &p.nonce, &p.blob_id, p.size, &p.stored).expect("the part opens"),
        );
    }
    plain
}

#[derive(Debug, PartialEq)]
struct BEntry {
    group_id: [u8; 16],
    channel_id: [u8; 16],
    epoch: u64,
    seq: u64,
    sender_user: Option<[u8; 16]>,
    sender_device: [u8; 16],
    recv_ts: u64,
    envelope: Vec<u8>,
    provenance: u64,
    shared_by: Option<[u8; 16]>,
}

/// `[v = 1, request_id, channel_id, entries]`, each entry in the archive's layout.
fn bundle(b: &Built) -> ([u8; 16], [u8; 16], Vec<BEntry>) {
    decode_strict(&plaintext(b), |d| {
        d.array(4)?;
        assert_eq!(d.uint()?, 1, "v = 1");
        let (request, channel) = (d.bytes_exact()?, d.bytes_exact()?);
        let n = d.array_len()?;
        let mut entries = Vec::with_capacity(n);
        for _ in 0..n {
            d.array(10)?;
            entries.push(BEntry {
                group_id: d.bytes_exact()?,
                channel_id: d.bytes_exact()?,
                epoch: d.uint()?,
                seq: d.uint()?,
                sender_user: d.opt_bytes_exact()?,
                sender_device: d.bytes_exact()?,
                recv_ts: d.uint()?,
                envelope: d.bytes()?.to_vec(),
                provenance: d.uint()?,
                shared_by: d.opt_bytes_exact()?,
            });
        }
        Ok((request, channel, entries))
    })
    .expect("[v, request_id, channel_id, entries]")
}

fn seqs(b: &Built) -> Vec<u64> {
    let (request, channel, entries) = bundle(b);
    assert_eq!((request, channel), (REQUEST, B_CHANNEL));
    assert_eq!(b.entries, entries.len() as u64);
    let seqs: Vec<u64> = entries.iter().map(|e| e.seq).collect();
    assert_eq!(
        (b.lo, b.hi),
        (
            *seqs.iter().min().expect("entries"),
            *seqs.iter().max().expect("entries")
        )
    );
    seqs
}

/// The cap counts entries: 10 000, the newest, newest first.
#[test]
fn a_bundle_stops_at_ten_thousand_entries() {
    let mut me = holder();
    let rows: Vec<Seed> = (1..=10_005).map(|s| seed(s, 8)).collect();
    plant(&me, &rows);
    let b = build(&mut me, -1, 8 << 20);
    assert_eq!(b.entries, 10_000);
    let want: Vec<u64> = (6..=10_005).rev().collect();
    assert_eq!(seqs(&b), want);
}

/// The cap counts plaintext bytes: the whole bundle stays within 64 MiB, and the next newest entry
/// would not have fit.
#[test]
fn a_bundle_stops_at_sixty_four_mebibytes() {
    let mut me = holder();
    let rows: Vec<Seed> = (1..=70).map(|s| seed(s, MIB)).collect();
    plant(&me, &rows);
    let b = build(&mut me, -1, 8 << 20);
    let plain = plaintext(&b);
    let n = b.entries as usize;
    assert!(n < 70, "capped by size: {n}");
    assert!(plain.len() <= 64 * MIB, "{}", plain.len());
    // The average entry stands for the next one only because every seeded entry is the same size
    // (`seed(s, MIB)`): seeding entries of differing sizes would make this check vacuous.
    assert!(
        plain.len() + plain.len() / n > 64 * MIB,
        "one more entry would not fit"
    );
    let want: Vec<u64> = (71 - n as u64..=70).rev().collect();
    assert_eq!(seqs(&b), want);
}

/// Only rows received inside the depth go: `now − days`, the bound included; −1 is no bound, and 0
/// (sharing off) is refused, as is any other negative. A depth holding no row is refused too: a
/// joiner never receives an empty bundle.
#[test]
fn a_bundle_keeps_only_the_depth() {
    let mut me = holder();
    let at = |seq: u64, ago: u64| Seed {
        recv_ts: NOW - ago,
        ..seed(seq, 16)
    };
    plant(
        &me,
        &[
            at(1, 40 * DAY),
            at(2, 30 * DAY),
            at(3, 30 * DAY + 1),
            at(4, 20 * DAY),
            at(5, 7 * DAY),
            at(6, 7 * DAY + 1),
            at(7, DAY),
        ],
    );
    assert_eq!(seqs(&build(&mut me, 7, 1 << 20)), vec![7, 5]);
    assert_eq!(seqs(&build(&mut me, 30, 1 << 20)), vec![7, 5, 6, 4, 2]);
    assert_eq!(
        seqs(&build(&mut me, -1, 1 << 20)),
        vec![7, 5, 6, 4, 2, 3, 1]
    );
    for depth in [0, -2, i64::MIN] {
        assert_eq!(
            code(try_build(&mut me, &[B_GROUP], depth, 1 << 20).map(|_| ())),
            "E_CORE_INPUT",
            "depth {depth}"
        );
    }

    let mut old = holder();
    plant(&old, &[at(1, 8 * DAY)]);
    assert_eq!(
        code(try_build(&mut old, &[B_GROUP], 7, 1 << 20).map(|_| ())),
        "E_CORE_NOT_FOUND",
        "no empty bundle"
    );
}

/// A deleted row (status 2), a purged one (`app_purges`), a row not readable (status 1, a class
/// lie's type 255 included) and a history envelope or opt-in (types 7 and 8) never go.
#[test]
fn purged_and_deleted_messages_are_left_out() {
    let mut me = holder();
    plant(
        &me,
        &[
            seed(1, 16),
            Seed {
                status: 2,
                envelope: None,
                ..seed(2, 0)
            },
            seed(3, 16),
            Seed {
                ty: Some(7),
                ..seed(4, 16)
            },
            Seed {
                ty: Some(8),
                ..seed(5, 16)
            },
            Seed {
                status: 1,
                ..seed(6, 16)
            },
            Seed {
                status: 1,
                ty: Some(255),
                ..seed(7, 16)
            },
            Seed {
                ty: None,
                ..seed(8, 16)
            },
            seed(9, 16),
        ],
    );
    me.probe
        .lock()
        .expect("lock")
        .execute(
            "INSERT INTO app_purges (group_id, seq, channel_id, blob_ids) VALUES (?1, 3, ?2, x'80')",
            rusqlite::params![B_GROUP.as_slice(), B_CHANNEL.as_slice()],
        )
        .expect("purge row");
    assert_eq!(seqs(&build(&mut me, -1, 1 << 20)), vec![9, 1]);
}

/// Edits, deletes, reactions and pins go as their own entries, each the original envelope with its
/// `k_f`, sender, epoch and receive time; the message a delete removed does not.
#[test]
fn edits_and_deletes_travel_as_their_own_entries() {
    let (_i, mut relay, mut me, mut peer) = start();
    const A: [u8; 16] = [0x51; 16];
    const B: [u8; 16] = [0x55; 16];
    let sent = [
        fold_envelope(A, EnvelopeType::Message, None, "hello"),
        fold_envelope([0x52; 16], EnvelopeType::Edit, Some(A), "hello, world"),
        fold_envelope([0x53; 16], EnvelopeType::ReactionAdd, Some(A), "+"),
        fold_envelope([0x54; 16], EnvelopeType::Pin, Some(A), ""),
        fold_envelope(B, EnvelopeType::Message, None, "oops"),
        fold_envelope([0x56; 16], EnvelopeType::Delete, Some(B), ""),
    ];
    let at: Vec<u64> = sent
        .iter()
        .map(|env| {
            let class = if env.kind == EnvelopeType::Message {
                0
            } else {
                1
            };
            post(&mut peer, &mut relay, env, class)
        })
        .collect();
    me.sync(&relay);
    assert_eq!(stored(&me, at[4]).0, 2, "B is deleted");

    let b = try_build(&mut me, &[GROUP], -1, 1 << 20).expect("history_bundle_build");
    let (_, channel, entries) = bundle(&b);
    assert_eq!(channel, CHANNEL);
    let want: Vec<(u64, EnvelopeType, [u8; 16])> = [5, 3, 2, 1, 0]
        .into_iter()
        .map(|i| (at[i], sent[i].kind, *sent[i].msg_id.as_bytes()))
        .collect();
    let got: Vec<(u64, EnvelopeType, [u8; 16])> = entries
        .iter()
        .map(|e| {
            let env = Envelope::decode(&e.envelope).expect("the original envelope");
            assert_eq!(env.k_f, [0x06; 32], "with its k_f");
            (e.seq, env.kind, *env.msg_id.as_bytes())
        })
        .collect();
    assert_eq!(got, want);
    for e in &entries {
        assert_eq!(e.group_id, GROUP);
        assert_eq!(e.sender_user, Some(peer.user));
        assert_eq!(e.sender_device, peer.device);
        assert_eq!(e.recv_ts, NOW + e.seq, "the relay's receive time");
        assert_eq!((e.provenance, e.shared_by), (0, None));
    }
    assert_eq!((b.lo, b.hi), (at[0], at[5]));
}

const FIRST: [u8; 16] = [0x51; 16];

/// What a bundle of GROUP carries, newest first.
fn carried(me: &mut Core, depth_days: i64, max_part: u64) -> Vec<u64> {
    let b = try_build(me, &[GROUP], depth_days, max_part).expect("history_bundle_build");
    let seqs: Vec<u64> = bundle(&b).2.iter().map(|e| e.seq).collect();
    let ends = (seqs.iter().min().copied(), seqs.iter().max().copied());
    assert_eq!((Some(b.lo), Some(b.hi)), ends);
    assert_eq!(b.entries, seqs.len() as u64);
    seqs
}

/// A message with `body`, an edit of it, and a later message; `me` has read none of them yet.
fn edited(body: &str) -> (Relay, Core, RawPeer, [u64; 3]) {
    let (_i, mut relay, me, mut peer) = start();
    let sent = [
        (fold_envelope(FIRST, EnvelopeType::Message, None, body), 0),
        (
            fold_envelope([0x52; 16], EnvelopeType::Edit, Some(FIRST), "second words"),
            1,
        ),
        (
            fold_envelope([0x53; 16], EnvelopeType::Message, None, "still here"),
            0,
        ),
    ];
    let seqs = sent.map(|(env, class)| post(&mut peer, &mut relay, &env, class));
    (relay, me, peer, seqs)
}

/// The instance removed the message before this device read it: the edit is stored, with its text, and stays here.
#[test]
fn an_edit_of_a_message_this_device_never_had_is_not_shared() {
    let (mut relay, mut me, _peer, [message, edit, later]) = edited("first words");
    relay.delete_message(message);
    me.sync(&relay);
    assert_eq!(stored(&me, edit), (0, String::new(), Some(1)));
    let body: String = me
        .probe
        .lock()
        .expect("lock")
        .query_row(
            "SELECT body FROM app_messages WHERE seq = ?1",
            [edit as i64],
            |r| r.get(0),
        )
        .expect("the edit");
    assert_eq!(body, "second words", "the device holds the text");
    assert_eq!(carried(&mut me, -1, 1 << 20), vec![later]);
}

/// The message is shown here but does not go: it is older than the depth, or the next one past the size cap.
#[test]
fn an_edit_goes_only_in_the_bundle_that_carries_its_message() {
    let (relay, mut me, _peer, [message, edit, later]) = edited("first words");
    me.sync(&relay);
    assert_eq!(carried(&mut me, 7, 1 << 20), vec![later, edit, message]);
    me.probe
        .lock()
        .expect("lock")
        .execute(
            "UPDATE app_messages SET recv_ts = ?2 WHERE seq = ?1",
            rusqlite::params![message as i64, (NOW - 8 * DAY) as i64],
        )
        .expect("an old message");
    assert_eq!(carried(&mut me, 7, 1 << 20), vec![later]);

    // The edit is the newest row, so what stays lies after it in the walk.
    me.probe
        .lock()
        .expect("lock")
        .execute(
            "UPDATE app_messages SET recv_ts = ?2 WHERE seq = ?1",
            rusqlite::params![edit as i64, (NOW + 100) as i64],
        )
        .expect("a new edit");
    assert_eq!(carried(&mut me, 7, 1 << 20), vec![later]);
    let b = try_build(&mut me, &[GROUP], 7, 1 << 20).expect("history_bundle_build");
    let kept = Envelope::decode(&bundle(&b).2[0].envelope).expect("the original envelope");
    assert_eq!(kept.body, "still here");

    // The channel's group before this one (state 4) has a row at the message's seq, inside the depth.
    {
        let c = me.probe.lock().expect("lock");
        c.execute(
            "INSERT INTO app_groups (group_id, kind, target_id, state) VALUES (?1, 0, ?2, 4)",
            rusqlite::params![B_GROUP.as_slice(), CHANNEL.as_slice()],
        )
        .expect("group row");
        c.execute(
            "INSERT INTO app_messages (group_id, seq, epoch, recv_ts, status, sender_user, \
             sender_device, msg_id, type, envelope, franking_tag) SELECT ?1, ?2, epoch, ?3, status, \
             sender_user, sender_device, msg_id, type, envelope, franking_tag FROM app_messages \
             WHERE seq = ?4",
            rusqlite::params![B_GROUP.as_slice(), message as i64, NOW as i64, later as i64],
        )
        .expect("message row");
    }
    let b = try_build(&mut me, &[GROUP, B_GROUP], 7, 1 << 20).expect("history_bundle_build");
    let got: Vec<([u8; 16], u64)> = bundle(&b).2.iter().map(|e| (e.group_id, e.seq)).collect();
    assert_eq!(got, vec![(GROUP, later), (B_GROUP, message)]);

    me.probe
        .lock()
        .expect("lock")
        .execute(
            "UPDATE app_messages SET recv_ts = ?2 WHERE seq = ?1",
            rusqlite::params![later as i64, (NOW - 8 * DAY) as i64],
        )
        .expect("an old message");
    assert_eq!(
        code(try_build(&mut me, &[GROUP], 7, 1 << 20).map(|_| ())),
        "E_CORE_NOT_FOUND",
        "the edit alone is no bundle"
    );

    let (relay, mut me, _peer, [_, _, later]) = edited(&"a".repeat(3_000));
    me.sync(&relay);
    // Ten parts of 100 bytes: room for the two short entries, not for the long one.
    assert_eq!(carried(&mut me, -1, 116), vec![later]);
}

/// Another member's edit never counts, so nobody sees that it travels: it does not.
#[test]
fn someone_elses_edit_of_a_shown_message_is_not_shared() {
    let (relay, mut me, _peer, [message, edit, later]) = edited("first words");
    me.sync(&relay);
    me.probe
        .lock()
        .expect("lock")
        .execute(
            "UPDATE app_messages SET sender_user = ?2 WHERE seq = ?1",
            rusqlite::params![edit as i64, me.user.as_slice()],
        )
        .expect("another author");
    assert_eq!(carried(&mut me, -1, 1 << 20), vec![later, message]);
}

/// A row this device holds as shared history keeps its original sharer; a live row and a row
/// restored from its own archive go as live (0). A shared row with no sharer stops the build.
#[test]
fn a_reshared_row_keeps_its_original_sharer() {
    let mut me = holder();
    plant(
        &me,
        &[
            seed(1, 16),
            Seed {
                provenance: 2,
                shared_by: Some(SHARER),
                ..seed(2, 16)
            },
            Seed {
                provenance: 1,
                ..seed(3, 16)
            },
        ],
    );
    let b = build(&mut me, -1, 1 << 20);
    let (_, _, entries) = bundle(&b);
    let got: Vec<(u64, u64, Option<[u8; 16]>)> = entries
        .iter()
        .map(|e| (e.seq, e.provenance, e.shared_by))
        .collect();
    assert_eq!(got, vec![(3, 0, None), (2, 2, Some(SHARER)), (1, 0, None)]);
    assert_eq!(
        entries[1],
        BEntry {
            group_id: B_GROUP,
            channel_id: B_CHANNEL,
            epoch: 3,
            seq: 2,
            sender_user: Some(B_PEER),
            sender_device: B_PEER_DEVICE,
            recv_ts: NOW - 100_000 + 2,
            envelope: vec![2; 16],
            provenance: 2,
            shared_by: Some(SHARER),
        }
    );

    plant(
        &me,
        &[Seed {
            provenance: 2,
            shared_by: None,
            ..seed(4, 16)
        }],
    );
    assert_eq!(
        code(try_build(&mut me, &[B_GROUP], -1, 1 << 20).map(|_| ())),
        "E_CORE_STORAGE"
    );
}

/// Every sealed part is at most `max_part` bytes, at most 10 parts go, each under its own key and
/// nonce; a limit too small for one entry, or for a tag, is refused.
#[test]
fn parts_never_exceed_the_blob_limit() {
    let mut me = holder();
    let rows: Vec<Seed> = (1..=40).map(|s| seed(s, 3_000)).collect();
    plant(&me, &rows);

    for max_part in [16 << 10, 4_096] {
        let b = build(&mut me, -1, max_part);
        assert!(
            (1..=10).contains(&b.parts.len()),
            "{max_part}: {} parts",
            b.parts.len()
        );
        for p in &b.parts {
            assert!(p.stored.len() as u64 <= max_part, "{max_part}");
            assert_eq!(p.size + 16, p.stored.len() as u64);
        }
        let mut keys: Vec<_> = b.parts.iter().map(|p| p.key).collect();
        let mut nonces: Vec<_> = b.parts.iter().map(|p| p.nonce).collect();
        keys.sort();
        keys.dedup();
        nonces.sort();
        nonces.dedup();
        assert_eq!(keys.len(), b.parts.len(), "a fresh key per part");
        assert_eq!(nonces.len(), b.parts.len(), "a fresh nonce per part");
        let got = seqs(&b);
        let want: Vec<u64> = (41 - b.entries..=40).rev().collect();
        assert_eq!(got, want, "{max_part}: the newest");
        if max_part == 16 << 10 {
            assert_eq!(b.entries, 40, "everything fits ten 16 KiB parts");
            assert!(b.parts.len() > 1, "split");
        } else {
            assert!(b.entries < 40, "ten 4 KiB parts hold fewer");
            assert!(
                plaintext(&b).len() + 3_100 > 10 * (4_096 - 16),
                "the next entry would not fit ten parts"
            );
        }
    }
    assert_eq!(
        code(try_build(&mut me, &[B_GROUP], -1, 300).map(|_| ())),
        "E_CORE_LIMIT",
        "the newest entry fits no ten parts"
    );
    for max_part in [0, 16] {
        assert_eq!(
            code(try_build(&mut me, &[B_GROUP], -1, max_part).map(|_| ())),
            "E_CORE_INPUT",
            "{max_part}"
        );
    }
}

/// The channel's groups are named by the caller: each must be a held text group, all of one
/// channel, none twice.
#[test]
fn the_bundle_reads_only_named_groups_of_one_channel() {
    let mut me = holder();
    plant(&me, &[seed(1, 16)]);
    me.probe
        .lock()
        .expect("lock")
        .execute(
            "INSERT INTO app_groups (group_id, kind, target_id, state) VALUES (?1, 0, ?2, 2)",
            rusqlite::params![[0x5eu8; 16].as_slice(), [0x77u8; 16].as_slice()],
        )
        .expect("group row");
    let refused =
        |me: &mut Core, groups: &[[u8; 16]]| code(try_build(me, groups, -1, 1 << 20).map(|_| ()));
    assert_eq!(refused(&mut me, &[]), "E_CORE_INPUT");
    assert_eq!(refused(&mut me, &[B_GROUP, B_GROUP]), "E_CORE_INPUT");
    assert_eq!(refused(&mut me, &[B_GROUP, [0x5e; 16]]), "E_CORE_INPUT");
    assert_eq!(refused(&mut me, &[[0x5f; 16]]), "E_CORE_NOT_FOUND");
    assert_eq!(
        code(
            me.core
                .history_bundle_build(&REQUEST, &[0x80, 0x00], -1, NOW, 1 << 20)
                .map(|_| ())
        ),
        "E_CORE_INPUT",
        "trailing bytes"
    );
    assert_eq!(seqs(&build(&mut me, -1, 1 << 20)), vec![1]);
}

/// The start fixture (me holds GROUP, a group of CHANNEL) with three peer posts synced.
fn sharing() -> (Instance, Relay, Core, RawPeer) {
    let (i, mut relay, mut me, mut peer) = start();
    for m in 0..3u8 {
        let env = fold_envelope([0x61 + m; 16], EnvelopeType::Message, None, "hi");
        post(&mut peer, &mut relay, &env, 0);
    }
    me.sync(&relay);
    (i, relay, me, peer)
}

/// Review Important 1: every member of the group a type 7 goes to receives the part keys, so a
/// bundle sealed for one channel is refused in another channel's group, and nothing is queued.
#[test]
fn a_bundle_offered_to_another_channels_group_is_refused() {
    let (_i, _relay, mut me, _peer) = sharing();
    me.probe
        .lock()
        .expect("lock")
        .execute(
            "INSERT INTO app_groups (group_id, kind, target_id, state) VALUES (?1, 0, ?2, 2)",
            rusqlite::params![B_GROUP.as_slice(), B_CHANNEL.as_slice()],
        )
        .expect("group row");
    plant(&me, &[seed(1, 16)]);
    let other = try_build(&mut me, &[B_GROUP], -1, 1 << 20).expect("a B_CHANNEL bundle");
    assert_eq!(
        code(
            me.core
                .history_envelope(&GROUP, &REQUEST, &JOINER, &other.raw)
        ),
        "E_CORE_INPUT"
    );
    assert!(me.outbox(&GROUP).is_empty(), "nothing is queued");

    // The same channel's bundle goes.
    let own = try_build(&mut me, &[GROUP], -1, 1 << 20).expect("a CHANNEL bundle");
    me.core
        .history_envelope(&GROUP, &REQUEST, &JOINER, &own.raw)
        .expect("history_envelope");
    assert_eq!(me.outbox(&GROUP).len(), 1);
}

/// Review Important 1: a bundle built for one request is never sent as the answer to another.
#[test]
fn a_bundle_offered_with_another_request_id_is_refused() {
    let (_i, _relay, mut me, _peer) = sharing();
    let b = try_build(&mut me, &[GROUP], -1, 1 << 20).expect("history_bundle_build");
    assert_eq!(
        code(
            me.core
                .history_envelope(&GROUP, &[0x0b; 16], &JOINER, &b.raw)
        ),
        "E_CORE_INPUT"
    );
    assert!(me.outbox(&GROUP).is_empty(), "nothing is queued");
}

/// `history_envelope` queues a type 7 naming the request, the joiner and the bundle's range, with
/// one history part per sealed part; `send_encrypt` uploads it as class 2 and `send_confirm`
/// stores it out of sight. `send_prepare` still refuses type 7.
#[test]
fn a_built_bundle_goes_out_as_a_class_two_history_envelope() {
    let (_i, mut relay, mut me, mut peer) = start();
    for m in 0..3u8 {
        let env = fold_envelope([0x61 + m; 16], EnvelopeType::Message, None, "hi");
        post(&mut peer, &mut relay, &env, 0);
    }
    me.sync(&relay);
    let b = try_build(&mut me, &[GROUP], -1, 1 << 20).expect("history_bundle_build");
    assert_eq!(b.entries, 3);

    assert_eq!(
        code(
            me.core
                .send_prepare(&GROUP, &request(7, None, "v1", &[]), NOW)
        ),
        "E_CORE_INPUT",
        "the public send path refuses type 7"
    );
    for bad in [Vec::new(), vec![0x80], b.raw[..b.raw.len() - 1].to_vec()] {
        assert_eq!(
            code(me.core.history_envelope(&GROUP, &REQUEST, &JOINER, &bad)),
            "E_CORE_INPUT"
        );
    }
    assert_eq!(
        code(
            me.core
                .history_envelope(&[0x5e; 16], &REQUEST, &JOINER, &b.raw)
        ),
        "E_CORE_NOT_FOUND"
    );

    let out = me
        .core
        .history_envelope(&GROUP, &REQUEST, &JOINER, &b.raw)
        .expect("history_envelope");
    let msg_id = decode_strict(&out, |d| {
        d.array(1)?;
        d.bytes_exact::<16>()
    })
    .expect("[msg_id]");
    let queued = me.outbox(&GROUP);
    assert_eq!(queued.len(), 1);
    assert_eq!((queued[0].msg_id, queued[0].ty), (msg_id, 7));

    let (_, upload) = me.encrypt(&msg_id);
    let (epoch, blob, class) = decode_strict(&upload, |d| {
        d.array(3)?;
        Ok((d.uint()?, d.bytes()?.to_vec(), d.uint()?))
    })
    .expect("[epoch, private_message, class]");
    assert_eq!(class, 2, "uploaded as class 2");
    let answer = relay.push_message(me.device, epoch, Some(blob), false);
    relay.messages.last_mut().expect("the upload").class = Some(2);
    let seq = seq_of_answer(&answer);
    me.core
        .send_confirm(&msg_id, &answer)
        .expect("send_confirm");
    assert!(me.outbox(&GROUP).is_empty());
    assert_eq!(stored(&me, seq), (0, String::new(), Some(7)));
    assert!(me.timeline(&GROUP).iter().all(|r| r.seq != seq));

    let envelope: Vec<u8> = me
        .probe
        .lock()
        .expect("lock")
        .query_row(
            "SELECT envelope FROM app_messages WHERE group_id = ?1 AND seq = ?2",
            rusqlite::params![GROUP.as_slice(), seq as i64],
            |r| r.get(0),
        )
        .expect("the stored type 7");
    let env = Envelope::decode(&envelope).expect("a valid envelope");
    assert_eq!(env.kind, EnvelopeType::History);
    assert_eq!(*env.msg_id.as_bytes(), msg_id);
    assert_eq!(
        HistoryBody::parse(&env.body).expect("the history body"),
        HistoryBody {
            request_id: REQUEST,
            joiner_device: JOINER,
            group_id: GROUP,
            lo_seq: b.lo,
            hi_seq: b.hi,
            entries: 3,
        }
    );
    let want: Vec<Attachment> = b
        .parts
        .iter()
        .map(|p| Attachment {
            blob_id: p.blob_id,
            key: p.key,
            nonce: p.nonce,
            size: p.size,
            mime: HISTORY_MIME.to_owned(),
            w: None,
            h: None,
            thumb: None,
            name: String::new(),
        })
        .collect();
    assert_eq!(env.attachments, want);

    // The echo of its own upload changes nothing; the archive never takes it.
    me.sync(&relay);
    assert_eq!(stored(&me, seq), (0, String::new(), Some(7)));
    assert!(me.timeline(&GROUP).iter().all(|r| r.seq != seq));
}

// --- Task 28: this device sends its own DM opt-in through `send_prepare`. ---

/// Me alone in a DM's text group (no community): the group a type 8 belongs in.
fn dm() -> (Instance, Relay, Core) {
    let instance = Instance::generate();
    let mut relay = Relay::new(DM_GROUP);
    let mut me = ready_core(0xa1, "alice");
    me.create_and_register_in(&mut relay, &instance, None, &DM_CHANNEL);
    (instance, relay, me)
}

fn dm_opt_ins(me: &Core) -> Vec<([u8; 16], bool, u64)> {
    let bytes = me.core.history_opt_ins(&DM_GROUP).expect("history_opt_ins");
    decode_strict(&bytes, |d| {
        let n = d.array_len()?;
        let mut rows = Vec::with_capacity(n);
        for _ in 0..n {
            d.array(3)?;
            let user = d.bytes_exact::<16>()?;
            let on = d.uint()? == 1;
            rows.push((user, on, d.uint()?));
        }
        Ok(rows)
    })
    .expect("history_opt_ins shape")
}

/// `send_prepare` queues a type 8 of body "on" or "off" in a DM's group; `send_encrypt` uploads it
/// as class 1, `send_confirm` stores it out of sight, and it is the sender's own latest opt-in.
#[test]
fn an_opt_in_goes_out_as_a_class_one_row_out_of_sight() {
    let (_i, mut relay, mut me) = dm();
    let msg_id = me.prepare_request(&DM_GROUP, &request(8, None, "on", &[]), NOW);
    let queued = me.outbox(&DM_GROUP);
    assert_eq!(queued.len(), 1);
    assert_eq!((queued[0].msg_id, queued[0].ty), (msg_id, 8));

    let (_, upload) = me.encrypt(&msg_id);
    let (epoch, blob, class) = decode_strict(&upload, |d| {
        d.array(3)?;
        Ok((d.uint()?, d.bytes()?.to_vec(), d.uint()?))
    })
    .expect("[epoch, private_message, class]");
    assert_eq!(class, 1, "uploaded as class 1");
    let answer = relay.push_message(me.device, epoch, Some(blob), false);
    relay.messages.last_mut().expect("the upload").class = Some(1);
    let on = seq_of_answer(&answer);
    me.core
        .send_confirm(&msg_id, &answer)
        .expect("send_confirm");
    assert!(me.outbox(&DM_GROUP).is_empty());
    assert!(me.timeline(&DM_GROUP).iter().all(|r| r.seq != on));
    assert_eq!(dm_opt_ins(&me), vec![(me.user, true, on)]);

    let (_, off) = me.send_request(&mut relay, &DM_GROUP, &request(8, None, "off", &[]), NOW);
    assert_eq!(dm_opt_ins(&me), vec![(me.user, false, off)]);
    me.sync(&relay);
    assert_eq!(dm_opt_ins(&me), vec![(me.user, false, off)]);
    assert!(me.timeline(&DM_GROUP).is_empty(), "no opt-in is shown");
}

/// A type 8 keeps its strict shape on the send path, and only in a DM; type 7 and any type above
/// 8 stay refused. Every refusal writes nothing.
#[test]
fn send_prepare_refuses_a_malformed_or_misplaced_opt_in() {
    let (_i, _relay, mut me) = dm();
    let target = [0x5a; 16];
    let cases: Vec<(Vec<u8>, &str)> = vec![
        (request(8, None, "", &[]), "the body is on or off"),
        (request(8, None, "yes", &[]), "the body is on or off"),
        (request(8, None, "On", &[]), "the body is on or off"),
        (
            request(8, Some(&target), "on", &[]),
            "an opt-in names no message",
        ),
        (
            request(8, None, "on", &[attachment(0x31)]),
            "only a message carries attachments",
        ),
        (
            thread_request(8, None, "on", Some(&target)),
            "only a message starts or joins a thread",
        ),
        (request(7, None, "on", &[]), "type is out of range"),
        // Wire 9 admits type 9 (a DM's own avatar record) but only with its own body.
        (
            request(9, None, "on", &[]),
            "the body is this device's own avatar record",
        ),
        (request(10, None, "on", &[]), "type is out of range"),
    ];
    for (req, detail) in cases {
        let err = me
            .core
            .send_prepare(&DM_GROUP, &req, NOW)
            .expect_err(detail);
        assert_eq!((err.code, err.detail.as_str()), ("E_CORE_INPUT", detail));
    }
    assert!(me.outbox(&DM_GROUP).is_empty(), "nothing is queued");

    // A server channel's group takes no opt-in: sharing there is the channel's setting.
    let (_i, _relay, mut me, _peer) = start();
    let err = me
        .core
        .send_prepare(&GROUP, &request(8, None, "on", &[]), NOW)
        .expect_err("not a DM");
    assert_eq!(
        (err.code, err.detail.as_str()),
        ("E_CORE_INPUT", "an opt-in is for a DM")
    );
    assert!(me.outbox(&GROUP).is_empty(), "nothing is queued");
}

// --- Task 24: the joiner verifies a bundle against the instance's fingerprints and imports it. ---

/// A text group of CHANNEL the sharer and the joiner both hold before GROUP (a gone predecessor,
/// state 4): a bundle may span more than one group of the channel.
const OLD_GROUP: [u8; 16] = [0x47; 16];
const GAP: &str = "E_HISTORY_GAP";
const UNCHECKED: &str = "E_HISTORY_UNCHECKED";

fn said(m: u8) -> String {
    format!("before the join {m}")
}

/// One fingerprint row as the instance serves it: `[seq, epoch, uploader_user, uploader_device, C,
/// T, recv_ts]`.
#[derive(Clone, Copy)]
struct Print {
    seq: u64,
    epoch: u64,
    user: [u8; 16],
    device: [u8; 16],
    c: [u8; 32],
    t: [u8; 32],
    recv_ts: u64,
}

/// `[[group_id, [[seq, epoch, uploader_user, uploader_device, C, T, recv_ts]…]]…]`.
fn fingerprints(groups: &[([u8; 16], Vec<Print>)]) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(groups.len());
    for (group, rows) in groups {
        e.array(2).bytes(group).array(rows.len());
        for p in rows {
            e.array(7)
                .uint(p.seq)
                .uint(p.epoch)
                .bytes(&p.user)
                .bytes(&p.device)
                .bytes(&p.c)
                .bytes(&p.t)
                .uint(p.recv_ts);
        }
    }
    e.into_vec()
}

/// `[stored…]`: the downloaded parts, in the type 7's order.
fn parts_of(b: &Built) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(b.parts.len());
    for p in &b.parts {
        e.bytes(&p.stored);
    }
    e.into_vec()
}

/// `[imported, dropped, [[group_id, lo, hi]…]]`.
type Outcome = (u64, u64, Vec<([u8; 16], u64, u64)>);

fn decode_outcome(bytes: &[u8]) -> Outcome {
    decode_strict(bytes, |d| {
        d.array(3)?;
        let (imported, dropped) = (d.uint()?, d.uint()?);
        let n = d.array_len()?;
        let mut gaps = Vec::with_capacity(n);
        for _ in 0..n {
            d.array(3)?;
            gaps.push((d.bytes_exact()?, d.uint()?, d.uint()?));
        }
        Ok((imported, dropped, gaps))
    })
    .expect("[imported, dropped, gaps]")
}

/// The sharer (alice) and the peer, as `start`, then `n` peer posts; then the joiner (bob, user
/// 0xb2) joins by external commit. The sharer and the joiner hold each other's signed lists, and
/// the joiner the peer's: the joiner holds none of the posts.
struct Share {
    _instance: Instance,
    relay: Relay,
    sharer: Core,
    peer: RawPeer,
    joiner: Core,
    /// The peer's posts before the join, oldest first.
    posts: Vec<u64>,
}

fn joined(n: u8) -> Share {
    let bodies: Vec<String> = (0..n).map(said).collect();
    joined_with(RawPeer::new(0xe5, 0xe6), &bodies, None)
}

/// `joined` with `peer` posting `bodies`; with `peer_kind`, the sharer and the joiner first store
/// the instance's attestations (`attest`).
fn joined_with(peer: RawPeer, bodies: &[String], peer_kind: Option<u8>) -> Share {
    let envelopes: Vec<Envelope> = bodies
        .iter()
        .zip(0u8..)
        .map(|(body, m)| fold_envelope([0x40 + m; 16], EnvelopeType::Message, None, body))
        .collect();
    joined_after(peer, &envelopes, peer_kind)
}

/// `joined_with`, the peer sending `envelopes`.
fn joined_after(peer: RawPeer, envelopes: &[Envelope], peer_kind: Option<u8>) -> Share {
    let (instance, mut relay, mut sharer, mut peer) = start_with(peer, peer_kind);
    let posts = envelopes
        .iter()
        .map(|env| {
            let class = u64::from(env.kind != EnvelopeType::Message);
            post(&mut peer, &mut relay, env, class)
        })
        .collect();
    sharer.sync(&relay);
    let mut joiner = ready_core(0xb2, "bob");
    if let Some(kind) = peer_kind {
        attest(&mut joiner, &peer.user, kind);
    }
    joiner.join_external(&mut relay);
    let join = relay.handshakes.last().expect("the join commit").seq;
    peer.apply_commit(&relay, join);
    sharer.sync(&relay);
    ingest_core_list(&mut sharer, &relay, &joiner);
    ingest_core_list(&mut joiner, &relay, &sharer);
    ingest_list_body(
        &mut joiner,
        &relay,
        peer.user,
        peer.device,
        &peer.device_list_body(),
    );
    assert!(
        joiner.timeline(&GROUP).is_empty(),
        "the joiner holds no post"
    );
    Share {
        _instance: instance,
        relay,
        sharer,
        peer,
        joiner,
        posts,
    }
}

impl Share {
    /// Builds a bundle of `groups` from the sharer's store, as `history_bundle_build` reads it.
    fn build(&mut self, groups: &[[u8; 16]]) -> Built {
        try_build(&mut self.sharer, groups, -1, 1 << 20).expect("history_bundle_build")
    }

    /// Sends `b`'s type 7 for REQUEST to the joiner, who syncs it; answers its seq.
    fn send(&mut self, b: &Built) -> u64 {
        let out = self
            .sharer
            .core
            .history_envelope(&GROUP, &REQUEST, &self.joiner.device, &b.raw)
            .expect("history_envelope");
        let msg_id = decode_strict(&out, |d| {
            d.array(1)?;
            d.bytes_exact::<16>()
        })
        .expect("[msg_id]");
        let (_, upload) = self.sharer.encrypt(&msg_id);
        let (epoch, blob) = decode_strict(&upload, |d| {
            d.array(3)?;
            let epoch = d.uint()?;
            let blob = d.bytes()?.to_vec();
            d.uint()?;
            Ok((epoch, blob))
        })
        .expect("[epoch, private_message, class]");
        let answer = self
            .relay
            .push_message(self.sharer.device, epoch, Some(blob), false);
        self.relay.messages.last_mut().expect("the upload").class = Some(2);
        self.sharer
            .core
            .send_confirm(&msg_id, &answer)
            .expect("send_confirm");
        self.joiner.sync(&self.relay);
        let seq = seq_of_answer(&answer);
        assert_eq!(stored(&self.joiner, seq), (0, String::new(), Some(7)));
        seq
    }

    /// The instance's fingerprint rows of GROUP at `seqs`, from what the relay stored.
    fn prints(&self, seqs: &[u64]) -> Vec<Print> {
        seqs.iter()
            .map(|s| {
                let m = self
                    .relay
                    .messages
                    .iter()
                    .find(|m| m.seq == *s)
                    .expect("a message row");
                // The instance knows each uploading session's user.
                let user = [
                    (self.peer.device, self.peer.user),
                    (self.sharer.device, self.sharer.user),
                    (self.joiner.device, self.joiner.user),
                ]
                .into_iter()
                .find(|(d, _)| *d == m.uploader)
                .expect("a known uploader")
                .1;
                Print {
                    seq: m.seq,
                    epoch: m.epoch,
                    user,
                    device: m.uploader,
                    c: m.commitment.expect("a commitment"),
                    t: m.franking_tag,
                    recv_ts: m.recv_ts,
                }
            })
            .collect()
    }

    fn try_import(
        &mut self,
        b: &Built,
        prints: &[([u8; 16], Vec<Print>)],
    ) -> Result<Vec<u8>, dilla_core::client::ClientError> {
        let sharer = self.sharer.user;
        self.joiner.core.history_import(
            &REQUEST,
            &GROUP,
            &sharer,
            &parts_of(b),
            &fingerprints(prints),
        )
    }

    fn import(&mut self, b: &Built, prints: &[([u8; 16], Vec<Print>)]) -> Outcome {
        decode_outcome(&self.try_import(b, prints).expect("history_import"))
    }

    /// Sets `set` on the sharer's stored row of GROUP at `seq`, before a build reads it.
    fn tamper(&self, seq: u64, set: &str, value: &dyn rusqlite::ToSql) {
        let n = self
            .sharer
            .probe
            .lock()
            .expect("lock")
            .execute(
                &format!("UPDATE app_messages SET {set} = ?3 WHERE group_id = ?1 AND seq = ?2"),
                rusqlite::params![GROUP.as_slice(), seq as i64, value],
            )
            .expect("tamper");
        assert_eq!(n, 1);
    }

    /// The joiner's shown rows of GROUP, `(seq, body, provenance, shared_by)`, rows that tell of others aside.
    fn shown(&self) -> Vec<(u64, String, u64, Option<[u8; 16]>)> {
        self.joiner
            .timeline(&GROUP)
            .into_iter()
            .filter(|r| r.reason != GAP && r.reason != UNCHECKED)
            .map(|r| (r.seq, r.body, r.provenance, r.shared_by))
            .collect()
    }

    fn shown_seqs(&self) -> Vec<u64> {
        self.shown().iter().map(|r| r.0).collect()
    }

    /// The joiner's gap rows of `group`, oldest first.
    fn gap_rows(&self, group: &[u8; 16]) -> Vec<TimelineRow> {
        self.joiner
            .timeline(group)
            .into_iter()
            .filter(|r| r.reason == GAP)
            .collect()
    }

    /// Where the joiner's timeline says that messages could not be checked yet.
    fn unchecked_seqs(&self) -> Vec<u64> {
        let rows = self.joiner.timeline(&GROUP);
        let told = rows.iter().filter(|r| r.reason == UNCHECKED);
        told.map(|r| {
            assert!(
                r.body.is_empty() && r.sender_user.is_none(),
                "it names nobody"
            );
            r.seq
        })
        .collect()
    }

    fn gap_seqs(&self, group: &[u8; 16]) -> Vec<u64> {
        self.gap_rows(group).iter().map(|r| r.seq).collect()
    }
}

/// A shared copy of a message whose answer never came shows that the instance has it. Its outbox entry goes, whether the
/// message is still there or was deleted.
#[test]
fn a_shared_copy_settles_its_upload() {
    for deleted in [false, true] {
        let mut s = joined(2);
        let (user, device) = (s.joiner.user, s.joiner.device);
        let mut prints = s.prints(&s.posts);
        for (m, print) in (0..).zip(&mut prints) {
            // The posts were this device's, from before it had to join again.
            (print.user, print.device) = (user, device);
            s.tamper(print.seq, "sender_user", &user.as_slice());
            s.tamper(print.seq, "sender_device", &device.as_slice());
            let sent = fold_envelope([0x40 + m; 16], EnvelopeType::Message, None, &said(m));
            s.joiner.sent_without_an_answer(&GROUP, &sent);
        }
        let b = s.build(&[GROUP]);
        s.send(&b);
        if deleted {
            s.joiner
                .core
                .message_deleted(&GROUP, s.posts[0])
                .expect("op 21");
        }
        s.import(&b, &[(GROUP, prints)]);
        assert!(s.joiner.outbox(&GROUP).is_empty(), "deleted {deleted}");
        let want = if deleted { &s.posts[1..] } else { &s.posts[..] };
        assert_eq!(s.shown_seqs(), want);
    }
}

/// The peer received a message of this device whose answer never came here, uploaded the same envelope as their own,
/// deleted that, and has it shared. It says nothing of this device's message, which keeps its entry and its files.
#[test]
fn another_members_upload_of_the_same_envelope_settles_nothing() {
    let mut sent = fold_envelope([0x40; 16], EnvelopeType::Message, None, "two files");
    sent.attachments = vec![attachment(0x41), attachment(0x42)];
    for deleted in [false, true] {
        let mut s = joined_after(RawPeer::new(0xe5, 0xe6), std::slice::from_ref(&sent), None);
        let b = s.build(&[GROUP]);
        s.send(&b);
        s.joiner.sent_without_an_answer(&GROUP, &sent);
        let theirs = s.posts[0];
        if deleted {
            s.joiner
                .core
                .message_deleted(&GROUP, theirs)
                .expect("op 21");
        }
        let prints = s.prints(&s.posts);
        s.import(&b, &[(GROUP, prints)]);
        assert_eq!(s.joiner.outbox(&GROUP).len(), 1, "deleted {deleted}");
        assert!(s.joiner.purges().is_empty(), "deleted {deleted}");

        the_own_row_settles(&mut s, &sent);
    }
}

/// The same attack without a bundle: the peer's row is served to this device, as it was sent or as deleted.
#[test]
fn another_members_row_of_the_same_envelope_settles_nothing() {
    let mut sent = fold_envelope([0x40; 16], EnvelopeType::Message, None, "two files");
    sent.attachments = vec![attachment(0x41), attachment(0x42)];
    for deleted in [false, true] {
        let mut s = joined(1);
        s.joiner.sent_without_an_answer(&GROUP, &sent);
        let theirs = post(&mut s.peer, &mut s.relay, &sent, 0);
        if deleted {
            s.relay.delete_message(theirs);
        }
        s.joiner.sync(&s.relay);
        let status = if deleted { 2 } else { 0 };
        assert_eq!(s.joiner.row_at(&GROUP, theirs).status, status);
        assert_eq!(s.joiner.outbox(&GROUP).len(), 1, "deleted {deleted}");
        assert!(s.joiner.purges().is_empty(), "deleted {deleted}");
        the_own_row_settles(&mut s, &sent);
    }
}

/// The server's row of `sent`, an upload of the joiner, takes its entry out of the outbox and shows the message.
fn the_own_row_settles(s: &mut Share, sent: &Envelope) {
    let epoch = s.joiner.group(&GROUP).expect("the group").epoch;
    let answer = s.relay.push_message(s.joiner.device, epoch, None, false);
    s.relay.messages.last_mut().expect("the row").commitment =
        Some(sent.commitment().expect("a commitment"));
    s.joiner.sync(&s.relay);
    assert!(s.joiner.outbox(&GROUP).is_empty());
    let mine = s.joiner.row_at(&GROUP, seq_of_answer(&answer));
    assert_eq!((mine.status, mine.body.as_str()), (0, "two files"));
    assert!(s.joiner.purges().is_empty());
}

/// The happy path: every entry matches its fingerprint and is stored as shared history (provenance
/// 2, shared by the sharer), although the sharer sent it as live (0). It is history, not news:
/// nothing unread, no mention. `history_offer` describes the held type 7 before any download.
#[test]
fn a_bundle_whose_every_fingerprint_matches_is_imported_as_shared() {
    let mut s = joined(3);
    let b = s.build(&[GROUP]);
    let (_, _, entries) = bundle(&b);
    assert!(entries.iter().all(|e| e.provenance == 0), "sent as live");
    let h = s.send(&b);

    let offer = s
        .joiner
        .core
        .history_offer(&GROUP, h)
        .expect("history_offer");
    type Offer = (
        [u8; 16],
        [u8; 16],
        u64,
        u64,
        u64,
        Vec<([u8; 32], u64)>,
        [u8; 16],
        [u8; 16],
    );
    let got: Offer = decode_strict(&offer, |d| {
        d.array(8)?;
        let (request, joiner) = (d.bytes_exact()?, d.bytes_exact()?);
        let (lo, hi, total) = (d.uint()?, d.uint()?, d.uint()?);
        let n = d.array_len()?;
        let mut parts = Vec::with_capacity(n);
        for _ in 0..n {
            d.array(2)?;
            parts.push((d.bytes_exact()?, d.uint()?));
        }
        Ok((
            request,
            joiner,
            lo,
            hi,
            total,
            parts,
            d.bytes_exact()?,
            d.bytes_exact()?,
        ))
    })
    .expect("the offer's shape");
    let want_parts: Vec<([u8; 32], u64)> = b.parts.iter().map(|p| (p.blob_id, p.size)).collect();
    let total: u64 = b.parts.iter().map(|p| p.stored.len() as u64).sum();
    assert_eq!(
        got,
        (
            REQUEST,
            s.joiner.device,
            b.lo,
            b.hi,
            total,
            want_parts,
            s.sharer.user,
            s.sharer.device
        )
    );
    assert_eq!(
        code(s.joiner.core.history_offer(&GROUP, s.posts[0])),
        "E_CORE_NOT_FOUND",
        "not a held type 7"
    );

    let prints = s.prints(&s.posts);
    assert_eq!(s.import(&b, &[(GROUP, prints)]), (3, 0, vec![]));
    let by = Some(s.sharer.user);
    let want: Vec<_> = s
        .posts
        .iter()
        .enumerate()
        .map(|(m, seq)| (*seq, said(m as u8), 2, by))
        .collect();
    assert_eq!(s.shown(), want);
    assert!(s.gap_rows(&GROUP).is_empty());
    let a = activity(&s.joiner.core)
        .into_iter()
        .find(|a| a.group_id == GROUP)
        .expect("activity");
    assert_eq!((a.unread, a.mentions), (0, 0), "history, not news");
}

/// One held type 7: seq, request id, sender user, sender device, imported.
type Held = (u64, [u8; 16], [u8; 16], [u8; 16], u64);

fn held(core: &Core) -> Vec<Held> {
    let raw = core.core.history_held(&GROUP).expect("history_held");
    decode_strict(&raw, |d| {
        let n = d.array_len()?;
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            d.array(5)?;
            out.push((
                d.uint()?,
                d.bytes_exact()?,
                d.bytes_exact()?,
                d.bytes_exact()?,
                d.uint()?,
            ));
        }
        Ok(out)
    })
    .expect("the held rows' shape")
}

/// Task 26, the joiner's trigger: `history_held` lists the type 7s naming this device, with their
/// authenticated sender, and says once their import ran; another member's store lists none.
#[test]
fn history_held_lists_the_type_sevens_naming_this_device() {
    let mut s = joined(2);
    assert!(held(&s.joiner).is_empty());
    let b = s.build(&[GROUP]);
    let h = s.send(&b);
    assert_eq!(
        held(&s.joiner),
        vec![(h, REQUEST, s.sharer.user, s.sharer.device, 0)]
    );
    assert!(held(&s.sharer).is_empty(), "names another device");
    let prints = s.prints(&s.posts);
    s.import(&b, &[(GROUP, prints)]);
    assert_eq!(
        held(&s.joiner),
        vec![(h, REQUEST, s.sharer.user, s.sharer.device, 1)]
    );
}

/// Review Focus 2: an entry whose envelope is not what was sent (its `C` differs from the
/// fingerprint's) is dropped and counted, never stored; its seq is a gap.
#[test]
fn an_altered_body_is_dropped() {
    let mut s = joined(3);
    let forged = fold_envelope([0x41; 16], EnvelopeType::Message, None, "forged")
        .encode()
        .expect("encode");
    s.tamper(s.posts[1], "envelope", &forged);
    let b = s.build(&[GROUP]);
    s.send(&b);
    let prints = s.prints(&s.posts);
    assert_eq!(
        s.import(&b, &[(GROUP, prints)]),
        (2, 1, vec![(GROUP, s.posts[1], s.posts[1])])
    );
    assert_eq!(s.shown_seqs(), vec![s.posts[0], s.posts[2]]);
    assert!(s.shown().iter().all(|r| r.1 != "forged"));
    assert_eq!(s.gap_seqs(&GROUP), vec![s.posts[1]]);
}

/// Review Focus 2: an entry naming another sender device than the one the instance saw upload
/// it, or another user whose signed list does not list that device, is dropped.
#[test]
fn a_reattributed_entry_is_dropped() {
    let mut s = joined(4);
    let other_device = s.sharer.device;
    s.tamper(s.posts[1], "sender_device", &other_device.as_slice());
    let other_user = s.sharer.user;
    s.tamper(s.posts[2], "sender_user", &other_user.as_slice());
    let b = s.build(&[GROUP]);
    s.send(&b);
    let prints = s.prints(&s.posts);
    assert_eq!(
        s.import(&b, &[(GROUP, prints)]),
        (2, 2, vec![(GROUP, s.posts[1], s.posts[2])])
    );
    assert_eq!(s.shown_seqs(), vec![s.posts[0], s.posts[3]]);
}

/// Review Focus 2 (decision 11): an entry whose receive time or epoch differs from the instance's
/// row is dropped.
#[test]
fn a_redated_entry_is_dropped() {
    let mut s = joined(4);
    let later = (NOW + s.posts[1] + 60) as i64;
    s.tamper(s.posts[1], "recv_ts", &later);
    s.tamper(s.posts[3], "epoch", &7i64);
    let b = s.build(&[GROUP]);
    s.send(&b);
    let prints = s.prints(&s.posts);
    assert_eq!(
        s.import(&b, &[(GROUP, prints)]),
        (
            2,
            2,
            vec![
                (GROUP, s.posts[1], s.posts[1]),
                (GROUP, s.posts[3], s.posts[3])
            ]
        )
    );
    assert_eq!(s.shown_seqs(), vec![s.posts[0], s.posts[2]]);
}

/// The sender device must be in its user's signed device-list history even where the instance's
/// row agrees with the entry (a colluding instance): an unlisted device is dropped, and an entry of
/// a user whose signed list this device does not hold is never shown (fail closed): it waits.
#[test]
fn a_sender_device_outside_the_list_history_is_dropped() {
    let mut s = joined(3);
    s.tamper(s.posts[0], "sender_device", &[0x77u8; 16].as_slice());
    s.tamper(s.posts[2], "sender_user", &[0x78u8; 16].as_slice());
    let b = s.build(&[GROUP]);
    s.send(&b);
    let mut prints = s.prints(&s.posts);
    prints[0].device = [0x77; 16];
    prints[2].user = [0x78; 16];
    assert_eq!(
        s.import(&b, &[(GROUP, prints)]),
        (1, 1, vec![(GROUP, s.posts[0], s.posts[0])])
    );
    assert_eq!(s.shown_seqs(), vec![s.posts[1]]);
    assert_eq!(awaiting(&s.joiner), 1);
}

/// Review Focus 4: a live row is never replaced by a shared copy of the same seq. It keeps its
/// provenance 0, and its entry counts as neither imported nor dropped.
#[test]
fn a_live_row_beats_a_shared_copy_of_the_same_seq() {
    let mut s = joined(2);
    let live = post(
        &mut s.peer,
        &mut s.relay,
        &fold_envelope([0x4f; 16], EnvelopeType::Message, None, "after the join"),
        0,
    );
    s.sharer.sync(&s.relay);
    s.joiner.sync(&s.relay);
    let b = s.build(&[GROUP]);
    s.send(&b);
    let mut seqs = s.posts.clone();
    seqs.push(live);
    let prints = s.prints(&seqs);
    assert_eq!(s.import(&b, &[(GROUP, prints)]), (2, 0, vec![]));
    let by = Some(s.sharer.user);
    assert_eq!(
        s.shown(),
        vec![
            (s.posts[0], said(0), 2, by),
            (s.posts[1], said(1), 2, by),
            (live, "after the join".to_owned(), 0, None),
        ]
    );
}

/// Review Focus 4, the fold (`RESOLVE_SQL`): a shared copy at an earlier seq naming a live
/// message's msg id never makes the live message a repeat. The live row stays the target and keeps
/// the reaction a member added to it live.
#[test]
fn a_shared_copy_never_takes_a_live_messages_place() {
    let mut s = joined(2);
    let live = post(
        &mut s.peer,
        &mut s.relay,
        &fold_envelope([0x40; 16], EnvelopeType::Message, None, "live, same id"),
        0,
    );
    post(
        &mut s.peer,
        &mut s.relay,
        &fold_envelope([0x7e; 16], EnvelopeType::ReactionAdd, Some([0x40; 16]), "+"),
        1,
    );
    s.sharer.sync(&s.relay);
    s.joiner.sync(&s.relay);
    let reactions = |s: &Share| {
        s.joiner
            .timeline(&GROUP)
            .into_iter()
            .find(|r| r.seq == live)
            .expect("the live row")
            .reactions
    };
    assert_eq!(reactions(&s), vec![("+".to_owned(), 1, 0)]);
    let b = s.build(&[GROUP]);
    s.send(&b);
    let prints = s.prints(&s.posts);
    assert_eq!(s.import(&b, &[(GROUP, prints)]).0, 2);
    assert_eq!(
        reactions(&s),
        vec![("+".to_owned(), 1, 0)],
        "the live row is still the target"
    );
}

/// Whether a bundle of GROUP or the next archive chunk that `me` builds has `text`.
fn leaves(me: &mut Core, text: &str) -> bool {
    let b = try_build(me, &[GROUP], -1, 1 << 20).expect("history_bundle_build");
    has_text(&plaintext(&b), text) || archives(me, text)
}

/// `message.deleted` comes while only a copy that another member shared is held, and then a page that was fetched before
/// the deletion brings the live row. The message stays deleted, and no table, bundle or chunk has its text. A bundle can
/// name a group whose catch-up is behind; here one page leaves the row out, and the next one starts at it.
#[test]
fn a_late_live_row_does_not_bring_a_deleted_shared_copy_back() {
    let mut s = joined(1);
    let late = fold_envelope([0x4f; 16], EnvelopeType::Message, None, "zebra crossing");
    let late = post(&mut s.peer, &mut s.relay, &late, 0);
    s.sharer.sync(&s.relay);
    let b = s.build(&[GROUP]);
    let prints = s.prints(&[s.posts[0], late]);
    let at = s.relay.messages.iter().position(|m| m.seq == late);
    let row = s.relay.messages.remove(at.expect("the late row"));
    s.send(&b);
    assert_eq!(s.import(&b, &[(GROUP, prints)]), (2, 0, vec![]));
    assert_eq!(s.shown_seqs(), [s.posts[0], late]);
    s.joiner.core.message_deleted(&GROUP, late).expect("op 21");
    let from = format!("UPDATE app_groups SET next_seq = {late} WHERE group_id = ?1");
    joiner_sql(&s, &from, &GROUP);
    s.joiner
        .core
        .group_apply(&GROUP, &[0x80], &encode_messages(&[&row]), late)
        .expect("the late page");
    let row = s.joiner.row_at(&GROUP, late);
    assert_eq!((row.status, row.body.as_str()), (2, ""));
    assert_eq!(s.joiner.places("zebra crossing"), [""; 0]);
    assert!(!leaves(&mut s.joiner, "zebra crossing"));
}

/// The first entry of the removal feed, for the message at `target_seq`, by a signer this device does not know.
fn unchecked_removal(target_seq: u64) -> RemovalFeedEntry {
    let proof = RemovalProof {
        request_id: MsgId::from_bytes([0xd1; 16]),
        actor_user: UserId::from_bytes([0xd2; 16]),
        actor_device: DeviceId::from_bytes([0xd3; 16]),
        community_id: CommunityId::from_bytes(COMMUNITY),
        group_id: MsgId::from_bytes(GROUP),
        target_seq,
        expires: NOW + 30,
    };
    RemovalFeedEntry {
        revision: 1,
        proof: proof.encode().expect("proof"),
        signature: [7; 64],
        accepted_at: NOW + 1,
    }
}

/// A newcomer reads the removal feed before a member's bundle comes. An entry it cannot check names the author's delete,
/// or their edit: the row is still imported and still counts, so the deleted message is not shown and the old text of
/// the edited one is not back.
#[test]
fn an_unverified_removal_does_not_undo_a_shared_delete_or_edit() {
    let message = fold_envelope([0x40; 16], EnvelopeType::Message, None, "first text");
    for (kind, body, shown) in [
        (EnvelopeType::Delete, "", ""),
        (EnvelopeType::Edit, "second text", "second text"),
    ] {
        let fold = fold_envelope([0x41; 16], kind, Some([0x40; 16]), body);
        let rows = [message.clone(), fold];
        let mut s = joined_after(RawPeer::new(0xe5, 0xe6), &rows, None);
        // The sharer still has the message, as one who missed the delete would.
        let envelope = message.encode().expect("envelope");
        s.tamper(s.posts[0], "status", &0);
        s.tamper(s.posts[0], "envelope", &envelope);
        let entry = unchecked_removal(s.posts[1]);
        let read = s.joiner.core.ingest_removals(&GROUP, &[entry]);
        assert_eq!(read.expect("the feed moves on"), 1);
        let b = s.build(&[GROUP]);
        s.send(&b);
        let prints = s.prints(&s.posts);
        assert_eq!(s.import(&b, &[(GROUP, prints)]), (2, 0, vec![]), "{kind:?}");
        let row = s.joiner.row_at(&GROUP, s.posts[0]);
        assert_eq!(row.body, shown, "{kind:?}");
        assert_eq!(row.status == 2, kind == EnvelopeType::Delete, "{kind:?}");
    }
}

/// A fingerprint row inside the bundle's range with no entry is a gap, stored and shown in the
/// timeline as one gap row in the 21-element shape (status 1, `E_HISTORY_GAP`, provenance 2, no
/// sharer, at the gap's highest seq). A row below the range is no gap: the bundle stops there.
#[test]
fn withheld_messages_become_a_gap() {
    let mut s = joined(5);
    for seq in [s.posts[0], s.posts[2], s.posts[3]] {
        s.tamper(seq, "status", &1i64);
    }
    let b = s.build(&[GROUP]);
    let taken: Vec<u64> = bundle(&b).2.iter().map(|e| e.seq).collect();
    assert_eq!(taken, vec![s.posts[4], s.posts[1]]);
    s.send(&b);
    let prints = s.prints(&s.posts);
    assert_eq!(
        s.import(&b, &[(GROUP, prints)]),
        (2, 0, vec![(GROUP, s.posts[2], s.posts[3])])
    );
    let rows = s.joiner.timeline(&GROUP);
    assert_eq!(
        rows.iter().map(|r| r.seq).collect::<Vec<_>>(),
        vec![s.posts[1], s.posts[3], s.posts[4]],
        "the gap sits between the rows it separates"
    );
    let gap = &rows[1];
    assert_eq!(
        (
            gap.status,
            gap.reason.as_str(),
            gap.sender_user,
            gap.msg_id,
            gap.ty,
            gap.body.as_str(),
            gap.provenance,
            gap.shared_by
        ),
        (1, GAP, None, None, None, "", 2, None)
    );
    let stored_gaps: i64 = s
        .joiner
        .probe
        .lock()
        .expect("lock")
        .query_row(
            "SELECT COUNT(*) FROM app_history_gaps WHERE group_id = ?1 AND lo = ?2 AND hi = ?3",
            rusqlite::params![GROUP.as_slice(), s.posts[2] as i64, s.posts[3] as i64],
            |r| r.get(0),
        )
        .expect("app_history_gaps");
    assert_eq!(stored_gaps, 1);
    assert_eq!(mine(&s.joiner).unread, 0, "a gap is not news");
}

/// A message with `body`, an edit of it and a later message, which a joiner has not read.
fn edited_history(peer: RawPeer, body: &str, peer_kind: Option<u8>) -> Share {
    let sent = [
        fold_envelope(FIRST, EnvelopeType::Message, None, body),
        fold_envelope([0x52; 16], EnvelopeType::Edit, Some(FIRST), "second words"),
        fold_envelope([0x53; 16], EnvelopeType::Message, None, "still here"),
    ];
    joined_after(peer, &sent, peer_kind)
}

/// A sharer on an older client sends an edit whose message the joiner does not take. The edit is not kept, and its seq
/// is a gap. A later import that brings the message brings the edit too.
#[test]
fn an_imported_edit_without_its_message_is_not_kept() {
    let mut s = edited_history(RawPeer::new(0xe5, 0xe6), "first words", None);
    let [message, edit, later] = s.posts[..] else {
        panic!("three posts")
    };
    let b = s.build(&[GROUP]);
    s.send(&b);
    // Without its fingerprint the message is dropped, as if the bundle had never carried it.
    let prints = s.prints(&[edit, later]);
    assert_eq!(
        s.import(&b, &[(GROUP, prints)]),
        (1, 2, vec![(GROUP, edit, edit)])
    );
    assert!(!stored_at(&s.joiner, edit));
    assert_eq!(s.shown_seqs(), vec![later]);

    let prints = s.prints(&[message, edit, later]);
    assert_eq!(s.import(&b, &[(GROUP, prints)]), (2, 0, vec![]));
    let bodies: Vec<String> = s.shown().into_iter().map(|r| r.1).collect();
    assert_eq!(bodies, ["second words", "still here"]);
}

/// The message of a bundle was removed here before, and its edit does not stay without it. Nothing of the bundle is left,
/// and yet it was imported: it is not fetched again.
#[test]
fn a_bundle_of_which_nothing_stays_was_imported() {
    let sent = [
        fold_envelope(FIRST, EnvelopeType::Message, None, "first words"),
        fold_envelope([0x52; 16], EnvelopeType::Edit, Some(FIRST), "second words"),
    ];
    let mut s = joined_after(RawPeer::new(0xe5, 0xe6), &sent, None);
    s.joiner
        .core
        .message_deleted(&GROUP, s.posts[0])
        .expect("deleted");
    let b = s.build(&[GROUP]);
    s.send(&b);
    assert_eq!(held(&s.joiner)[0].4, 0);
    let prints = s.prints(&s.posts);
    let (imported, dropped, _) = s.import(&b, &[(GROUP, prints)]);
    assert_eq!((imported, dropped), (0, 1));
    assert!(s.shown().is_empty());
    assert_eq!(held(&s.joiner)[0].4, 1);
}

/// A second bundle for the same request (a replacement claimant's) fills what the first left out:
/// the imports merge by seq, an entry already held is neither imported nor dropped, and the gap
/// it fills goes.
#[test]
fn two_partial_imports_merge_by_seq() {
    let mut s = joined(5);
    for seq in [s.posts[1], s.posts[2]] {
        s.tamper(seq, "status", &1i64);
    }
    let first = s.build(&[GROUP]);
    s.send(&first);
    let prints = s.prints(&s.posts);
    assert_eq!(
        s.import(&first, &[(GROUP, prints.clone())]),
        (3, 0, vec![(GROUP, s.posts[1], s.posts[2])])
    );
    assert_eq!(s.gap_seqs(&GROUP), vec![s.posts[2]]);

    for seq in [s.posts[1], s.posts[2]] {
        s.tamper(seq, "status", &0i64);
    }
    let second = s.build(&[GROUP]);
    s.send(&second);
    // The first bundle's parts still name the first type 7 and import nothing new.
    assert_eq!(
        s.import(&first, &[(GROUP, prints.clone())]),
        (0, 0, vec![(GROUP, s.posts[1], s.posts[2])])
    );
    assert_eq!(s.import(&second, &[(GROUP, prints)]), (2, 0, vec![]));
    assert_eq!(s.shown_seqs(), s.posts);
    assert!(s.gap_rows(&GROUP).is_empty());
}

/// Gaps are worked out for each group against its own entries: a bundle spans GROUP and its gone
/// predecessor OLD_GROUP, and one `lo`/`hi` covers both. A fingerprint of GROUP above GROUP's own
/// entries but inside the bundle's range is no gap; a missing row inside OLD_GROUP's entries is.
#[test]
fn gaps_are_worked_out_per_group() {
    let mut s = joined(3);
    for core in [&s.sharer, &s.joiner] {
        core.probe
            .lock()
            .expect("lock")
            .execute(
                "INSERT INTO app_groups (group_id, kind, target_id, state) VALUES (?1, 0, ?2, 4)",
                rusqlite::params![OLD_GROUP.as_slice(), CHANNEL.as_slice()],
            )
            .expect("the old group");
    }
    // OLD_GROUP's rows are older than GROUP's, at higher seqs; 102 is withheld (unreadable).
    let mut old_prints = Vec::new();
    for seq in 100..=103u64 {
        let env = fold_envelope(
            [0x90 + seq as u8; 16],
            EnvelopeType::Message,
            None,
            &format!("old {seq}"),
        );
        let recv_ts = NOW - 50_000 + seq;
        s.sharer
            .probe
            .lock()
            .expect("lock")
            .execute(
                "INSERT INTO app_messages (group_id, seq, epoch, recv_ts, status, sender_user, \
                 sender_device, msg_id, type, body, envelope, franking_tag) \
                 VALUES (?1, ?2, 1, ?3, ?4, ?5, ?6, ?7, 0, ?8, ?9, x'00')",
                rusqlite::params![
                    OLD_GROUP.as_slice(),
                    seq as i64,
                    recv_ts as i64,
                    i64::from(seq == 102),
                    s.peer.user.as_slice(),
                    s.peer.device.as_slice(),
                    env.msg_id.as_bytes().as_slice(),
                    env.body,
                    env.encode().expect("encode")
                ],
            )
            .expect("an old row");
        old_prints.push(Print {
            seq,
            epoch: 1,
            user: s.peer.user,
            device: s.peer.device,
            c: env.commitment().expect("C"),
            t: [0x01; 32],
            recv_ts,
        });
    }
    let b = s.build(&[GROUP, OLD_GROUP]);
    assert_eq!((b.lo, b.hi), (s.posts[0], 103));
    s.send(&b);
    let mut prints = s.prints(&s.posts);
    // A fingerprint of GROUP past its own entries, inside the bundle's single range.
    let mut stray = prints[0];
    stray.seq = 60;
    prints.push(stray);
    let (imported, dropped, gaps) = s.import(&b, &[(GROUP, prints), (OLD_GROUP, old_prints)]);
    assert_eq!((imported, dropped), (6, 0));
    assert_eq!(gaps, vec![(OLD_GROUP, 102, 102)]);
    assert!(s.gap_rows(&GROUP).is_empty());
    assert_eq!(s.gap_seqs(&OLD_GROUP), vec![102]);
}

/// A bundle whose sealed header names another request than its type 7 is refused whole, with
/// nothing stored; so is a sharer other than the type 7's sender, and parts no held type 7 names.
#[test]
fn a_bundle_whose_header_names_another_request_is_refused_whole() {
    let mut s = joined(2);
    let b = try_build(&mut s.sharer, &[GROUP], -1, 1 << 20).expect("build");
    let h = s.send(&b);
    // A second build for another request, under its own keys; a dishonest sharer's type 7 names
    // REQUEST but points at it.
    let other = s
        .sharer
        .core
        .history_bundle_build(&[0x0b; 16], &channel_groups(&[GROUP]), -1, NOW, 1 << 20)
        .map(decode_built)
        .expect("another request's bundle");
    let mut env = Envelope::decode(&{
        let probe = s.joiner.probe.lock().expect("lock");
        probe
            .query_row(
                "SELECT envelope FROM app_messages WHERE group_id = ?1 AND seq = ?2",
                rusqlite::params![GROUP.as_slice(), h as i64],
                |r| r.get::<_, Vec<u8>>(0),
            )
            .expect("the held type 7")
    })
    .expect("a type 7");
    env.msg_id = MsgId::from_bytes([0x6d; 16]);
    env.attachments = other
        .parts
        .iter()
        .map(|p| Attachment {
            blob_id: p.blob_id,
            key: p.key,
            nonce: p.nonce,
            size: p.size,
            mime: HISTORY_MIME.to_owned(),
            w: None,
            h: None,
            thumb: None,
            name: String::new(),
        })
        .collect();
    s.joiner
        .probe
        .lock()
        .expect("lock")
        .execute(
            "INSERT INTO app_messages (group_id, seq, epoch, recv_ts, status, sender_user, \
             sender_device, msg_id, type, body, envelope, franking_tag) \
             VALUES (?1, 900, 1, ?2, 0, ?3, ?4, ?5, 7, ?6, ?7, x'00')",
            rusqlite::params![
                GROUP.as_slice(),
                NOW as i64,
                s.sharer.user.as_slice(),
                s.sharer.device.as_slice(),
                [0x6du8; 16].as_slice(),
                env.body,
                env.encode().expect("encode")
            ],
        )
        .expect("the dishonest type 7");
    let prints = s.prints(&s.posts);
    assert_eq!(
        code(s.try_import(&other, &[(GROUP, prints.clone())])),
        "E_CORE_INPUT"
    );
    assert!(s.shown().is_empty(), "nothing is stored");

    // The honest bundle, from someone else than its sender, is refused too: the peer sent no
    // type 7 naming these parts, the sharer did.
    let fps = fingerprints(&[(GROUP, prints.clone())]);
    assert_eq!(
        code(
            s.joiner
                .core
                .history_import(&REQUEST, &GROUP, &s.peer.user, &parts_of(&b), &fps)
        ),
        "E_CORE_INPUT"
    );
    // Parts no held type 7 names.
    let mut stray = decode_built(b.raw.clone());
    stray.parts[0].stored[0] ^= 1;
    assert_eq!(
        code(s.try_import(&stray, &[(GROUP, prints.clone())])),
        "E_CORE_NOT_FOUND"
    );
    assert!(s.shown().is_empty(), "nothing is stored");
    assert_eq!(s.import(&b, &[(GROUP, prints)]).0, 2);
}

// --- Task 24 fix round 1: the uploader user is bound (R78), the sharer is the authenticated one
// (R79), a re-sent type 7 cannot block an import, and entries stay inside the type 7's range. ---

/// The joiner's held type 7 at `h`, decoded.
fn held_envelope(s: &Share, h: u64) -> Envelope {
    let probe = s.joiner.probe.lock().expect("lock");
    let bytes = probe
        .query_row(
            "SELECT envelope FROM app_messages WHERE group_id = ?1 AND seq = ?2",
            rusqlite::params![GROUP.as_slice(), h as i64],
            |r| r.get::<_, Vec<u8>>(0),
        )
        .expect("the held type 7");
    Envelope::decode(&bytes).expect("a type 7")
}

/// Mallory (user 0xc5, device 0xc6), another member, joins after the joiner; the joiner holds her
/// signed list v1, and with `naming_peer` a v2 that also lists the peer's device id as hers (a
/// user signs only her own list, and may name any device id in it).
fn mallory(s: &mut Share, naming_peer: bool) -> RawPeer {
    let mut m = RawPeer::new(0xc5, 0xc6);
    let join = m.join_external(&mut s.relay);
    s.peer.apply_commit(&s.relay, join);
    s.sharer.sync(&s.relay);
    s.joiner.sync(&s.relay);
    let body = m.device_list_body();
    ingest_list_body(&mut s.joiner, &s.relay, m.user, m.device, &body);
    if naming_peer {
        let blob = decode_strict(&body, |d| {
            d.array(4)?;
            d.uint()?;
            let blob = d.bytes()?.to_vec();
            d.skip()?;
            d.skip()?;
            Ok(blob)
        })
        .expect("list body");
        let v1 = DeviceList::decode(&blob).expect("v1");
        let v2 = sec_next(
            &v1,
            vec![v1.unsigned.entries[0].clone(), sec_entry(&s.peer)],
            0xc5u8.wrapping_add(0x40),
        );
        sec_ingest(&mut s.joiner, &s.relay, &m.user, m.device, &[&v1, &v2]);
    }
    m
}

/// `from` re-sends the joiner's held type 7 at `h` as its own message (a new msg id, class 2), as
/// any member who decrypted it can; the joiner syncs and accepts it. Answers its seq.
fn resend(s: &mut Share, from: &mut RawPeer, h: u64) -> u64 {
    let mut env = held_envelope(s, h);
    env.msg_id = MsgId::from_bytes([0x6e; 16]);
    let seq = post(from, &mut s.relay, &env, 2);
    s.joiner.sync(&s.relay);
    assert_eq!(stored(&s.joiner, seq), (0, String::new(), Some(7)));
    seq
}

/// Ruling R78: a sharer whose own signed list names another user's device id, and who attributes
/// that user's real message to herself, gets the entry dropped: the instance's fingerprint row
/// names the user who uploaded it. Mallory sends the type 7 as her own, so she is its
/// MLS-authenticated sharer: she re-sends it, and the joiner holds no earlier copy (the original
/// row is taken out of its store, as if Mallory had sealed the bundle herself).
#[test]
fn a_sharer_listing_another_users_device_cannot_take_its_message() {
    let mut s = joined(3);
    let mut m = mallory(&mut s, true);
    let thief = m.user;
    s.tamper(s.posts[1], "sender_user", &thief.as_slice());
    let b = s.build(&[GROUP]);
    let h = s.send(&b);
    resend(&mut s, &mut m, h);
    s.joiner
        .probe
        .lock()
        .expect("lock")
        .execute(
            "DELETE FROM app_messages WHERE group_id = ?1 AND seq = ?2",
            rusqlite::params![GROUP.as_slice(), h as i64],
        )
        .expect("only Mallory's envelope is held");
    let prints = s.prints(&s.posts);
    let out = s
        .joiner
        .core
        .history_import(
            &REQUEST,
            &GROUP,
            &thief,
            &parts_of(&b),
            &fingerprints(&[(GROUP, prints)]),
        )
        .expect("history_import");
    assert_eq!(
        decode_outcome(&out),
        (2, 1, vec![(GROUP, s.posts[1], s.posts[1])])
    );
    let by = Some(thief);
    assert_eq!(
        s.shown(),
        vec![(s.posts[0], said(0), 2, by), (s.posts[2], said(2), 2, by)]
    );
}

/// Review I2: every member decrypts the type 7, and another member re-sending a copy at a newer
/// seq cannot block the import from the real sharer's row.
#[test]
fn a_re_sent_history_envelope_cannot_block_the_import() {
    let mut s = joined(2);
    let mut m = mallory(&mut s, false);
    let b = s.build(&[GROUP]);
    let h = s.send(&b);
    let copy = resend(&mut s, &mut m, h);
    assert!(copy > h, "the copy is newer");
    let prints = s.prints(&s.posts);
    assert_eq!(s.import(&b, &[(GROUP, prints)]), (2, 0, vec![]));
    let by = Some(s.sharer.user);
    assert!(s.shown().iter().all(|r| r.3 == by));
}

/// Task 26 review I2 (the earliest-sender ruling): Mallory re-sends the sharer's type 7, and a
/// colluding instance names her the request's claimant, so a client would pass her as the sharer.
/// The earliest envelope with these parts is the sharer's: the import under Mallory is refused
/// whole, nothing is stored, and the sharer's own import still labels every row with the sharer.
#[test]
fn a_re_sent_copy_never_takes_the_sharers_label() {
    let mut s = joined(2);
    let mut m = mallory(&mut s, false);
    let b = s.build(&[GROUP]);
    let h = s.send(&b);
    resend(&mut s, &mut m, h);
    let prints = s.prints(&s.posts);
    let copier = m.user;
    let refused = s.joiner.core.history_import(
        &REQUEST,
        &GROUP,
        &copier,
        &parts_of(&b),
        &fingerprints(&[(GROUP, prints.clone())]),
    );
    assert_eq!(code(refused), "E_CORE_INPUT");
    assert!(s.shown().is_empty(), "nothing is stored");
    assert_eq!(s.import(&b, &[(GROUP, prints)]), (2, 0, vec![]));
    let by = Some(s.sharer.user);
    assert!(s.shown().iter().all(|r| r.3 == by));
}

/// Task 26 re-review N1: a member who decrypted the sharer's type 7 re-posts it with its group
/// rewritten into another channel's group, where it lands at a lower seq (seqs are per group). The
/// earliest-sender decision is taken in the importing group only: the copy elsewhere neither
/// blocks the sharer's import nor decides it.
#[test]
fn a_copy_in_another_group_cannot_block_the_import() {
    const ELSEWHERE: [u8; 16] = [0x3c; 16];
    let mut s = joined(2);
    let b = s.build(&[GROUP]);
    let h = s.send(&b);
    let mut env = held_envelope(&s, h);
    let mut body = HistoryBody::parse(&env.body).expect("a history body");
    body.group_id = ELSEWHERE;
    env.body = body.to_body();
    env.msg_id = MsgId::from_bytes([0x3d; 16]);
    s.joiner
        .probe
        .lock()
        .expect("lock")
        .execute(
            "INSERT INTO app_messages (group_id, seq, epoch, recv_ts, status, sender_user, \
             sender_device, msg_id, type, body, envelope, franking_tag) \
             VALUES (?1, 1, 1, ?2, 0, ?3, ?4, ?5, 7, ?6, ?7, x'00')",
            rusqlite::params![
                ELSEWHERE.as_slice(),
                NOW as i64,
                [0xc5u8; 16].as_slice(),
                [0xc6u8; 16].as_slice(),
                [0x3du8; 16].as_slice(),
                env.body,
                env.encode().expect("encode")
            ],
        )
        .expect("the copy in another group");
    assert!(h > 1, "the copy's seq is lower");
    let prints = s.prints(&s.posts);
    assert_eq!(s.import(&b, &[(GROUP, prints)]), (2, 0, vec![]));
    let by = Some(s.sharer.user);
    assert!(s.shown().iter().all(|r| r.3 == by));
}

/// Ruling R79: an entry the sharer held as shared already is labelled with the sharer that sent
/// it (MLS-authenticated), never with the unverifiable first sharer the bundle names.
#[test]
fn a_reshared_entry_is_labelled_with_its_authenticated_sharer() {
    let mut s = joined(2);
    s.tamper(s.posts[0], "provenance", &2i64);
    s.tamper(s.posts[0], "shared_by", &[0x5au8; 16].as_slice());
    let b = s.build(&[GROUP]);
    assert!(
        bundle(&b)
            .2
            .iter()
            .any(|e| e.provenance == 2 && e.shared_by == Some([0x5a; 16])),
        "the bundle names a first sharer"
    );
    s.send(&b);
    let prints = s.prints(&s.posts);
    assert_eq!(s.import(&b, &[(GROUP, prints)]), (2, 0, vec![]));
    let by = Some(s.sharer.user);
    assert_eq!(
        s.shown(),
        vec![(s.posts[0], said(0), 2, by), (s.posts[1], said(1), 2, by)]
    );
}

/// Review M5 (defence in depth): an entry outside the type 7's `[lo, hi]` is dropped even when
/// its fingerprint matches, and marks no gap. The sharer's type 7 here claims a narrower range
/// than its bundle holds.
#[test]
fn an_entry_outside_the_type_sevens_range_is_dropped() {
    let mut s = joined(3);
    let b = s.build(&[GROUP]);
    let h = s.send(&b);
    let mut env = held_envelope(&s, h);
    let mut body = HistoryBody::parse(&env.body).expect("a history body");
    body.lo_seq = s.posts[1];
    env.body = body.to_body();
    env.msg_id = MsgId::from_bytes([0x6f; 16]);
    // The narrower type 7 is the only one held (the earliest envelope with these parts decides).
    s.joiner
        .probe
        .lock()
        .expect("lock")
        .execute(
            "DELETE FROM app_messages WHERE group_id = ?1 AND seq = ?2",
            rusqlite::params![GROUP.as_slice(), h as i64],
        )
        .expect("the wide type 7 taken out");
    s.joiner
        .probe
        .lock()
        .expect("lock")
        .execute(
            "INSERT INTO app_messages (group_id, seq, epoch, recv_ts, status, sender_user, \
             sender_device, msg_id, type, body, envelope, franking_tag) \
             VALUES (?1, 900, 1, ?2, 0, ?3, ?4, ?5, 7, ?6, ?7, x'00')",
            rusqlite::params![
                GROUP.as_slice(),
                NOW as i64,
                s.sharer.user.as_slice(),
                s.sharer.device.as_slice(),
                [0x6fu8; 16].as_slice(),
                env.body,
                env.encode().expect("encode")
            ],
        )
        .expect("the narrower type 7");
    let prints = s.prints(&s.posts);
    assert_eq!(s.import(&b, &[(GROUP, prints)]), (2, 1, vec![]));
    assert_eq!(s.shown_seqs(), vec![s.posts[1], s.posts[2]]);
}

// ---- Releases channel (Task 12, protocol/04 § Envelope limits) ----
//
// A shared entry carries no credential, so a type-0 body over 4 000 bytes is shown only from an
// account the instance attests as a Bot. Without an attestation the verified entry waits, never
// shown and still a gap, until the sender's kind is known: then it is stored as shared history (a
// Bot) or dropped (anyone else).

/// Entries waiting for their sender's attested kind.
fn awaiting(me: &Core) -> i64 {
    me.probe
        .lock()
        .expect("lock")
        .query_row("SELECT COUNT(*) FROM app_awaiting_kind", [], |r| r.get(0))
        .expect("count")
}

/// A member's long post, which the sharer's own core refused on receipt and a sharer that skips
/// the check put in its bundle anyway (the stored row tampered back to readable).
fn member_long_post(peer_kind: Option<u8>) -> (Share, Built) {
    let long = "a".repeat(4_001);
    let bodies = [said(0), long.clone(), said(2)];
    let mut s = joined_with(RawPeer::new(0xe5, 0xe6), &bodies, peer_kind);
    assert_eq!(
        stored(&s.sharer, s.posts[1]),
        (1, "E_ENVELOPE_LIMIT".to_owned(), None),
        "the sharer's core refused it on receipt"
    );
    let sent = fold_envelope([0x41; 16], EnvelopeType::Message, None, &long)
        .encode()
        .expect("encode");
    s.tamper(s.posts[1], "status", &0i64);
    s.tamper(s.posts[1], "type", &0i64);
    s.tamper(s.posts[1], "sender_user", &s.peer.user.as_slice());
    s.tamper(s.posts[1], "envelope", &sent);
    let b = s.build(&[GROUP]);
    s.send(&b);
    (s, b)
}

#[test]
fn a_shared_history_entry_over_4000_from_a_member_is_dropped() {
    let (mut s, b) = member_long_post(Some(0));
    let prints = s.prints(&s.posts);
    assert_eq!(
        s.import(&b, &[(GROUP, prints)]),
        (2, 1, vec![(GROUP, s.posts[1], s.posts[1])])
    );
    assert_eq!(s.shown_seqs(), vec![s.posts[0], s.posts[2]]);
    assert_eq!(awaiting(&s.joiner), 0, "refused for good, nothing waits");
}

/// Unattested at the import, then attested as a person: it waited unseen, and is dropped.
#[test]
fn a_shared_long_post_from_a_member_waits_then_is_dropped() {
    let (mut s, b) = member_long_post(None);
    let prints = s.prints(&s.posts);
    assert_eq!(
        s.import(&b, &[(GROUP, prints)]),
        (2, 0, vec![(GROUP, s.posts[1], s.posts[1])]),
        "neither stored nor dropped yet"
    );
    assert_eq!(awaiting(&s.joiner), 1);
    let peer = s.peer.user;
    s.joiner
        .core
        .account_kind_ingest(&peer, &account_kind_attestation(&peer, 0))
        .expect("attested");
    assert_eq!(s.shown_seqs(), vec![s.posts[0], s.posts[2]]);
    assert_eq!(s.gap_seqs(&GROUP), vec![s.posts[1]], "still a gap");
    assert_eq!(awaiting(&s.joiner), 0);
}

/// The Bot's long post, attested as the Bot's at the joiner, is imported whole.
#[test]
fn a_shared_history_entry_of_16000_from_the_bot_is_imported() {
    let long = "a".repeat(16_000);
    let bodies = [said(0), long.clone()];
    let mut s = joined_with(RawPeer::new_bot(0xe5, 0xe6), &bodies, Some(1));
    let b = s.build(&[GROUP]);
    s.send(&b);
    let prints = s.prints(&s.posts);
    assert_eq!(s.import(&b, &[(GROUP, prints)]), (2, 0, vec![]));
    let shown = s.shown();
    assert_eq!(shown.len(), 2);
    assert_eq!(shown[1].1, long);
}

/// A shared row carries no credential, so its sender's kind is the instance's attestation of the
/// account: the Bot's shared post shows as the Bot's (releases plan, Task 21: a newcomer's past
/// releases posts), a member's as a member's, and a sender with none held shows no kind.
#[test]
fn a_shared_post_shows_its_senders_attested_kind() {
    let kinds = |peer: RawPeer, kind: Option<u8>| {
        let mut s = joined_with(peer, &[said(0)], kind);
        let b = s.build(&[GROUP]);
        s.send(&b);
        let prints = s.prints(&s.posts);
        assert_eq!(s.import(&b, &[(GROUP, prints)]), (1, 0, vec![]));
        s.joiner
            .timeline(&GROUP)
            .into_iter()
            .filter(|r| r.reason != GAP)
            .map(|r| (r.provenance, r.sender_kind))
            .collect::<Vec<_>>()
    };
    assert_eq!(kinds(RawPeer::new_bot(0xe5, 0xe6), Some(1)), [(2, Some(1))]);
    assert_eq!(kinds(RawPeer::new(0xe5, 0xe6), Some(0)), [(2, Some(0))]);
    assert_eq!(kinds(RawPeer::new(0xe5, 0xe6), None), [(2, None)]);
}

/// A joiner that holds no attestation for the Bot yet keeps its verified long post waiting, then
/// shows it as shared history once the attestation arrives, and the gap closes.
#[test]
fn a_shared_bot_post_waits_for_the_attestation_then_shows() {
    let long = "a".repeat(16_000);
    let bodies = [said(0), long.clone()];
    let mut s = joined_with(RawPeer::new_bot(0xe5, 0xe6), &bodies, Some(1));
    let peer = s.peer.user;
    s.joiner
        .probe
        .lock()
        .expect("lock")
        .execute(
            "DELETE FROM app_account_kinds WHERE user_id = ?1",
            [peer.as_slice()],
        )
        .expect("the joiner has not met the Bot's attestation yet");
    let b = s.build(&[GROUP]);
    s.send(&b);
    let prints = s.prints(&s.posts);
    assert_eq!(
        s.import(&b, &[(GROUP, prints)]),
        (1, 0, vec![(GROUP, s.posts[1], s.posts[1])])
    );
    assert_eq!(
        s.shown_seqs(),
        vec![s.posts[0]],
        "never shown while unattested"
    );
    assert_eq!(awaiting(&s.joiner), 1);
    s.joiner
        .core
        .account_kind_ingest(&peer, &account_kind_attestation(&peer, 1))
        .expect("attested");
    let by = Some(s.sharer.user);
    assert_eq!(
        s.shown(),
        vec![
            (s.posts[0], said(0), 2, by),
            (s.posts[1], long.clone(), 2, by)
        ]
    );
    assert!(s.gap_seqs(&GROUP).is_empty(), "the gap closed");
    assert_eq!(awaiting(&s.joiner), 0);
}

/// The Bot's verified long post, imported by a joiner that holds no attestation for the Bot: it
/// waits (fix round 2 builds on it).
fn waiting_bot_post() -> Share {
    let bodies = [said(0), "a".repeat(16_000)];
    let mut s = joined_with(RawPeer::new_bot(0xe5, 0xe6), &bodies, Some(1));
    let peer = s.peer.user;
    s.joiner
        .probe
        .lock()
        .expect("lock")
        .execute(
            "DELETE FROM app_account_kinds WHERE user_id = ?1",
            [peer.as_slice()],
        )
        .expect("the joiner has not met the Bot's attestation yet");
    let b = s.build(&[GROUP]);
    s.send(&b);
    let prints = s.prints(&s.posts);
    assert_eq!(
        s.import(&b, &[(GROUP, prints)]),
        (1, 0, vec![(GROUP, s.posts[1], s.posts[1])])
    );
    assert_eq!(awaiting(&s.joiner), 1);
    s
}

/// Whether the joiner stores any row of GROUP at `seq`.
fn stored_at(me: &Core, seq: u64) -> bool {
    me.probe
        .lock()
        .expect("lock")
        .query_row(
            "SELECT COUNT(*) FROM app_messages WHERE group_id = ?1 AND seq = ?2",
            rusqlite::params![GROUP.as_slice(), seq as i64],
            |r| r.get::<_, i64>(0),
        )
        .expect("count")
        > 0
}

/// Fix round 2 (R1): the release runs the import's group check again. A group this device no
/// longer holds as the entry's text group (its row gone, here without the purge) never gets the
/// post back.
#[test]
fn a_shared_long_post_released_after_its_group_is_forgotten_is_dropped() {
    let mut s = waiting_bot_post();
    s.joiner
        .probe
        .lock()
        .expect("lock")
        .execute(
            "DELETE FROM app_groups WHERE group_id = ?1",
            [GROUP.as_slice()],
        )
        .expect("the group row is gone");
    let peer = s.peer.user;
    s.joiner
        .core
        .account_kind_ingest(&peer, &account_kind_attestation(&peer, 1))
        .expect("attested");
    assert!(!stored_at(&s.joiner, s.posts[1]), "never stored");
    assert_eq!(awaiting(&s.joiner), 0);
}

const SECOND_DEVICE: [u8; 16] = [0xd4; 16];

/// The peer's second device joins, and its list v2 revokes the first, the sender of every post.
fn revoke_first_device(s: &mut Share) {
    revoke_or_leave_out_first_device(s, true);
}

fn revoke_or_leave_out_first_device(s: &mut Share, revoke: bool) {
    let ssk = s.peer.user[0].wrapping_add(0x40);
    let mut second = RawPeer::new_with_keys(s.peer.user[0], 0xd4, s.peer.user[0], ssk);
    second.join_external(&mut s.relay);
    s.joiner.sync(&s.relay);
    let v1 = list_of(&s.peer.device_list_body());
    let mut revoked = v1.unsigned.entries[0].clone();
    revoked.revoked_at = Some(NOW + 4);
    let mut entries = vec![revoked, sec_entry(&second)];
    if !revoke {
        entries.remove(0);
    }
    let v2 = sec_next(&v1, entries, ssk);
    let peer = s.peer.user;
    assert_eq!(second.device, SECOND_DEVICE);
    sec_ingest(&mut s.joiner, &s.relay, &peer, second.device, &[&v1, &v2]);
}

/// Fix round 2 (R1): the release runs the import's list check again. A signed list that revokes
/// the sender's device between the wait and the attestation drops the post.
#[test]
fn a_shared_long_post_from_a_device_refused_meanwhile_is_dropped() {
    let mut s = waiting_bot_post();
    revoke_first_device(&mut s);
    let peer = s.peer.user;
    s.joiner
        .core
        .account_kind_ingest(&peer, &account_kind_attestation(&peer, 1))
        .expect("attested");
    assert!(!stored_at(&s.joiner, s.posts[1]), "never stored");
    assert_eq!(s.shown_seqs(), vec![s.posts[0]]);
    assert_eq!(awaiting(&s.joiner), 0);
}

/// Fix round 3 (N1): "Delete wins" reaches a shared post still waiting for its sender's kind.
#[test]
fn a_shared_post_deleted_while_it_waits_is_never_shown() {
    let mut s = waiting_bot_post();
    s.joiner
        .core
        .message_deleted(&GROUP, s.posts[1])
        .expect("op 21");
    let peer = s.peer.user;
    s.joiner
        .core
        .account_kind_ingest(&peer, &account_kind_attestation(&peer, 1))
        .expect("attested");
    assert_eq!(s.shown_seqs(), vec![s.posts[0]], "never shown");
    assert_eq!(awaiting(&s.joiner), 0);
}

/// `edited_history` of a Bot's long post, imported by a joiner that holds no attestation for the Bot: the post waits and
/// the edit is stored.
fn waiting_edited_post() -> Share {
    let long = "a".repeat(16_000);
    let mut s = edited_history(RawPeer::new_bot(0xe5, 0xe6), &long, Some(1));
    let [message, edit, _] = s.posts[..] else {
        panic!("three posts")
    };
    joiner_sql(
        &s,
        "DELETE FROM app_account_kinds WHERE user_id = ?1",
        &s.peer.user,
    );
    let b = s.build(&[GROUP]);
    s.send(&b);
    let prints = s.prints(&s.posts);
    assert_eq!(
        s.import(&b, &[(GROUP, prints)]),
        (2, 0, vec![(GROUP, message, message)])
    );
    assert_eq!(awaiting(&s.joiner), 1);
    assert!(stored_at(&s.joiner, edit));
    s
}

/// Changes one row of the joiner's store; `sql` names `value` as `?1`.
fn joiner_sql(s: &Share, sql: &str, value: &[u8]) {
    let c = s.joiner.probe.lock().expect("lock");
    assert_eq!(c.execute(sql, [value]).expect(sql), 1, "{sql}");
}

fn attest_peer(s: &mut Share, kind: u8) {
    let peer = s.peer.user;
    s.joiner
        .core
        .account_kind_ingest(&peer, &account_kind_attestation(&peer, kind))
        .expect("attested");
    assert_eq!(awaiting(&s.joiner), 0);
}

/// The message waits for its sender's attestation: the edit stays with it, and shares its fate.
#[test]
fn an_edit_of_a_waiting_message_shares_its_fate() {
    for (kind, kept) in [(1, true), (0, false)] {
        let mut s = waiting_edited_post();
        let [message, edit, later] = s.posts[..] else {
            panic!("three posts")
        };
        attest_peer(&mut s, kind);
        assert_eq!(stored_at(&s.joiner, edit), kept);
        assert_eq!(
            s.shown_seqs(),
            if kept {
                vec![message, later]
            } else {
                vec![later]
            }
        );
        if kept {
            assert_eq!(s.shown()[0].1, "second words");
        }
    }
}

/// The live row of the post comes while its shared copy waits. The release does not store the copy, but the message is
/// shown, so its edit stays.
#[test]
fn an_edit_stays_when_the_release_finds_its_message_shown() {
    let mut s = waiting_edited_post();
    let [message, edit, later] = s.posts[..] else {
        panic!("three posts")
    };
    let env = fold_envelope(FIRST, EnvelopeType::Message, None, &"a".repeat(16_000));
    s.joiner
        .probe
        .lock()
        .expect("lock")
        .execute(
            "INSERT INTO app_messages (group_id, seq, epoch, recv_ts, status, sender_user, sender_device, msg_id, type, body, \
             envelope, franking_tag) VALUES (?1, ?2, 1, 1, 0, ?3, ?4, ?5, 0, ?6, ?7, zeroblob(32))",
            rusqlite::params![
                GROUP.as_slice(),
                message as i64,
                s.peer.user.as_slice(),
                s.peer.device.as_slice(),
                FIRST.as_slice(),
                env.body,
                env.encode().expect("envelope"),
            ],
        )
        .expect("the live row");
    attest_peer(&mut s, 1);
    assert!(stored_at(&s.joiner, edit));
    assert_eq!(s.shown_seqs(), vec![message, later]);
}

/// The post is not stored although its sender is a Bot after all: the edit goes with it on every way out of the release.
/// Only an entry that cannot be read, or whose envelope cannot, names no message: its edit stays.
#[test]
fn an_edit_goes_with_a_waiting_message_that_the_release_drops() {
    let entry = |s: &Share| -> Vec<u8> {
        let c = s.joiner.probe.lock().expect("lock");
        c.query_row("SELECT entry FROM app_awaiting_kind", [], |r| r.get(0))
            .expect("the waiting entry")
    };
    let put = |s: &Share, bytes: &[u8]| {
        joiner_sql(s, "UPDATE app_awaiting_kind SET entry = ?1", bytes);
    };
    type Change<'a> = &'a dyn Fn(&mut Share);
    let cases: [(&str, bool, Change<'_>); 7] = [
        ("a byte too many", false, &|s| {
            let mut bytes = entry(s);
            bytes.push(0);
            put(s, &bytes);
        }),
        ("no sharer", false, &|s| {
            let sharer = s.sharer.user;
            joiner_sql(
                s,
                "UPDATE app_awaiting_kind SET sharer = NULL WHERE sharer = ?1",
                &sharer,
            );
        }),
        ("no tag", false, &|s| {
            let sharer = s.sharer.user;
            joiner_sql(
                s,
                "UPDATE app_awaiting_kind SET tag = NULL WHERE sharer = ?1",
                &sharer,
            );
        }),
        ("a forgotten group", false, &|s| {
            joiner_sql(s, "DELETE FROM app_groups WHERE group_id = ?1", &GROUP);
        }),
        // An entry this device cannot check keeps the post out, and shows nothing of it.
        ("a removal", false, &|s| {
            let target = s.posts[0];
            let read = s
                .joiner
                .core
                .ingest_removals(&GROUP, &[unchecked_removal(target)]);
            assert_eq!(read.expect("the feed moves on"), 1);
        }),
        ("no sender", true, &|s| {
            let bytes = entry(s);
            let user = [&[0x50][..], &s.peer.user].concat();
            let at = bytes
                .windows(user.len())
                .position(|w| w == user)
                .expect("the sender");
            put(
                s,
                &[&bytes[..at], &[0xf6], &bytes[at + user.len()..]].concat(),
            );
        }),
        ("an unreadable envelope", true, &|s| {
            let mut bytes = entry(s);
            bytes[8_000] = 0xff;
            put(s, &bytes);
        }),
    ];
    for (what, kept, change) in cases {
        let mut s = waiting_edited_post();
        let [message, edit, later] = s.posts[..] else {
            panic!("three posts")
        };
        change(&mut s);
        attest_peer(&mut s, 1);
        assert!(!stored_at(&s.joiner, message), "{what}");
        assert_eq!(stored_at(&s.joiner, edit), kept, "{what}");
        assert!(stored_at(&s.joiner, later), "{what}");
    }
}

/// The post's device was revoked while it waited. Its edit, which another device of the author sent, goes with it.
#[test]
fn an_edit_goes_with_a_waiting_message_of_a_refused_device() {
    let mut s = waiting_edited_post();
    let [message, edit, _] = s.posts[..] else {
        panic!("three posts")
    };
    joiner_sql(
        &s,
        "UPDATE app_messages SET sender_device = ?1 WHERE type = 1",
        &SECOND_DEVICE,
    );
    // The list names the edit's own device; it is the post's device that it revoked.
    revoke_first_device(&mut s);
    attest_peer(&mut s, 1);
    assert!(!stored_at(&s.joiner, message));
    assert!(!stored_at(&s.joiner, edit));
}

/// The post is deleted while it waits for its sender's attestation, by the instance's word or by a removal this device
/// checked. No release runs for it any more, and its edit goes with it: no table, bundle or chunk has the edit's text.
#[test]
fn an_edit_goes_with_a_waiting_message_that_is_deleted() {
    for removed in [false, true] {
        let mut s = waiting_edited_post();
        let [message, edit, later] = s.posts[..] else {
            panic!("three posts")
        };
        if removed {
            let entry = signed_removal(&mut s.sharer, &GROUP, 1, message);
            let checked = s.joiner.core.removal_verifies(&GROUP, &entry);
            assert!(checked.expect("the entry"));
            let read = s.joiner.core.ingest_removals(&GROUP, &[entry]);
            assert_eq!(read.expect("the removal"), 1);
        } else {
            s.joiner
                .core
                .message_deleted(&GROUP, message)
                .expect("op 21");
        }
        assert_eq!(awaiting(&s.joiner), 0);
        assert_eq!(
            s.joiner.places("second words"),
            [""; 0],
            "removed {removed}"
        );
        assert!(!leaves(&mut s.joiner, "second words"), "removed {removed}");
        assert!(!stored_at(&s.joiner, edit), "removed {removed}");
        attest_peer(&mut s, 1);
        assert_eq!(s.shown_seqs(), [later], "removed {removed}");
    }
}

// ---- An import that a sender's signed list is missing for ----
//
// The list could not be read (the instance refused it for now, or the connection was lost). What the sender wrote was
// checked against the instance's fingerprints; only the device waits for the list. It is kept unseen and judged when the
// list is in, without the bundle. Until then it is no gap ("weren't shared" would be wrong), after a refusal it is one.

/// The joiner has not read the peer's list yet.
fn forget_peer_list(s: &Share) {
    joiner_sql(
        s,
        "DELETE FROM app_device_lists WHERE user_id = ?1",
        &s.peer.user,
    );
    joiner_sql(
        s,
        "DELETE FROM app_trust_pins WHERE user_id = ?1",
        &s.peer.user,
    );
}

/// The peer's new key, which waits for the person's word.
fn changed_key(s: &Share) -> [u8; 32] {
    let db = s.joiner.probe.lock().unwrap();
    let query = "SELECT changed_umk FROM app_trust_pins WHERE user_id=?1";
    db.query_row(query, [s.peer.user.as_slice()], |r| r.get(0))
        .unwrap()
}

fn read_peer_list(s: &mut Share) {
    let body = s.peer.device_list_body();
    let (user, device) = (s.peer.user, s.peer.device);
    ingest_list_body(&mut s.joiner, &s.relay, user, device, &body);
}

/// Three posts of the peer, imported while the peer's list is missing.
fn waiting_for_the_list() -> Share {
    let mut s = joined(3);
    forget_peer_list(&s);
    let b = s.build(&[GROUP]);
    s.send(&b);
    let prints = s.prints(&s.posts);
    assert_eq!(
        s.import(&b, &[(GROUP, prints)]),
        (0, 0, vec![]),
        "neither shown nor given up"
    );
    assert!(s.shown().is_empty(), "nothing unchecked is shown");
    assert!(s.gap_seqs(&GROUP).is_empty(), "it was shared");
    assert_eq!(s.unchecked_seqs(), [s.posts[2]], "one line says so");
    assert_eq!(awaiting(&s.joiner), 3);
    s
}

#[test]
fn shared_posts_wait_for_their_senders_list_then_show() {
    let mut s = waiting_for_the_list();
    assert_eq!(held(&s.joiner)[0].4, 1, "the bundle is not fetched again");
    read_peer_list(&mut s);
    assert_eq!(s.shown_seqs(), s.posts);
    assert!(
        s.shown()
            .iter()
            .all(|r| r.2 == 2 && r.3 == Some(s.sharer.user)),
        "as history that the sharer shared"
    );
    assert!(s.gap_seqs(&GROUP).is_empty(), "unbroken");
    assert!(s.unchecked_seqs().is_empty(), "nothing waits");
    assert_eq!(awaiting(&s.joiner), 0);
    assert_eq!(mine(&s.joiner).unread, 0, "history, not news");
}

/// The list that comes in does not let the device through: it revoked the sender of every post.
#[test]
fn shared_posts_of_a_device_the_list_refuses_are_dropped() {
    let mut s = waiting_for_the_list();
    revoke_first_device(&mut s);
    assert!(s.shown().is_empty());
    assert_eq!(awaiting(&s.joiner), 0);
    assert_eq!(s.gap_seqs(&GROUP).len(), 1, "one gap now");
    assert!(s.unchecked_seqs().is_empty(), "it is checked");
}

/// The peer's leaf is removed, and the sharer and the joiner know.
fn peer_leaves(s: &mut Share) {
    s._instance.propose_remove(&mut s.relay, s.peer.device);
    s.sharer.sync(&s.relay);
    s.sharer.commit(&mut s.relay);
    s.joiner.sync(&s.relay);
}

/// Whoever has no leaf in an active group of this device cannot be asked about: a list is only taken for a leaf. What they
/// wrote is told of as the ordinary gap, and it is decided when the timeline is read, as people leave and come back.
#[test]
fn posts_of_somebody_who_left_are_a_gap_until_they_come_back() {
    let mut s = waiting_for_the_list();
    peer_leaves(&mut s);
    assert!(s.unchecked_seqs().is_empty(), "nobody can be asked");
    assert_eq!(s.gap_seqs(&GROUP), [s.posts[2]], "one line for the run");
    assert_eq!(awaiting(&s.joiner), 3, "the posts are kept");
    s.peer = RawPeer::new(0xe5, 0xe6);
    s.peer.join_external(&mut s.relay);
    s.joiner.sync(&s.relay);
    assert_eq!(s.unchecked_seqs(), [s.posts[2]], "they can be asked again");
    assert!(s.gap_seqs(&GROUP).is_empty());
    read_peer_list(&mut s);
    assert_eq!(s.shown_seqs(), s.posts);
}

/// Who is in a group that does not load is not known, so nobody is said to be gone meanwhile.
#[test]
fn nobody_is_said_to_be_gone_while_a_group_does_not_load() {
    let mut s = waiting_for_the_list();
    peer_leaves(&mut s);
    let sql = |s: &Share, sql: &str| {
        let changed = s.joiner.probe.lock().unwrap().execute(sql, []);
        assert_eq!(changed.unwrap(), 1);
    };
    sql(
        &s,
        "INSERT INTO app_groups(group_id,kind,target_id,state) VALUES(zeroblob(16),0,zeroblob(16),2)",
    );
    assert_eq!(s.unchecked_seqs(), [s.posts[2]]);
    assert!(s.gap_seqs(&GROUP).is_empty());
    sql(&s, "DELETE FROM app_groups WHERE group_id=zeroblob(16)");
    assert!(s.unchecked_seqs().is_empty());
    assert_eq!(s.gap_seqs(&GROUP), [s.posts[2]]);
}

/// The newcomer never met the sender: they had left the server, or deleted their account, before the newcomer came.
#[test]
fn a_newcomer_is_told_of_posts_by_somebody_who_was_gone_before() {
    let mut s = joined(3);
    peer_leaves(&mut s);
    forget_peer_list(&s);
    let b = s.build(&[GROUP]);
    s.send(&b);
    let prints = s.prints(&s.posts);
    assert_eq!(s.import(&b, &[(GROUP, prints)]), (0, 0, vec![]));
    assert!(s.shown().is_empty());
    assert_eq!(s.gap_seqs(&GROUP), [s.posts[2]]);
    assert!(s.unchecked_seqs().is_empty());
}

/// A second bundle whose range covers what waits, without carrying it, does not say that it was not shared (review M2).
#[test]
fn a_later_bundle_makes_no_gap_of_what_waits() {
    let mut s = waiting_for_the_list();
    let gone = "DELETE FROM app_messages WHERE group_id = ?1 AND seq = ?2";
    let at = rusqlite::params![GROUP.as_slice(), s.posts[1] as i64];
    s.sharer.probe.lock().unwrap().execute(gone, at).unwrap();
    let b = s.build(&[GROUP]);
    s.send(&b);
    let prints = s.prints(&s.posts);
    s.import(&b, &[(GROUP, prints)]);
    assert!(s.gap_seqs(&GROUP).is_empty());
    assert_eq!(s.unchecked_seqs(), [s.posts[2]]);
}

/// The list is stored and the app ends before what waited is released (review of 3a3fd18fd, I1). The timeline goes on telling
/// of it, a later bundle does not call it a gap, and the release is owed until it is done, though nobody is left to ask.
#[test]
fn a_list_stored_without_its_release_leaves_no_silence() {
    let mut s = waiting_for_the_list();
    assert!(s.joiner.core.shared_history_owed().unwrap().is_empty());
    let user = s.peer.user;
    let v1 = list_of(&s.peer.device_list_body());
    let place = [(GROUP, s.relay.leaf_of(s.peer.device))];
    let judged = s.joiner.core.device_list_ingest_places(
        &place,
        &user,
        &sec_history(&[&v1]),
        &v1.encode(),
        NOW + 3,
    );
    assert!(judged.answers.iter().all(Result::is_ok));
    s.joiner.core = ClientCore::open(s.joiner.probe.clone()).expect("the app starts again");
    assert!(s.shown().is_empty());
    assert_eq!(s.unchecked_seqs(), [s.posts[2]], "it is still told of");
    let gone = "DELETE FROM app_messages WHERE group_id = ?1 AND seq = ?2";
    let at = rusqlite::params![GROUP.as_slice(), s.posts[1] as i64];
    s.sharer.probe.lock().unwrap().execute(gone, at).unwrap();
    let b = s.build(&[GROUP]);
    s.send(&b);
    let prints = s.prints(&s.posts[1..2]);
    s.import(&b, &[(GROUP, prints)]);
    assert!(s.gap_seqs(&GROUP).is_empty(), "no gap of what waits");
    peer_leaves(&mut s);
    assert_eq!(s.gap_seqs(&GROUP), [s.posts[2]], "nobody can be asked");
    assert_eq!(s.joiner.core.shared_history_owed().unwrap(), [user]);
    assert!(s.joiner.core.release_shared_history(&user).unwrap());
    assert_eq!(s.shown_seqs(), s.posts);
    assert!(s.gap_seqs(&GROUP).is_empty());
    assert!(s.joiner.core.shared_history_owed().unwrap().is_empty());
}

/// Another device of the peer's, under another user key with the same signing key: the list names both. Whichever place is
/// judged first, the other one brings the doubt, and the posts wait for the person's word (review M1).
#[test]
fn shared_posts_do_not_go_by_the_order_of_places() {
    for first in [0, 1] {
        let mut s = waiting_for_the_list();
        let user = s.peer.user;
        let ssk = user[0].wrapping_add(0x40);
        let mut other = RawPeer::new_with_keys(user[0], 0xd4, 0xf7, ssk);
        other.join_external(&mut s.relay);
        s.joiner.sync(&s.relay);
        let v1 = list_of(&s.peer.device_list_body());
        let entries = vec![v1.unsigned.entries[0].clone(), sec_entry(&other)];
        let v2 = sec_next(&v1, entries, ssk);
        let mut places = [s.peer.device, other.device].map(|d| (GROUP, s.relay.leaf_of(d)));
        places.rotate_left(first);
        let history = sec_history(&[&v1, &v2]);
        let core = &mut s.joiner.core;
        let judged =
            core.device_list_ingest_places(&places, &user, &history, &v2.encode(), NOW + 3);
        assert_eq!(judged.answers.len(), 2);
        assert!(judged.answers.iter().all(Result::is_ok));
        core.release_shared_history(&user).unwrap();
        assert!(s.shown().is_empty(), "first {first}");
        assert_eq!(awaiting(&s.joiner), 3, "first {first}");
    }
}

/// The person confirms a changed key, and the list under it revokes the device that wrote the posts, or does not name it
/// (review M6): they go, and are a gap.
#[test]
fn confirming_a_key_drops_the_posts_of_a_device_its_list_refuses() {
    for revoked in [true, false] {
        let mut s = waiting_for_the_list();
        let user = s.peer.user;
        let set = "INSERT INTO app_trust_pins(user_id,umk_pub,first_seen,verified) VALUES(?1,zeroblob(32),1,0)";
        joiner_sql(&s, set, &user);
        revoke_or_leave_out_first_device(&mut s, revoked);
        assert_eq!(awaiting(&s.joiner), 3, "the key is not confirmed");
        let key = changed_key(&s);
        s.joiner.core.trust_verify(&user, &key, NOW).unwrap();
        assert!(s.shown().is_empty(), "revoked: {revoked}");
        assert_eq!(awaiting(&s.joiner), 0);
        assert_eq!(s.gap_seqs(&GROUP), [s.posts[2]]);
    }
}

/// "Delete wins" reaches a post that waits for the list, and the edit of one that waits comes and goes with it.
#[test]
fn what_waits_for_a_list_can_be_deleted() {
    let mut s = edited_history(RawPeer::new(0xe5, 0xe6), "first words", None);
    let [message, edit, later] = s.posts[..] else {
        panic!("three posts")
    };
    forget_peer_list(&s);
    let b = s.build(&[GROUP]);
    s.send(&b);
    let prints = s.prints(&s.posts);
    assert_eq!(s.import(&b, &[(GROUP, prints)]).0, 0);
    s.joiner
        .core
        .message_deleted(&GROUP, message)
        .expect("op 21");
    read_peer_list(&mut s);
    assert_eq!(s.shown_seqs(), [later]);
    assert!(!stored_at(&s.joiner, edit), "no edit without its message");
    assert_eq!(awaiting(&s.joiner), 0);
}

#[test]
fn an_edit_that_waits_with_its_message_shows_with_it() {
    let mut s = edited_history(RawPeer::new(0xe5, 0xe6), "first words", None);
    forget_peer_list(&s);
    let b = s.build(&[GROUP]);
    s.send(&b);
    let prints = s.prints(&s.posts);
    assert_eq!(s.import(&b, &[(GROUP, prints)]).0, 0);
    read_peer_list(&mut s);
    let bodies: Vec<String> = s.shown().into_iter().map(|r| r.1).collect();
    assert_eq!(bodies, ["second words", "still here"]);
}

/// The Bot's long post needs both the list and the kind; whichever comes first, it waits on for the other.
#[test]
fn a_shared_bot_post_waits_for_both_its_list_and_its_kind() {
    for list_first in [true, false] {
        let mut s = waiting_bot_post();
        forget_peer_list(&s);
        let peer = s.peer.user;
        if list_first {
            read_peer_list(&mut s);
        } else {
            s.joiner
                .core
                .account_kind_ingest(&peer, &account_kind_attestation(&peer, 1))
                .expect("attested");
        }
        assert_eq!(awaiting(&s.joiner), 1, "list first: {list_first}");
        assert!(!stored_at(&s.joiner, s.posts[1]));
        if list_first {
            attest_peer(&mut s, 1);
        } else {
            read_peer_list(&mut s);
        }
        assert!(stored_at(&s.joiner, s.posts[1]), "list first: {list_first}");
        assert_eq!(awaiting(&s.joiner), 0);
    }
}

/// A key change that nobody confirmed vouches for nothing: what waits, waits on, and shows once the person confirmed.
#[test]
fn a_list_under_an_unconfirmed_key_releases_nothing() {
    let mut s = waiting_for_the_list();
    let set = "INSERT INTO app_trust_pins(user_id,umk_pub,first_seen,verified) VALUES(?1,zeroblob(32),1,0)";
    joiner_sql(&s, set, &s.peer.user);
    read_peer_list(&mut s);
    assert!(s.shown().is_empty());
    assert_eq!(awaiting(&s.joiner), 3);
    let key = changed_key(&s);
    s.joiner.core.trust_verify(&s.peer.user, &key, NOW).unwrap();
    assert_eq!(s.shown_seqs(), s.posts, "at once, with no other list read");
}

/// The message of a waiting edit was dropped at the import (no fingerprint): the edit does not show without it.
#[test]
fn an_edit_that_waits_does_not_show_without_its_message() {
    let mut s = edited_history(RawPeer::new(0xe5, 0xe6), "first words", None);
    let [_, edit, later] = s.posts[..] else {
        panic!("three posts")
    };
    forget_peer_list(&s);
    let b = s.build(&[GROUP]);
    s.send(&b);
    let prints = s.prints(&[edit, later]);
    assert_eq!(s.import(&b, &[(GROUP, prints)]), (0, 1, vec![]));
    read_peer_list(&mut s);
    assert_eq!(s.shown_seqs(), [later]);
    assert!(!stored_at(&s.joiner, edit));
    assert_eq!(s.gap_seqs(&GROUP), [edit], "its place is a gap");
}
