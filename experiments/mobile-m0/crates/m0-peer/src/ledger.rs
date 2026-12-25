//! A ledger: what one side of the check shows of the channel, in the order it shows it. An entry is the message's place
//! in the group and a short hash of its id, never its text.

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// `[seq, sha256(msg_id)[..8]]`.
pub type Entry = (u64, [u8; 8]);

/// The first 8 bytes of the message id's SHA-256, as `m0-core-ffi`'s `short_hash` answers them on a phone.
pub fn short_hash(msg_id: &[u8]) -> [u8; 8] {
    let mut out = [0; 8];
    out.copy_from_slice(&Sha256::digest(msg_id)[..8]);
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Verdict {
    /// Sent and not shown.
    pub missing: usize,
    /// Shown again: every showing after a message's first.
    pub doubled: usize,
    /// Shown messages that come before the one shown ahead of them, or that stand at another seq than they were sent at.
    pub out_of_order: usize,
    compared: usize,
}

impl Verdict {
    /// Nothing missing, doubled or out of order. An empty `sent` proves nothing, so it is never clean.
    pub fn clean(&self) -> bool {
        self.compared > 0 && self.missing == 0 && self.doubled == 0 && self.out_of_order == 0
    }
}

/// Compares what one side sent with what the other shows. A shown message that was never sent is not counted here:
/// the comparison the other way round finds it missing.
pub fn compare(sent: &[Entry], shown: &[Entry]) -> Verdict {
    let place: HashMap<[u8; 8], (usize, u64)> = sent
        .iter()
        .enumerate()
        .map(|(at, (seq, hash))| (*hash, (at, *seq)))
        .collect();
    let mut seen = HashSet::new();
    let (mut doubled, mut out_of_order, mut before) = (0, 0, None);
    for (seq, hash) in shown {
        if !seen.insert(*hash) {
            doubled += 1;
            continue;
        }
        let Some((at, sent_seq)) = place.get(hash) else {
            continue;
        };
        if before.is_some_and(|b| b > *at) || seq != sent_seq {
            out_of_order += 1;
        }
        before = Some(*at);
    }
    Verdict {
        missing: place.keys().filter(|h| !seen.contains(*h)).count(),
        doubled,
        out_of_order,
        compared: sent.len(),
    }
}

pub fn to_json(ledger: &[Entry]) -> Value {
    ledger
        .iter()
        .map(|(seq, hash)| json!([seq, hex(hash)]))
        .collect()
}

/// `None` unless every entry is `[seq, 16 hexadecimal digits]`.
pub fn from_json(value: &Value) -> Option<Vec<Entry>> {
    let entry = |v: &Value| {
        let [seq, hash] = v.as_array()?.as_slice() else {
            return None;
        };
        let hash = hash.as_str()?;
        if hash.len() != 16 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        Some((
            seq.as_u64()?,
            u64::from_str_radix(hash, 16).ok()?.to_be_bytes(),
        ))
    };
    value.as_array()?.iter().map(entry).collect()
}

fn hex(hash: &[u8; 8]) -> String {
    format!("{:016x}", u64::from_be_bytes(*hash))
}
