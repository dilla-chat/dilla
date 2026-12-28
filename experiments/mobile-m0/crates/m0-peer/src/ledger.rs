//! A ledger: what one side of the check shows of the channel, in the order it shows it. An entry is the message's place
//! in the group, a short hash and the message's state, never a text or an id.

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// `[seq, hash, state]`. The hash is of the message's id; of an edited message it is of the text it has now.
pub type Entry = (u64, [u8; 8], State);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Live,
    Edited,
    Deleted,
}

impl State {
    const ALL: [(State, &'static str); 3] = [
        (State::Live, "live"),
        (State::Edited, "edited"),
        (State::Deleted, "deleted"),
    ];
}

/// The first 8 bytes of the SHA-256, as `m0-core-ffi`'s `short_hash` answers them on a phone.
pub fn short_hash(bytes: &[u8]) -> [u8; 8] {
    let mut out = [0; 8];
    out.copy_from_slice(&Sha256::digest(bytes)[..8]);
    out
}

/// One message's entry.
pub fn entry(seq: u64, msg_id: &[u8; 16], body: &str, edited: bool, deleted: bool) -> Entry {
    if deleted {
        (seq, short_hash(msg_id), State::Deleted)
    } else if edited {
        (seq, short_hash(body.as_bytes()), State::Edited)
    } else {
        (seq, short_hash(msg_id), State::Live)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Verdict {
    /// Sent and not shown.
    pub missing: usize,
    /// Of the missing, those that may be: see [`compare`].
    pub gone: usize,
    /// Shown again: every showing after a message's first.
    pub doubled: usize,
    /// Shown messages that come before the one shown ahead of them, or that stand at another seq than they were sent at.
    pub out_of_order: usize,
    /// Shown without an edit or a deletion, or with another text than the edit gave.
    pub stale: usize,
    /// Shown and never sent.
    pub unknown: usize,
    compared: usize,
}

impl Verdict {
    /// The two sides show the same, but for messages it never could have. An empty `sent` proves nothing, so it is never clean.
    pub fn clean(&self) -> bool {
        self.compared > 0
            && [
                self.missing - self.gone,
                self.doubled,
                self.out_of_order,
                self.stale,
                self.unknown,
            ] == [0; 5]
    }
}

/// Compares what one side sent with what the other shows. The seq finds a message; its hash must be the same one, unless
/// an edit made it a text's. A message at a foreign seq is still found by its hash.
///
/// `may_miss` has the hashes of the messages that were sent and deleted while the other side was away. The author's device has the
/// server throw its copy away at once, so whoever comes later learns the place and no id. The caller knows them by what it did
/// itself. That a message is deleted, a server can say of any, and a client that lost a deleted one it had shown is wrong too.
pub fn compare(sent: &[Entry], shown: &[Entry], may_miss: &HashSet<[u8; 8]>) -> Verdict {
    let by_seq: HashMap<u64, usize> = sent.iter().enumerate().map(|(i, e)| (e.0, i)).collect();
    // The hash of an edited message is its text's, and two messages may have one text.
    let by_id: HashMap<[u8; 8], usize> = sent
        .iter()
        .enumerate()
        .filter(|(_, e)| e.2 != State::Edited)
        .map(|(i, e)| (e.1, i))
        .collect();
    let mut found = HashSet::new();
    let mut v = Verdict {
        missing: 0,
        gone: 0,
        doubled: 0,
        out_of_order: 0,
        stale: 0,
        unknown: 0,
        compared: sent.len(),
    };
    let mut before = None;
    for &(seq, hash, state) in shown {
        let edited = |i: usize| state == State::Edited || sent[i].2 == State::Edited;
        let here = by_seq
            .get(&seq)
            .copied()
            .filter(|&i| sent[i].1 == hash || edited(i));
        let at = here.or_else(|| by_id.get(&hash).copied().filter(|_| state != State::Edited));
        let Some(at) = at else {
            v.unknown += 1;
            continue;
        };
        if !found.insert(at) {
            v.doubled += 1;
            continue;
        }
        if here.is_none() || before.is_some_and(|b| b > at) {
            v.out_of_order += 1;
        }
        before = Some(at);
        if (sent[at].1, sent[at].2) != (hash, state) {
            v.stale += 1;
        }
    }
    v.missing = sent.len() - found.len();
    let gone = |(i, e): &(usize, &Entry)| {
        e.2 == State::Deleted && may_miss.contains(&e.1) && !found.contains(i)
    };
    v.gone = sent.iter().enumerate().filter(gone).count();
    v
}

pub fn to_json(ledger: &[Entry]) -> Value {
    let name = |s: &State| State::ALL.iter().find(|(is, _)| is == s).map(|(_, n)| *n);
    ledger
        .iter()
        .map(|(seq, hash, state)| {
            json!([
                seq,
                format!("{:016x}", u64::from_be_bytes(*hash)),
                name(state)
            ])
        })
        .collect()
}

/// `None` unless every entry is `[seq, 16 hexadecimal digits, "live" | "edited" | "deleted"]`.
pub fn from_json(value: &Value) -> Option<Vec<Entry>> {
    let entry = |v: &Value| {
        let [seq, hash, state] = v.as_array()?.as_slice() else {
            return None;
        };
        let (hash, state) = (hash.as_str()?, state.as_str()?);
        if hash.len() != 16 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        Some((
            seq.as_u64()?,
            u64::from_str_radix(hash, 16).ok()?.to_be_bytes(),
            State::ALL.iter().find(|(_, name)| *name == state)?.0,
        ))
    };
    value.as_array()?.iter().map(entry).collect()
}
