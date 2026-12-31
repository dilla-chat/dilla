//! The settings `nav` (packages/ui/src/SettingsNav; METRICS.md "Side column"): 32px items, radius 6, 12.5px in `--fg-2`;
//! the current one `--fg` 600 on `--surface-hi` with a 2px accent bar 7px from its top and bottom; group headings are 10px
//! uppercase micro labels; a danger item (Ownership, Leave server) has a rule before it and is drawn in `--danger`. One
//! tab stop (the last focused item, else the current one, else the first); Up and Down move focus without selecting, Home
//! and End jump, Enter and Space choose. While the search field has text, its results replace the list.
//!
//! The side column's other blocks live here too: the [`IdentityBlock`], the [`AudienceSwitch`] ("You | Server | Host", a
//! tablist) and the [`NavSearch`] field.

use std::cell::RefCell;
use std::rc::Rc;

use std::collections::HashMap;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, ElementId, Entity, Focusable, Global, Hsla,
    InteractiveElement, IntoElement, Keystroke, ParentElement, RenderOnce, ScrollHandle,
    SharedString, StatefulInteractiveElement, Styled, Subscription, Window, WindowId, canvas, div,
    point, px,
};
use gpui_component::input::{Input, InputEvent, InputState};

use crate::a11y::{Accessible, Role};
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::metrics::{LABEL_TRACKING_WIDE, focus_ring};
use crate::roving::{Roving, focus_handles};
use crate::text::{Face, line, line_height, wrap_mono};
use crate::tokens::{color, font, radius, text};

/// The side column's sizes (METRICS.md "Side column"), in px.
pub mod side {
    /// The column's width, its 1px right edge included.
    pub const WIDTH: f32 = 240.0;
    pub const PAD_TOP: f32 = 20.0;
    pub const PAD_X: f32 = 12.0;
    pub const PAD_BOTTOM: f32 = 12.0;
    /// Between its blocks: identity, audience switch, search, list, version line.
    pub const GAP: f32 = 12.0;
    /// Between the list's items.
    pub const LIST_GAP: f32 = 2.0;
    pub const ITEM_H: f32 = 32.0;
    pub const ITEM_PAD_X: f32 = 10.0;
    pub const ICON: f32 = 15.0;
    pub const ICON_GAP: f32 = 10.0;
    /// The current item's bar: 2 wide, 7 from the item's top and bottom.
    pub const BAR_W: f32 = 2.0;
    pub const BAR_INSET: f32 = 7.0;
    pub const HEADING_PAD_TOP: f32 = 14.0;
    pub const FIRST_HEADING_PAD_TOP: f32 = 4.0;
    pub const HEADING_PAD_X: f32 = 10.0;
    pub const HEADING_PAD_BOTTOM: f32 = 6.0;
    /// The rule before the danger item: 1px, margin 10 / 6.
    pub const RULE_MARGIN_Y: f32 = 10.0;
    pub const RULE_MARGIN_X: f32 = 6.0;
    /// A search result: padding 7 / 10, two lines at line height 1.35.
    pub const RESULT_PAD_Y: f32 = 7.0;
    pub const RESULT_PAD_X: f32 = 10.0;
    pub const RESULT_LEADING: f32 = 1.35;
    /// The audience switch: 32 high (1 edge, 2 padding, 26 buttons), radius 7; buttons radius 5, 2 apart.
    pub const SWITCH_H: f32 = 32.0;
    pub const SWITCH_PAD: f32 = 2.0;
    pub const SWITCH_BUTTON_H: f32 = 26.0;
    pub const SWITCH_GAP: f32 = 2.0;
    pub const SWITCH_RADIUS: f32 = 7.0;
    pub const SWITCH_BUTTON_RADIUS: f32 = 5.0;
    /// The search field: 32 high, radius 6; a 13px icon 10 from the left; the text 32 from the left; 10 right padding.
    pub const SEARCH_H: f32 = 32.0;
    pub const SEARCH_ICON: f32 = 13.0;
    pub const SEARCH_ICON_LEFT: f32 = 10.0;
    pub const SEARCH_TEXT_LEFT: f32 = 32.0;
    pub const SEARCH_PAD_RIGHT: f32 = 10.0;
    /// The identity block: min height 36, padding 0 / 6, a 32px picture (a server's radius 9), a 10 gap.
    pub const IDENTITY_MIN_H: f32 = 36.0;
    pub const IDENTITY_PAD_X: f32 = 6.0;
    pub const IDENTITY_PICTURE: f32 = 32.0;
    pub const IDENTITY_SERVER_RADIUS: f32 = 9.0;
    pub const IDENTITY_GAP: f32 = 10.0;
    /// The version line: a 1px top edge, 10 above the text.
    pub const VERSION_PAD_TOP: f32 = 10.0;
}

#[derive(Clone, Debug, PartialEq)]
pub struct NavItem {
    pub id: SharedString,
    pub label: SharedString,
    pub icon: Option<IconName>,
    pub group: Option<SharedString>,
    /// A danger item (Ownership, Leave server): a rule before it, label and icon in `--danger`.
    pub danger: bool,
    /// A number at the row's end, and what a screen reader hears instead of the label.
    pub count: Option<(usize, SharedString)>,
}

/// An item's label (and icon) colour: `--danger` for a danger item, else `--fg` when current and `--fg-2` otherwise.
pub fn label_color(current: bool, danger: bool) -> Hsla {
    if danger {
        color::DANGER
    } else if current {
        color::FG
    } else {
        color::FG_2
    }
}

