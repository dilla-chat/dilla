// Native only: every test opens an in-memory SQLite connection.
#![cfg(not(target_arch = "wasm32"))]

//! Batch 4 Task 3: per-thread read markers, a group marker that can move back, and replies to my
//! own messages counting as mentions. Every peer row is a real MLS application message.

mod client_support;

use client_support::*;
use dilla_core::cbor::decode_strict;
use dilla_core::envelope::Envelope;
use dilla_core::envelope::EnvelopeType::{self, Message};
use dilla_core::ids::MsgId;

const ROOT: [u8; 16] = [0x71; 16];
const UNHELD: [u8; 16] = [0xee; 16];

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

/// One envelope from `peer` with msg id 16 × `msg`, in thread `thread`; answers its seq.
fn post_in(
    peer: &mut RawPeer,
    relay: &mut Relay,
    msg: u8,
    kind: EnvelopeType,
    reply_to: Option<[u8; 16]>,
    thread: Option<[u8; 16]>,
    body: &str,
) -> u64 {
    let mut env: Envelope = fold_envelope([msg; 16], kind, reply_to, body);
    env.thread_id = thread.map(MsgId::from_bytes);
    peer.send_envelope(relay, &env)
}

fn thread_activity(me: &Core) -> Vec<([u8; 16], u64, u64, u64)> {
    let bytes = me.core.thread_activity(&GROUP).expect("thread_activity");
    decode_strict(&bytes, |d| {
        let n = d.array_len()?;
        let mut rows = Vec::with_capacity(n);
        for _ in 0..n {
            d.array(4)?;
            rows.push((d.bytes_exact::<16>()?, d.uint()?, d.uint()?, d.uint()?));
        }
        Ok(rows)
    })
    .expect("thread_activity shape")
}

fn mine(me: &Core) -> Activity {
    activity(&me.core)
        .into_iter()
        .find(|a| a.group_id == GROUP)
        .expect("the group's activity row")
}

/// Root R (seq 2), replies in R (3, 4) and a top-level post (5), all from the peer.
fn threaded() -> (Instance, Relay, Core, RawPeer) {
    let (i, mut relay, mut me, mut peer) = start();
    assert_eq!(
        post_in(&mut peer, &mut relay, 0x71, Message, None, None, "root"),
        2
    );
    assert_eq!(
        post_in(&mut peer, &mut relay, 0x72, Message, None, Some(ROOT), "a"),
        3
    );
    assert_eq!(
        post_in(&mut peer, &mut relay, 0x73, Message, None, Some(ROOT), "b"),
        4
    );
    assert_eq!(
        post_in(&mut peer, &mut relay, 0x74, Message, None, None, "top"),
        5
    );
    me.sync(&relay);
    (i, relay, me, peer)
}

#[test]
fn reading_the_channel_leaves_thread_replies_unread() {
    let (_i, _relay, mut me, _peer) = threaded();
    me.core.mark_read(&GROUP, 5, NOW).expect("mark_read");
    assert_eq!(mine(&me).unread, 0);
    assert_eq!(thread_activity(&me), vec![(ROOT, 2, 0, 0)]);
}

#[test]
fn opening_a_thread_reads_only_that_thread() {
    let (_i, _relay, mut me, _peer) = threaded();
    me.core.mark_read(&GROUP, 5, NOW).expect("mark_read");
    let before = mine(&me);
    me.core
        .mark_thread_read(&GROUP, &ROOT, 5, NOW)
        .expect("mark_thread_read");
    assert_eq!(thread_activity(&me), vec![]);
    assert_eq!(mine(&me), before);
    assert_eq!(me.core.thread_read_marker(&GROUP, &ROOT).unwrap(), 5);
    me.core
        .mark_thread_read(&GROUP, &ROOT, 1, NOW)
        .expect("forward only");
    assert_eq!(me.core.thread_read_marker(&GROUP, &ROOT).unwrap(), 5);
    me.core
        .set_thread_read_marker(&GROUP, &ROOT, 2, NOW)
        .expect("back");
    assert_eq!(thread_activity(&me), vec![(ROOT, 2, 0, 2)]);
}

