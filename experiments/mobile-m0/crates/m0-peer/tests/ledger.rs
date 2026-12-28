//! The control runs of spike (b): a counter that cannot see a loss, a double or a swap would pass any client.

use std::collections::HashSet;

use m0_peer::ledger::{Entry, State, Verdict, short_hash};

/// Nothing may be missing.
fn compare(sent: &[Entry], shown: &[Entry]) -> Verdict {
    m0_peer::ledger::compare(sent, shown, &HashSet::new())
}

fn ten() -> Vec<Entry> {
    (0..10u8)
        .map(|i| (u64::from(i) + 1, short_hash(&[i; 16]), State::Live))
        .collect()
}

#[test]
fn a_dropped_message_is_seen() {
    let mut s = ten();
    let all = ten();
    s.remove(4);
    assert_eq!(compare(&all, &s).missing, 1);
}

#[test]
fn a_doubled_message_is_seen() {
    let mut s = ten();
    s.push(s[4]);
    assert_eq!(compare(&ten(), &s).doubled, 1);
}

#[test]
fn a_message_doubled_at_another_seq_is_seen() {
    let mut s = ten();
    s.push((99, s[4].1, State::Live));
    assert_eq!(compare(&ten(), &s).doubled, 1);
}

#[test]
fn a_swapped_pair_is_seen() {
    let mut s = ten();
    s.swap(2, 3);
    assert_eq!(compare(&ten(), &s).out_of_order, 1);
}

#[test]
fn a_message_at_another_seq_is_seen() {
    let mut s = ten();
    s[9].0 = 99;
    assert_eq!(compare(&ten(), &s).out_of_order, 1);
}

#[test]
fn a_message_nobody_sent_is_seen() {
    let mut s = ten();
    s.push((11, short_hash(&[99; 16]), State::Live));
    let v = compare(&ten(), &s);
    assert_eq!((v.missing, v.unknown), (0, 1));
    assert!(!v.clean());
}

#[test]
fn another_message_in_a_ones_place_is_missing_and_unknown() {
    let mut s = ten();
    s[4].1 = short_hash(&[99; 16]);
    let v = compare(&ten(), &s);
    assert_eq!((v.missing, v.unknown), (1, 1));
}

/// Of ten, the fifth is edited and the sixth deleted.
fn changed() -> Vec<Entry> {
    let mut all = ten();
    all[4] = (5, short_hash(b"the new text"), State::Edited);
    all[5].2 = State::Deleted;
    all
}

#[test]
fn an_ignored_edit_and_an_ignored_delete_are_seen() {
    let v = compare(&changed(), &ten());
    assert_eq!((v.stale, v.missing, v.unknown), (2, 0, 0));
    assert!(!v.clean());
    assert!(compare(&changed(), &changed()).clean());
}

#[test]
fn an_edit_with_the_wrong_text_is_seen() {
    let mut s = changed();
    s[4].1 = short_hash(b"an older text");
    assert_eq!(compare(&changed(), &s).stale, 1);
}

#[test]
fn the_same_list_is_clean() {
    assert!(compare(&ten(), &ten()).clean());
}

#[test]
fn an_empty_ledger_is_not_clean() {
    assert!(!compare(&[], &[]).clean());
}

/// Two are deleted: the sixth was sent and deleted while the other side was away, and the third was not.
fn two_deleted() -> (Vec<Entry>, HashSet<[u8; 8]>) {
    let mut all = changed();
    all[2].2 = State::Deleted;
    let away = HashSet::from([all[5].1]);
    (all, away)
}

fn without(all: &[Entry], places: &[u64]) -> Vec<Entry> {
    let kept = |e: &&Entry| !places.contains(&e.0);
    all.iter().filter(kept).copied().collect()
}

#[test]
fn a_message_deleted_while_the_client_was_away_may_be_left_out() {
    let (sent, away) = two_deleted();
    let v = m0_peer::ledger::compare(&sent, &without(&sent, &[6]), &away);
    assert_eq!((v.missing, v.gone), (1, 1));
    assert!(v.clean());
}

/// The client had shown it, and a moderator removed it. Or the server calls a message deleted that nobody deleted, and the desktop
/// believes it: the two look the same from here.
#[test]
fn any_other_deleted_message_is_missed() {
    let (sent, away) = two_deleted();
    let v = m0_peer::ledger::compare(&sent, &without(&sent, &[3, 6]), &away);
    assert_eq!((v.missing, v.gone), (2, 1));
    assert!(!v.clean());
}

/// The desktop still shows it, so it was not deleted after all.
#[test]
fn a_live_message_is_missed_whatever_was_done_to_it() {
    let (mut sent, away) = two_deleted();
    sent[5].2 = State::Live;
    let v = m0_peer::ledger::compare(&sent, &without(&sent, &[6]), &away);
    assert_eq!((v.missing, v.gone), (1, 0));
    assert!(!v.clean());
}
