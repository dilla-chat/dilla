//! What shows copies of stored messages, in one list. A removal, a delete, an edit, a block or a purge reaches the app as a
//! group reported changed. The publisher reads that group's timeline again by itself; whatever else holds a message's
//! words is named in [`changed`], and nowhere else: a new view that keeps them goes there.
//!
//! Two follow the published state instead: the notifications ([`crate::features::notify::Engine`]) and the dialogs of the
//! desktop look at the timeline and the open thread.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use crate::client::Inner;
use crate::state::AppState;

/// What may read differently now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    /// The stored messages of this group.
    Group([u8; 16]),
    /// The groups that the removal gate held back: they may be shown again.
    Released,
}

#[derive(Debug, Default)]
struct Counts {
    released: u64,
    total: u64,
    groups: HashMap<[u8; 16], u64>,
}

/// How many changes were reported. Whoever reads the core and publishes later takes the count before it reads: one that has
/// moved when the publish lands means that what was read may be a removed message's.
#[derive(Clone, Debug, Default)]
pub(crate) struct Changes(Arc<Mutex<Counts>>);

impl Changes {
    fn note(&self, what: Change) {
        let mut counts = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        counts.total += 1;
        match what {
            Change::Group(g) => *counts.groups.entry(g).or_default() += 1,
            Change::Released => counts.released += 1,
        }
    }

    /// The count for the group `g`.
    pub(crate) fn of(&self, g: &[u8; 16]) -> u64 {
        let counts = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        counts.released + counts.groups.get(g).copied().unwrap_or(0)
    }

    /// The count for every group.
    pub(crate) fn total(&self) -> u64 {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).total
    }
}

/// Called on the publisher's loop, before it publishes, for every group reported changed and every release of the removal
/// gate: everything that shows copies of stored messages renews them.
pub(crate) fn changed(inner: &Arc<Inner>, state: &AppState, what: Change) {
    // The open thread and the thread lists: their loop looks at the count ([`crate::features::threads`]).
    inner.stored_changes().note(what);
    crate::features::search::stored_changed(inner, state);
    crate::features::messages::stored_changed(inner, what);
    crate::features::mentions::stored_changed(inner, state, what);
    crate::features::moderation::files::stored_changed(inner, state, what);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_group_counts_its_own_changes_and_every_release() {
        let (changes, [a, b]) = (Changes::default(), [[1; 16], [2; 16]]);
        let seen = || (changes.of(&a), changes.of(&b), changes.total());
        changes.note(Change::Group(a));
        assert_eq!(seen(), (1, 0, 1));
        changes.note(Change::Released);
        assert_eq!(seen(), (2, 1, 2));
        changes.note(Change::Group(b));
        assert_eq!(seen(), (2, 2, 3));
    }
}
