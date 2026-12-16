//! Releases channel (Task 12, protocol/04 § Envelope limits): a type-0 body may hold up to 16 000
//! bytes only when its sender is the community's Bot; every other body stays at 4 000. A live row
//! is the Bot's when the MLS credential says Bot **and** the instance attests the account as a Bot
//! (preflight ruling C6): a credential's kind alone is the sender's own claim. Every peer row here
//! is a real MLS application message.
#![cfg(not(target_arch = "wasm32"))]

mod client_support;

use client_support::*;
use dilla_core::client::ClientCore;
use dilla_core::mls::ConnHandle;

const BOT_INSTALLATION: [u8; 16] = [0x3c; 16];
const BOT_USER: [u8; 16] = [0x4c; 16];
const CREATE_OP: [u8; 16] = [0x77; 16];
const OPERATION: [u8; 16] = [0x88; 16];
const SECOND_OPERATION: [u8; 16] = [0x89; 16];
const ATTEMPT: [u8; 16] = [0x99; 16];

fn body(len: usize) -> String {
    "a".repeat(len)
}

/// A managed Bot, as `client_bot_events.rs`'s `ready_bot()` builds one, holding one registered
/// text group of its community.
fn ready_bot() -> (ClientCore, ConnHandle) {
    let connection = memory();
    let mut core = ClientCore::open(connection.clone()).expect("open");
    core.bot_bootstrap_begin(&INSTANCE, &COMMUNITY, &BOT_INSTALLATION, &[0x77; 32])
        .expect("begin");
    core.bot_bootstrap_complete(&BOT_USER, "release-bot", NOW)
        .expect("complete");
    core.bot_group_create(&CREATE_OP, &GROUP, &CHANNEL, 0, 0, &[0x88; 32])
        .expect("create group");
    core.bot_group_registered(&CREATE_OP, &GROUP, 1)
        .expect("register group");
    (core, connection)
}

fn outbox_rows(connection: &ConnHandle) -> i64 {
    connection
        .lock()
        .expect("lock")
        .query_row("SELECT COUNT(*) FROM app_outbox", [], |r| r.get(0))
        .expect("outbox count")
}

/// Alice created and registered GROUP; `peer` joined it by external commit and Alice holds its
/// signed list. With `peer_kind`, Alice first stored the instance's attestations: herself a
/// person, the peer of `peer_kind`.
fn alice_and(mut peer: RawPeer, peer_kind: Option<u8>) -> (Instance, Relay, Core, RawPeer) {
    let instance = Instance::generate();
    let mut relay = Relay::new(GROUP);
    let mut alice = ready_core(0xa1, "alice");
    if let Some(kind) = peer_kind {
        let own = alice.user;
        alice
            .core
            .account_kind_ingest(&own, &account_kind_attestation(&own, 0))
            .expect("alice attested");
        alice
            .core
            .account_kind_ingest(&peer.user, &account_kind_attestation(&peer.user, kind))
            .expect("peer attested");
    }
    alice.create_and_register(&mut relay, &instance);
    peer.join_external(&mut relay);
    alice.sync(&relay);
    ingest_list_body(
        &mut alice,
        &relay,
        peer.user,
        peer.device,
        &peer.device_list_body(),
    );
    (instance, relay, alice, peer)
}

#[test]
fn the_bot_can_send_16000_bytes() {
    let (mut bot, connection) = ready_bot();
    bot.bot_send_prepare(
        &OPERATION,
        &ATTEMPT,
        &GROUP,
        &request(0, None, &body(16_000), &[]),
        NOW + 1,
        7,
    )
    .expect("a 16 000-byte post from the Bot");
    assert_eq!(outbox_rows(&connection), 1);
    let over = bot.bot_send_prepare(
        &SECOND_OPERATION,
        &ATTEMPT,
        &GROUP,
        &request(0, None, &body(16_001), &[]),
        NOW + 2,
        7,
    );
    assert_eq!(code(over), "E_ENVELOPE_LIMIT");
    assert_eq!(outbox_rows(&connection), 1, "a refusal writes nothing");
}

