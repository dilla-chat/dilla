//! The `#channel` pills of a thread pane's row: a press area over each line a channel's name is drawn on, as the log's
//! `<#id>` pills have (`messages::links`). The pane's text is plain (Ruling R38), so the pill is drawn by the text; this
//! is the quiet fill under it and the click, the one keyboard stop and Enter. The click re-checks the reader's access in
//! the shell (`timeline::may_open_channel`), so a pill drawn before the view was lost opens nothing.

use gpui::{
    AnyElement, ElementId, Entity, FocusHandle, InteractiveElement as _, IntoElement, MouseButton,
    SharedString, StatefulInteractiveElement as _, Styled as _, div,
};

use dilla_desktop_ui::a11y::{Accessible as _, Role};
use dilla_desktop_ui::metrics::focus_ring;
use dilla_desktop_ui::tokens::{color, radius};

use crate::screens::messages::links::open_channel;
use crate::screens::messages::mentions::ChannelLink;
use crate::screens::messages::selection::{TextMap, selection_rects};
use crate::screens::messages::ui::MessageUi;
use crate::strings::tf;

/// The press areas of `links` in the row `row_key`, over the lines `map` laid their names on. `handles` holds one focus
/// handle per link (the first line of each is its tab stop, reached by Tab when `tab`, the row being the pane's roving
/// stop); a link without a handle is drawn without its keyboard stop.
pub(super) fn channel_pills(
    ui: &Entity<MessageUi>,
    row_key: &str,
    map: &TextMap,
    links: &[ChannelLink],
    handles: &[FocusHandle],
    tab: bool,
) -> Vec<AnyElement> {
    let mut out = Vec::new();
    for (n, link) in links.iter().enumerate() {
        for (frag, rect) in selection_rects(&map.runs, &link.chars)
            .into_iter()
            .enumerate()
        {
            let selector = format!("thread-channel-{row_key}-{n}-{frag}");
            let channel = link.channel;
            let mut el = div()
                .id(ElementId::Name(selector.clone().into()))
                .debug_selector(move || selector.clone())
                .absolute()
                .left(rect.origin.x)
                .top(rect.origin.y)
                .w(rect.size.width)
                .h(rect.size.height)
                .bg(color::SURFACE_HI)
                .rounded(radius::TAG)
                .cursor_pointer()
                // The press is the pill's: no selection starts under it and the row keeps its focus.
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                })
                .on_click({
                    let ui = ui.clone();
                    move |e: &gpui::ClickEvent, _, cx| {
                        // The pointer's click; the keyboard's Enter is the key handler's.
                        if e.is_keyboard() {
                            return;
                        }
                        cx.stop_propagation();
                        open_channel(&ui, channel, cx);
                    }
                });
            if frag == 0
                && let Some(handle) = handles.get(n)
            {
                let ui = ui.clone();
                el = el
                    .a11y(
                        Role::Link,
                        SharedString::from(tf("channel.pill.a11y", &[("name", &link.name)])),
                    )
                    .track_focus(&handle.clone().tab_stop(tab))
                    .focus_visible(|s| s.shadow(focus_ring()))
                    .on_key_down(move |event, _, cx| {
                        let k = &event.keystroke;
                        if k.key == "enter" && !k.modifiers.modified() {
                            cx.stop_propagation();
                            open_channel(&ui, channel, cx);
                        }
                    });
            }
            out.push(el.into_any_element());
        }
    }
    out
}
