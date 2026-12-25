//! Tests: what a window's live region reads out.

use std::time::Duration;

use dilla_desktop_ui::a11y::{
    READ_ONCE_MS, announcement_seq, last_announcement, last_announcement_assertive,
};
use gpui::accesskit::Role;
use gpui::{
    Context, Entity, IntoElement, ParentElement, Render, StyleRefinement, Styled,
    VisualTestContext, Window, div,
};

/// A window's root as the app's: the screen in a cached view, and the live region beside it.
pub(crate) struct Host<V>(pub Entity<V>);

impl<V: Render> Render for Host<V> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .child(
                self.0
                    .clone()
                    .cached(StyleRefinement::default().size_full()),
            )
            .child(dilla_desktop_ui::a11y::announcer(window, cx))
    }
}

/// Follows the announcements of a window whose root draws the live region (`a11y::announcer`).
pub(crate) struct ReadOut(Option<u64>);

impl ReadOut {
    /// Nothing has been read out yet.
    pub fn new(vcx: &mut VisualTestContext) -> Self {
        vcx.update(|window, _| {
            window.activate_a11y_for_test();
            window.refresh();
        });
        vcx.run_until_parked();
        assert_eq!(vcx.update(|window, cx| announcement_seq(window, cx)), None);
        Self(None)
    }

    /// `line` was read out since the last look, at once and once, in a frame the app drew by itself: a redraw reads nothing
    /// more, and nothing of it is left in the live region soon after.
    pub fn once(&mut self, line: &str, vcx: &mut VisualTestContext) {
        vcx.run_until_parked();
        let said = vcx.update(|window, cx| announcement_seq(window, cx));
        assert!(said.is_some() && said > self.0, "{line:?} is read out");
        self.0 = said;
        vcx.update(|window, cx| {
            assert_eq!(last_announcement(window, cx).as_deref(), Some(line));
            assert_eq!(last_announcement_assertive(window, cx), Some(true));
        });
        assert_eq!(in_region(line, vcx), 1, "{line:?} reaches the tree");
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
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

/// The live region's nodes that say `line` in the last frame: never drawn here, as that would hide a line that no frame of
/// the app's own carries.
fn in_region(line: &str, vcx: &mut VisualTestContext) -> usize {
    vcx.update(|window, _| {
        let tree = window.a11y_tree_update().expect("accessibility is on");
        let says = |n: &gpui::accesskit::Node| {
            n.role() == Role::Status && n.label() == Some(line) && n.value() == Some(line)
        };
        tree.nodes.iter().filter(|(_, n)| says(n)).count()
    })
}