#[test]
fn a_bot_message_of_16000_bytes_is_shown() {
    let (_instance, mut relay, mut alice, mut bot) =
        alice_and(RawPeer::new_bot(0xb0, 0xb1), Some(1));
    let seq = bot.send(&mut relay, &body(16_000));
    alice.sync(&relay);
    let row = alice.row_at(&GROUP, seq);
    assert_eq!(
        (
            row.status,
            row.reason.as_str(),
            row.sender_kind,
            row.body.len()
        ),
        (0, "", Some(1), 16_000)
    );
}

#[test]
fn a_member_cannot_send_4001_bytes() {
    let instance = Instance::generate();
    let mut relay = Relay::new(GROUP);
    let mut alice = ready_core(0xa1, "alice");
    alice.create_and_register(&mut relay, &instance);
    let over = alice
        .core
        .send_prepare(&GROUP, &request(0, None, &body(4_001), &[]), NOW);
    assert_eq!(code(over), "E_ENVELOPE_LIMIT");
    assert!(alice.outbox(&GROUP).is_empty(), "a refusal writes nothing");
    alice
        .core
        .send_prepare(&GROUP, &request(0, None, &body(4_000), &[]), NOW)
        .expect("4 000 bytes from a member");
    assert_eq!(alice.outbox(&GROUP).len(), 1);
}

/// The peer's core skips the send check: its 4 001-byte post reaches the relay as a real MLS
/// message, and the receiver refuses it.
#[test]
fn a_members_message_of_4001_bytes_is_refused_on_receipt() {
    let (_instance, mut relay, mut alice, mut peer) = alice_and(RawPeer::new(0xe5, 0xe6), Some(0));
    let fits = peer.send(&mut relay, &body(4_000));
    let over = peer.send(&mut relay, &body(4_001));
    alice.sync(&relay);
    let fits = alice.row_at(&GROUP, fits);
    assert_eq!((fits.status, fits.body.len()), (0, 4_000));
    let over = alice.row_at(&GROUP, over);
    assert_eq!(
        (over.status, over.reason.as_str(), over.body.as_str()),
        (1, "E_ENVELOPE_LIMIT", "")
    );
}

/// A post that waited for its sender's signed list: the list (and, with `kind`, the attestation)
/// arrives after the row, and the release applies the same sender rule as a live row.
fn held_then_released(peer: RawPeer, kind: Option<u8>, len: usize) -> TimelineRow {
    let instance = Instance::generate();
    let mut relay = Relay::new(GROUP);
    let mut alice = ready_core(0xa1, "alice");
    alice.create_and_register(&mut relay, &instance);
    let mut peer = peer;
    peer.join_external(&mut relay);
    alice.sync(&relay);
    let seq = peer.send(&mut relay, &body(len));
    alice.sync(&relay);
    assert_eq!(
        alice.row_at(&GROUP, seq).reason,
        "E_DEVICE_LIST_STALE",
        "held for the list"
    );
    if let Some(kind) = kind {
        alice
            .core
            .account_kind_ingest(&peer.user, &account_kind_attestation(&peer.user, kind))
            .expect("attested");
    }
    ingest_list_body(
        &mut alice,
        &relay,
        peer.user,
        peer.device,
        &peer.device_list_body(),
    );
    alice
        .core
        .revalidate_pending(&GROUP, relay.leaf_of(peer.device), 256)
        .expect("revalidate");
    alice.row_at(&GROUP, seq)
}

#[test]
fn a_held_bot_message_of_16000_bytes_is_shown_once_released() {
    let row = held_then_released(RawPeer::new_bot(0xb0, 0xb1), Some(1), 16_000);
    assert_eq!((row.status, row.body.len()), (0, 16_000));
}