impl NavItem {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            group: None,
            danger: false,
            count: None,
        }
    }

    /// Shows `n` at the row's end; a screen reader hears `said` ("Reports, 9 open") in the label's place.
    pub fn count(mut self, n: usize, said: impl Into<SharedString>) -> Self {
        self.count = Some((n, said.into()));
        self
    }

    /// Marks the item as a danger item: a rule before it, its label and icon `--danger`.
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn group(mut self, group: impl Into<SharedString>) -> Self {
        self.group = Some(group.into());
        self
    }
}

/// The headings to draw: an item's group is shown above it when it differs from the item before's.
pub fn group_headings(items: &[NavItem]) -> Vec<Option<SharedString>> {
    let mut previous: Option<&SharedString> = None;
    items
        .iter()
        .map(|item| {
            let show = item.group.is_some() && item.group.as_ref() != previous;
            previous = item.group.as_ref();
            if show { item.group.clone() } else { None }
        })
        .collect()
}

type SelectHandler = Rc<dyn Fn(&str, &mut Window, &mut App) + 'static>;

/// The scroll handle of each window's settings side column (the frame registers it): the nav scrolls its current item
/// into it, as the web's `scrollIntoView({ block: 'nearest' })` does.
#[derive(Default)]
pub(crate) struct SideScroll(HashMap<WindowId, ScrollHandle>);

impl Global for SideScroll {}

pub(crate) fn register_side(handle: &ScrollHandle, window: &Window, cx: &mut App) {
    // Closed windows' handles go (review m7): only the open windows keep an entry.
    let open: Vec<WindowId> = cx.windows().iter().map(|w| w.window_id()).collect();
    let sides = &mut cx.default_global::<SideScroll>().0;
    sides.retain(|id, _| open.contains(id));
    sides.insert(window.window_handle().window_id(), handle.clone());
}

/// The nav's scroll-into-view of its current item: which item, whether it is in view, and the geometry each try saw.
#[derive(Default)]
struct ScrolledTo {
    id: Option<SharedString>,
    done: bool,
    /// The frames tried for this item.
    frames: u8,
    /// The port and item edges the last try saw, and how many tries in a row saw the same.
    last: Option<[f32; 4]>,
    stable: u8,
}

impl ScrolledTo {
    /// The tries that may see the same layout before the item counts as out of reach (a column with no size or no room
    /// to scroll): the layout is stable, so another frame would not bring it.
    const STABLE: u8 = 2;
    /// The most frames a newly current item may take, however long its layout keeps moving.
    const MAX_FRAMES: u8 = 32;

    /// Whether to try (again) to bring `id` into view: always for a newly current item, then until it is in view, the
    /// layout is stable without it, or the frames run out.
    fn try_for(&mut self, id: &SharedString) -> bool {
        if self.id.as_ref() != Some(id) {
            *self = Self {
                id: Some(id.clone()),
                ..Self::default()
            };
        }
        if self.done || self.stable >= Self::STABLE || self.frames >= Self::MAX_FRAMES {
            return false;
        }
        self.frames += 1;
        true
    }

    /// What a try saw: the port's and the item's top and bottom. The same as the last try's counts toward a stable
    /// layout; a change starts the count again.
    fn observe(&mut self, seen: [f32; 4]) {
        if self.last == Some(seen) {
            self.stable += 1;
        } else {
            self.stable = 0;
            self.last = Some(seen);
        }
    }
}

/// Asks for another frame from inside a draw: `Window::refresh` is a no-op while the window draws, so it runs once this
/// frame is done.
fn redraw(window: &mut Window, cx: &mut App) {
    window.defer(cx, |window, _| window.refresh());
}

/// The scroll offset that brings `item` (top, bottom) fully into `port` (top, bottom) by the least movement, from
/// `offset` (negative down the column), or `None` when it is already in view.
pub fn nearest_offset(offset: f32, item: (f32, f32), port: (f32, f32)) -> Option<f32> {
    if item.1 - item.0 > port.1 - port.0 || item.0 < port.0 {
        (item.0 != port.0).then_some(offset + (port.0 - item.0))
    } else if item.1 > port.1 {
        Some(offset - (item.1 - port.1))
    } else {
        None
    }
}

