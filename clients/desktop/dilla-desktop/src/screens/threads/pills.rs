//! The `#channel` and `@person` pills of a thread pane's row: a press area over each line a channel's name is drawn on, as the log's
//! `<#id>` pills have (`messages::links`). The pane's text is plain (Ruling R38), so the pill is drawn by the text; this
//! is the quiet fill under it and the click, the one keyboard stop and Enter. The click re-checks the reader's access in
//! the shell (`timeline::may_open_channel`), so a pill drawn before the view was lost opens nothing. A person's pill opens
//! that person's profile card (`members::open_card_for`), by a click, or Enter or Space on its one stop.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, Bounds, ElementId, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _,
    Styled as _, canvas, div,
};

use dilla_client::state::CommunityId;

use dilla_desktop_ui::a11y::{Accessible as _, Role};
use dilla_desktop_ui::metrics::focus_ring;
use dilla_desktop_ui::tokens::{color, radius};

use crate::screens::messages::links::{open_channel, open_person_in};
use crate::screens::messages::mentions::{ChannelLink, PillTarget, SpoilerPill};
use crate::screens::messages::selection::{TextMap, selection_rects};
use crate::screens::messages::ui::MessageUi;
use crate::strings::{t, tf};

/// The press areas of `links` in the row `row_key`, over the lines `map` laid their names on. `handles` holds one focus
/// handle per link (the first line of each is its tab stop, reached by Tab when `tab`, the row being the pane's roving
/// stop); a link without a handle is drawn without its keyboard stop. A person's pill opens their card in `community`.
pub(super) fn channel_pills(
    ui: &Entity<MessageUi>,
    row_key: &str,
    map: &TextMap,
    links: &[ChannelLink],
    handles: &[FocusHandle],
    tab: bool,
    community: Option<CommunityId>,
) -> Vec<AnyElement> {
    let mut out = Vec::new();
    for (n, link) in links.iter().enumerate() {
        for (frag, rect) in selection_rects(&map.runs, &link.chars)
            .into_iter()
            .enumerate()
        {
            let selector = match link.target {
                PillTarget::Channel(_) => format!("thread-channel-{row_key}-{n}-{frag}"),
                PillTarget::Person(_) => format!("thread-person-{row_key}-{n}-{frag}"),
            };
            let target = link.target;
            let opener = handles.get(n).cloned();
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
                    let (ui, opener) = (ui.clone(), opener.clone());
                    move |e: &gpui::ClickEvent, window, cx| {
                        // The pointer's click; the keyboard's Enter is the key handler's.
                        if e.is_keyboard() {
                            return;
                        }
                        cx.stop_propagation();
                        match target {
                            PillTarget::Channel(channel) => open_channel(&ui, channel, cx),
                            PillTarget::Person(user) => {
                                if let Some(community) = community {
                                    let at = window.mouse_position();
                                    open_person_in(community, user, at, opener.clone(), window, cx);
                                }
                            }
                        }
                    }
                });
            if frag == 0
                && let Some(handle) = handles.get(n)
            {
                let ui = ui.clone();
                let (role, name) = match target {
                    PillTarget::Channel(_) => {
                        (Role::Link, tf("channel.pill.a11y", &[("name", &link.name)]))
                    }
                    PillTarget::Person(_) => (
                        Role::Button,
                        tf("mention.person.a11y", &[("name", &link.name)]),
                    ),
                };
                let laid: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::default();
                let record = laid.clone();
                el = el
                    .a11y(role, SharedString::from(name))
                    .track_focus(&handle.clone().tab_stop(tab))
                    .focus_visible(|s| s.shadow(focus_ring()))
                    .on_key_down(move |event, window, cx| {
                        let k = &event.keystroke;
                        if k.modifiers.modified() {
                            return;
                        }
                        match target {
                            PillTarget::Channel(channel) if k.key == "enter" => {
                                cx.stop_propagation();
                                open_channel(&ui, channel, cx);
                            }
                            PillTarget::Person(user) if k.key == "enter" || k.key == "space" => {
                                cx.stop_propagation();
                                if let Some(community) = community {
                                    let at = laid.get().map_or_else(
                                        || window.mouse_position(),
                                        crate::screens::members::key_anchor,
                                    );
                                    open_person_in(community, user, at, opener.clone(), window, cx);
                                }
                            }
                            _ => {}
                        }
                    })
                    .child(
                        canvas(move |b, _, _| record.set(Some(b)), |_, _, _, _| {})
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full(),
                    );
            }
            out.push(el.into_any_element());
        }
    }
    out
}

/// The press areas of a row's hidden spoilers, over the lines `map` laid their word on: a quiet fill under the word, as the
/// channel pills have, a click that reveals the spoiler (in the pane, under `reveal_key`), and, on its first line, the one
/// keyboard stop, where Enter and Space reveal it too. From the keyboard the focus goes to the row, since the stop goes away
/// with the spoiler's pill.
#[allow(clippy::too_many_arguments)]
pub(super) fn spoiler_pills(
    ui: &Entity<MessageUi>,
    row_key: &str,
    reveal_key: &str,
    row_focus: Option<FocusHandle>,
    map: &TextMap,
    pills: &[SpoilerPill],
    handles: &[FocusHandle],
    tab: bool,
) -> Vec<AnyElement> {
    let reveal = {
        let (ui, reveal_key) = (ui.clone(), reveal_key.to_owned());
        move |index: u16,
              row_focus: &Option<FocusHandle>,
              window: &mut gpui::Window,
              cx: &mut gpui::App| {
            cx.default_global::<crate::screens::messages::spoilers::Revealed>()
                .reveal(&reveal_key, index);
            if let Some(handle) = row_focus {
                handle.focus(window, cx);
            }
            ui.update(cx, |_, cx| cx.notify());
            window.refresh();
        }
    };
    let mut out = Vec::new();
    for (n, pill) in pills.iter().enumerate() {
        let index = pill.index;
        for (frag, rect) in selection_rects(&map.runs, &pill.chars)
            .into_iter()
            .enumerate()
        {
            let selector = format!("thread-spoiler-{row_key}-{index}-{frag}");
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
                    let reveal = reveal.clone();
                    move |e: &gpui::ClickEvent, window, cx| {
                        // The pointer's click; Enter and Space are the key handler's.
                        if e.is_keyboard() {
                            return;
                        }
                        cx.stop_propagation();
                        reveal(index, &None, window, cx);
                    }
                });
            if frag == 0
                && let Some(handle) = handles.get(n)
            {
                let (reveal, row_focus) = (reveal.clone(), row_focus.clone());
                el = el
                    .a11y(Role::Button, SharedString::from(t("emoji.spoiler.hidden")))
                    .track_focus(&handle.clone().tab_stop(tab))
                    .focus_visible(|s| s.shadow(focus_ring()))
                    .on_key_down(move |event, window, cx| {
                        let k = &event.keystroke;
                        if (k.key == "enter" || k.key == "space") && !k.modifiers.modified() {
                            cx.stop_propagation();
                            reveal(index, &row_focus, window, cx);
                        }
                    });
            }
            out.push(el.into_any_element());
        }
    }
    out
}