#[test]
fn a_held_members_message_of_4001_bytes_is_refused_on_release() {
    let row = held_then_released(RawPeer::new(0xe5, 0xe6), None, 4_001);
    assert_eq!(
        (row.status, row.reason.as_str(), row.body.as_str()),
        (1, "E_ENVELOPE_LIMIT", "")
    );
    let claimant = held_then_released(RawPeer::new_bot(0xb0, 0xb1), None, 4_001);
    assert_eq!(
        (claimant.status, claimant.reason.as_str()),
        (1, "E_ENVELOPE_LIMIT"),
        "a Bot credential without the attestation"
    );
}

/// Preflight ruling C6: a credential's kind is its user's own claim, and before this client has
/// seen any attestation the leaf verdict keeps the earlier rule. A member whose credential says Bot
/// is still read as a member, but a long body needs the instance's word that the account is a Bot.
#[test]
fn a_member_claiming_bot_kind_without_attestation_is_refused() {
    let (_instance, mut relay, mut alice, mut claimant) =
        alice_and(RawPeer::new_bot(0xb0, 0xb1), None);
    let fits = claimant.send(&mut relay, &body(4_000));
    let over = claimant.send(&mut relay, &body(16_000));
    alice.sync(&relay);
    let fits = alice.row_at(&GROUP, fits);
    assert_eq!(
        (fits.status, fits.sender_kind, fits.body.len()),
        (0, Some(1), 4_000),
        "the leaf itself is accepted"
    );
    let over = alice.row_at(&GROUP, over);
    assert_eq!(
        (over.status, over.reason.as_str(), over.body.as_str()),
        (1, "E_ENVELOPE_LIMIT", "")
    );
}

/// The other half of the rule: an account the instance attests as a Bot, posting from a device
/// whose credential says member, never shows a long body. The credential check, which compares
/// the leaf's kind with the attestation, refuses the row before the sender rule (whose
/// `claimed` arm stays as defence in depth).
#[test]
fn an_attested_bot_sending_with_a_member_credential_is_refused_over_4000() {
    let (_instance, mut relay, mut alice, mut peer) = alice_and(RawPeer::new(0xe5, 0xe6), Some(1));
    let over = peer.send(&mut relay, &body(4_001));
    alice.sync(&relay);
    let over = alice.row_at(&GROUP, over);
    assert_eq!(
        (over.status, over.reason.as_str(), over.body.as_str()),
        (1, "E_CREDENTIAL", "")
    );
}

type PreviewRow = (String, String, String, Option<Vec<u8>>);

fn preview(url: &str, title: &str, description: &str, image: Option<&[u8]>) -> PreviewRow {
    (
        url.to_owned(),
        title.to_owned(),
        description.to_owned(),
        image.map(<[u8]>::to_vec),
    )
}

/// Wire 10 (ruling R10): the request with its sixth element, `previews [[url, title, description, image|null]]`.
fn previews_request(
    ty: u64,
    reply_to: Option<&[u8; 16]>,
    body: &str,
    previews: &[PreviewRow],
) -> Vec<u8> {
    let mut e = dilla_core::cbor::Encoder::new();
    e.array(6)
        .uint(ty)
        .opt_bytes(reply_to.map(|r| r.as_slice()))
        .text(body)
        .array(0)
        .null()
        .array(previews.len());
    for (url, title, description, image) in previews {
        e.array(4)
            .text(url)
            .text(title)
            .text(description)
            .opt_bytes(image.as_deref());
    }
    e.into_vec()
}

/// Bots and webhooks make no previews (spec § Link previews): a Bot's send carrying any is refused and writes nothing.
#[test]
fn a_bot_send_carries_no_previews() {
    let (mut bot, connection) = ready_bot();
    let card = preview("https://example.com/", "Title", "", None);
    let refused = bot.bot_send_prepare(
        &OPERATION,
        &ATTEMPT,
        &GROUP,
        &previews_request(0, None, "see https://example.com/", &[card]),
        NOW + 1,
        7,
    );
    assert_eq!(code(refused), "E_CORE_INPUT");
    assert_eq!(outbox_rows(&connection), 0, "a refusal writes nothing");
    bot.bot_send_prepare(
        &SECOND_OPERATION,
        &ATTEMPT,
        &GROUP,
        &previews_request(0, None, "no previews", &[]),
        NOW + 2,
        7,
    )
    .expect("a Bot post without previews");
    assert_eq!(outbox_rows(&connection), 1);
}

