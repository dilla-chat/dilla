// Native only: every test opens an in-memory SQLite connection.
#![cfg(not(target_arch = "wasm32"))]

//! Part C wave 4: new-member history. Task 22: the history envelope (type 7, upload class 2) and
//! the DM history opt-in (type 8, class 1) are accepted from the group but never shown, counted,
//! searched, folded or archived; the latest opt-in per member is what counts. Every peer row is a
//! real MLS application message. Task 23: the sharer builds a capped, depth-bounded bundle from
//! its store and queues the type 7 that points at it.

mod client_support;

use client_support::*;
use dilla_core::attachment::open_blob;
use dilla_core::cbor::{Encoder, decode_strict};
use dilla_core::envelope::{Attachment, Envelope, EnvelopeType, HISTORY_MIME, HistoryBody};
use dilla_core::identity::DeviceList;
use dilla_core::ids::MsgId;

/// "me" (alice, 0xa1) created and registered GROUP; the raw peer (user 0xe5, device 0xe6) joined
/// by external commit at seq 1; me applied it and ingested the peer's device list.
fn start() -> (Instance, Relay, Core, RawPeer) {
    let instance = Instance::generate();
    let mut relay = Relay::new(GROUP);
    let mut me = ready_core(0xa1, "alice");
    me.create_and_register(&mut relay, &instance);
    let mut peer = RawPeer::new(0xe5, 0xe6);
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
    let bytes = me.core.search(2, None, query, None, 50).expect("search");
    decode_strict(&bytes, |d| {
        let n = d.array_len()?;
        for _ in 0..n {
            d.skip()?;
        }
        Ok(n)
    })
    .expect("search shape")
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
