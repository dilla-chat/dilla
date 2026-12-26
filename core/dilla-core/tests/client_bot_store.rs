//! A Bot's store holds no text of the messages it opens.
#![cfg(not(target_arch = "wasm32"))]

mod client_support;

use client_support::{
    Core, Instance, RawPeer, Relay, alice_and_bob_trusted, attachment, fold_envelope, request,
    text_binding,
};
use dilla_core::bot::RemovalProof;
use dilla_core::cbor::{Encoder, decode_strict};
use dilla_core::client::{ClientCore, RemovalFeedEntry};
use dilla_core::envelope::{EnvelopeType, Preview};
use dilla_core::ids::{CommunityId, DeviceId, MsgId, UserId};
use dilla_core::mls::ConnHandle;
use std::sync::{Arc, Mutex};

const INSTANCE: [u8; 16] = [0x11; 16];
const COMMUNITY: [u8; 16] = [0x22; 16];
const INSTALLATION: [u8; 16] = [0x33; 16];
const USER: [u8; 16] = [0x44; 16];
const PEER_USER: [u8; 16] = [0x71; 16];
const PEER_DEVICE: [u8; 16] = [0x72; 16];
const GROUP: [u8; 16] = [0x73; 16];
const CHANNEL: [u8; 16] = [0x74; 16];
const POLICY: u64 = 1;
const NOW: u64 = 1_800_000_000;

fn conn() -> ConnHandle {
    Arc::new(Mutex::new(
        rusqlite::Connection::open_in_memory().expect("sqlite"),
    ))
}

fn ready_bot() -> (ClientCore, ConnHandle) {
    let connection = conn();
    let core = enrol(&connection);
    (core, connection)
}

fn enrol(connection: &ConnHandle) -> ClientCore {
    let mut core = ClientCore::open(connection.clone()).expect("open");
    core.bot_bootstrap_begin(&INSTANCE, &COMMUNITY, &INSTALLATION, &[0x77; 32])
        .expect("begin");
    core.bot_bootstrap_complete(&USER, "store-bot", NOW)
        .expect("complete");
    core
}

fn device_of(connection: &ConnHandle) -> [u8; 16] {
    let identity: Vec<u8> = connection
        .lock()
        .expect("lock")
        .query_row("SELECT v FROM app_meta WHERE k='identity'", [], |r| {
            r.get(0)
        })
        .expect("native identity");
    decode_strict(&identity, |d| {
        d.array(13)?;
        d.uint()?;
        d.bytes_exact::<16>()?;
        d.bytes_exact::<16>()?;
        let device = d.bytes_exact::<16>()?;
        for _ in 0..9 {
            d.skip()?;
        }
        Ok(device)
    })
    .expect("device id")
}

fn peer_history(peer: &RawPeer) -> (Vec<u8>, Vec<u8>) {
    let body = peer.device_list_body();
    let (version, list, signature, previous) = decode_strict(&body, |d| {
        d.array(4)?;
        Ok((
            d.uint()?,
            d.bytes()?.to_vec(),
            d.bytes()?.to_vec(),
            d.bytes()?.to_vec(),
        ))
    })
    .expect("signed device list");
    let mut history = Encoder::new();
    history
        .array(1)
        .array(4)
        .uint(version)
        .bytes(&list)
        .bytes(&signature)
        .bytes(&previous);
    (history.into_vec(), list)
}

/// A Bot in a text channel's group with one member, whose device list it holds.
fn bot_core() -> (Core, Relay, RawPeer) {
    bot_core_on(conn())
}

/// The same with its store on `connection`.
fn bot_core_on(connection: ConnHandle) -> (Core, Relay, RawPeer) {
    bot_core_of(&Instance::generate(), connection)
}

/// The same on `instance`.
fn bot_core_of(instance: &Instance, connection: ConnHandle) -> (Core, Relay, RawPeer) {
    let mut relay = Relay::new(GROUP);
    let mut peer = RawPeer::new(PEER_USER[0], PEER_DEVICE[0]);
    peer.create_as(&mut relay, instance, &text_binding(CHANNEL));
    let mut bot = enrol(&connection);
    let join = bot
        .group_join_external(
            &GROUP,
            Some(&COMMUNITY),
            &CHANNEL,
            POLICY,
            &relay.info_body(),
            &relay.tree_body(),
        )
        .expect("join bot");
    let joined = relay.resync(&join).expect("relay resync");
    let seq = decode_strict(&joined, |d| {
        d.array(2)?;
        let seq = d.uint()?;
        d.uint()?;
        Ok(seq)
    })
    .expect("resync response");
    bot.group_joined(&GROUP, seq).expect("join complete");
    peer.apply_commit(&relay, seq);
    let (history, head) = peer_history(&peer);
    bot.device_list_ingest(
        &GROUP,
        relay.leaf_of(PEER_DEVICE),
        &PEER_USER,
        &history,
        &head,
        NOW,
    )
    .expect("trust signed MLS sender");
    let device = device_of(&connection);
    let bot = Core {
        core: bot,
        probe: connection,
        user: USER,
        device,
    };
    (bot, relay, peer)
}

const NOWHERE: [String; 0] = [];

/// Every place of the store that holds one of `needles` (lower case), as `table.column`: each column of each table there
/// is, the text index's own among them, read as text or as bytes. A table added later is read too. The words of the text
/// index are asked for as well, since its pages do not spell each word out.
///
/// What it does not see: what is made from a text (a hash, whether it named the Bot), the pieces of old rows in the unused
/// space of the file's pages, and the tables of the Bot helper, which this store without a helper does not have. Those
/// have tests of their own: `bot_send_intent_tests` in `client/messages.rs`,
/// `whether_a_message_named_the_bot_is_not_kept`, `nothing_of_an_older_bots_text_is_left_in_the_file`, and the helper's
/// `helper_applies_real_text_messages_and_stores_none_of_their_text` for the messages.
fn places_of(connection: &ConnHandle, needles: &[&str]) -> Vec<String> {
    let db = connection.lock().expect("lock");
    let holds = |bytes: &[u8]| {
        let bytes = bytes.to_ascii_lowercase();
        needles
            .iter()
            .any(|n| bytes.windows(n.len()).any(|w| w == n.as_bytes()))
    };
    let tables: Vec<String> = db
        .prepare("SELECT name FROM sqlite_schema WHERE type='table' ORDER BY name")
        .expect("tables")
        .query_map([], |r| r.get(0))
        .expect("tables")
        .collect::<Result<_, _>>()
        .expect("tables");
    for table in ["app_messages", "app_search_data", "app_bot_events"] {
        assert!(tables.iter().any(|t| t == table), "{table} is read");
    }
    let mut places = std::collections::BTreeSet::new();
    for table in &tables {
        let mut read = db
            .prepare(&format!("SELECT * FROM \"{table}\""))
            .expect("read a table");
        let columns: Vec<String> = read.column_names().map(str::to_owned).collect();
        let mut rows = read.query([]).expect("rows");
        while let Some(row) = rows.next().expect("a row") {
            for (at, column) in columns.iter().enumerate() {
                use rusqlite::types::ValueRef::{Blob, Text};
                if let Text(bytes) | Blob(bytes) = row.get_ref(at).expect("a column")
                    && holds(bytes)
                {
                    places.insert(format!("{table}.{column}"));
                }
            }
        }
    }
    db.execute_batch(
        "CREATE VIRTUAL TABLE IF NOT EXISTS temp.words_read USING fts5vocab('main','app_search','row')",
    )
    .expect("the words of the text index");
    let mut words = db
        .prepare("SELECT term FROM temp.words_read")
        .expect("words");
    let mut words = words.query([]).expect("words");
    while let Some(word) = words.next().expect("a word") {
        if holds(word.get_ref(0).expect("a word").as_bytes().expect("text")) {
            places.insert("app_search words".to_owned());
        }
    }
    places.into_iter().collect()
}

