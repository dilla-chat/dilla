//! The control runs of spike (b): a counter that cannot see a loss, a double or a swap would pass any client.

use m0_peer::ledger::{Entry, State, compare, short_hash};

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

/// It may have been away from before the message was sent until after it was deleted.
#[test]
fn a_deleted_message_may_be_left_out() {
    let sent = changed();
    let (deleted, live): (Vec<Entry>, Vec<Entry>) =
        sent.iter().partition(|e| e.2 == State::Deleted);
    let v = compare(&sent, &live);
    assert_eq!((v.missing, v.gone), (deleted.len(), deleted.len()));
    assert!(!deleted.is_empty() && v.clean());
    let v = compare(&sent, &live[1..]);
    assert_eq!((v.missing, v.gone), (deleted.len() + 1, deleted.len()));
    assert!(!v.clean());
}