/// A canvas over a nav row that scrolls the side column the least that shows the row whole (`scrollIntoView({ block:
/// 'nearest' })`), once for `id` as `state` tracks it.
fn into_view(state: gpui::Entity<ScrolledTo>, id: SharedString) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| {
            // One frame per try, while the layout still moves: a column that cannot show the item (no size, no room to
            // scroll) stops asking once its layout is stable; at most MAX_FRAMES.
            if !state.update(cx, |s, _| s.try_for(&id)) {
                return;
            }
            let Some(side) = cx
                .try_global::<SideScroll>()
                .and_then(|s| s.0.get(&window.window_handle().window_id()))
                .cloned()
            else {
                return;
            };
            let port = side.bounds();
            let seen = [
                f32::from(port.top()),
                f32::from(port.bottom()),
                f32::from(bounds.top()),
                f32::from(bounds.bottom()),
            ];
            state.update(cx, |s, _| s.observe(seen));
            if port.size.height <= px(0.0) {
                // The column is not laid out yet (its first frame): try again on the next one.
                redraw(window, cx);
                return;
            }
            let offset = side.offset();
            if let Some(y) = nearest_offset(
                f32::from(offset.y),
                (f32::from(bounds.top()), f32::from(bounds.bottom())),
                (f32::from(port.top()), f32::from(port.bottom())),
            ) {
                // The offset lands on a later frame; this item counts as scrolled to once a frame finds it in view.
                side.set_offset(point(offset.x, px(y)));
                redraw(window, cx);
            } else {
                state.update(cx, |s, _| s.done = true);
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

/// The side column's inner width less a heading's 10px sides (240px with its 1px edge, 12px padding each side).
fn heading_width() -> f32 {
    side::WIDTH - 2.0 * side::PAD_X - 1.0 - 2.0 * side::HEADING_PAD_X
}

/// A group heading of the list (or the results' count): `text-micro` 10 / 600 uppercase, tracking 0.12em, `--fg-3`,
/// padding 14 / 10 / 6 (4 on top for the first). A long heading (a server's name) wraps in the column, as the web's does.
fn group_heading(key: &str, heading: &SharedString, first: bool) -> gpui::Div {
    let advance = f32::from(text::MICRO) * (crate::text::MONO_ADVANCE + LABEL_TRACKING_WIDE);
    let columns = ((heading_width() / advance).floor() as usize).max(1);
    let group = crate::text::next_group();
    let (outer, lines) = (
        format!("nav-heading-{key}"),
        format!("nav-heading-lines-{key}"),
    );
    div()
        .debug_selector(move || outer.clone())
        .flex()
        .flex_col()
        .px(px(side::HEADING_PAD_X))
        .pt(px(if first {
            side::FIRST_HEADING_PAD_TOP
        } else {
            side::HEADING_PAD_TOP
        }))
        .pb(px(side::HEADING_PAD_BOTTOM))
        .child(
            div()
                .debug_selector(move || lines.clone())
                .flex()
                .flex_col()
                .children(
                    wrap_mono(&heading.to_uppercase(), columns)
                        .into_iter()
                        .map(|l| {
                            line(l, text::MICRO, line_height(text::MICRO, 1.5), color::FG_3)
                                .weight(font::WEIGHT_LABEL)
                                .tracking(LABEL_TRACKING_WIDE)
                                .group(group)
                        }),
                ),
        )
}

/// One search result (METRICS.md "Search result"): what the search found, under the field, in place of the list.
#[derive(Clone, Debug, PartialEq)]
pub struct NavResult {
    /// The host's id of what was found (a row or a section).
    pub id: SharedString,
    pub label: SharedString,
    /// Where it is: "You / Voice & audio", "{Server} / Roles".
    pub crumb: SharedString,
}

#[derive(IntoElement)]
pub struct SettingsNav {
    id: ElementId,
    items: Vec<NavItem>,
    active: SharedString,
    on_select: Option<SelectHandler>,
    /// The navigation's accessible name (`settings.nav.label`).
    label: SharedString,
    /// While the search has text: its count heading ("2 results") and what it found, drawn instead of the items.
    results: Option<(SharedString, Vec<NavResult>)>,
    on_result: Option<SelectHandler>,
}

impl SettingsNav {
    pub fn new(
        id: impl Into<ElementId>,
        items: Vec<NavItem>,
        active: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            items,
            active: active.into(),
            on_select: None,
            label: SharedString::default(),
            results: None,
            on_result: None,
        }
    }

    /// The search's results, which replace the items while the field has text: `heading` is the count ("2 results").
    pub fn results(mut self, heading: impl Into<SharedString>, results: Vec<NavResult>) -> Self {
        self.results = Some((heading.into(), results));
        self
    }

    /// A result was chosen (a click, or Enter or Space on it): its id.
    pub fn on_result(mut self, handler: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_result = Some(Rc::new(handler));
        self
    }

    /// Names the navigation for a screen reader (`settings.nav.label`, "Settings sections").
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
        self
    }

    pub fn on_select(mut self, handler: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }
}

impl SettingsNav {
    /// The search's results in place of the list: the count as a (first) group heading, then one two-line link per
    /// result (label 12.5 over the breadcrumb 10.5 `--fg-3`), a roving list like the items.
    fn render_results(
        id: ElementId,
        label: SharedString,
        heading: SharedString,
        results: Vec<NavResult>,
        on_result: Option<SelectHandler>,
        window: &mut Window,
        cx: &mut App,
    ) -> gpui::Stateful<gpui::Div> {
        let count = results.len();
        let handles = focus_handles((id.clone(), "result-focus"), count, window, cx);
        let last_focused = handles.iter().position(|h| h.contains_focused(window, cx));
        let stop = Roving::stop(last_focused, None, count);
        let key_handles = handles.clone();
        let leading = side::RESULT_LEADING;
        div()
            .id(id.clone())
            .debug_selector(|| "settings-nav".to_owned())
            .landmark(Role::Navigation, label)
            .flex()
            .flex_col()
            .gap(px(side::LIST_GAP))
            .on_key_down(move |event, window, cx| {
                let Some(from) = key_handles.iter().position(|h| h.is_focused(window)) else {
                    return;
                };
                if let Some(next) = Roving::List.next(&event.keystroke, from, key_handles.len()) {
                    cx.stop_propagation();
                    key_handles[next].focus(window, cx);
                }
            })
            .child(
                group_heading("results", &heading, true)
                    .debug_selector(|| "nav-results-heading".to_owned()),
            )
            .children(results.into_iter().enumerate().map(|(i, result)| {
                let (outer, label_sel, crumb_sel) = (
                    format!("nav-result-{}", result.id),
                    format!("nav-result-label-{}", result.id),
                    format!("nav-result-crumb-{}", result.id),
                );
                let mut row = div()
                    .id((id.clone(), format!("result-{}", result.id)))
                    .debug_selector(move || outer.clone())
                    .a11y(Role::Link, result.label.clone())
                    .aria_description(result.crumb.clone())
                    .track_focus(&handles[i].clone().tab_stop(i == stop))
                    .flex()
                    .flex_col()
                    .w_full()
                    .px(px(side::RESULT_PAD_X))
                    .py(px(side::RESULT_PAD_Y))
                    .rounded(radius::MD)
                    .cursor_pointer()
                    .hover(|s| s.bg(color::BG_2))
                    .focus_visible(|s| s.shadow(focus_ring()))
                    .child(
                        div().debug_selector(move || label_sel.clone()).child(
                            line(
                                result.label.clone(),
                                text::SM,
                                line_height(text::SM, leading),
                                color::FG,
                            )
                            .ellipsis(),
                        ),
                    )
                    .child(
                        div().debug_selector(move || crumb_sel.clone()).child(
                            line(
                                result.crumb.clone(),
                                text::META,
                                line_height(text::META, leading),
                                color::FG_3,
                            )
                            .ellipsis(),
                        ),
                    );
                if let Some(handler) = on_result.clone() {
                    let id = result.id.clone();
                    row = row.on_click(move |_, window, cx| handler(&id, window, cx));
                }
                row
            }))
    }
}

