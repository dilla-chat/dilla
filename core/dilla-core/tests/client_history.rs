// Native only: every test opens an in-memory SQLite connection.
#![cfg(not(target_arch = "wasm32"))]

//! Part C wave 4: new-member history. Task 22: the history envelope (type 7, upload class 2) and
//! the DM history opt-in (type 8, class 1) are accepted from the group but never shown, counted,
//! searched, folded or archived; the latest opt-in per member is what counts. Every peer row is a
//! real MLS application message.

mod client_support;

use client_support::*;
use dilla_core::cbor::decode_strict;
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