/// `(status, type, sender, message id)` of the row at `seq`.
type RowFacts = (i64, Option<i64>, Option<[u8; 16]>, Option<[u8; 16]>);

fn facts_at(connection: &ConnHandle, seq: u64) -> RowFacts {
    connection
        .lock()
        .expect("lock")
        .query_row(
            "SELECT status,type,sender_user,msg_id FROM app_messages WHERE group_id=?1 AND seq=?2",
            rusqlite::params![GROUP.as_slice(), seq as i64],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .expect("the row at that seq")
}

/// How many rows the two tables hold that carried text for a reader: the queue of an older Bot, and the messages that
/// wait for their sender's device list.
fn rows_kept(connection: &ConnHandle) -> [i64; 2] {
    let db = connection.lock().expect("lock");
    ["app_bot_events", "app_pending_history"].map(|table| {
        db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .expect("rows")
    })
}

fn mentions_kept(connection: &ConnHandle) -> i64 {
    connection
        .lock()
        .expect("lock")
        .query_row(
            "SELECT count(*) FROM app_messages WHERE mention<>0",
            [],
            |r| r.get(0),
        )
        .expect("mentions")
}

const POST: [u8; 16] = [0x61; 16];
const EDIT: [u8; 16] = [0x62; 16];
const ZEBRA_EMOJI: &str = "<:zebra:0123456789abcdef0123456789abcdef>";

/// The walk itself: a table nobody has heard of, in text and in bytes, and a word only the text index holds.
#[test]
fn the_search_for_text_reads_every_table() {
    let (_bot, connection) = ready_bot();
    assert_eq!(places_of(&connection, &["zebra"]), NOWHERE);
    connection
        .lock()
        .expect("lock")
        .execute_batch(
            "CREATE TABLE app_added_later(id INTEGER PRIMARY KEY, words TEXT, bytes BLOB, other TEXT);
             INSERT INTO app_added_later(words,bytes,other) VALUES('a Zebra',NULL,'a horse'),('',x'00ff7a65627261ff',NULL);
             INSERT INTO app_search(rowid,body) VALUES(1,'zebras zebrafish');",
        )
        .expect("text in places added later");
    let places = places_of(&connection, &["zebra"]);
    for place in [
        "app_added_later.words",
        "app_added_later.bytes",
        "app_search words",
    ] {
        assert!(places.iter().any(|p| p == place), "{place}: {places:?}");
    }
    assert!(!places.iter().any(|p| p == "app_added_later.other"));
}

/// What members and the Bot itself post, in every kind of message that carries text, is in no table: only where each
/// message stands, who sent it, its kind and its id.
#[test]
fn a_bots_store_holds_no_text() {
    let (mut bot, mut relay, mut peer) = bot_core();
    let mut post = fold_envelope(POST, EnvelopeType::Message, None, "keep the zebra out");
    post.attachments = vec![attachment(1)];
    post.attachments[0].name = "zebra.png".to_owned();
    post.attachments[0].thumb = Some(b"zebra".to_vec());
    post.previews = vec![Preview {
        url: "https://zebra.example/".to_owned(),
        title: "Zebra".to_owned(),
        description: "about a zebra".to_owned(),
        image: Some(b"zebra".to_vec()),
    }];
    let mut in_thread = fold_envelope([0x66; 16], EnvelopeType::Message, None, "zebra thread");
    in_thread.thread_id = Some(MsgId::from_bytes(POST));
    let sent = [
        post,
        fold_envelope(EDIT, EnvelopeType::Edit, Some(POST), "keep the zebras out"),
        fold_envelope(
            [0x63; 16],
            EnvelopeType::ReactionAdd,
            Some(POST),
            ZEBRA_EMOJI,
        ),
        fold_envelope([0x64; 16], EnvelopeType::Pin, Some(POST), ""),
        fold_envelope(
            [0x65; 16],
            EnvelopeType::Message,
            Some(POST),
            "a zebra? <@everyone>",
        ),
        in_thread,
        // An edit and a reaction of a message this Bot does not hold.
        fold_envelope(
            [0x67; 16],
            EnvelopeType::Edit,
            Some([0x5f; 16]),
            "lost zebra",
        ),
        fold_envelope(
            [0x68; 16],
            EnvelopeType::ReactionAdd,
            Some([0x5f; 16]),
            ZEBRA_EMOJI,
        ),
    ];
    let seqs: Vec<u64> = sent
        .iter()
        .map(|envelope| peer.send_envelope(&mut relay, envelope))
        .collect();
    bot.sync(&relay);

    // The Bot's own: a post, an edit of it, a reaction, and a post that comes back before the upload is confirmed.
    let (own, own_seq) = bot.send(&mut relay, &GROUP, "an ocelot answers", NOW);
    bot.send_request(
        &mut relay,
        &GROUP,
        &request(1, Some(&own), "two ocelots", &[]),
        NOW,
    );
    bot.send_request(
        &mut relay,
        &GROUP,
        &request(3, Some(&POST), ZEBRA_EMOJI, &[]),
        NOW,
    );
    let (_, echoed) = bot.post_request(
        &mut relay,
        &GROUP,
        &request(0, None, "ocelot echo", &[]),
        NOW,
    );
    bot.sync(&relay);
    assert!(bot.outbox(&GROUP).is_empty(), "everything was sent");

    // A member whose device list comes later: the message is refused, and its text is not kept for the list.
    let mut late = RawPeer::new(0x75, 0x76);
    let joined = late.join_external_as(&mut relay, &text_binding(CHANNEL));
    peer.apply_commit(&relay, joined);
    let refused = late.send(&mut relay, "zebra from someone new");
    bot.sync(&relay);
    assert_eq!(places_of(&bot.probe, &["zebra", "ocelot"]), NOWHERE);
    let (history, head) = peer_history(&late);
    let leaf = relay.leaf_of(late.device);
    bot.core
        .device_list_ingest(&GROUP, leaf, &late.user, &history, &head, NOW)
        .expect("the list arrives");
    assert_eq!(
        bot.core
            .revalidate_pending(&GROUP, leaf, 10)
            .expect("nothing waits"),
        0
    );
    assert_eq!(facts_at(&bot.probe, refused).0, 1, "it stays refused");
    let next = late.send(&mut relay, "zebra from someone known");
    bot.sync(&relay);
    assert_eq!(facts_at(&bot.probe, next).0, 0);

    assert_eq!(places_of(&bot.probe, &["zebra", "ocelot"]), NOWHERE);
    assert_eq!(rows_kept(&bot.probe), [0, 0]);
    for (envelope, seq) in sent.iter().zip(&seqs) {
        assert_eq!(
            facts_at(&bot.probe, *seq),
            (
                0,
                Some(i64::from(envelope.kind.as_u8())),
                Some(PEER_USER),
                Some(*envelope.msg_id.as_bytes())
            )
        );
    }
    assert_eq!(
        facts_at(&bot.probe, own_seq),
        (0, Some(0), Some(USER), Some(own))
    );
    assert_eq!(facts_at(&bot.probe, echoed).2, Some(USER));
}

/// A removal this Bot cannot verify (its feed names a signer whose signature does not check) hides the message; what is
/// set aside of it holds no text.
#[test]
fn an_unverified_removal_sets_no_text_aside() {
    let (mut bot, mut relay, mut peer) = bot_core();
    let seq = peer.send(&mut relay, "a zebra, removed by whom");
    bot.sync(&relay);
    assert_eq!(facts_at(&bot.probe, seq).0, 0);
    let proof = RemovalProof {
        request_id: MsgId::from_bytes([0xd1; 16]),
        actor_user: UserId::from_bytes(PEER_USER),
        actor_device: DeviceId::from_bytes(PEER_DEVICE),
        community_id: CommunityId::from_bytes(COMMUNITY),
        group_id: MsgId::from_bytes(GROUP),
        target_seq: seq,
        expires: NOW + 30,
    };
    let entry = RemovalFeedEntry {
        revision: 1,
        proof: proof.encode().expect("proof"),
        signature: [7; 64],
        accepted_at: NOW + 1,
    };
    assert_eq!(
        bot.core
            .ingest_removals(&GROUP, &[entry])
            .expect("moves on"),
        1
    );
    let held: i64 = bot
        .probe
        .lock()
        .expect("lock")
        .query_row(
            "SELECT count(*) FROM app_removal_held WHERE group_id=?1 AND seq=?2",
            rusqlite::params![GROUP.as_slice(), seq as i64],
            |r| r.get(0),
        )
        .expect("the held message");
    assert_eq!(held, 1, "the message is hidden, not deleted");
    assert_eq!(places_of(&bot.probe, &["zebra"]), NOWHERE);
}

/// Nothing the Bot does needs the text of an earlier message: over a restart it reads on, applies what is done to the
/// message (an edit, a reaction, its author's delete), and sends, edits and answers.
#[test]
fn a_bot_without_text_reads_on_after_a_restart() {
    let (mut bot, mut relay, mut peer) = bot_core();
    let post_seq = peer.send_envelope(
        &mut relay,
        &fold_envelope(POST, EnvelopeType::Message, None, "keep the zebra out"),
    );
    bot.sync(&relay);
    let (own, own_seq) = bot.send(&mut relay, &GROUP, "an ocelot answers", NOW);

    let mut bot = bot.reopen();
    let edit_seq = peer.send_envelope(
        &mut relay,
        &fold_envelope(EDIT, EnvelopeType::Edit, Some(POST), "keep the zebras out"),
    );
    peer.send_envelope(
        &mut relay,
        &fold_envelope([0x63; 16], EnvelopeType::ReactionAdd, Some(POST), "🦓"),
    );
    let next = peer.send(&mut relay, "the next zebra");
    bot.sync(&relay);
    let edited: i64 = bot
        .probe
        .lock()
        .expect("lock")
        .query_row(
            "SELECT edit_seq FROM app_messages WHERE group_id=?1 AND seq=?2",
            rusqlite::params![GROUP.as_slice(), post_seq as i64],
            |r| r.get(0),
        )
        .expect("the post");
    assert_eq!(edited, edit_seq as i64, "the edit found its message");
    assert_eq!(facts_at(&bot.probe, next).0, 0, "the next message is read");

    bot.send_request(
        &mut relay,
        &GROUP,
        &request(1, Some(&own), "two ocelots", &[]),
        NOW,
    );
    bot.send_request(
        &mut relay,
        &GROUP,
        &request(0, Some(&POST), "ocelot reply", &[]),
        NOW,
    );
    let mut bot = bot.reopen();
    peer.send_envelope(
        &mut relay,
        &fold_envelope([0x69; 16], EnvelopeType::Delete, Some(POST), ""),
    );
    bot.send_request(&mut relay, &GROUP, &request(2, Some(&own), "", &[]), NOW);
    let last = peer.send(&mut relay, "one more zebra");
    bot.sync(&relay);
    assert_eq!(facts_at(&bot.probe, post_seq).0, 2, "its author deleted it");
    assert_eq!(
        facts_at(&bot.probe, own_seq).0,
        2,
        "the Bot deleted its own"
    );
    assert_eq!(facts_at(&bot.probe, last).0, 0);
    assert_eq!(places_of(&bot.probe, &["zebra", "ocelot", "🦓"]), NOWHERE);
}

/// Writes what a Bot from before this rule kept: the bodies and envelopes of a post, its edit and a reaction, the edit
/// shown on the post, its search row, the reaction, a message set aside, the queue for its reader, and a message that
/// waits for its sender's device list.
fn an_older_bots_text(connection: &ConnHandle) {
    connection
        .lock()
        .expect("lock")
        .execute_batch(&format!(
            "UPDATE app_messages SET body='an old zebra '||seq, envelope=CAST('zebra envelope' AS BLOB), mention=1
               WHERE status=0;
             UPDATE app_messages SET edit_body='an old zebra, edited' WHERE edit_seq>0;
             DELETE FROM app_search_rows;
             INSERT INTO app_search_rows(group_id,seq,user_id,device_id,body,terms)
               SELECT group_id,seq,sender_user,sender_device,'an old zebra, edited',' an old zebra edited'
               FROM app_messages WHERE type=0 AND status=0;
             DELETE FROM app_reactions;
             INSERT INTO app_reactions(group_id,target,user_id,emoji,seq)
               SELECT group_id,reply_to,sender_user,'{ZEBRA_EMOJI}',seq FROM app_messages WHERE type=3;
             INSERT OR REPLACE INTO app_removal_held(group_id,seq,target,status,reason,body,edit_body,edit_seq,envelope,archived)
               SELECT group_id,seq,seq,0,'','a hidden zebra','a hidden zebra, edited',1,CAST('zebra' AS BLOB),0
               FROM app_messages WHERE type=0 LIMIT 1;
             INSERT OR REPLACE INTO app_bot_events(group_id,source_seq,community_id,channel_id,epoch,recv_ts,sender_user,sender_device,sender_kind,sender_tier,sender_leaf,sender_credential,sender_sig_key,message_id,envelope_type,original_body)
               SELECT group_id,seq,zeroblob(16),zeroblob(16),0,0,sender_user,sender_device,0,0,0,x'01',zeroblob(32),msg_id,type,'a queued zebra'
               FROM app_messages;
             INSERT INTO app_pending_history(group_id,user_id,device_id,seq,ciphertext,envelope,sender_leaf,sender_credential)
               SELECT group_id,sender_user,sender_device,1000+seq,x'00',CAST('a waiting zebra' AS BLOB),0,x'01'
               FROM app_messages WHERE type=0;",
        ))
        .expect("an older Bot's rows");
}

const OLDER_TEXT: [&str; 13] = [
    "app_bot_events.original_body",
    "app_messages.body",
    "app_messages.edit_body",
    "app_messages.envelope",
    "app_pending_history.envelope",
    "app_reactions.emoji",
    "app_removal_held.body",
    "app_removal_held.edit_body",
    "app_removal_held.envelope",
    "app_search words",
    "app_search_data.block",
    "app_search_rows.body",
    "app_search_rows.terms",
];

/// A Bot with a post, an edit of it and a reaction to it, and the text an older one would have kept of them.
fn upgraded_bot() -> (Core, Relay, RawPeer) {
    let (mut bot, mut relay, mut peer) = bot_core();
    for envelope in [
        fold_envelope(POST, EnvelopeType::Message, None, "first"),
        fold_envelope(EDIT, EnvelopeType::Edit, Some(POST), "second"),
        fold_envelope([0x63; 16], EnvelopeType::ReactionAdd, Some(POST), "🎯"),
    ] {
        peer.send_envelope(&mut relay, &envelope);
    }
    bot.sync(&relay);
    an_older_bots_text(&bot.probe);
    assert_eq!(places_of(&bot.probe, &["zebra"]), OLDER_TEXT);
    (bot, relay, peer)
}

/// What an older Bot kept is gone after the next start, and from then on a start has nothing to write.
#[test]
fn text_an_older_bot_stored_is_cleared_at_open() {
    let (bot, mut relay, mut peer) = upgraded_bot();
    let rows = |c: &ConnHandle| -> Vec<(i64, i64, i64, i64, String)> {
        let db = c.lock().expect("lock");
        let mut read = db
            .prepare("SELECT seq,status,type,edit_seq,hex(sender_user)||hex(msg_id)||hex(reply_to) FROM app_messages ORDER BY seq")
            .expect("rows");
        let rows = read.query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        });
        rows.expect("rows").collect::<Result<_, _>>().expect("rows")
    };
    let before = rows(&bot.probe);
    let bot = bot.reopen();
    assert_eq!(places_of(&bot.probe, &["zebra"]), NOWHERE);
    assert_eq!(rows_kept(&bot.probe), [0, 0]);
    assert_eq!(mentions_kept(&bot.probe), 0);
    assert!(!bot.core.bot_stored_text_kept());
    assert_eq!(rows(&bot.probe), before, "place, sender, kind and id stay");
    assert_eq!(before.len(), 3);

    // An open writes some rows of its own; this one writes no more of them than that of a store with no message.
    let written = |connection: &ConnHandle| {
        let changes = || connection.lock().expect("lock").total_changes();
        let before = changes();
        ClientCore::open(connection.clone()).expect("open again");
        changes() - before
    };
    assert_eq!(written(&bot.probe), written(&ready_bot().1));

    // An older Bot in between stores text again: the next start clears that too, and the Bot reads on. So it does with
    // the words of a message that older Bot deleted, which only the pages of the text index still hold: its index had no
    // `secure-delete`.
    an_older_bots_text(&bot.probe);
    let bot = bot.reopen();
    assert_eq!(places_of(&bot.probe, &["zebra"]), NOWHERE);
    bot.probe
        .lock()
        .expect("lock")
        .execute_batch(
            "INSERT INTO app_search(app_search,rank) VALUES('secure-delete',0);
             INSERT INTO app_search_rows(group_id,seq,user_id,device_id,body,terms)
               VALUES(zeroblob(16),1,zeroblob(16),zeroblob(16),'zebra',' zebra');
             DELETE FROM app_search_rows;",
        )
        .expect("a deleted message");
    assert_eq!(places_of(&bot.probe, &["zebra"]), ["app_search_data.block"]);
    let mut bot = bot.reopen();
    assert_eq!(places_of(&bot.probe, &["zebra"]), NOWHERE);
    let next = peer.send(&mut relay, "the next zebra");
    bot.sync(&relay);
    assert_eq!(facts_at(&bot.probe, next).0, 0);
    assert_eq!(places_of(&bot.probe, &["zebra"]), NOWHERE);
}

