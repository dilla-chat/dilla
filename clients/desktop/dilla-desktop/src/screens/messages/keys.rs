//! The messages area's key bindings (Task 9): `crate::keys::bind_all` calls [`bind`] once per app.
//!
//! PageUp and PageDown scroll the log while it holds the focus, Ctrl+Home takes it to its top, and Shift+PageUp jumps to
//! the first unread message (Discord's key; the plain PageUp keeps scrolling). Enter, Shift+Enter, Up
//! and Escape in the composer and the editor, and the mention list's keys, are the fields' own (`screens/composer.rs`,
//! `messages/editor.rs`).

use gpui::{App, KeyBinding};

use crate::screens::timeline::{JumpUnread, LogTop, PageDown, PageUp};

/// Registers this area's bindings.
pub fn bind(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("pageup", PageUp, Some("MessageLog")),
        KeyBinding::new("pagedown", PageDown, Some("MessageLog")),
        KeyBinding::new("shift-pageup", JumpUnread, Some("MessageLog")),
        // The web's log is a focused `tabIndex=0` scroller (MessageLog.tsx:131) whose key handler leaves Ctrl+Home alone
        // (:118-124, and Conversation.tsx `rowKey` returns on Ctrl), so Chromium scrolls it to its top; GPUI has no native
        // scrolling by key. Plain Home is not native there: `rowKey` (Conversation.tsx:348-354) moves to the first row,
        // which the rows' own handler does here.
        KeyBinding::new("ctrl-home", LogTop, Some("MessageLog")),
    ]);
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui::{
        Context, FocusHandle, InteractiveElement as _, IntoElement, ParentElement as _, Render,
        Styled as _, Window, div,
    };

    use super::*;

    /// A log's key context holding the focus, counting what the keys reach.
    struct Log {
        focus: FocusHandle,
        page_up: Rc<Cell<u32>>,
        jump: Rc<Cell<u32>>,
    }

    impl Render for Log {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let (page_up, jump) = (self.page_up.clone(), self.jump.clone());
            div()
                .size_full()
                .key_context("MessageLog")
                .track_focus(&self.focus)
                .on_action(move |_: &PageUp, _, _| page_up.set(page_up.get() + 1))
                .on_action(move |_: &JumpUnread, _, _| jump.set(jump.get() + 1))
                .child("log")
        }
    }

    /// Shift+PageUp is the jump to the first unread; plain PageUp still scrolls the log and never jumps.
    #[gpui::test]
    fn shift_pageup_jumps_and_plain_pageup_still_scrolls(cx: &mut gpui::TestAppContext) {
        cx.update(bind);
        let (page_up, jump) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let (a, b) = (page_up.clone(), jump.clone());
        let (log, vcx) = cx.add_window_view(move |_, cx| Log {
            focus: cx.focus_handle(),
            page_up: a,
            jump: b,
        });
        let focus = log.read_with(vcx, |l, _| l.focus.clone());
        vcx.update(|window, cx| focus.focus(window, cx));
        vcx.simulate_keystrokes("pageup");
        assert_eq!((page_up.get(), jump.get()), (1, 0), "plain PageUp scrolls");
        vcx.simulate_keystrokes("shift-pageup");
        assert_eq!((page_up.get(), jump.get()), (1, 1), "Shift+PageUp jumps");
    }
}
