//! Two real processes, "app" and "extension", on one store.
//!
//! A run prints its counts before it returns: once the binding has been called in this process, its panic hook swallows
//! what a failed assertion would say.

use m0_core_ffi::LockMode;
use m0_rounds::{KillPlan, freed_after_kill, rounds};

#[test]
fn a_thousand_rounds_lose_nothing() {
    let r = rounds(1000, LockMode::Held, KillPlan::EveryTenth);
    assert_eq!((r.missing, r.doubled, r.undecryptable), (0, 0, 0));
    assert!(
        r.app_opens > 200 && r.wakes > 200 && r.lock_refusals > 0,
        "the two never met: nothing was tested"
    );
    assert!(
        r.other_codes.is_empty(),
        "a process failed with a code of its own"
    );
}

/// The control: it must go wrong.
#[test]
fn without_the_lock_the_harness_sees_the_loss() {
    let r = rounds(200, LockMode::None, KillPlan::Never);
    assert!(
        r.missing + r.undecryptable > 0,
        "the harness cannot see a loss"
    );
}

#[test]
fn a_killed_holder_frees_its_lock() {
    let f = freed_after_kill(20);
    assert_eq!(f.refused_while_alive, 20, "the holder did not hold");
    assert_eq!(
        f.refused_after_reaping, 0,
        "the lock outlived the process that held it"
    );
}