/// Whether a message named the Bot is a fact taken from its text, and is not kept.
#[test]
fn whether_a_message_named_the_bot_is_not_kept() {
    let (mut bot, mut relay, mut peer) = bot_core();
    let named: String = USER.iter().map(|b| format!("{b:02x}")).collect();
    let seq = peer.send(&mut relay, &format!("<@{named}> hello"));
    bot.sync(&relay);
    assert_eq!(facts_at(&bot.probe, seq).0, 0);
    assert_eq!(mentions_kept(&bot.probe), 0);
}

/// A clearing that cannot be written, wherever it stops, changes nothing and does not keep the Bot from starting: the
/// Bot says so, and the next start finishes.
#[test]
fn a_clearing_cut_short_is_finished_by_the_next_open() {
    for table in [
        "app_messages",
        "app_search_rows",
        "app_reactions",
        "app_removal_held",
        "app_bot_events",
        "app_pending_history",
    ] {
        let (bot, _relay, _peer) = upgraded_bot();
        let Core { core, probe, .. } = bot;
        drop(core);
        let sql = |sql: &str| {
            probe
                .lock()
                .expect("lock")
                .execute_batch(sql)
                .expect("trigger")
        };
        let count = || -> i64 {
            probe
                .lock()
                .expect("lock")
                .query_row("SELECT count(*) FROM app_messages", [], |r| r.get(0))
                .expect("rows")
        };
        let held = count();
        sql(&format!(
            "CREATE TRIGGER cut_u BEFORE UPDATE ON {table} BEGIN SELECT RAISE(ABORT,'cut'); END; \
             CREATE TRIGGER cut_d BEFORE DELETE ON {table} BEGIN SELECT RAISE(ABORT,'cut'); END;"
        ));
        let core = ClientCore::open(probe.clone()).expect("the Bot starts");
        assert!(core.bot_stored_text_kept(), "{table}");
        assert_eq!(places_of(&probe, &["zebra"]), OLDER_TEXT, "{table}");
        drop(core);
        sql("DROP TRIGGER cut_u; DROP TRIGGER cut_d;");
        let core = ClientCore::open(probe.clone()).expect("the next open");
        assert!(!core.bot_stored_text_kept(), "{table}");
        assert_eq!(places_of(&probe, &["zebra"]), NOWHERE, "{table}");
        assert_eq!(rows_kept(&probe), [0, 0], "{table}");
        assert_eq!(count(), held, "{table}");
    }
}

