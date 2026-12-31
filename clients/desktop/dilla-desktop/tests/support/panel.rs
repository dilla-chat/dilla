//! The window the soundboard's and the statistics' tests drive: the voice panel at the sidebar's width with room above it,
//! the soundboard's dialogs over it as the shell draws them, and what a test asks of such a window.

use dilla_desktop::screens::{FocusNext, FocusPrevious, soundboard, voice};
use gpui::{
    Context, FocusHandle, InteractiveElement, IntoElement, Modifiers, ParentElement, Render,
    Styled, VisualTestContext, Window, div, px,
};

/// The host; with a handle, the window's own focus is on it and a key reaches its actions as in the shell.
#[derive(Default)]
pub struct Host(pub Option<FocusHandle>);

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let host = div()
            .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &FocusPrevious, window, cx| window.focus_prev(cx))
            .size_full()
            .flex()
            .flex_col()
            .justify_end();
        let host = match &self.0 {
            Some(handle) => host.track_focus(handle),
            None => host,
        };
        host.child(div().w(px(244.0)).flex().flex_col().children(voice::dock(
            |_, _, _| None,
            window,
            cx,
        )))
        .children(soundboard::dialogs(window, cx))
    }
}

pub fn has(vcx: &mut VisualTestContext, id: &'static str) -> bool {
    vcx.debug_bounds(id).is_some()
}

pub fn click(vcx: &mut VisualTestContext, id: &'static str) {
    let bounds = vcx.debug_bounds(id);
    let at = bounds.unwrap_or_else(|| panic!("{id} is drawn")).center();
    vcx.simulate_click(at, Modifiers::none());
    vcx.run_until_parked();
}

/// The window's newest frame, as a screen reader finds it.
pub fn a11y(vcx: &mut VisualTestContext) -> gpui::accesskit::TreeUpdate {
    vcx.update(|window, cx| {
        window.activate_a11y_for_test();
        window.refresh();
        window.draw(cx).clear(cx);
    });
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        window.a11y_tree_update().expect("accessibility is on")
    })
}