impl RenderOnce for SettingsNav {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if let Some((heading, results)) = self.results {
            return Self::render_results(
                self.id,
                self.label,
                heading,
                results,
                self.on_result,
                window,
                cx,
            );
        }
        let count = self.items.len();
        let handles = focus_handles((self.id.clone(), "focus"), count, window, cx);
        let active = self.items.iter().position(|i| i.id == self.active);
        // The tab stop is the item that last had focus, else the current one.
        let last_focused = handles.iter().position(|h| h.contains_focused(window, cx));
        let stop = Roving::stop(last_focused, active, count);
        let glyphs = self.items.iter().any(|i| i.icon.is_some());
        let headings = group_headings(&self.items);
        let key_handles = handles.clone();
        // The item the side column last scrolled to: the web scrolls on a route change only, so a column the person
        // wheels away from the current item stays where they left it (review I1).
        let scrolled_to = window.use_keyed_state((self.id.clone(), "scrolled-to"), cx, |_, _| {
            ScrolledTo::default()
        });
        // The item the keyboard focus last brought into view; it starts again whenever the focus leaves the nav.
        let focused_to = window.use_keyed_state((self.id.clone(), "focused-to"), cx, |_, _| {
            ScrolledTo::default()
        });
        let focused = handles.iter().position(|h| h.is_focused(window));
        if focused.is_none() && focused_to.read(cx).id.is_some() {
            focused_to.update(cx, |s, _| *s = ScrolledTo::default());
        }
        let mut list = div()
            .id(self.id.clone())
            .debug_selector(|| "settings-nav".to_owned())
            .landmark(Role::Navigation, self.label.clone())
            .flex()
            .flex_col()
            .gap(px(side::LIST_GAP))
            .on_key_down(move |event, window, cx| {
                let Some(from) = key_handles.iter().position(|h| h.is_focused(window)) else {
                    return;
                };
                if let Some(next) = Roving::List.next(&event.keystroke, from, key_handles.len()) {
                    cx.stop_propagation();
                    key_handles[next].focus(window, cx);
                }
            });
        let mut first_heading = true;
        for (i, item) in self.items.iter().enumerate() {
            if let Some(heading) = &headings[i] {
                list = list.child(group_heading(heading, heading, first_heading));
                first_heading = false;
            }
            if item.danger && i > 0 {
                // The rule before the danger item: drawn, not a stop (no id, no role, no focus).
                let rule = format!("nav-rule-{}", item.id);
                list = list.child(
                    div()
                        .debug_selector(move || rule.clone())
                        .flex_none()
                        .h(px(1.0))
                        .my(px(side::RULE_MARGIN_Y))
                        .mx(px(side::RULE_MARGIN_X))
                        .bg(color::HAIRLINE),
                );
            }
            let current = item.id == self.active;
            let ink = label_color(current, item.danger);
            let selector = format!("nav-item-{}", item.id);
            let mut row = div()
                .id((self.id.clone(), format!("item-{}", item.id)))
                .debug_selector(move || selector.clone())
                // A section link; the current one is `aria-current="page"`.
                .a11y(
                    Role::Link,
                    item.count
                        .as_ref()
                        .map_or_else(|| item.label.clone(), |(_, said)| said.clone()),
                )
                .aria_selected(current)
                // The handle's own flag decides the tab stop of a tracked element.
                .track_focus(&handles[i].clone().tab_stop(i == stop))
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(side::ICON_GAP))
                .w_full()
                .h(px(side::ITEM_H))
                .px(px(side::ITEM_PAD_X))
                .rounded(radius::MD)
                .cursor_pointer()
                .focus_visible(|s| s.shadow(focus_ring()));
            row = if current {
                row.bg(color::SURFACE_HI)
            } else {
                row.hover(|s| s.bg(color::BG_2))
            };
            if current {
                // When it becomes current, scrolls the side column the least that shows this item whole
                // (`scrollIntoView({ block: 'nearest' })` on the route change); afterwards the column is the person's.
                row = row.child(into_view(scrolled_to.clone(), item.id.clone()));
                // The bar: 2px at the left edge, 7px in from the top and bottom.
                let bar = format!("nav-bar-{}", item.id);
                row = row.child(
                    div()
                        .debug_selector(move || bar.clone())
                        .absolute()
                        .left_0()
                        .top(px(side::BAR_INSET))
                        .bottom(px(side::BAR_INSET))
                        .w(px(side::BAR_W))
                        .rounded(px(side::BAR_W))
                        .bg(color::ACCENT),
                );
            }
            if focused == Some(i) {
                // Ruling R25 (WCAG 2.4.11): an item the keyboard focuses is brought into view the same way, once per
                // focus, so a focus ring below the window's edge is never hidden; the wheel then has the column again.
                row = row.child(into_view(focused_to.clone(), item.id.clone()));
            }
            if glyphs {
                let icon_sel = format!("nav-icon-{}", item.id);
                row = row.child(
                    div()
                        .debug_selector(move || icon_sel.clone())
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(side::ICON))
                        .children(
                            item.icon
                                .map(|icon| Icon::new(icon).size(px(side::ICON)).color(ink)),
                        ),
                );
            }
            let label_sel = format!("nav-label-{}", item.id);
            let weight = if current {
                font::WEIGHT_LABEL
            } else {
                font::WEIGHT_BODY
            };
            let label_line = |ink| {
                line(
                    item.label.clone(),
                    text::SM,
                    line_height(text::SM, 1.5),
                    ink,
                )
                .weight(weight)
                .ellipsis()
            };
            let mut label = div()
                .debug_selector(move || label_sel.clone())
                .relative()
                .min_w_0();
            if current || item.danger {
                label = label.child(label_line(ink));
            } else {
                // Hover turns the label `--fg` (METRICS.md "Item"): a painted line keeps its colour, so the `--fg` copy
                // lies over the `--fg-2` one and the row's hover swaps them, with no transition.
                let group: SharedString = format!("nav-row-{}", item.id).into();
                let hover_sel = format!("nav-label-hover-{}", item.id);
                row = row.group(group.clone());
                label = label
                    .child(
                        div()
                            .group_hover(group.clone(), |s| s.opacity(0.0))
                            .child(label_line(ink)),
                    )
                    .child(
                        div()
                            .debug_selector(move || hover_sel.clone())
                            .absolute()
                            .inset_0()
                            .opacity(0.0)
                            .group_hover(group, |s| s.opacity(1.0))
                            .child(label_line(color::FG)),
                    );
            }
            row = row.child(label);
            if let Some((n, _)) = &item.count {
                let count_sel = format!("nav-count-{}", item.id);
                row = row.child(
                    div()
                        .debug_selector(move || count_sel.clone())
                        .flex_none()
                        .ml_auto()
                        .child(line(
                            n.to_string(),
                            text::META,
                            line_height(text::META, 1.5),
                            color::FG_2,
                        )),
                );
            }
            if let Some(handler) = self.on_select.clone() {
                let id = item.id.clone();
                row = row.on_click(move |_, window, cx| handler(&id, window, cx));
            }
            list = list.child(row);
        }
        list
    }
}

