//! The Home sidebar's DM list (packages/ui ChannelList on `/dm`, ChannelList.css): the title in the server head's
//! display serif (Shell.tsx passes `titleKind="server"`), the square-pen "message someone" button and the host's menu
//! (the DM defaults' ⌄) in the head, the stats line (online, conversations), a hairline, and the DMs as person rows
//! (Row with `person`, 42px), each with its context menu (a right-click; ChannelList.tsx `rowMenu`, Ruling Z: a DM's
//! call and pins). Automation ids: `dm-list`, `dm-new`, `dm-<i>` (a row); test selector `dm-row-<i>`.

use std::rc::Rc;

use gpui::{
    App, ClickEvent, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement,
    Pixels, Point, RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::components::icon_button::{IconButton, IconButtonSize};
use crate::components::row::{Person, Row, RowKind};
use crate::icon_names::IconName;
use crate::metrics::Density;
use crate::text::{Face, line, line_height};
use crate::tokens::{color, text};

/// `.d-channel-list__empty`: `padding: 1rem var(--row-pad-x)`.
const EMPTY_PAD_Y: f32 = 16.0;

/// One DM as the list draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct DmItem {
    pub name: SharedString,
    pub person: Person,
    pub active: bool,
    pub unread: u32,
    pub mentions: u32,
}

type Select = Rc<dyn Fn(usize, &mut Window, &mut App) + 'static>;
type Menu = Rc<dyn Fn(usize, Point<Pixels>, &mut Window, &mut App) + 'static>;
type Click = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

#[derive(IntoElement)]
pub struct DmList {
    title: SharedString,
    stats: Vec<SharedString>,
    live: Option<bool>,
    empty: SharedString,
    new_label: SharedString,
    items: Vec<DmItem>,
    on_select: Select,
    on_new: Click,
    wrap_new: Option<fn(gpui::AnyElement) -> gpui::AnyElement>,
    on_menu: Option<Menu>,
    menu: Option<gpui::AnyElement>,
}

impl DmList {
    /// `stats` are the stats line's parts (`shell.dms.online`, `shell.dms.count`), `empty` the empty list's line
    /// (`shell.dms.empty`), `new_label` the head button's name (`shell.dms.new`). The list has no section label of its
    /// own: it would repeat the title above it.
    ///
    /// The stats line's dot is live (green) from [`Self::live`], grey until then.
    pub fn new(
        title: impl Into<SharedString>,
        stats: Vec<SharedString>,
        empty: impl Into<SharedString>,
        new_label: impl Into<SharedString>,
        items: Vec<DmItem>,
    ) -> Self {
        Self {
            title: title.into(),
            stats,
            live: Some(true),
            empty: empty.into(),
            new_label: new_label.into(),
            items,
            on_select: Rc::new(|_, _, _| {}),
            on_new: Rc::new(|_, _, _| {}),
            wrap_new: None,
            on_menu: None,
            menu: None,
        }
    }

    /// Whether anyone is online: the stats line's dot is the live green, else `--fg-4`. `None`: not known, and the stats
    /// come without that part and without the dot.
    pub fn live(mut self, live: Option<bool>) -> Self {
        self.live = live;
        self
    }

    /// The head's menu after the "message someone" button (Shell.tsx `dmsMenu`, the host's own `ActionMenu`).
    pub fn menu(mut self, menu: impl IntoElement) -> Self {
        self.menu = Some(menu.into_any_element());
        self
    }

    /// A row was chosen (its index in the items).
    pub fn on_select(mut self, handler: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Rc::new(handler);
        self
    }

