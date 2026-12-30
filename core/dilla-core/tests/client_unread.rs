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

type Mention = (
    [u8; 16],
    u64,
    [u8; 16],
    Option<[u8; 16]>,
    [u8; 16],
    u64,
    u64,
    String,
    u64,
    (u64, u64),
);

fn mentions(me: &Core, cursor: Option<&Mention>, limit: u32) -> Vec<Mention> {
    let (ts, group, seq) = cursor.map_or((0, [0; 16], 0), |m| (m.5, m.0, m.1));
    let bytes = me.core.mentions(ts, &group, seq, limit).expect("mentions");
    decode_strict(&bytes, |d| {
        let n = d.array_len()?;
        let mut rows = Vec::with_capacity(n);
        for _ in 0..n {
            d.array(11)?;
            rows.push((
                d.bytes_exact::<16>()?,
                d.uint()?,
                d.bytes_exact::<16>()?,
                d.opt_bytes_exact::<16>()?,
                d.bytes_exact::<16>()?,
                d.uint()?,
                d.uint()?,
                d.text()?.to_owned(),
                d.uint()?,
                (d.uint()?, d.uint()?),
            ));
        }
        Ok(rows)
    })
    .expect("mentions shape")
}

fn me_token() -> String {
    format!("hi <@{}>", "a1".repeat(16))
}

#[test]
fn a_blocked_senders_messages_count_nowhere() {
    let (_i, mut relay, mut me, mut peer) = start();
    me.core
        .authority_set(&GROUP, &[], &peer.user, &[])
        .expect("the peer may broadcast");
    let (_msg, mseq) = me.send(&mut relay, &GROUP, "mine", NOW);
    let mine_id = me.row_at(&GROUP, mseq).msg_id.expect("a msg id");
    me.sync(&relay);
    post_in(&mut peer, &mut relay, 0x71, Message, None, None, "root");
    post_in(&mut peer, &mut relay, 0x72, Message, None, None, "two");
    post_in(
        &mut peer,
        &mut relay,
        0x73,
        Message,
        None,
        None,
        "<@everyone>",
    );
    post_in(
        &mut peer,
        &mut relay,
        0x74,
        Message,
        Some(mine_id),
        None,
        "re",
    );
    post_in(
        &mut peer,
        &mut relay,
        0x75,
        Message,
        None,
        Some(ROOT),
        &me_token(),
    );
    me.sync(&relay);
    let before = mine(&me);
    assert_eq!((before.unread, before.mentions), (4, 3));
    assert_eq!(thread_activity(&me), vec![(ROOT, 1, 1, 0)]);
    assert_eq!(mentions(&me, None, 50).len(), 3);

    me.core.block_user(&peer.user, NOW).expect("block");
    let a = mine(&me);
    assert_eq!((a.unread, a.mentions), (0, 0));
    assert_eq!(thread_activity(&me), vec![]);
    assert_eq!(mentions(&me, None, 50), vec![]);

    me.core.unblock_user(&peer.user, NOW).expect("unblock");
    assert_eq!(mine(&me), before);
    assert_eq!(thread_activity(&me), vec![(ROOT, 1, 1, 0)]);
    assert_eq!(mentions(&me, None, 50).len(), 3);
}

#[test]
fn blocking_yourself_is_refused() {
    let (_i, _relay, mut me, _peer) = start();
    assert_eq!(code(me.core.block_user(&[0xa1; 16], NOW)), "E_CORE_INPUT");
}

#[test]
fn the_block_list_round_trips() {
    let (_i, _relay, mut me, _peer) = start();
    me.core.block_user(&[0x30; 16], NOW + 5).expect("block");
    me.core.block_user(&[0x10; 16], NOW).expect("block");
    me.core.block_user(&[0x10; 16], NOW + 99).expect("repeat");
    let bytes = me.core.blocked_users().expect("list");
    let rows = decode_strict(&bytes, |d| {
        let n = d.array_len()?;
        let mut v = Vec::new();
        for _ in 0..n {
            d.array(2)?;
            v.push((d.bytes_exact::<16>()?, d.uint()?));
        }
        Ok(v)
    })
    .expect("shape");
    assert_eq!(rows, vec![([0x10; 16], NOW), ([0x30; 16], NOW + 5)]);
}