/// Whose settings are shown: the person's own, the open server's, or the host's (for the people who run it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Audience {
    You,
    Server,
    Host,
}

type AudienceHandler = Rc<dyn Fn(Audience, &mut Window, &mut App) + 'static>;

/// The windows whose next [`AudienceSwitch`] takes the keyboard to its chosen tab.
#[derive(Default)]
struct FocusChosen(std::collections::HashSet<gpui::WindowId>);

impl gpui::Global for FocusChosen {}

/// The switch of `window` opened other settings, which draw a switch of their own: the keyboard goes to its chosen tab.
/// Call it once those settings are on show.
pub fn focus_chosen_side(window: &Window, cx: &mut App) {
    cx.default_global::<FocusChosen>()
        .0
        .insert(window.window_handle().window_id());
}

/// The audience switch at the top of the side column (METRICS.md "Audience switch"): "You | Server | Host" as a tablist
/// named by [`AudienceSwitch::label`] ("Whose settings"). One tab stop, on the chosen tab; Left and Right (and Home and
/// End) move between the tabs without choosing, Enter and Space choose. A side without a label is not drawn: the server's
/// with no server open (ruling R7), the host's for everybody who does not run it.
#[derive(IntoElement)]
pub struct AudienceSwitch {
    id: ElementId,
    you: SharedString,
    server: Option<SharedString>,
    host: Option<SharedString>,
    chosen: Audience,
    label: SharedString,
    on_change: Option<AudienceHandler>,
}

impl AudienceSwitch {
    pub fn new(
        id: impl Into<ElementId>,
        you_label: impl Into<SharedString>,
        server_label: Option<SharedString>,
        host_label: Option<SharedString>,
        chosen: Audience,
    ) -> Self {
        Self {
            id: id.into(),
            you: you_label.into(),
            server: server_label,
            host: host_label,
            chosen,
            label: SharedString::default(),
            on_change: None,
        }
    }

