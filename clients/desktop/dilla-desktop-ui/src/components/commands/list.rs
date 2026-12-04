//! `CommandList` (packages/ui CommandPicker, `.d-cmd-list`): the commands that match the `/` draft, over the composer.
//! No row takes focus: the draft field keeps it and ↑↓ move the selection. A greyed command stays listed at half
//! opacity and says why in its description. With no match the list says so and offers "Send as text".
//!
//! CommandPicker.css is content-box: a 40px row with 4px padding is 48px tall. The list shows whole rows (five, 240px
//! in 4px of padding), so no row is cut by its bottom edge; its rows' text ends in an ellipsis, and a list narrower than
//! 320px drops the source tag column.

use std::rc::Rc;

use gpui::{
    AnyElement, App, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce,
    SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};

use super::{accent_bar, shadow_2};
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::metrics::{LABEL_TRACKING_WIDE, TRACKING_TAG};
use crate::text::{line, line_height};
use crate::tokens::{color, font, motion, radius, text};

/// The rows the list shows before it scrolls.
pub const LIST_ROWS: usize = 5;
/// The list's scroll box: five whole rows inside 4px of padding.
pub const LIST_MAX: f32 = LIST_ROWS as f32 * ROW_HEIGHT;
/// A list narrower than this draws no source tag ("built-in") column.
pub const SOURCE_MIN_WIDTH: f32 = 320.0;
/// One row: `min-height: 2.5rem` and 4px above and below (content-box).
pub const ROW_HEIGHT: f32 = 48.0;
/// The list sits this far in from its anchor's sides: none. The anchor is the composer box (the composer's popup slot
/// is inset by the area's padding), so the list's left edge is the box's left edge.
pub const PICKER_INSET_X: gpui::Pixels = gpui::px(0.0);
/// The command list is at most this wide, anchored to the composer box's left edge: on a wide window it stays a list
/// to read down, not a row across the whole feed.
pub const PICKER_MAX_WIDTH: gpui::Pixels = gpui::px(480.0);
/// CommandPicker.css: the gap between the list and the composer under it.
pub const PICKER_GAP: gpui::Pixels = gpui::px(6.0);
const ROW_PAD_Y: f32 = 4.0;
const ROW_PAD_X: f32 = 10.0;
const SCROLL_PAD: f32 = 4.0;
const ICON_BOX: f32 = 26.0;

/// One command of the list (`CommandListItem`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListItem {
    pub id: SharedString,
    pub icon: IconName,
    pub name: SharedString,
    pub args: SharedString,
    pub description: SharedString,
    pub source: SharedString,
    pub disabled: bool,
}

/// The list's copy (`labels`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListLabels {
    pub title: SharedString,
    pub hint: SharedString,
    pub no_match: SharedString,
    pub send_as_text: SharedString,
}

type OnIndex = Rc<dyn Fn(usize, &mut Window, &mut App)>;
type OnClick = Rc<dyn Fn(&mut Window, &mut App)>;
type RowIds = Rc<dyn Fn(usize) -> ElementId>;

#[derive(IntoElement)]
pub struct CommandList {
    id: ElementId,
    items: Vec<ListItem>,
    active: Option<usize>,
    show_hint: bool,
    labels: ListLabels,
    on_pick: Option<OnIndex>,
    on_active: Option<OnIndex>,
    on_send_as_text: Option<OnClick>,
    row_ids: Option<RowIds>,
}

impl CommandList {
    pub fn new(id: impl Into<ElementId>, items: Vec<ListItem>, labels: ListLabels) -> Self {
        Self {
            id: id.into(),
            items,
            active: None,
            show_hint: true,
            labels,
            on_pick: None,
            on_active: None,
            on_send_as_text: None,
            row_ids: None,
        }
    }

    pub fn active(mut self, active: Option<usize>) -> Self {
        self.active = active;
        self
    }

    pub fn show_hint(mut self, show: bool) -> Self {
        self.show_hint = show;
        self
    }

    pub fn on_pick(mut self, f: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_pick = Some(Rc::new(f));
        self
    }

    pub fn on_active(mut self, f: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_active = Some(Rc::new(f));
        self
    }

    pub fn on_send_as_text(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_send_as_text = Some(Rc::new(f));
        self
    }

    /// The element id of row `i` (automation); `<list id>-row-<i>` otherwise.
    pub fn row_ids(mut self, f: impl Fn(usize) -> ElementId + 'static) -> Self {
        self.row_ids = Some(Rc::new(f));
        self
    }

    /// The scroll box's content height for `rows` matching rows: a whole number of rows.
    pub fn rows_height(rows: usize) -> f32 {
        rows.min(LIST_ROWS) as f32 * ROW_HEIGHT
    }