    /// A row's context menu was asked for (a right-click at the point): its index in the items.
    pub fn on_menu(
        mut self,
        handler: impl Fn(usize, Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_menu = Some(Rc::new(handler));
        self
    }

    /// Wraps the head's "message someone" button (the screen's automation probe).
    pub fn wrap_new(mut self, wrap: fn(gpui::AnyElement) -> gpui::AnyElement) -> Self {
        self.wrap_new = Some(wrap);
        self
    }

    /// The head's "message someone" button.
    pub fn on_new(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_new = Rc::new(handler);
        self
    }
}

/// The stats line's 6px dot: the live green while anyone is online, `--fg-4` at zero.
pub fn stat_dot(live: bool) -> gpui::Hsla {
    if live { color::OK } else { color::FG_4 }
}

/// The rows' step: a person row (42px) carries its own 1px margins (`.d-chrow[data-person] { margin: 1px 0 }` in a flow-root
/// `li`), and the cells add no gap of their own, so rows step 44px.
pub const ROW_PITCH: f32 = crate::components::row::PERSON_HEIGHT + 2.0;

impl RenderOnce for DmList {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let density = Density::of(window, cx);
        let on_new = self.on_new.clone();
        let head = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.0))
            .pt(px(14.0))
            .pb(px(8.0))
            .pl(px(14.0))
            .pr(px(12.0))
            .child(
                div().flex_1().min_w_0().flex().child(
                    line(
                        self.title,
                        text::TITLE,
                        line_height(text::TITLE, 1.5),
                        color::FG,
                    )
                    .face(Face::SerifItalic)
                    .clip(),
                ),
            )
            .child({
                let new = IconButton::new("dm-new", IconName::SquarePen, self.new_label)
                    .size(IconButtonSize::S28)
                    .on_click(move |e, w, cx| on_new(e, w, cx))
                    .into_any_element();
                match self.wrap_new {
                    Some(wrap) => wrap(new),
                    None => new,
                }
            })
            .children(self.menu);
        let meta = |s: SharedString| {
            line(
                s,
                text::META,
                crate::text::root_line_height(text::META),
                color::FG_3,
            )
        };
        let mut stats = div()
            .flex_none()
            .flex()
            .gap(px(10.0))
            .px(px(14.0))
            .pb(px(10.0));
        for (i, s) in self.stats.into_iter().enumerate() {
            if let (0, Some(live)) = (i, self.live) {
                stats = stats.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(5.0))
                        .child(div().size(px(6.0)).rounded_full().bg(stat_dot(live)))
                        .child(meta(s)),
                );
            } else {
                if i > 0 {
                    stats = stats.child(meta("·".into()));
                }
                stats = stats.child(meta(s));
            }
        }
        // ChannelList.tsx: with no DMs the list's body is `.d-channel-list__empty` alone (no section label), `1rem
        // var(--row-pad-x)` around a line in the root's `--line-height`, both with the window's density.
        if self.items.is_empty() {
            return div()
                .size_full()
                .flex()
                .flex_col()
                .child(head)
                .child(stats)
                .child(
                    div()
                        .id("dm-list")
                        .py(px(EMPTY_PAD_Y))
                        .px(density.row_pad_x())
                        .child(line(
                            self.empty,
                            text::SM,
                            line_height(text::SM, density.line_height()),
                            color::FG_3,
                        )),
                );
        }
        let rows: Vec<_> = {
            self.items
                .into_iter()
                .enumerate()
                .map(|(i, item)| {
                    let select = self.on_select.clone();
                    let mut cell = div().debug_selector(move || format!("dm-row-{i}"));
                    if let Some(menu) = self.on_menu.clone() {
                        cell = cell.on_mouse_down(
                            MouseButton::Right,
                            move |e: &MouseDownEvent, window, cx| menu(i, e.position, window, cx),
                        );
                    }
                    cell.child(
                        Row::new(("dm", i), item.name, RowKind::Dm)
                            .person(item.person)
                            .active(item.active)
                            .unread(item.unread)
                            .mentions(item.mentions)
                            .on_click(move |_, window, cx| select(i, window, cx)),
                    )
                    .into_any_element()
                })
                .collect()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(head)
            .child(stats)
            .child(
                div()
                    .id("dm-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    // The hairline the section label carried, then the channel list's own 4px above the rows.
                    .border_t_1()
                    .border_color(color::HAIRLINE)
                    .pt(px(4.0))
                    .px(px(8.0))
                    .flex()
                    .flex_col()
                    .children(rows),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_live_dot_is_grey_at_zero() {
        assert_eq!(stat_dot(false), color::FG_4);
        assert_eq!(stat_dot(true), color::OK);
    }

    #[test]
    fn person_rows_step_by_their_own_44px() {
        assert_eq!(ROW_PITCH, 44.0);
    }
}
