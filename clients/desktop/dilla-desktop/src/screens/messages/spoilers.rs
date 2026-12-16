//! Which spoilers of the log the reader has revealed (spec `2026-12-16-emoji-and-link-previews-design.md` § 3). A `||spoiler||`
//! is hidden until a click, or Enter or Space on it, shows it. A reveal lasts the session: it is kept here by the row's key
//! and the spoiler's place among the row's, and it is stored nowhere. A release forgets it ([`Revealed::forget`]).

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui::Global;

/// The most rows a session keeps reveals for: past it every reveal is forgotten (a spoiler hides again), so a long session
/// never grows without limit.
const MAX_ROWS: usize = 4096;

/// The spoilers revealed so far, by row. A GPUI global.
#[derive(Default)]
pub struct Revealed {
    rows: HashMap<String, Rc<HashSet<u16>>>,
}

impl Global for Revealed {}

impl Revealed {
    /// Whether spoiler `index` of row `row` is revealed.
    pub fn is_revealed(&self, row: &str, index: u16) -> bool {
        self.rows.get(row).is_some_and(|set| set.contains(&index))
    }

    /// Reveals spoiler `index` of row `row`, for the session.
    pub fn reveal(&mut self, row: &str, index: u16) {
        if self.rows.len() >= MAX_ROWS && !self.rows.contains_key(row) {
            self.rows.clear();
        }
        let set = self.rows.entry(row.to_owned()).or_default();
        Rc::make_mut(set).insert(index);
    }

    /// The spoilers of row `row` that are revealed, as the row's draw holds them.
    pub fn of(&self, row: &str) -> Rc<HashSet<u16>> {
        self.rows.get(row).cloned().unwrap_or_default()
    }

    /// Forgets every reveal (a release: what a signed-out account read is not kept).
    pub fn forget(&mut self) {
        self.rows.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reveal_is_the_rows_and_the_spoilers_own() {
        let mut r = Revealed::default();
        assert!(!r.is_revealed("m1", 0));
        r.reveal("m1", 1);
        assert!(r.is_revealed("m1", 1));
        assert!(!r.is_revealed("m1", 0), "another spoiler of the row");
        assert!(!r.is_revealed("m2", 1), "another row");
        assert!(r.of("m1").contains(&1) && r.of("m2").is_empty());
        r.forget();
        assert!(!r.is_revealed("m1", 1), "a release forgets it");
    }

    #[test]
    fn the_rows_kept_are_bounded() {
        let mut r = Revealed::default();
        for n in 0..=MAX_ROWS {
            r.reveal(&format!("m{n}"), 0);
        }
        assert!(r.rows.len() <= MAX_ROWS);
        assert!(
            r.is_revealed(&format!("m{MAX_ROWS}"), 0),
            "the newest stays"
        );
    }
}