    /// The list's height for `rows` matching rows (0: the no-match line), header and borders included.
    pub fn height(rows: usize) -> f32 {
        let head = 2.0 * 8.0 + crate::text::root_line_height(text::MICRO) + 1.0;
        let body = if rows == 0 {
            // The no-match line sits in the scroll's 4px padding too: 10 + the 28px button's content box with its 1px
            // edges (`.d-cmd-list__send` is content-box) + 10.
            2.0 * SCROLL_PAD + 2.0 * 10.0 + 28.0 + 2.0
        } else {
            Self::rows_height(rows) + 2.0 * SCROLL_PAD
        };
        2.0 + head + body
    }
}

fn row(item: &ListItem, active: bool, index: usize, show_source: bool) -> impl IntoElement {
    let name_line = line(
        format!("/{}", item.name),
        text::SM,
        line_height(text::SM, 1.35),
        color::FG,
    )
    .weight(font::WEIGHT_DISPLAY)
    .ellipsis();
    let args = (!item.args.is_empty()).then(|| {
        line(
            format!(" {}", item.args),
            text::SM,
            line_height(text::SM, 1.35),
            color::FG_3,
        )
        .ellipsis()
    });
    let mut r = div()
        .relative()
        .flex()
        .items_center()
        .gap(px(10.0))
        .min_h(px(ROW_HEIGHT))
        .py(px(ROW_PAD_Y))
        .px(px(ROW_PAD_X))
        .rounded(radius::SEG)
        .overflow_hidden()
        .child(
            div()
                .flex_none()
                .size(px(ICON_BOX))
                .rounded(radius::MD)
                .bg(color::HOVER)
                .flex()
                .items_center()
                .justify_center()
                .child(Icon::new(item.icon).size(px(14.0)).color(if active {
                    color::ACCENT
                } else {
                    color::FG_2
                })),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .min_w_0()
                        .overflow_hidden()
                        .child(name_line)
                        .children(args),
                )
                .child(
                    line(
                        item.description.clone(),
                        text::META,
                        line_height(text::META, 1.35),
                        color::FG_2,
                    )
                    .ellipsis(),
                ),
        )
        .children(show_source.then(|| {
            div()
                .debug_selector(move || format!("command-source-{index}"))
                .flex_none()
                .px(px(5.0))
                .border_1()
                .border_color(color::LINE_STRONG)
                .rounded(radius::TAG)
                .child(
                    line(item.source.clone(), text::CHIP, 15.0, color::FG_2).tracking(TRACKING_TAG),
                )
        }));
    if active {
        r = r.bg(color::SURFACE_HI).child(accent_bar());
    }
    if item.disabled {
        r = r.opacity(0.5);
    }
    r
}

