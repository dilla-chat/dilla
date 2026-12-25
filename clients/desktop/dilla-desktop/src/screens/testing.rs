//! Tests: what a window's live region reads out.

use std::time::Duration;

use dilla_desktop_ui::a11y::{
    READ_ONCE_MS, announcement_seq, last_announcement, last_announcement_assertive,
};
use gpui::VisualTestContext;
use gpui::accesskit::Role;

/// Follows the announcements of a window whose root draws the live region (`a11y::announcer`).
pub(crate) struct ReadOut(Option<u64>);

impl ReadOut {
    /// Nothing has been read out yet.
    pub fn new(vcx: &mut VisualTestContext) -> Self {
        vcx.update(|window, _| window.activate_a11y_for_test());
        assert_eq!(vcx.update(|window, cx| announcement_seq(window, cx)), None);
        Self(None)
    }

    /// `line` was read out since the last look, at once and once: a redraw reads nothing more, and nothing of it is left in
    /// the live region soon after.
    pub fn once(&mut self, line: &str, vcx: &mut VisualTestContext) {
        let said = vcx.update(|window, cx| announcement_seq(window, cx));
        assert!(said.is_some() && said > self.0, "{line:?} is read out");
        self.0 = said;
        vcx.update(|window, cx| {
            assert_eq!(last_announcement(window, cx).as_deref(), Some(line));
            assert_eq!(last_announcement_assertive(window, cx), Some(true));
        });
        assert_eq!(in_region(line, vcx), 1);
        let again = vcx.update(|window, cx| announcement_seq(window, cx));
        assert_eq!(again, said, "a redraw reads nothing");

        let gone = Duration::from_millis(READ_ONCE_MS + 100);
        vcx.executor().advance_clock(gone);
        vcx.run_until_parked();
        assert_eq!(in_region(line, vcx), 0, "nothing is left to read again");
        let after = vcx.update(|window, cx| announcement_seq(window, cx));
        assert_eq!(after, None);
    }
}

/// Draws the window; the live region's nodes that say `line`.
fn in_region(line: &str, vcx: &mut VisualTestContext) -> usize {
    vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let tree = window.a11y_tree_update().expect("accessibility is on");
        let says = |n: &gpui::accesskit::Node| {
            n.role() == Role::Status && n.label() == Some(line) && n.value() == Some(line)
        };
        tree.nodes.iter().filter(|(_, n)| says(n)).count()
    })
}