#[test]
fn set_read_marker_moves_back_and_mark_read_still_only_moves_forward() {
    let (_i, _relay, mut me, _peer) = threaded();
    assert_eq!(me.core.read_marker(&GROUP).unwrap(), 0);
    me.core.mark_read(&GROUP, 5, NOW).expect("mark_read");
    me.core.set_read_marker(&GROUP, 2, NOW).expect("back");
    assert_eq!(me.core.read_marker(&GROUP).unwrap(), 2);
    assert_eq!(mine(&me).unread, 1, "only seq 5 is top-level");
    me.core.mark_read(&GROUP, 1, NOW).expect("mark_read");
    assert_eq!(me.core.read_marker(&GROUP).unwrap(), 2);
    me.core.set_read_marker(&GROUP, 99, NOW).expect("clamp");
    assert_eq!(me.core.read_marker(&GROUP).unwrap(), 5);
}

#[test]
fn a_reply_to_me_is_a_mention() {
    let (_i, mut relay, mut me, mut peer) = start();
    let (_msg, mseq) = me.send(&mut relay, &GROUP, "mine", NOW);
    let mine_id = me.row_at(&GROUP, mseq).msg_id.expect("a msg id");
    me.sync(&relay);
    assert_eq!(
        post_in(
            &mut peer,
            &mut relay,
            0x81,
            Message,
            Some(mine_id),
            None,
            "no token"
        ),
        mseq + 1
    );
    me.sync(&relay);
    assert_eq!(mine(&me).mentions, 1);
    assert_eq!(
        post_in(&mut peer, &mut relay, 0x82, Message, None, None, "own post"),
        mseq + 2
    );
    me.sync(&relay);
    assert_eq!(
        post_in(
            &mut peer,
            &mut relay,
            0x83,
            Message,
            Some([0x82; 16]),
            None,
            "to itself"
        ),
        mseq + 3
    );
    assert_eq!(
        post_in(
            &mut peer,
            &mut relay,
            0x84,
            Message,
            Some(UNHELD),
            None,
            "to nobody held"
        ),
        mseq + 4
    );
    me.sync(&relay);
    assert_eq!(mine(&me).mentions, 1);
}

#[test]
fn a_role_view_rescan_keeps_a_reply_mention() {
    let (_i, mut relay, mut me, mut peer) = start();
    me.core
        .authority_set(&GROUP, &[], &peer.user, &[])
        .expect("the peer may broadcast");
    let (_msg, mseq) = me.send(&mut relay, &GROUP, "mine", NOW);
    let mine_id = me.row_at(&GROUP, mseq).msg_id.expect("a msg id");
    me.sync(&relay);
    post_in(
        &mut peer,
        &mut relay,
        0x81,
        Message,
        Some(mine_id),
        None,
        "<@everyone>",
    );
    me.sync(&relay);
    assert_eq!(mine(&me).mentions, 1);
    me.core
        .authority_set(&GROUP, &[], &[], &[])
        .expect("the peer may not");
    assert_eq!(mine(&me).mentions, 1);
}

#[test]
fn a_thread_mention_counts_on_the_channel_badge() {
    let (_i, mut relay, mut me, mut peer) = start();
    assert_eq!(
        post_in(&mut peer, &mut relay, 0x71, Message, None, None, "root"),
        2
    );
    let token = format!("hi <@{}>", "a1".repeat(16));
    assert_eq!(
        post_in(
            &mut peer,
            &mut relay,
            0x72,
            Message,
            None,
            Some(ROOT),
            &token
        ),
        3
    );
    me.sync(&relay);
    me.core.mark_read(&GROUP, 3, NOW).expect("mark_read");
    let a = mine(&me);
    assert_eq!((a.unread, a.mentions), (0, 1));
    assert_eq!(thread_activity(&me), vec![(ROOT, 1, 1, 0)]);
    me.core
        .mark_thread_read(&GROUP, &ROOT, 3, NOW)
        .expect("open");
    assert_eq!(mine(&me).mentions, 0);
}

#[test]
fn an_upgraded_store_keeps_old_thread_replies_read() {
    let (_i, mut relay, mut me, mut peer) = threaded();
    let head = 5;
    me.core.mark_read(&GROUP, head, NOW).expect("mark_read");
    me.probe
        .lock()
        .expect("lock")
        .execute_batch(
            "DROP TABLE app_thread_read_state; DELETE FROM app_meta WHERE k = 'thread_read_v1';",
        )
        .expect("simulate a pre-batch store");
    let mut me = me.reopen();
    assert_eq!(thread_activity(&me), vec![]);
    assert_eq!(
        post_in(
            &mut peer,
            &mut relay,
            0x75,
            Message,
            None,
            Some(ROOT),
            "later"
        ),
        head + 1
    );
    me.sync(&relay);
    assert_eq!(thread_activity(&me), vec![(ROOT, 1, 0, head)]);
}