impl RenderOnce for CommandList {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // The list's own width, measured as it paints (a frame behind): no source column below 320px, and none until
        // it is measured.
        let measured = window.use_keyed_state((self.id.clone(), "width"), cx, |_, _| 0.0f32);
        let show_source = *measured.read(cx) >= SOURCE_MIN_WIDTH;
        let probe = {
            let measured = measured.clone();
            gpui::canvas(
                |bounds, _, _| bounds,
                move |_, bounds, _, cx| {
                    // The probe fills the list inside its 1px edges.
                    let width = f32::from(bounds.size.width) + 2.0;
                    if (width - *measured.read(cx)).abs() > 0.5 {
                        measured.update(cx, |w, cx| {
                            *w = width;
                            cx.notify();
                        });
                    }
                },
            )
            .absolute()
            .size_full()
        };
        let head = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .py(px(8.0))
            .px(px(12.0))
            .border_b_1()
            .border_color(color::HAIRLINE)
            .child(
                line(
                    self.labels.title.to_uppercase(),
                    text::MICRO,
                    crate::text::root_line_height(text::MICRO),
                    color::FG_3,
                )
                .weight(font::WEIGHT_LABEL)
                .tracking(LABEL_TRACKING_WIDE),
            )
            .child(div().flex_1())
            .children(self.show_hint.then(|| {
                line(
                    self.labels.hint.clone(),
                    text::MICRO,
                    crate::text::root_line_height(text::MICRO),
                    color::FG_3,
                )
                .weight(font::WEIGHT_BTN)
            }));
        let list_id = self.id.clone();
        let rows: Vec<AnyElement> = self
            .items
            .iter()
            .enumerate()
            .map(|(i, item)| {
                let rid = self.row_ids.as_ref().map_or_else(
                    || ElementId::Name(format!("{list_id}-row-{i}").into()),
                    |f| f(i),
                );
                let pick = self.on_pick.clone();
                let hover = self.on_active.clone();
                div()
                    .id(rid)
                    .cursor_pointer()
                    .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
                        if let Some(f) = &pick {
                            f(i, window, cx);
                        }
                    })
                    .on_hover(move |&over, window, cx| {
                        if over && let Some(f) = &hover {
                            f(i, window, cx);
                        }
                    })
                    .child(row(item, self.active == Some(i), i, show_source))
                    .into_any_element()
            })
            .collect();
        let none = self.items.is_empty().then(|| {
            let send = self.on_send_as_text.clone();
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .p(px(10.0))
                .child(div().flex_1().min_w_0().child(line(
                    self.labels.no_match.clone(),
                    text::UI,
                    crate::text::root_line_height(text::UI),
                    color::FG_2,
                )))
                .child(
                    div()
                        .id("command-send-as-text")
                        .flex_none()
                        .flex()
                        .items_center()
                        // `.d-cmd-list__send`: content-box, 28px high inside its 1px edges.
                        .h(px(30.0))
                        .px(px(10.0))
                        .border_1()
                        .border_color(color::CONTROL_EDGE)
                        .rounded(radius::MD)
                        .cursor_pointer()
                        .on_click(move |_, window, cx| {
                            if let Some(f) = &send {
                                f(window, cx);
                            }
                        })
                        .child(line(
                            self.labels.send_as_text.clone(),
                            text::UI,
                            crate::text::root_line_height(text::UI),
                            color::FG,
                        )),
                )
        });
        let enter_id = (self.id.clone(), "enter");
        let list = div()
            .id(self.id)
            .overflow_hidden()
            .bg(color::SURFACE_2)
            .border_1()
            .border_color(color::LINE_STRONG)
            .rounded(radius::XL)
            .shadow(shadow_2())
            .relative()
            .child(probe)
            .child(head)
            .child(
                div()
                    .id("command-list-scroll")
                    .max_h(px(LIST_MAX + 2.0 * SCROLL_PAD))
                    .overflow_y_scroll()
                    .p(px(SCROLL_PAD))
                    .children(rows)
                    .children(none),
            );
        // CommandPicker.css:8: `d-modal` over `--duration-spin`.
        crate::motion::modal_in(list, enter_id, motion::SPIN, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_list_shows_whole_rows() {
        for rows in 1..=12 {
            assert_eq!(
                CommandList::rows_height(rows) % ROW_HEIGHT,
                0.0,
                "{rows} rows"
            );
        }
        assert_eq!(LIST_MAX % ROW_HEIGHT, 0.0, "the scroll box's cap");
        assert_eq!(CommandList::rows_height(40), LIST_MAX);
    }

    fn item(i: usize) -> ListItem {
        ListItem {
            id: format!("cmd{i}").into(),
            icon: IconName::Hash,
            name: format!("cmd{i}").into(),
            args: "<a-very-long-argument-name> [and-another-long-one]".into(),
            description: "A description that is far too long to fit beside its tag".into(),
            source: "built-in".into(),
            disabled: false,
        }
    }

    /// A list under 320px draws no source tag; a wider one does.
    #[gpui::test]
    fn a_narrow_list_drops_the_source_column(cx: &mut gpui::TestAppContext) {
        use gpui::{Context, Render};

        struct Host(f32);
        impl Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().w(px(self.0)).child(CommandList::new(
                    "list",
                    vec![item(0)],
                    ListLabels {
                        title: "Commands".into(),
                        hint: "esc close".into(),
                        no_match: "none".into(),
                        send_as_text: "Send".into(),
                    },
                ))
            }
        }

        cx.update(|cx| cx.set_reduce_motion(true));
        for (width, shown) in [(300.0, false), (319.0, false), (320.0, true), (500.0, true)] {
            let (_, vcx) = cx.add_window_view(|_, _| Host(width));
            for _ in 0..3 {
                vcx.run_until_parked();
                vcx.update(|window, cx| window.draw(cx).clear(cx));
            }
            assert_eq!(
                vcx.debug_bounds("command-source-0").is_some(),
                shown,
                "{width}px"
            );
        }
    }

    #[test]
    fn heights_follow_the_content_box_rules() {
        // Header: 8 + 15 + 8 + 1 border; rows 48 each to 260, plus 4+4 padding; plus the 1px borders.
        assert_eq!(CommandList::height(1), 2.0 + 32.0 + 48.0 + 8.0);
        assert_eq!(CommandList::height(10), 2.0 + 32.0 + 240.0 + 8.0);
        // The no-match line: the scroll's 4px padding, 10 + a 30px button + 10.
        assert_eq!(CommandList::height(0), 2.0 + 32.0 + 8.0 + 50.0);
    }
}
