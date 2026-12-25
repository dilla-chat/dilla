//! The seeded store holds what the spec names. Everything here is read from the finished store.

use dilla_core::mls::ConnHandle;
use m0_core_ffi::{LockMode, M0Core};
use m0_seed::{Plan, folds_of, rows_with_status_other_than_shown, seed, shape_of, wrong_counts};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

/// A small store of its own, opened twice: by the binding, and by a connection that counts. The files have no name
/// left when this answers, so nothing stays behind.
fn open_small() -> (Arc<M0Core>, ConnHandle) {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("m0-shape-{}-{n}", std::process::id()));
    let store = seed(&dir, &Plan::SMALL);
    let opened = (store.open(LockMode::None), store.connect());
    std::fs::remove_dir_all(&dir).unwrap();
    opened
}

#[test]
fn the_seed_has_the_shape_the_spec_names() {
    let (core, conn) = open_small();
    let s = shape_of(&core, &conn);
    // Printed first: the binding's panic hook swallows what an assertion would say.
    println!("{s:?}");
    assert_eq!((s.groups, s.server_channels, s.dms), (50, 30, 20));
    assert_eq!(s.big_members, 200);
    assert_eq!(s.median_members, 20);
    assert_eq!((s.messages, s.big_messages), (1_000, 100));
    // 1 % of the 5,000 reactions and 2,000 edits.
    assert_eq!(folds_of(&conn), (50, 20));
}

#[test]
fn every_seeded_message_was_really_decrypted() {
    let (core, _conn) = open_small();
    assert_eq!(rows_with_status_other_than_shown(&core), 0);
}

#[test]
fn a_wrong_shape_names_each_count_that_is_off() {
    let wanted = Plan::SMALL.shape();
    assert!(wrong_counts(&wanted, &wanted).is_empty());
    let mut found = wanted.clone();
    found.messages -= 3;
    found.big_members += 1;
    assert_eq!(
        wrong_counts(&found, &wanted),
        [
            "messages: 997, wanted 1000 (-3)",
            "big_members: 201, wanted 200 (+1)"
        ]
    );
}
