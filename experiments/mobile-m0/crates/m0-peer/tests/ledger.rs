//! The control runs of spike (b): a counter that cannot see a loss, a double or a swap would pass any client.

use m0_peer::ledger::{Entry, compare, short_hash};

fn ten() -> Vec<Entry> {
    (0..10u8)
        .map(|i| (u64::from(i) + 1, short_hash(&[i; 16])))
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
fn a_swapped_pair_is_seen() {
    let mut s = ten();
    s.swap(2, 3);
    assert_eq!(compare(&ten(), &s).out_of_order, 1);
}

#[test]
fn the_same_list_is_clean() {
    assert!(compare(&ten(), &ten()).clean());
}

#[test]
fn an_empty_ledger_is_not_clean() {
    assert!(!compare(&[], &[]).clean());
}