#[test]
fn mentions_are_newest_first_and_page() {
    let (_i, mut relay, mut me, mut peer) = start();
    for n in 0..5u8 {
        post_in(
            &mut peer,
            &mut relay,
            0x60 + n,
            Message,
            None,
            None,
            &me_token(),
        );
    }
    me.sync(&relay);
    let seqs = |v: &[Mention]| v.iter().map(|m| m.1).collect::<Vec<_>>();
    let p1 = mentions(&me, None, 2);
    assert_eq!(seqs(&p1), vec![6, 5]);
    let p2 = mentions(&me, p1.last(), 2);
    assert_eq!(seqs(&p2), vec![4, 3]);
    let p3 = mentions(&me, p2.last(), 2);
    assert_eq!(seqs(&p3), vec![2]);
    assert_eq!(code(me.core.mentions(0, &GROUP, 0, 0)), "E_CORE_INPUT");
    assert_eq!(code(me.core.mentions(0, &GROUP, 0, 51)), "E_CORE_INPUT");
}

#[test]
fn a_read_mention_is_listed_as_read() {
    let (_i, mut relay, mut me, mut peer) = start();
    post_in(
        &mut peer,
        &mut relay,
        0x61,
        Message,
        None,
        None,
        &me_token(),
    );
    me.sync(&relay);
    assert_eq!(mentions(&me, None, 50)[0].6, 1);
    me.core.mark_read(&GROUP, 2, NOW).expect("mark_read");
    let m = mentions(&me, None, 50);
    assert_eq!((m.len(), m[0].6), (1, 0));
}

#[test]
fn a_thread_mention_names_its_root() {
    let (_i, mut relay, mut me, mut peer) = start();
    post_in(&mut peer, &mut relay, 0x71, Message, None, None, "root");
    post_in(
        &mut peer,
        &mut relay,
        0x72,
        Message,
        None,
        Some(ROOT),
        &me_token(),
    );
    me.sync(&relay);
    me.core.mark_read(&GROUP, 3, NOW).expect("mark_read");
    let m = mentions(&me, None, 50);
    assert_eq!(m.len(), 1);
    assert_eq!(m[0].3, Some(ROOT));
    assert_eq!(m[0].6, 1, "against the thread's own marker");
    assert_eq!(m[0].7, me_token());
    me.core
        .mark_thread_read(&GROUP, &ROOT, 3, NOW)
        .expect("open");
    assert_eq!(mentions(&me, None, 50)[0].6, 0);
}

#[test]
fn a_reply_to_me_is_in_the_inbox() {
    let (_i, mut relay, mut me, mut peer) = start();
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
        "no token",
    );
    me.sync(&relay);
    let m = mentions(&me, None, 50);
    assert_eq!(m.len(), 1);
    assert_eq!(
        (m[0].1, m[0].4, m[0].7.as_str()),
        (mseq + 1, peer.user, "no token")
    );
}

/// Final wave (T3): a reply to me that arrives before its sender's device list is loaded is parked as pending
/// history, uncounted; once the list is in and the row is released (`revalidate_pending`), it counts as a mention,
/// as it would have had it arrived later.
#[test]
fn a_reply_to_me_released_from_pending_history_is_a_mention() {
    let instance = Instance::generate();
    let mut relay = Relay::new(GROUP);
    let mut me = ready_core(0xa1, "alice");
    me.create_and_register(&mut relay, &instance);
    let (_msg, mseq) = me.send(&mut relay, &GROUP, "mine", NOW);
    let mine_id = me.row_at(&GROUP, mseq).msg_id.expect("a msg id");
    let mut peer = RawPeer::new(0xe5, 0xe6);
    peer.join_external(&mut relay);
    me.sync(&relay);
    let rseq = post_in(
        &mut peer,
        &mut relay,
        0x81,
        Message,
        Some(mine_id),
        None,
        "no token",
    );
    me.sync(&relay);
    assert_eq!(mine(&me).mentions, 0, "parked: not counted yet");
    ingest_list_body(
        &mut me,
        &relay,
        peer.user,
        peer.device,
        &peer.device_list_body(),
    );
    assert_eq!(
        me.core
            .revalidate_pending(&GROUP, relay.leaf_of(peer.device), 256)
            .expect("revalidate_pending"),
        1,
        "the reply is released"
    );
    assert_eq!(me.row_at(&GROUP, rseq).status, 0);
    assert_eq!(mine(&me).mentions, 1, "a released reply to me is a mention");
}

