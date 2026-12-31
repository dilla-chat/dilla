//! Copies of messages that did not come live: restored from the account's archive, and shared by a member.
#![allow(dead_code)]

use crate::client_support::*;
use dilla_core::cbor::{Encoder, decode_strict};
use dilla_core::identity::sha256;

const REQUEST: [u8; 16] = [0x0a; 16];

/// A chunk of `alice`'s archive, restored into another device of her account.
pub fn restored_copy(relay: &mut Relay, alice: &mut Core, recovery_key: &str) -> Core {
    let mut other = enrolled_core(alice, recovery_key, NOW + 60);
    other.join_external(relay);
    let core = &mut alice.core;
    let chunk = core
        .archive_chunk_build(4 << 20)
        .expect("build")
        .expect("a chunk");
    let (chunk_seq, stored) = decode_strict(&chunk, |d| {
        d.array(2)?;
        Ok((d.uint()?, d.bytes()?.to_vec()))
    })
    .expect("[chunk_seq, stored]");
    let blob = sha256(&stored);
    let mut list = Encoder::new();
    list.array(1)
        .array(3)
        .bytes(&alice.device)
        .uint(chunk_seq)
        .bytes(&blob);
    let manifest = core
        .archive_manifest_seal(&list.into_vec(), 1)
        .expect("seal");
    other
        .core
        .archive_manifest_open(&manifest, 1)
        .expect("open")
        .expect("taken");
    other.core.archive_import(&stored, &blob).expect("import");
    other
}

/// `alice`'s history bundle with `author`'s rows at `seqs`, imported by a member who joined after the messages.
pub fn shared_copy(relay: &mut Relay, alice: &mut Core, author: &RawPeer, seqs: &[u64]) -> Core {
    let mut joiner = ready_core(0xb2, "bob");
    joiner.join_external(relay);
    alice.sync(relay);
    ingest_core_list(alice, relay, &joiner);
    ingest_core_list(&mut joiner, relay, alice);
    let list = author.device_list_body();
    let (user, device) = (author.user, author.device);
    ingest_list_body(&mut joiner, relay, user, device, &list);

    let mut groups = Encoder::new();
    groups.array(1).bytes(&GROUP);
    let built = alice
        .core
        .history_bundle_build(&REQUEST, &groups.into_vec(), -1, NOW, 1 << 20)
        .expect("history_bundle_build");
    let msg_id = decode_strict(
        &alice
            .core
            .history_envelope(&GROUP, &REQUEST, &joiner.device, &built)
            .expect("history_envelope"),
        |d| {
            d.array(1)?;
            d.bytes_exact::<16>()
        },
    )
    .expect("[msg_id]");
    let (_, body) = alice.encrypt(&msg_id);
    let (epoch, blob) = decode_strict(&body, |d| {
        d.array(3)?;
        let row = (d.uint()?, d.bytes()?.to_vec());
        d.uint()?;
        Ok(row)
    })
    .expect("[epoch, private_message, class]");
    relay.push_message(alice.device, epoch, Some(blob), false);
    relay.messages.last_mut().unwrap().class = Some(2);
    joiner.sync(relay);

    let parts = decode_strict(&built, |d| {
        d.array(4)?;
        let n = d.array_len()?;
        let mut parts = Encoder::new();
        parts.array(n);
        for _ in 0..n {
            d.array(5)?;
            parts.bytes(d.bytes()?);
            for _ in 0..4 {
                d.skip()?;
            }
        }
        for _ in 0..3 {
            d.skip()?;
        }
        Ok(parts.into_vec())
    })
    .expect("[parts, lo, hi, entries]");
    let mut prints = Encoder::new();
    prints.array(1).array(2).bytes(&GROUP).array(seqs.len());
    for seq in seqs {
        let row = relay.messages.iter().find(|m| m.seq == *seq).unwrap();
        prints
            .array(7)
            .uint(row.seq)
            .uint(row.epoch)
            .bytes(&user)
            .bytes(&row.uploader)
            .bytes(&row.commitment.unwrap())
            .bytes(&row.franking_tag)
            .uint(row.recv_ts);
    }
    joiner
        .core
        .history_import(&REQUEST, &GROUP, &alice.user, &parts, &prints.into_vec())
        .expect("history_import");
    joiner
}