    /// The tablist's accessible name (`settingsRedesign.audience.label`, "Whose settings").
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
        self
    }

    /// A tab was chosen (a click, Enter or Space).
    pub fn on_change(
        mut self,
        handler: impl Fn(Audience, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for AudienceSwitch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // Each side keeps its own focus handle, so one that comes or goes never moves the focus of another. The focus of
        // one that went goes to the chosen tab.
        let own = focus_handles((self.id.clone(), "tab-focus"), 3, window, cx);
        let sides = [
            (Audience::You, Some(self.you.clone()), "audience-you"),
            (Audience::Server, self.server.clone(), "audience-server"),
            (Audience::Host, self.host.clone(), "audience-host"),
        ];
        let lost = sides
            .iter()
            .zip(&own)
            .any(|((_, label, _), handle)| label.is_none() && handle.is_focused(window));
        let (tabs, handles): (Vec<_>, Vec<_>) = sides
            .into_iter()
            .zip(own)
            .filter_map(|((side, label, selector), handle)| {
                Some(((side, label?, selector), handle))
            })
            .unzip();
        // A side that is not there cannot be the chosen one.
        let chosen = tabs
            .iter()
            .map(|(side, ..)| *side)
            .find(|side| *side == self.chosen)
            .unwrap_or(Audience::You);
        let asked = cx
            .default_global::<FocusChosen>()
            .0
            .remove(&window.window_handle().window_id());
        if (lost || asked)
            && let Some(i) = tabs.iter().position(|(side, ..)| *side == chosen)
        {
            handles[i].focus(window, cx);
            // Again after the frame: settings that open take the focus to themselves then (`dialog::sync_open_focus`).
            if asked {
                let tab = handles[i].clone();
                window.defer(cx, move |window, cx| tab.focus(window, cx));
            }
        }
        let key_handles = handles.clone();
        div()
            .id(self.id.clone())
            .debug_selector(|| "audience-switch".to_owned())
            .a11y(Role::TabList, self.label.clone())
            .flex()
            .items_center()
            .gap(px(side::SWITCH_GAP))
            .w_full()
            .h(px(side::SWITCH_H))
            .p(px(side::SWITCH_PAD))
            .rounded(px(side::SWITCH_RADIUS))
            .border_1()
            .border_color(color::HAIRLINE_2)
            .bg(color::BG_2)
            .on_key_down(move |event, window, cx| {
                let Some(from) = key_handles.iter().position(|h| h.is_focused(window)) else {
                    return;
                };
                let n = key_handles.len();
                let to = match event.keystroke.key.as_str() {
                    _ if event.keystroke.modifiers.modified() => None,
                    "right" => Some((from + 1) % n),
                    "left" => Some((from + n - 1) % n),
                    "home" => Some(0),
                    "end" => Some(n - 1),
                    _ => None,
                };
                if let Some(to) = to {
                    cx.stop_propagation();
                    key_handles[to].focus(window, cx);
                }
            })
            .children(
                tabs.into_iter()
                    .enumerate()
                    .map(|(i, (audience, label, selector))| {
                        let on = audience == chosen;
                        let pick = self.on_change.clone();
                        div()
                            .id((self.id.clone(), selector))
                            .debug_selector(move || selector.to_owned())
                            .a11y(Role::Tab, label.clone())
                            .aria_selected(on)
                            .track_focus(&handles[i].clone().tab_stop(on))
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .justify_center()
                            .h(px(side::SWITCH_BUTTON_H))
                            .rounded(px(side::SWITCH_BUTTON_RADIUS))
                            .cursor_pointer()
                            // Every tab keeps a 1px edge (clear when not chosen), so they stay equal.
                            .border_1()
                            .border_color(gpui::transparent_black())
                            .when(on, |d| {
                                d.bg(color::SURFACE_HI).border_color(color::HAIRLINE_2)
                            })
                            .focus_visible(|s| s.shadow(focus_ring()))
                            .on_click(move |_, window, cx| {
                                if let Some(f) = &pick {
                                    f(audience, window, cx);
                                }
                            })
                            .child(
                                line(
                                    label,
                                    text::BTN,
                                    line_height(text::BTN, 1.5),
                                    if on { color::FG } else { color::FG_2 },
                                )
                                .weight(if on {
                                    font::WEIGHT_LABEL
                                } else {
                                    font::WEIGHT_BODY
                                })
                                .ellipsis(),
                            )
                    }),
            )
    }
}

type InputHandler = Rc<dyn Fn(&str, &mut Window, &mut App) + 'static>;
type KeyHandler = Rc<dyn Fn(&Keystroke, &mut Window, &mut App) -> bool + 'static>;

/// The search field's own state: the editor, the value the host last gave, and the host's latest handler.
struct SearchMemory {
    input: Entity<InputState>,
    host_value: SharedString,
    on_input: Rc<RefCell<Option<InputHandler>>>,
    _changes: Subscription,
}

/// Each window's settings search field, as last drawn: Escape on a result puts the focus back in it.
#[derive(Default)]
struct SearchFields(HashMap<WindowId, gpui::WeakFocusHandle>);

impl Global for SearchFields {}

/// Focuses the settings search field drawn in `window`; `false` when none is.
pub fn focus_nav_search(window: &mut Window, cx: &mut App) -> bool {
    let handle = cx
        .try_global::<SearchFields>()
        .and_then(|f| f.0.get(&window.window_handle().window_id()))
        .and_then(gpui::WeakFocusHandle::upgrade);
    match handle {
        Some(h) => {
            window.focus(&h, cx);
            true
        }
        None => false,
    }
}

/// The search field in the side column (METRICS.md "Search field"; README §8): "Search settings", between the audience
/// switch and the list. The field keeps its editor; the host gives the value it holds (a change of it, such as clearing
/// on Escape, is written into the field), hears each edit through [`NavSearch::on_input`] and each key through
/// [`NavSearch::on_key`] (Escape, Enter and the arrows: return `true` for a key it used, which then goes no further).
#[derive(IntoElement)]
pub struct NavSearch {
    id: ElementId,
    value: SharedString,
    placeholder: SharedString,
    on_input: Option<InputHandler>,
    on_key: Option<KeyHandler>,
}

impl NavSearch {
    pub fn new(
        id: impl Into<ElementId>,
        value: impl Into<SharedString>,
        placeholder: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            value: value.into(),
            placeholder: placeholder.into(),
            on_input: None,
            on_key: None,
        }
    }

    /// The field's text changed: the new text.
    pub fn on_input(mut self, handler: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_input = Some(Rc::new(handler));
        self
    }

    /// A key went down in the field; `true` when the host used it.
    pub fn on_key(
        mut self,
        handler: impl Fn(&Keystroke, &mut Window, &mut App) -> bool + 'static,
    ) -> Self {
        self.on_key = Some(Rc::new(handler));
        self
    }
}