/// While old text cannot be cleared, the Bot reads on and stores no new text beside it.
#[test]
fn a_bot_that_cannot_clear_stores_no_new_text() {
    let (bot, mut relay, mut peer) = upgraded_bot();
    let sql = |probe: &ConnHandle, sql: &str| {
        probe
            .lock()
            .expect("lock")
            .execute_batch(sql)
            .expect("trigger");
    };
    sql(
        &bot.probe,
        "CREATE TRIGGER cut BEFORE DELETE ON app_bot_events BEGIN SELECT RAISE(ABORT,'cut'); END;",
    );
    let mut bot = bot.reopen();
    assert!(bot.core.bot_stored_text_kept());
    let post = peer.send(&mut relay, "a new giraffe");
    let edit = peer.send_envelope(
        &mut relay,
        &fold_envelope(
            [0x69; 16],
            EnvelopeType::Edit,
            Some(POST),
            "an edited giraffe",
        ),
    );
    bot.sync(&relay);
    assert_eq!([post, edit].map(|seq| facts_at(&bot.probe, seq).0), [0, 0]);
    assert_eq!(places_of(&bot.probe, &["giraffe"]), NOWHERE);
    sql(&bot.probe, "DROP TRIGGER cut;");
    let bot = bot.reopen();
    assert!(!bot.core.bot_stored_text_kept());
    assert_eq!(places_of(&bot.probe, &["zebra", "giraffe"]), NOWHERE);
}