/// A post's link previews ride in its envelope and come back as the 22nd element of its timeline row, the sender's and
/// every receiver's; nothing but a type 0 carries any, and the envelope's limits hold (at most two, title 256, image
/// 16 384 bytes). A 4-element request carries none; a 7-element one is malformed.
#[test]
fn send_prepare_carries_previews_on_type_0_only() {
    let (_instance, mut relay, mut alice, mut bob) = alice_and(RawPeer::new(0xe5, 0xe6), Some(0));
    let link = "https://example.com/a";
    let card = preview(link, "Title", "Words", Some(&[0xff, 0xd8, 0xff, 0xe0]));
    let second = preview("https://example.org/", "Other", "", None);
    let (msg, seq) = alice.send_request(
        &mut relay,
        &GROUP,
        &previews_request(
            0,
            None,
            &format!("see {link} and https://example.org/"),
            &[card.clone(), second.clone()],
        ),
        NOW,
    );
    assert_eq!(
        alice.row_at(&GROUP, seq).previews,
        vec![card.clone(), second.clone()],
        "the sender's own row"
    );

    let queued = alice.outbox(&GROUP).len();
    for ty in [1, 2, 3, 5] {
        let body = match ty {
            1 => "edited",
            3 => "\u{1f44d}",
            _ => "",
        };
        let request = previews_request(ty, Some(&msg), body, std::slice::from_ref(&card));
        let refused = alice.core.send_prepare(&GROUP, &request, NOW + 1);
        assert_eq!(code(refused), "E_CORE_INPUT", "type {ty}");
    }
    let three = previews_request(
        0,
        None,
        "three",
        &[card.clone(), card.clone(), card.clone()],
    );
    assert_eq!(
        code(alice.core.send_prepare(&GROUP, &three, NOW + 1)),
        "E_ENVELOPE_LIMIT"
    );
    let long_title = previews_request(
        0,
        None,
        "long",
        &[preview(link, &"t".repeat(257), "", None)],
    );
    assert_eq!(
        code(alice.core.send_prepare(&GROUP, &long_title, NOW + 1)),
        "E_ENVELOPE_LIMIT"
    );
    let fat_image = previews_request(
        0,
        None,
        "fat",
        &[preview(link, "T", "", Some(&[0; 16_385]))],
    );
    assert_eq!(
        code(alice.core.send_prepare(&GROUP, &fat_image, NOW + 1)),
        "E_ENVELOPE_LIMIT"
    );
    let mut seven = previews_request(0, None, "seven", &[]);
    seven[0] = 0x87;
    seven.push(0xf6);
    assert_eq!(
        code(alice.core.send_prepare(&GROUP, &seven, NOW + 1)),
        "E_CORE_INPUT"
    );
    assert_eq!(
        alice.outbox(&GROUP).len(),
        queued,
        "a refusal writes nothing"
    );

    // A 4-element request carries none, and its row shows none.
    let (_, plain) = alice.send(&mut relay, &GROUP, "no previews", NOW + 2);
    assert!(alice.row_at(&GROUP, plain).previews.is_empty());

    // A receiver draws a peer's previews from the message alone.
    let mut env = fold_envelope(
        [0x6a; 16],
        dilla_core::envelope::EnvelopeType::Message,
        None,
        "look https://example.com/a",
    );
    env.previews = vec![dilla_core::envelope::Preview {
        url: link.to_owned(),
        title: "Title".to_owned(),
        description: "Words".to_owned(),
        image: None,
    }];
    let from_bob = bob.send_envelope(&mut relay, &env);
    alice.sync(&relay);
    assert_eq!(
        alice.row_at(&GROUP, from_bob).previews,
        vec![preview(link, "Title", "Words", None)]
    );
}