/// The search field's frame, the nav's and a section's (README §4): 32 high, the text 32 in, `--surface-2` inside a
/// 1px `--edge`, the focus ring while `focused`; the typed text is `--fg`, as every text field's is.
pub(super) fn search_frame(id: ElementId, focused: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .relative()
        .flex()
        .items_center()
        .h(px(side::SEARCH_H))
        .pl(px(side::SEARCH_TEXT_LEFT - 1.0))
        .pr(px(side::SEARCH_PAD_RIGHT - 1.0))
        .rounded(radius::MD)
        .border_1()
        .border_color(color::EDGE)
        .bg(color::SURFACE_2)
        .text_color(color::FG)
        .when(focused, |d| d.shadow(focus_ring()))
}

impl RenderOnce for NavSearch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let placeholder = self.placeholder.clone();
        let memory = window.use_keyed_state((self.id.clone(), "search"), cx, |window, cx| {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
            let on_input: Rc<RefCell<Option<InputHandler>>> = Rc::default();
            let hear = on_input.clone();
            let changes = window.subscribe(&input, cx, move |input, event, window, cx| {
                if let InputEvent::Change = event {
                    let value = input.read(cx).value();
                    let handler = hear.borrow().clone();
                    if let Some(h) = handler {
                        h(&value, window, cx);
                    }
                }
            });
            SearchMemory {
                input,
                host_value: SharedString::default(),
                on_input,
                _changes: changes,
            }
        });
        let input = memory.update(cx, |m, _| {
            *m.on_input.borrow_mut() = self.on_input.clone();
            m.input.clone()
        });
        // The host changed its value (cleared it, say): the field shows it. An edit the host took is already there.
        if memory.read(cx).host_value != self.value {
            memory.update(cx, |m, _| m.host_value = self.value.clone());
            if input.read(cx).value() != self.value {
                let value = self.value.clone();
                input.update(cx, |s, cx| s.set_value(value, window, cx));
            }
        }
        let focused = input.focus_handle(cx).contains_focused(window, cx);
        let handle = input.focus_handle(cx);
        let fields = &mut cx.default_global::<SearchFields>().0;
        fields.retain(|_, h| h.upgrade().is_some());
        fields.insert(window.window_handle().window_id(), handle.downgrade());
        let on_key = self.on_key.clone();
        search_frame(self.id.clone(), focused)
            .debug_selector(|| "nav-search".to_owned())
            .w_full()
            .capture_key_down(move |event, window, cx| {
                if let Some(h) = &on_key
                    && h(&event.keystroke, window, cx)
                {
                    cx.stop_propagation();
                }
            })
            .child(
                div()
                    .debug_selector(|| "nav-search-icon".to_owned())
                    .absolute()
                    .left(px(side::SEARCH_ICON_LEFT - 1.0))
                    .top(px((side::SEARCH_H - 2.0 - side::SEARCH_ICON) / 2.0))
                    .size(px(side::SEARCH_ICON))
                    .child(
                        Icon::new(IconName::Search)
                            .size(px(side::SEARCH_ICON))
                            .color(color::FG_3),
                    ),
            )
            .child(
                div()
                    .debug_selector(|| "nav-search-input".to_owned())
                    .flex_1()
                    .min_w_0()
                    .child(
                        Input::new(&input)
                            .aria_label(self.placeholder.clone())
                            .appearance(false)
                            .text_size(text::UI)
                            .px_0()
                            .py_0(),
                    ),
            )
    }
}

/// The identity block at the top of the side column (METRICS.md "Identity"): min height 36, padding 0 / 6, a 32px
/// picture, a 10 gap, then the name over a second line. A person's picture is a circle, name 13 / 600 over the handle 11
/// `--fg-2`; a server's picture has radius 9 on `--accent`, its name DM Serif Display Italic 17 over its role line; the
/// host's (moderation boards, q02) is the server glyph on `--surface-hi`, its name as a person's.
#[derive(IntoElement)]
pub struct IdentityBlock {
    of: Audience,
    picture: AnyElement,
    name: SharedString,
    second: SharedString,
}

impl IdentityBlock {
    /// The person: their avatar (32px), name and handle.
    pub fn person(
        avatar: impl IntoElement,
        name: impl Into<SharedString>,
        handle: impl Into<SharedString>,
    ) -> Self {
        Self {
            of: Audience::You,
            picture: avatar.into_any_element(),
            name: name.into(),
            second: handle.into(),
        }
    }

    /// The server: its icon, name and role line ("Server settings · Owner").
    pub fn server(
        icon: impl IntoElement,
        name: impl Into<SharedString>,
        role_line: impl Into<SharedString>,
    ) -> Self {
        Self {
            of: Audience::Server,
            picture: icon.into_any_element(),
            name: name.into(),
            second: role_line.into(),
        }
    }

    /// The host: its name and what the person is there ("This host · Host admin").
    pub fn host(name: impl Into<SharedString>, role_line: impl Into<SharedString>) -> Self {
        Self {
            of: Audience::Host,
            picture: Icon::new(IconName::Server)
                .size(px(side::ICON))
                .color(color::FG_STRONG)
                .into_any_element(),
            name: name.into(),
            second: role_line.into(),
        }
    }
}