/// A row says why it is there, the first reason that is so, and what the files of a message without a text are.
#[test]
fn a_mention_says_why_and_what_it_holds() {
    let (_i, mut relay, mut me, mut peer) = start();
    me.core
        .authority_set(&GROUP, &[], &peer.user, &[])
        .expect("the peer may broadcast");
    let (_msg, mseq) = me.send(&mut relay, &GROUP, "mine", NOW);
    let mine_id = me.row_at(&GROUP, mseq).msg_id;
    me.sync(&relay);
    let (png, gif, mp4) = ("image/png", "image/gif", "video/mp4");
    let (svg, heic) = ("image/svg+xml", "image/heic");
    let poll = format!("<@everyone> raid?\n[dilla-poll:v1:{}]", "ab".repeat(16));
    let cases = [
        (me_token(), None, vec![png], (0, (0, 0))),
        (me_token(), mine_id, vec![], (0, (0, 0))),
        ("re".to_owned(), mine_id, vec![], (1, (0, 0))),
        ("<@everyone> re".to_owned(), mine_id, vec![], (1, (0, 0))),
        ("<@here> look".to_owned(), None, vec![], (2, (0, 0))),
        (String::new(), mine_id, vec![png, gif], (1, (1, 2))),
        (String::new(), mine_id, vec![gif], (1, (2, 1))),
        (String::new(), mine_id, vec![mp4], (1, (3, 1))),
        (String::new(), mine_id, vec![png, mp4], (1, (3, 2))),
        // The chat shows a file card for these.
        (String::new(), mine_id, vec![svg], (1, (3, 1))),
        (String::new(), mine_id, vec![png, heic], (1, (3, 2))),
        (poll, None, vec![], (2, (4, 1))),
    ];
    for (n, (body, reply_to, files, _)) in cases.iter().enumerate() {
        let mut env = fold_envelope([0x60 + n as u8; 16], Message, *reply_to, body);
        env.attachments = files.iter().map(|mime| attachment(mime)).collect();
        peer.send_envelope(&mut relay, &env);
    }
    me.sync(&relay);
    // A member's post with the marker line is a text; the Bot's is a poll.
    assert_eq!(mentions(&me, None, 1)[0].9, (0, 0));
    me.probe
        .lock()
        .expect("lock")
        .execute(
            "UPDATE app_messages SET sender_kind = 1 WHERE seq = (SELECT MAX(seq) FROM app_messages)",
            [],
        )
        .expect("the Bot's row");
    let mut got: Vec<_> = mentions(&me, None, 50).iter().map(|m| (m.8, m.9)).collect();
    got.reverse();
    let want: Vec<_> = cases.iter().map(|c| c.3).collect();
    assert_eq!(got, want);
}

/// A role of mine counts where the sender may name it. Beside `@everyone` it is the reason only while the sender may not
/// write to everyone; a row with no reason left (its role is no longer mine) says so.
#[test]
fn a_role_is_the_reason_where_everyone_is_not() {
    const ROLE: [u8; 16] = [0x3c; 16];
    let (_i, mut relay, mut me, mut peer) = start();
    let peer_user = peer.user;
    me.core.own_roles_set(&COMMUNITY, &ROLE).expect("my role");
    me.core
        .authority_set(&GROUP, &[], &[], &ROLE)
        .expect("anyone may name the role, the peer not everyone");
    let role = format!("<@{}>", "3c".repeat(16));
    let both = format!("<@everyone> {role}");
    post_in(&mut peer, &mut relay, 0x71, Message, None, None, &role);
    post_in(&mut peer, &mut relay, 0x72, Message, None, None, &both);
    me.sync(&relay);
    let why = |me: &Core| {
        let mut why: Vec<_> = mentions(me, None, 50).iter().map(|m| m.8).collect();
        why.reverse();
        why
    };
    assert_eq!(why(&me), [0, 0]);
    me.core
        .authority_set(&GROUP, &[], &peer_user, &ROLE)
        .expect("the peer may write to everyone");
    assert_eq!(why(&me), [0, 2]);
    me.core
        .own_roles_set(&COMMUNITY, &[])
        .expect("no role any more");
    assert_eq!(why(&me), [3, 2]);
}

fn attachment(mime: &str) -> dilla_core::envelope::Attachment {
    dilla_core::envelope::Attachment {
        blob_id: [0x43; 32],
        key: [0x44; 32],
        nonce: [0x45; 12],
        size: 1234,
        mime: mime.into(),
        w: None,
        h: None,
        thumb: None,
        name: String::new(),
    }
}