/// A folder of this test, removed at its end.
struct Folder(std::path::PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("dilla-bot-store-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&path).expect("folder");
        Self(path)
    }

    fn at(&self, name: &str) -> std::path::PathBuf {
        self.0.join(name)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The store at `path`, set up as the Bot's helper does, but without waiting for the disk.
fn file_store(path: &std::path::Path, key: Option<&[u8; 32]>) -> ConnHandle {
    let db = match key {
        None => rusqlite::Connection::open(path).expect("open"),
        Some(key) => {
            dilla_core::native_store::open_keyed(path, rusqlite::OpenFlags::default(), key, |_| {
                Ok(())
            })
            .expect("open with a key")
            .conn
        }
    };
    db.execute_batch("PRAGMA secure_delete=ON; PRAGMA journal_mode=WAL; PRAGMA synchronous=OFF;")
        .expect("settings");
    db.busy_timeout(std::time::Duration::ZERO)
        .expect("no waiting");
    Arc::new(Mutex::new(db))
}

/// A Bot's store in a file, with `messages` that an older Bot wrote one by one: each with its search row and its place in
/// the queue for the reader, which took most of them; some edited, some deleted.
fn an_older_bots_file(path: &std::path::Path, key: Option<&[u8; 32]>, messages: usize) {
    // 5 to 200 bytes, in no order.
    let text = |n: usize| "zebra ".repeat(34).chars().take(5 + n * 71 % 196).collect();
    an_older_bots_file_of(path, key, messages, 1, text);
}

/// The same with message `n` saying `text(n)`, and `at_once` messages in each transaction.
fn an_older_bots_file_of(
    path: &std::path::Path,
    key: Option<&[u8; 32]>,
    messages: usize,
    at_once: usize,
    text: impl Fn(usize) -> String,
) {
    let connection = file_store(path, key);
    enrol(&connection);
    let db = connection.lock().expect("lock");
    db.execute_batch("INSERT INTO app_search(app_search,rank) VALUES('secure-delete',0)")
        .expect("an older index");
    let mut post = db
        .prepare(
            "INSERT INTO app_messages(group_id,seq,epoch,recv_ts,status,sender_user,sender_device,msg_id,type,body,envelope,franking_tag)
             VALUES(zeroblob(16),?1,0,?1,0,zeroblob(16),zeroblob(16),randomblob(16),0,?2,CAST(?2 AS BLOB),zeroblob(32))",
        )
        .expect("post");
    let mut words = db
        .prepare(
            "INSERT INTO app_search_rows(group_id,seq,user_id,device_id,body,terms)
             VALUES(zeroblob(16),?1,zeroblob(16),zeroblob(16),?2,' '||?2)",
        )
        .expect("words");
    let mut queue = db
        .prepare(
            "INSERT INTO app_bot_events(group_id,source_seq,community_id,channel_id,epoch,recv_ts,sender_user,sender_device,sender_kind,sender_tier,sender_leaf,sender_credential,sender_sig_key,message_id,envelope_type,original_body)
             VALUES(zeroblob(16),?1,zeroblob(16),zeroblob(16),0,0,zeroblob(16),zeroblob(16),0,0,0,x'01',zeroblob(32),randomblob(16),0,?2)",
        )
        .expect("queue");
    for n in 1..=messages {
        if at_once > 1 && n % at_once == 1 {
            db.execute_batch("BEGIN").expect("begin");
        }
        let row = rusqlite::params![n as i64, text(n)];
        post.execute(row).expect("a post");
        words.execute(row).expect("its words");
        queue.execute(row).expect("its place in the queue");
        if n % 20 == 0 {
            db.execute_batch(&format!(
                "UPDATE app_bot_events SET original_body='' WHERE delivery_id>{n}-20;
                 UPDATE app_messages SET edit_body='zebra edited',edit_seq=seq WHERE group_id=zeroblob(16) AND seq={};
                 UPDATE app_messages SET status=2,body='',envelope=NULL WHERE group_id=zeroblob(16) AND seq={};
                 DELETE FROM app_search_rows WHERE group_id=zeroblob(16) AND seq={};",
                n - 3,
                n - 7,
                n - 7,
            ))
            .expect("an edit and a deletion");
        }
        if !db.is_autocommit() && (n % at_once == 0 || n == messages) {
            db.execute_batch("COMMIT").expect("commit");
        }
    }
}

/// Message `n` as people write: 4 to 24 words out of 60,000. Each ends in the word the tests look for, since the index
/// leaves out the beginning that a word has in common with the one before it.
fn many_words(n: usize) -> String {
    // A plain multiplicative generator, the same at every run.
    let mut state = n as u64 + 1;
    let mut next = |below: u64| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (state >> 33) % below
    };
    let words = 4 + next(21);
    let word = |of: u64| {
        let mut left = of.wrapping_mul(2_654_435_761) % 308_915_776;
        let letters: String = (0..6)
            .map(|_| {
                let letter = char::from(b'a' + (left % 26) as u8);
                left /= 26;
                letter
            })
            .collect();
        format!("{letters}zebra")
    };
    let said: Vec<String> = (0..words).map(|_| word(next(60_000))).collect();
    said.join(" ")
}

/// The full-text index agrees with itself, and takes deleted words out of its pages.
fn sound_index(connection: &ConnHandle) {
    let db = connection.lock().expect("lock");
    db.execute_batch("INSERT INTO app_search(app_search) VALUES('integrity-check')")
        .expect("a sound index");
    let secure: i64 = db
        .query_row(
            "SELECT v FROM app_search_config WHERE k='secure-delete'",
            [],
            |r| r.get(0),
        )
        .expect("the setting");
    assert_eq!(secure, 1);
}

/// How often the word stands in the bytes of the store's file, of its log and of the log's index.
fn zebras_in_file(path: &std::path::Path) -> usize {
    ["", "-wal", "-shm"]
        .iter()
        .filter_map(|suffix| std::fs::read(format!("{}{suffix}", path.display())).ok())
        .map(|bytes| bytes.windows(5).filter(|w| w == b"zebra").count())
        .sum()
}

/// The tables may read clean while the unused space of the file's pages keeps pieces of old rows, and the log whole
/// ones. After the first start neither holds any.
#[test]
fn nothing_of_an_older_bots_text_is_left_in_the_file() {
    let folder = Folder::new("file");
    let path = folder.at("state.db");
    an_older_bots_file(&path, None, 6_000);
    assert!(zebras_in_file(&path) > 100_000);
    let connection = file_store(&path, None);
    let core = ClientCore::open(connection.clone()).expect("open");
    assert!(!core.bot_stored_text_kept());
    assert_eq!(places_of(&connection, &["zebra"]), NOWHERE);
    assert_eq!(zebras_in_file(&path), 0);
}

/// The clearing takes no message out of the index by itself while `secure-delete` is on. That rewrites the index's pages
/// for each of them, which needs minutes for 100,000 messages; the index is emptied whole instead. No word of any message
/// is left either way.
#[test]
fn a_clearing_does_not_take_each_message_out_of_the_index() {
    let folder = Folder::new("whole");
    let path = folder.at("state.db");
    an_older_bots_file_of(&path, None, 2_000, 1_000, many_words);
    assert!(zebras_in_file(&path) > 20_000);
    let connection = file_store(&path, None);
    connection
        .lock()
        .expect("lock")
        .execute_batch(
            "CREATE TRIGGER slow BEFORE DELETE ON app_search_rows
             WHEN (SELECT v FROM app_search_config WHERE k='secure-delete') IS 1
             BEGIN SELECT RAISE(ABORT,'one by one'); END;",
        )
        .expect("a guard");
    let core = ClientCore::open(connection.clone()).expect("open");
    assert!(!core.bot_stored_text_kept(), "the clearing was refused");
    assert_eq!(places_of(&connection, &["zebra"]), NOWHERE);
    assert_eq!(zebras_in_file(&path), 0);
    sound_index(&connection);
}

/// A clearing that is undone after the index was emptied leaves the index as it was: whole, and with a deleted message's
/// words taken out of it at once.
#[test]
fn a_clearing_undone_leaves_the_index_whole() {
    let folder = Folder::new("undone");
    let path = folder.at("state.db");
    an_older_bots_file_of(&path, None, 2_000, 1_000, |n| match n {
        1_001 => "a lonely quokkaquokka".to_owned(),
        n => many_words(n),
    });
    let connection = file_store(&path, None);
    let sql = |sql: &str| {
        let db = connection.lock().expect("lock");
        db.execute_batch(sql).expect("beside the Bot");
    };
    let count = |sql: &str| -> i64 {
        let db = connection.lock().expect("lock");
        db.query_row(sql, [], |r| r.get(0)).expect("count")
    };
    const ROWS: &str = "SELECT count(*) FROM app_search_rows";
    const TEXT: &str = "SELECT count(*) FROM app_messages WHERE body<>''";
    const FOUND: &str = "SELECT count(*) FROM app_search WHERE app_search MATCH 'quokkaquokka'";
    // Without the beginning, which the index leaves out when the word before it has the same.
    const IN_PAGES: &str =
        "SELECT count(*) FROM app_search_data WHERE instr(block,CAST('kaquokka' AS BLOB))>0";
    let before = [ROWS, TEXT, FOUND].map(count);
    assert_eq!(before[2], 1);
    // The rows of the queue go after those of the search.
    sql("CREATE TRIGGER cut BEFORE DELETE ON app_bot_events BEGIN SELECT RAISE(ABORT,'cut'); END;");
    let core = ClientCore::open(connection.clone()).expect("the Bot starts");
    assert!(core.bot_stored_text_kept());
    assert_eq!([ROWS, TEXT, FOUND].map(count), before);
    sound_index(&connection);
    assert!(count(IN_PAGES) > 0);
    sql("DELETE FROM app_search_rows WHERE body='a lonely quokkaquokka'");
    assert_eq!([FOUND, IN_PAGES].map(count), [0, 0]);
    drop(core);
    sql("DROP TRIGGER cut;");
    let core = ClientCore::open(connection.clone()).expect("the next open");
    assert!(!core.bot_stored_text_kept());
    assert_eq!(places_of(&connection, &["zebra", "quokka"]), NOWHERE);
    assert_eq!(zebras_in_file(&path), 0);
    sound_index(&connection);
}

/// A start that ends when the tables are clear and the file is not yet: the next one finishes, though no row holds text
/// any more. Here a reader keeps the log in use, and the files are taken as they lie at that moment, as a start that is
/// killed there leaves them.
#[test]
fn a_file_not_yet_written_anew_is_finished_by_the_next_open() {
    let folder = Folder::new("cut");
    let path = folder.at("state.db");
    an_older_bots_file(&path, None, 1_000);
    let reader = file_store(&path, None);
    let held: i64 = {
        let db = reader.lock().expect("lock");
        db.execute_batch("BEGIN").expect("begin");
        db.query_row("SELECT count(*) FROM app_messages", [], |r| r.get(0))
            .expect("read")
    };
    let connection = file_store(&path, None);
    let core = ClientCore::open(connection.clone()).expect("the Bot starts");
    assert!(core.bot_stored_text_kept());
    assert_eq!(places_of(&connection, &["zebra"]), NOWHERE);
    assert!(zebras_in_file(&path) > 0, "the file still holds text");

    let killed = folder.at("killed.db");
    for suffix in ["", "-wal"] {
        std::fs::copy(
            format!("{}{suffix}", path.display()),
            format!("{}{suffix}", killed.display()),
        )
        .expect("the files at that moment");
    }
    drop(core);
    reader
        .lock()
        .expect("lock")
        .execute_batch("COMMIT")
        .expect("the reader ends");
    for (path, connection) in [(&path, connection), (&killed, file_store(&killed, None))] {
        let core = ClientCore::open(connection.clone()).expect("the next open");
        assert!(!core.bot_stored_text_kept());
        assert_eq!(zebras_in_file(path), 0);
        let db = connection.lock().expect("lock");
        let rows: i64 = db
            .query_row("SELECT count(*) FROM app_messages", [], |r| r.get(0))
            .expect("rows");
        assert_eq!(rows, held);
        let marks: i64 = db
            .query_row(
                "SELECT count(*) FROM app_meta WHERE k='bot_text_in_file'",
                [],
                |r| r.get(0),
            )
            .expect("mark");
        assert_eq!(marks, 0, "the open after this one has nothing to finish");
    }
}

fn store_files(path: &std::path::Path) -> [Vec<u8>; 2] {
    ["", "-wal"]
        .map(|suffix| std::fs::read(format!("{}{suffix}", path.display())).unwrap_or_default())
}

/// The clearing needs about as much free space as the store is large, for the log. With less it does not begin: a full
/// disk would stop the instance too, which has its own files there.
#[test]
fn without_room_nothing_is_cleared() {
    let folder = Folder::new("room");
    let path = folder.at("state.db");
    an_older_bots_file(&path, None, 1_000);
    let connection = file_store(&path, None);
    // Every open makes a part of the schema anew, which takes a page more the second time.
    for _ in 0..2 {
        drop(
            ClientCore::open_with_room(connection.clone(), &|| 0, &|_, _| Ok(false)).expect("open"),
        );
    }
    connection
        .lock()
        .expect("lock")
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
        .expect("empty the log");
    let sizes = || store_files(&path).map(|file| file.len());
    let before = (sizes(), zebras_in_file(&path));
    let size = before.0[0] as u64;
    for free in [0, size] {
        let core = ClientCore::open_with_room(connection.clone(), &|| free, &|_, _| Ok(false))
            .expect("the Bot starts");
        assert!(core.bot_stored_text_kept(), "{free} bytes free");
        assert_eq!((sizes(), zebras_in_file(&path)), before, "{free} free");
    }
    let core =
        ClientCore::open_with_room(connection.clone(), &|| size * 2 + (16 << 20), &|_, _| {
            Ok(false)
        })
        .expect("open");
    assert!(!core.bot_stored_text_kept());
    assert_eq!(zebras_in_file(&path), 0);
    drop(core);
    let core =
        ClientCore::open_with_room(connection, &|| 0, &|_, _| Ok(false)).expect("the next open");
    assert!(!core.bot_stored_text_kept(), "nothing is left to clear");
}

/// The same on a disk that is really full: a small one of its own, which Linux gives a test without any rights. Where
/// it does not (some build machines), this says so and checks nothing; the next test covers the rule with a trigger.
#[cfg(target_os = "linux")]
#[test]
fn a_disk_that_fills_up_in_the_clearing_keeps_its_room() {
    const DISK: &str = "DILLA_TEST_SMALL_DISK";
    const NAME: &str = "a_disk_that_fills_up_in_the_clearing_keeps_its_room";
    let Some(disk) = std::env::var_os(DISK).map(std::path::PathBuf::from) else {
        let folder = Folder::new("disk");
        std::fs::create_dir(folder.at("small")).expect("a place for the disk");
        let inside = std::process::Command::new("unshare")
            .args(["-Urm", "sh", "-c"])
            .arg(
                "mount -t tmpfs -o size=64m disk \"$1\" || exit 77
                 exec \"$2\" --exact \"$3\" --nocapture",
            )
            .arg("sh")
            .arg(folder.at("small"))
            .arg(std::env::current_exe().expect("this test"))
            .arg(NAME)
            .env(DISK, folder.at("small"))
            .status();
        // 1: no `unshare` for this user; 77: no disk. A failed test ends with 101.
        match inside.map(|status| status.code()) {
            Ok(Some(0)) => {}
            Err(_) | Ok(Some(1 | 77)) => eprintln!("no small disk here: nothing was checked"),
            Ok(code) => panic!("on the small disk: {code:?}"),
        }
        return;
    };
    let path = disk.join("state.db");
    an_older_bots_file(&path, None, 20_000);
    let connection = file_store(&path, None);
    let checkpoint = || {
        connection
            .lock()
            .expect("lock")
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .expect("empty the log");
    };
    checkpoint();
    let size = store_files(&path)[0].len();
    // Half of what the log needs is left for it.
    std::fs::write(disk.join("others"), vec![1; (64 << 20) - size - size / 2]).expect("others");
    let core = ClientCore::open(connection.clone()).expect("the Bot starts");
    assert!(core.bot_stored_text_kept());
    let log = store_files(&path)[1].len();
    assert!(log < 20_000, "{log} bytes of log");
    // What the instance writes beside it.
    std::fs::write(disk.join("instance"), vec![1; size / 3]).expect("room for the instance");
    drop(core);
    std::fs::remove_file(disk.join("others")).expect("more room");
    let core = ClientCore::open(connection.clone()).expect("with a larger disk");
    assert!(!core.bot_stored_text_kept());
    assert_eq!(zebras_in_file(&path), 0);
}

/// A clearing that fails half-way (the disk filled up after all) has written much of the store into the log by then. It
/// gives that room back, so that the instance beside the Bot can write.
#[test]
fn a_clearing_that_fails_leaves_no_log_behind() {
    let folder = Folder::new("fails");
    let path = folder.at("state.db");
    an_older_bots_file(&path, None, 2_000);
    let connection = file_store(&path, None);
    connection
        .lock()
        .expect("lock")
        .execute_batch(
            "PRAGMA cache_size=10;
             CREATE TRIGGER cut BEFORE DELETE ON app_bot_events BEGIN SELECT RAISE(ABORT,'cut'); END;",
        )
        .expect("a failure late in the clearing");
    let core = ClientCore::open(connection.clone()).expect("the Bot starts");
    assert!(core.bot_stored_text_kept());
    // Only the page with the count of its tries, written after the log was emptied.
    let log = store_files(&path)[1].len();
    assert!(log < 20_000, "{log} bytes");
}

/// A try that was cut short (killed, out of memory, out of time) is counted. After three the Bot starts without one, so
/// it is not kept down for good; the start after that tries again.
#[test]
fn after_three_tries_cut_short_the_bot_starts_without_one() {
    let (bot, _relay, _peer) = upgraded_bot();
    let Core { core, probe, .. } = bot;
    drop(core);
    let sql = |sql: &str| {
        probe
            .lock()
            .expect("lock")
            .execute_batch(sql)
            .expect("beside the Bot");
    };
    let numbers = |sql: &str| -> Vec<Vec<u8>> {
        let db = probe.lock().expect("lock");
        let mut read = db.prepare(sql).expect("read");
        read.query_map([], |r| r.get(0))
            .expect("read")
            .collect::<Result<_, _>>()
            .expect("read")
    };
    const TRIES: &str = "SELECT v FROM app_meta WHERE k='bot_text_in_file'";
    // What a start that is killed in the clearing leaves: its count, written before it began.
    sql("CREATE TABLE seen(v BLOB);
         CREATE TRIGGER look BEFORE DELETE ON app_bot_events BEGIN
           INSERT INTO seen SELECT v FROM app_meta WHERE k='bot_text_in_file'; END;
         INSERT INTO app_meta(k,v) VALUES('bot_text_in_file',x'03');");
    let core = ClientCore::open(probe.clone()).expect("the Bot starts");
    assert!(core.bot_stored_text_kept());
    assert_eq!(places_of(&probe, &["zebra"]), OLDER_TEXT, "no try was made");
    assert!(numbers("SELECT v FROM seen").is_empty());
    drop(core);
    // A try that ends with an error is not one that was cut short.
    sql("CREATE TRIGGER cut BEFORE DELETE ON app_reactions BEGIN SELECT RAISE(ABORT,'cut'); END;");
    for _ in 0..4 {
        let core = ClientCore::open(probe.clone()).expect("the Bot starts");
        assert!(core.bot_stored_text_kept());
        assert_eq!(numbers(TRIES), [[2]]);
    }
    sql("DROP TRIGGER cut;");
    let core = ClientCore::open(probe.clone()).expect("the start after it");
    assert!(!core.bot_stored_text_kept());
    assert_eq!(places_of(&probe, &["zebra"]), NOWHERE);
    assert!(numbers(TRIES).is_empty());
    let seen = numbers("SELECT v FROM seen");
    assert!(!seen.is_empty() && seen.iter().all(|count| count == &[3]));
}

/// The same on a store with a key. Its bytes cannot be searched, but the file was written anew without the text: it is
/// small, has no unused page, and its log is empty.
#[test]
fn a_store_with_a_key_is_written_anew_too() {
    let folder = Folder::new("key");
    let path = folder.at("state.db");
    let key = [0x2f; 32];
    an_older_bots_file(&path, Some(&key), 2_000);
    let size = |suffix: &str| {
        std::fs::metadata(format!("{}{suffix}", path.display())).map_or(0, |file| file.len())
    };
    let before = size("");
    let connection = file_store(&path, Some(&key));
    let core = ClientCore::open(connection.clone()).expect("open");
    assert!(!core.bot_stored_text_kept());
    assert_eq!(places_of(&connection, &["zebra"]), NOWHERE);
    assert!(size("") * 2 < before, "{} of {before} bytes", size(""));
    let unused: i64 = connection
        .lock()
        .expect("lock")
        .query_row("PRAGMA freelist_count", [], |r| r.get(0))
        .expect("unused pages");
    assert_eq!(unused, 0);
    // Only the page the mark was on, written after the log was emptied.
    assert!(size("-wal") < 40_000, "{}", size("-wal"));
}

/// A commit that removes the Bot takes the post that waits there with it. Forgetting the group then changes nothing, and
/// a late answer of the server still settles the post.
#[test]
fn a_post_left_in_a_group_the_bot_was_removed_from_is_gone_from_the_file() {
    use sha2::{Digest, Sha256};
    let mut body = Encoder::new();
    body.array(4)
        .uint(0)
        .null()
        .text("a zebra that nobody saw")
        .array(0);
    let body = body.into_vec();
    for accepted in [false, true] {
        let folder = Folder::new(if accepted { "late-yes" } else { "late-no" });
        let path = folder.at("state.db");
        let connection = file_store(&path, None);
        let instance = Instance::generate();
        let (mut bot, mut relay, mut peer) = bot_core_of(&instance, connection.clone());
        let sent = bot
            .core
            .bot_send_prepare(&POST, &EDIT, &GROUP, &body, NOW, 7)
            .expect("a sealed post");
        let (epoch, blob, class) = decode_strict(&sent, |d| {
            d.array(2)?;
            d.bytes_exact::<16>()?;
            decode_strict(d.bytes()?, |d| {
                d.array(3)?;
                Ok((d.uint()?, d.bytes()?.to_vec(), d.uint()?))
            })
        })
        .expect("its upload");
        peer.remove(&mut relay, &instance, bot.device);
        assert_eq!(places_of(&connection, &["zebra"]), ["app_outbox.envelope"]);
        assert_eq!(bot.sync(&relay).state, 4);
        assert_eq!(places_of(&connection, &["zebra"]), NOWHERE);
        bot.core.bot_group_forget(&GROUP).expect("forget");
        assert_eq!(bot.core.bot_sends_waiting(None).expect("list"), [0x80]);
        let posts: i64 = connection
            .lock()
            .expect("lock")
            .query_row("SELECT count(*) FROM app_outbox", [], |r| r.get(0))
            .expect("outbox");
        assert_eq!(posts, 0);
        connection
            .lock()
            .expect("lock")
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .expect("empty the log");
        for file in std::fs::read_dir(&folder.0).expect("the store's files") {
            let file = file.expect("a file").path();
            let bytes = std::fs::read(&file).expect("read");
            assert!(
                !bytes.windows(5).any(|w| w == b"zebra"),
                "{}",
                file.display()
            );
        }
        let answer = accepted.then(|| {
            let mut e = Encoder::new();
            e.array(3).uint(9).bytes(&[0x5a; 32]).uint(NOW + 1);
            e.into_vec()
        });
        let mut receipt = Encoder::new();
        receipt
            .array(12)
            .uint(1)
            .bytes(&POST)
            .bytes(&EDIT)
            .null()
            .bytes(&COMMUNITY)
            .bytes(&GROUP)
            .uint(7)
            .bytes(&Sha256::digest(&blob))
            .uint(class)
            .uint(u64::from(accepted))
            .uint(epoch)
            .opt_bytes(answer.as_deref());
        bot.core
            .bot_send_receipt(&POST, &receipt.into_vec())
            .expect("a late receipt");
    }
}

/// The Bot's own posts wait in its outbox. Once they are settled and the log is emptied, which the helper does then, the
/// file holds nothing of them, though several waited at a time and went in another order.
#[test]
fn nothing_of_the_bots_own_posts_is_left_in_the_file() {
    let folder = Folder::new("own");
    let path = folder.at("state.db");
    let connection = file_store(&path, None);
    let (mut bot, mut relay, _peer) = bot_core_on(connection.clone());
    for round in 0..40 {
        // 5 to 1500 bytes.
        let waiting: Vec<[u8; 16]> = (0..7)
            .map(|at| {
                let length = 5 + (round * 7 + at) * 71 % 1_496;
                let text: String = "zebra ".repeat(251).chars().take(length).collect();
                bot.prepare_request(&GROUP, &request(0, None, &text, &[]), NOW)
            })
            .collect();
        for at in [3, 0, 6, 2, 5, 1, 4] {
            bot.encrypt_and_confirm(&mut relay, &GROUP, &waiting[at]);
        }
    }
    assert_eq!(places_of(&connection, &["zebra"]), NOWHERE);
    assert!(zebras_in_file(&path) > 0, "the log holds them");
    connection
        .lock()
        .expect("lock")
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
        .expect("empty the log");
    assert_eq!(zebras_in_file(&path), 0);
}

/// Every row of every table, in order.
fn whole_store(connection: &ConnHandle) -> Vec<String> {
    let db = connection.lock().expect("lock");
    let tables: Vec<String> = db
        .prepare("SELECT name FROM sqlite_schema WHERE type='table' ORDER BY name")
        .expect("tables")
        .query_map([], |r| r.get(0))
        .expect("tables")
        .collect::<Result<_, _>>()
        .expect("tables");
    let mut all = Vec::new();
    for table in tables {
        let mut read = db
            .prepare(&format!("SELECT * FROM \"{table}\""))
            .expect("read a table");
        let columns = read.column_count();
        let mut rows = read.query([]).expect("rows");
        while let Some(row) = rows.next().expect("a row") {
            let values: Vec<rusqlite::types::Value> = (0..columns)
                .map(|at| row.get(at).expect("a column"))
                .collect();
            all.push(format!("{table}: {values:?}"));
        }
    }
    all
}

/// A person's device keeps every text, and an open changes nothing in its store.
#[test]
fn a_persons_store_keeps_its_text() {
    let (_instance, mut relay, mut alice, mut bob) = alice_and_bob_trusted();
    let group = relay.group_id;
    let (post, _) = bob.send(&mut relay, &group, "keep the zebra in", NOW);
    alice.sync(&relay);
    bob.send_request(
        &mut relay,
        &group,
        &request(1, Some(&post), "keep the zebras in", &[]),
        NOW,
    );
    bob.send_request(
        &mut relay,
        &group,
        &request(3, Some(&post), ZEBRA_EMOJI, &[]),
        NOW,
    );
    alice.sync(&relay);
    alice.send(&mut relay, &group, "a zebra of my own", NOW);
    for person in [alice, bob] {
        let text = places_of(&person.probe, &["zebra"]);
        for place in [
            "app_messages.body",
            "app_messages.edit_body",
            "app_messages.envelope",
            "app_reactions.emoji",
            "app_search words",
            "app_search_rows.body",
        ] {
            assert!(text.iter().any(|p| p == place), "{place}: {text:?}");
        }
        let before = whole_store(&person.probe);
        let person = person.reopen();
        assert!(
            whole_store(&person.probe) == before,
            "an open wrote to a person's store"
        );
    }
}