impl RenderOnce for IdentityBlock {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let kind = match self.of {
            Audience::You => "person",
            Audience::Server => "server",
            Audience::Host => "host",
        };
        let (outer, picture, name_sel) = (
            format!("settings-identity-{kind}"),
            format!("settings-identity-picture-{kind}"),
            format!("settings-identity-name-{kind}"),
        );
        let pic = div()
            .debug_selector(move || picture.clone())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(side::IDENTITY_PICTURE))
            .overflow_hidden()
            .map(|d| match self.of {
                Audience::You => d.rounded(radius::AVATAR),
                Audience::Server => d
                    .rounded(px(side::IDENTITY_SERVER_RADIUS))
                    .bg(color::ACCENT),
                Audience::Host => d
                    .rounded(px(side::IDENTITY_SERVER_RADIUS))
                    .bg(color::SURFACE_HI)
                    .border_1()
                    .border_color(color::HAIRLINE_2),
            })
            .child(self.picture);
        let name = if self.of == Audience::Server {
            line(self.name, text::LG, line_height(text::LG, 1.2), color::FG)
                .face(Face::SerifItalic)
                .ellipsis()
        } else {
            line(
                self.name,
                text::INPUT,
                line_height(text::INPUT, 1.3),
                color::FG,
            )
            .weight(font::WEIGHT_LABEL)
            .ellipsis()
        };
        div()
            .debug_selector(move || outer.clone())
            .flex()
            .items_center()
            .gap(px(side::IDENTITY_GAP))
            .w_full()
            .min_h(px(side::IDENTITY_MIN_H))
            .px(px(side::IDENTITY_PAD_X))
            .child(pic)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(div().debug_selector(move || name_sel.clone()).child(name))
                    .child(
                        line(
                            self.second,
                            text::XS,
                            line_height(text::XS, 1.4),
                            color::FG_2,
                        )
                        .ellipsis(),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// states.png (search): the typed query is light, `--fg`, in the nav's field and a section's (the editor draws in the
    /// colour its frame sets, else the theme's near-black).
    #[test]
    fn the_search_field_draws_its_text_in_fg() {
        for focused in [false, true] {
            let mut frame = search_frame("s".into(), focused);
            assert_eq!(
                frame.text_style().color,
                Some(color::FG),
                "focused: {focused}"
            );
        }
    }

    #[test]
    fn the_current_item_scrolls_the_least_into_view() {
        // Below the port: its bottom meets the port's bottom.
        assert_eq!(
            nearest_offset(0.0, (760.0, 794.0), (0.0, 700.0)),
            Some(-94.0)
        );
        // Above the port: its top meets the port's top.
        assert_eq!(
            nearest_offset(-94.0, (-10.0, 24.0), (0.0, 700.0)),
            Some(-84.0)
        );
        // In view: no change.
        assert_eq!(nearest_offset(0.0, (100.0, 134.0), (0.0, 700.0)), None);
    }

    /// Task 28 (T6c re-review, I1's cap): the scroll-into-view tries again while the layout still moves (no fixed frame
    /// count that one more late frame would exceed), stops once the layout is stable and the item still cannot come
    /// into view, and is bounded either way.
    #[test]
    fn the_scroll_into_view_retries_until_the_layout_is_stable() {
        let id: SharedString = "danger".into();
        let mut s = ScrolledTo::default();
        // A layout that settles late: every frame a new geometry, more frames than the old fixed cap of four.
        for n in 0..8 {
            assert!(s.try_for(&id), "frame {n}: the layout still moves");
            s.observe([0.0, 700.0, 760.0 - n as f32, 794.0]);
        }
        // Stable and still out of view (a column with no room to scroll): a few more tries, then it stops.
        let mut tries = 0;
        while s.try_for(&id) {
            s.observe([0.0, 700.0, 760.0, 794.0]);
            tries += 1;
            assert!(tries < 10, "a stable layout stops the tries");
        }
        assert!(tries >= 2, "a stable layout gets a second look ({tries})");
        // A layout that never settles is bounded too.
        let mut s = ScrolledTo::default();
        let mut frames = 0;
        while s.try_for(&id) {
            s.observe([0.0, 700.0, frames as f32, 34.0 + frames as f32]);
            frames += 1;
            assert!(frames <= 64, "bounded");
        }
        // A newly current item starts again.
        assert!(s.try_for(&"profile".into()));
        // An item found in view is done.
        s.done = true;
        assert!(!s.try_for(&"profile".into()));
    }

    #[test]
    fn a_long_heading_wraps_at_the_column() {
        let advance = f32::from(text::MICRO) * (crate::text::MONO_ADVANCE + LABEL_TRACKING_WIDE);
        let columns = (heading_width() / advance).floor() as usize;
        assert_eq!(
            wrap_mono(
                "MIDGARD CREW OF THE NORTHERN LIGHTS AND THE VERY LONG WINTER NIGHTS SOCIETY",
                columns
            ),
            [
                "MIDGARD CREW OF THE",
                "NORTHERN LIGHTS AND THE",
                "VERY LONG WINTER NIGHTS",
                "SOCIETY"
            ]
        );
    }

    #[test]
    fn a_group_heading_shows_where_the_group_changes() {
        let items = vec![
            NavItem::new("profile", "Profile").group("Account"),
            NavItem::new("devices", "Devices").group("Account"),
            NavItem::new("voice", "Voice").group("App"),
            NavItem::new("about", "About"),
            NavItem::new("keys", "Keyboard").group("App"),
        ];
        let shown: Vec<_> = group_headings(&items)
            .into_iter()
            .map(|h| h.map(|s| s.to_string()))
            .collect();
        assert_eq!(
            shown,
            [
                Some("Account".to_owned()),
                None,
                Some("App".to_owned()),
                None,
                Some("App".to_owned())
            ]
        );
    }
}
