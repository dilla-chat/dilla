//! The settings `frame` (packages/ui/src/SettingsFrame): Settings covers the window on `--bg`. A 240px side column (the
//! identity, the search, the nav) and the content pane sit in a grid of at most 1280px, centred; the close button is the
//! window's, at its top right, with ESC under it.
//!
//! The content pane is a column: an optional call-activity bar (the older hosts'), the scrolling body (METRICS.md: padding
//! 36 / 96 / 110 / 44, narrow 28 / 64 / 110 / 24; the return-to-call bar first, then the section, at most 720px, `wide`
//! 920px, left aligned) and the sticky footer. The redesign's draft bar floats over the bottom of the content column,
//! fixed to the frame. **Focus** goes to the frame on opening and Tab stays inside; Escape
//! and the close button call `on_close` (the host's dirty-draft guard, `edit_state`, decides); closing hands focus back to
//! what had it. The frame fills its parent: render it last in the window's root.
//!
//! [`section_header`] and [`group_heading`] draw the section rhythm the CSS gives a section's children; rows that touch
//! (one group) go in their own column with no gap, as [`super::row::GroupPosition`] describes.

use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, ElementId, FocusHandle, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Window, deferred,
    div, px,
};

use super::super::dialog::{
    HasOpenFocus, OVERLAY_CONTEXT, OpenFocus, TrapNext, TrapPrevious, sync_open_focus, trap_tab,
};
use super::nav::side;
use crate::a11y::{Accessible, Role};
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::ledge;
use crate::metrics::{LABEL_TRACKING_WIDE, focus_ring};
use crate::text::{line, line_height, paragraph};
use crate::tokens::{color, font, motion, radius, text};

type CloseHandler = Rc<dyn Fn(&mut Window, &mut App) + 'static>;

struct Memory {
    panel: FocusHandle,
    focus: OpenFocus,
    /// Whether this frame arrived as a handoff from the other settings frame, decided when it first drew (SettingsFrame.css:6
    /// `data-handoff`): its panel then has no entrance, for as long as this frame stays.
    handoff: Option<bool>,
}

/// The windows whose next settings frame arrives as the other one's replacement (SettingsFrame.css:6 `data-handoff`).
#[derive(Default)]
struct Handoffs {
    pending: std::collections::HashSet<gpui::WindowId>,
    /// What the window's latest settings frame decided when it first drew (for tests).
    last: std::collections::HashMap<gpui::WindowId, bool>,
}

impl gpui::Global for Handoffs {}

/// Marks that the settings frame `window` draws next replaces the one it draws now (the server settings handing over to the
/// user settings or the other way): that frame has no entrance. Call it where the host opens the other frame.
pub fn mark_handoff(window: &Window, cx: &mut App) {
    cx.default_global::<Handoffs>()
        .pending
        .insert(window.window_handle().window_id());
}

/// Takes the mark of `window`: whether the frame drawing now is the arriving half of a handoff.
fn take_handoff(window: &Window, cx: &mut App) -> bool {
    cx.default_global::<Handoffs>()
        .pending
        .remove(&window.window_handle().window_id())
}

/// Whether the latest settings frame drawn in `window` arrived as a handoff (`None` before any), for tests.
pub fn last_frame_was_handoff(window: &Window, cx: &App) -> Option<bool> {
    cx.try_global::<Handoffs>()?
        .last
        .get(&window.window_handle().window_id())
        .copied()
}

/// The scroll handle of each window's settings body (the frame registers it as it draws): a section brings a row that
/// search or a link opened into view in it (README §8).
#[derive(Default)]
struct BodyScroll(std::collections::HashMap<gpui::WindowId, ScrollHandle>);

impl gpui::Global for BodyScroll {}

/// What [`reveal_in_body`] did for an element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyReveal {
    /// No settings body is drawn in the window, or it has no size yet (its first frame): try again on the next one.
    NotLaidOut,
    /// The body scrolled; the element is in view on the next frame.
    Moved,
    /// The element is in view whole (or as much of it as the body shows).
    InView,
}

/// Scrolls the window's settings body the least that shows `item` (window coordinates) whole, as `scrollIntoView({ block:
/// 'nearest' })` does. A caller that gets [`BodyReveal::Moved`] or [`BodyReveal::NotLaidOut`] asks for another frame.
pub fn reveal_in_body(item: gpui::Bounds<gpui::Pixels>, window: &Window, cx: &App) -> BodyReveal {
    let Some(body) = cx
        .try_global::<BodyScroll>()
        .and_then(|b| b.0.get(&window.window_handle().window_id()))
    else {
        return BodyReveal::NotLaidOut;
    };
    let port = body.bounds();
    if port.size.height <= px(0.0) {
        return BodyReveal::NotLaidOut;
    }
    let offset = body.offset();
    match super::nav::nearest_offset(
        f32::from(offset.y),
        (f32::from(item.top()), f32::from(item.bottom())),
        (f32::from(port.top()), f32::from(port.bottom())),
    ) {
        Some(y) => {
            body.set_offset(gpui::point(offset.x, px(y)));
            BodyReveal::Moved
        }
        None => BodyReveal::InView,
    }
}

fn register_body(handle: &ScrollHandle, window: &Window, cx: &mut App) {
    let open: Vec<gpui::WindowId> = cx.windows().iter().map(|w| w.window_id()).collect();
    let bodies = &mut cx.default_global::<BodyScroll>().0;
    bodies.retain(|id, _| open.contains(id));
    bodies.insert(window.window_handle().window_id(), handle.clone());
}

impl HasOpenFocus for Memory {
    fn open_focus(&mut self) -> &mut OpenFocus {
        &mut self.focus
    }
}

/// The frame's sizes (METRICS.md "Frame" and "Header and groups"), in px.
pub mod layout {
    /// The frame: at most 1280 wide, centred; the side column 240, the content pane the rest.
    pub const FRAME_MAX: f32 = 1280.0;
    pub const SIDE: f32 = super::super::nav::side::WIDTH;
    /// Content padding: top 36, right 96 (clears the close button), bottom 110 (clears the draft bar), left 44.
    pub const PAD_TOP: f32 = 36.0;
    pub const PAD_RIGHT: f32 = 96.0;
    pub const PAD_BOTTOM: f32 = 110.0;
    pub const PAD_LEFT: f32 = 44.0;
    /// Below this window width the frame is narrow: padding 28 / 64 / 110 / 24.
    pub const NARROW_BELOW: f32 = 860.0;
    pub const NARROW_PAD_TOP: f32 = 28.0;
    pub const NARROW_PAD_RIGHT: f32 = 64.0;
    pub const NARROW_PAD_BOTTOM: f32 = 110.0;
    pub const NARROW_PAD_LEFT: f32 = 24.0;
    /// The content column: 720, wide sections 920, left aligned.
    pub const COLUMN: f32 = 720.0;
    pub const COLUMN_WIDE: f32 = 920.0;
    /// A page that fills the pane (the reports queue): padding 36 / 96 / 24 / 44, and 20 / 64 / 14 / 22 in a window below
    /// 1100 wide. It scrolls inside itself, and in the pane only when that is lower than its least height.
    pub const FILL_COMPACT_BELOW: f32 = 1100.0;
    pub const FILL_PAD_BOTTOM: f32 = 24.0;
    pub const FILL_COMPACT_PAD: (f32, f32, f32, f32) = (20.0, 64.0, 14.0, 22.0);
    pub const FILL_MIN: f32 = 420.0;
    /// The return-to-call bar: at most 720, padding 8 / 8 / 8 / 12, radius 8, 20 above the header.
    pub const CALL_BAR_MAX: f32 = 720.0;
    pub const CALL_BAR_PAD: f32 = 8.0;
    pub const CALL_BAR_PAD_LEFT: f32 = 12.0;
    pub const CALL_BAR_RADIUS: f32 = 8.0;
    pub const CALL_BAR_GAP: f32 = 20.0;
    /// The draft bar, fixed to the frame: bottom 20, left 284 (the column's left edge), right at least 40, at most 720;
    /// narrow, left 264 and right 20.
    pub const DRAFT_BOTTOM: f32 = 20.0;
    pub const DRAFT_LEFT: f32 = SIDE + PAD_LEFT;
    pub const DRAFT_RIGHT: f32 = 40.0;
    pub const DRAFT_LEFT_NARROW: f32 = SIDE + NARROW_PAD_LEFT;
    pub const DRAFT_RIGHT_NARROW: f32 = 20.0;
    pub const DRAFT_MAX: f32 = 720.0;
    /// The section head: the title 4 under the crumb (line height 28), the intro 4 under the title (12 / 18, at most
    /// 560), then 22 to the first group.
    pub const HEAD_GAP: f32 = 4.0;
    pub const TITLE_LEADING: f32 = 28.0;
    pub const INTRO_LEADING: f32 = 18.0;
    pub const INTRO_MAX: f32 = 560.0;
    pub const HEAD_TO_GROUP: f32 = 22.0;
    /// The close button (METRICS.md "Close button"): a 36 × 36 circle in 1px `hairline-2`, filled `bg`; its "ESC" caption
    /// `text-chip` 9.5 in `fg-3`, tracking 0.08em.
    pub const CLOSE_SIZE: f32 = 36.0;
    pub const CLOSE_EDGE: gpui::Hsla = crate::tokens::color::HAIRLINE_2;
    pub const CLOSE_FILL: gpui::Hsla = crate::tokens::color::BG;
    pub const ESC_COLOR: gpui::Hsla = crate::tokens::color::FG_3;
    pub const ESC_TRACKING: f32 = 0.08;
}

/// The content column's width: 720px, `wide` 920px, never more than the pane.
pub fn section_width(wide: bool) -> f32 {
    if wide {
        layout::COLUMN_WIDE
    } else {
        layout::COLUMN
    }
}

/// Whether a page that fills the pane is drawn for little room, in a window `width` wide.
pub fn fills_compact(width: f32) -> bool {
    width < layout::FILL_COMPACT_BELOW
}

/// How wide a page is that fills the pane, in a window `width` wide.
pub fn filled_width(width: f32) -> f32 {
    let (_, right, _, left) = fill_padding(fills_compact(width));
    (width.min(layout::FRAME_MAX) - layout::SIDE - left - right).min(layout::COLUMN_WIDE)
}

/// Top, right, bottom and left.
fn fill_padding(compact: bool) -> (f32, f32, f32, f32) {
    match compact {
        true => layout::FILL_COMPACT_PAD,
        false => (
            layout::PAD_TOP,
            layout::PAD_RIGHT,
            layout::FILL_PAD_BOTTOM,
            layout::PAD_LEFT,
        ),
    }
}

#[derive(IntoElement)]
pub struct SettingsFrame {
    id: ElementId,
    open: bool,
    close_label: SharedString,
    nav: Option<AnyElement>,
    identity: Option<AnyElement>,
    audience: Option<AnyElement>,
    search: Option<AnyElement>,
    version_line: Option<SharedString>,
    activity: Option<AnyElement>,
    call_bar: Option<AnyElement>,
    body: Vec<AnyElement>,
    footer: Option<AnyElement>,
    draft_bar: Option<AnyElement>,
    wide: bool,
    fill: bool,
    /// Whether the frame is narrow; `None` decides it from the window (below 860 wide).
    narrow: Option<bool>,
    on_close: Option<CloseHandler>,
    /// Escape's first use before it closes (README §0: a menu, then the search, then the settings): `true` when used.
    on_escape: Option<EscapeHandler>,
    /// The dialog's accessible name (the web's `aria-labelledby` title).
    title: SharedString,
    /// Room at the side column's top for the window's own buttons (the macOS traffic lights), logical px.
    top_inset: f32,
}

impl SettingsFrame {
    pub fn new(id: impl Into<ElementId>, close_label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            open: true,
            close_label: close_label.into(),
            nav: None,
            identity: None,
            audience: None,
            search: None,
            version_line: None,
            top_inset: 0.0,
            activity: None,
            call_bar: None,
            body: Vec::new(),
            footer: None,
            draft_bar: None,
            wide: false,
            fill: false,
            narrow: None,
            on_close: None,
            on_escape: None,
            title: SharedString::default(),
        }
    }

    /// Names the settings dialog for a screen reader: the open section's title (SettingsFrame.tsx `aria-labelledby`).
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = title.into();
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    pub fn nav(mut self, nav: impl IntoElement) -> Self {
        self.nav = Some(nav.into_any_element());
        self
    }

    pub fn identity(mut self, identity: impl IntoElement) -> Self {
        self.identity = Some(identity.into_any_element());
        self
    }

    pub fn search(mut self, search: impl IntoElement) -> Self {
        self.search = Some(search.into_any_element());
        self
    }

    /// Call controls while a call runs: a quiet row above the content.
    pub fn activity(mut self, activity: impl IntoElement) -> Self {
        self.activity = Some(activity.into_any_element());
        self
    }

    /// The footer under the body (the dirty-draft guard's Save and Reset).
    pub fn footer(mut self, footer: impl IntoElement) -> Self {
        self.footer = Some(footer.into_any_element());
        self
    }

    pub fn wide(mut self, wide: bool) -> Self {
        self.wide = wide;
        self
    }

    /// The section fills the pane down to its end and scrolls inside itself ([`filled_width`]).
    pub fn fill(mut self, fill: bool) -> Self {
        self.fill = fill;
        self
    }

    /// The audience switch ([`super::nav::AudienceSwitch`]), under the identity block.
    pub fn audience(mut self, audience: impl IntoElement) -> Self {
        self.audience = Some(audience.into_any_element());
        self
    }

    /// Room at the side column's top for the window's own buttons, which the frame is drawn under (Jonas, 2026-12-18:
    /// the macOS traffic lights covered the identity block). The column's top padding becomes at least `inset`.
    pub fn top_inset(mut self, inset: f32) -> Self {
        self.top_inset = inset;
        self
    }

    /// The version line under the list (You only): "Dilla {version}", `text-meta` `--fg-3` over a 1px hairline.
    pub fn version_line(mut self, version: impl Into<SharedString>) -> Self {
        self.version_line = Some(version.into());
        self
    }

    /// The return-to-call bar while a call runs: the first thing in the pane, 20 above the header, scrolling with the
    /// content; the close button keeps its place. `bar` is its content ("In a call in …" and Return to call).
    pub fn call_bar(mut self, bar: impl IntoElement) -> Self {
        self.call_bar = Some(bar.into_any_element());
        self
    }

    /// The floating draft bar ([`super::footer::DraftBar`]), fixed to the frame over the bottom of the content column.
    pub fn draft_bar(mut self, bar: impl IntoElement) -> Self {
        self.draft_bar = Some(bar.into_any_element());
        self
    }

    /// Whether the frame is narrow (padding 28 / 64 / 110 / 24, the draft bar at 264 / 20). Unset, the frame is narrow
    /// in a window below 860 wide.
    pub fn narrow(mut self, narrow: bool) -> Self {
        self.narrow = Some(narrow);
        self
    }

    pub fn on_close(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(handler));
        self
    }

    /// Escape that reached the frame (nothing inside used it, such as an open menu) goes here first; `true` when the
    /// host used it (the search had text, say), and then the settings stay open.
    pub fn on_escape(mut self, handler: impl Fn(&mut Window, &mut App) -> bool + 'static) -> Self {
        self.on_escape = Some(Rc::new(handler));
        self
    }
}

type EscapeHandler = Rc<dyn Fn(&mut Window, &mut App) -> bool>;

impl ParentElement for SettingsFrame {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.body.extend(elements);
    }
}

/// A section's title (20/700) and its sub-line (12px `--fg-2`, 4px under the title), then the 22px the content below keeps.
pub fn section_header(title: impl Into<SharedString>, sub: Option<&str>) -> gpui::Div {
    header_at(title, sub, sub_measure())
}

/// [`section_header`] of a section whose intro takes the full width (`section[data-measure="full"] > p`: Roles, Invites,
/// Bot, Music): the sub-line wraps at the content column instead of 60 characters.
pub fn section_header_full(title: impl Into<SharedString>, sub: Option<&str>) -> gpui::Div {
    header_at(title, sub, section_width(false))
}

/// The sub-line's measure (`.d-settings-frame__body > section > p { max-width: 60ch }`) at its 12px mono advance.
pub fn sub_measure() -> f32 {
    60.0 * f32::from(text::UI) * crate::text::MONO_ADVANCE
}

fn header_at(title: impl Into<SharedString>, sub: Option<&str>, measure: f32) -> gpui::Div {
    // The section's `<h2>` and its intro `<p>`, as nodes a reader finds.
    let title: SharedString = title.into();
    let mut head = div()
        .flex()
        .flex_col()
        .pb(px(22.0))
        .child(crate::a11y::heading(
            2,
            title.clone(),
            line(
                title,
                text::HEADING,
                line_height(text::HEADING, 1.5),
                color::FG,
            )
            .weight(font::WEIGHT_DISPLAY),
        ));
    if let Some(sub) = sub {
        head = head.child(
            crate::a11y::paragraph(sub.to_owned(), div())
                .pt(px(4.0))
                .flex()
                .flex_col()
                .children(paragraph(
                    sub,
                    text::UI,
                    crate::text::root_line_height(text::UI),
                    color::FG_2,
                    measure,
                )),
        );
    }
    head
}

/// The redesign's section head (METRICS.md "Header and groups"): the crumb (`text-micro` 10 / 600 uppercase, tracking
/// 0.12em, `--fg-3`), the title 4 under it (20 / 700, line height 28, an `<h2>`), the intro 4 under that (12 / 18
/// `--fg-2`, at most 560 wide, a paragraph), then the 22 to the first group. Replaces [`section_header`] as each section
/// moves to the redesign.
pub fn section_head(
    crumb: impl Into<SharedString>,
    title: impl Into<SharedString>,
    intro: impl Into<SharedString>,
) -> gpui::Div {
    let (crumb, title, intro): (SharedString, SharedString, SharedString) =
        (crumb.into(), title.into(), intro.into());
    div()
        .flex()
        .flex_col()
        .pb(px(layout::HEAD_TO_GROUP))
        .child(
            div().debug_selector(|| "section-crumb".to_owned()).child(
                line(
                    crumb.to_uppercase(),
                    text::MICRO,
                    line_height(text::MICRO, 1.5),
                    color::FG_3,
                )
                .weight(font::WEIGHT_LABEL)
                .tracking(LABEL_TRACKING_WIDE),
            ),
        )
        .child(
            crate::a11y::heading(
                2,
                title.clone(),
                line(title, text::HEADING, layout::TITLE_LEADING, color::FG)
                    .weight(font::WEIGHT_DISPLAY),
            )
            .debug_selector(|| "section-title".to_owned())
            .mt(px(layout::HEAD_GAP)),
        )
        .child(
            crate::a11y::paragraph(
                intro.clone(),
                div().flex().flex_col().children(paragraph(
                    &intro,
                    text::UI,
                    layout::INTRO_LEADING,
                    color::FG_2,
                    layout::INTRO_MAX,
                )),
            )
            .debug_selector(|| "section-intro".to_owned())
            .mt(px(layout::HEAD_GAP))
            .max_w(px(layout::INTRO_MAX)),
        )
}

/// The space between a section's blocks (`.d-settings-frame__body > section > * + * { margin-top: 14px }`).
pub const SECTION_GAP: f32 = 14.0;

/// The air over a field or prompt that follows a block inside a section (12px).
pub const FIELD_AIR: f32 = 12.0;

/// A section (`.d-settings-frame__body > section`, `gap: 0`): its [`section_header`], then its blocks. The first block sits
/// the header's 22px under the title (`h2 + :not(p)`, `h2 + p + *`); each later block is [`SECTION_GAP`] under the one
/// above (`> * + *`), except a paragraph: the web app's `.dw-settings-section p { margin: 0 }` (app.css) ties that rule's
/// specificity and comes later, so a section's `p` sits flush under the block above. Rows that touch
/// (`.d-settings-row + .d-settings-row { margin-top: 0 }`) are one block: put them in one column.
pub struct Section {
    col: gpui::Div,
    blocks: usize,
}

impl Section {
    pub fn new(header: gpui::Div) -> Self {
        Self {
            col: div().flex().flex_col().w_full().child(header),
            blocks: 0,
        }
    }

    /// A block (a group of rows, a table, a row of its own).
    pub fn block(self, block: impl IntoElement) -> Self {
        let top = if self.blocks == 0 { 0.0 } else { SECTION_GAP };
        self.push(top, block)
    }

    /// A paragraph of the section (`<p>`): no space above it, after the first block.
    pub fn paragraph(self, paragraph: impl IntoElement) -> Self {
        self.push(0.0, paragraph)
    }

    fn push(mut self, top: f32, child: impl IntoElement) -> Self {
        self.col = self
            .col
            .child(div().flex().flex_col().pt(px(top)).child(child));
        self.blocks += 1;
        self
    }

    pub fn into_div(self) -> gpui::Div {
        self.col
    }
}

/// The close button's place with no activity bar: 22px from the panel's top, 16px from its right (SettingsFrame.css).
pub const CLOSE_TOP: f32 = 22.0;
pub const CLOSE_RIGHT: f32 = 16.0;
/// The activity bar's padding above and below its tallest item (the close button, 58px with its ESC).
pub const BAR_PAD_Y: f32 = 12.0;

/// A group's micro heading (10px 600, 0.12em, uppercase, `--fg-3`): 22px under the block above, 8px over its group.
pub fn group_heading(text_: impl Into<SharedString>) -> gpui::Div {
    let text_: SharedString = text_.into();
    div().pt(px(22.0)).pb(px(8.0)).child(crate::a11y::heading(
        3,
        text_.clone(),
        line(
            text_.to_uppercase(),
            text::MICRO,
            line_height(text::MICRO, 1.5),
            color::FG_3,
        )
        .weight(font::WEIGHT_LABEL)
        .tracking(LABEL_TRACKING_WIDE),
    ))
}

/// The frame's deferred priority.
const FRAME_LAYER: usize = 8;

impl RenderOnce for SettingsFrame {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let memory = window.use_keyed_state((self.id.clone(), "frame"), cx, |_, cx| Memory {
            panel: cx.focus_handle().tab_stop(true),
            focus: OpenFocus::default(),
            handoff: None,
        });
        let panel = memory.read(cx).panel.clone();
        sync_open_focus(&memory, self.open, &panel, panel.clone(), window, cx);
        let root = div().id(self.id.clone());
        if !self.open {
            return root.size_0().into_any_element();
        }
        // Decided once, when this frame first draws: the mark is read and cleared then, so it is no timing guess.
        let first = memory.read(cx).handoff.is_none();
        let marked = first && take_handoff(window, cx);
        let handoff = memory.update(cx, |m, _| *m.handoff.get_or_insert(marked));
        if first {
            let key = window.window_handle().window_id();
            cx.default_global::<Handoffs>().last.insert(key, handoff);
        }

        let on_close = self.on_close;
        let close_with = move |window: &mut Window, cx: &mut App| {
            if let Some(h) = &on_close {
                h(window, cx);
            }
        };
        let on_escape = self.on_escape;

        // The side column: identity, search, nav. Its scroll handle lets the nav bring its current item into view.
        let side_scroll = window
            .use_keyed_state((self.id.clone(), "side-scroll"), cx, |_, _| {
                ScrollHandle::new()
            })
            .read(cx)
            .clone();
        super::nav::register_side(&side_scroll, window, cx);
        // The scrolling body's handle, so a section can bring a row into view in it.
        let body_scroll = window
            .use_keyed_state((self.id.clone(), "body-scroll"), cx, |_, _| {
                ScrollHandle::new()
            })
            .read(cx)
            .clone();
        register_body(&body_scroll, window, cx);
        // METRICS.md "Side column": padding 20 / 12 / 12, the blocks 12 apart: identity, audience switch, search, list,
        // version line.
        let mut side = div()
            .id((self.id.clone(), "side"))
            .debug_selector(|| "settings-side".to_owned())
            .track_scroll(&side_scroll)
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(side::GAP))
            .w(px(side::WIDTH))
            .h_full()
            .px(px(side::PAD_X))
            .pt(px(side::PAD_TOP.max(self.top_inset)))
            .pb(px(side::PAD_BOTTOM))
            .border_r_1()
            .border_color(color::HAIRLINE)
            .overflow_y_scroll();
        for part in [self.identity, self.audience, self.search, self.nav]
            .into_iter()
            .flatten()
        {
            side = side.child(div().flex_none().min_w_0().child(part));
        }
        if let Some(version) = self.version_line {
            side = side.child(
                div()
                    .debug_selector(|| "settings-version".to_owned())
                    .flex_none()
                    .pt(px(side::VERSION_PAD_TOP))
                    .border_t_1()
                    .border_color(color::HAIRLINE)
                    .child(
                        div()
                            .debug_selector(|| "settings-version-text".to_owned())
                            .child(line(
                                version,
                                text::META,
                                line_height(text::META, 1.5),
                                color::FG_3,
                            )),
                    ),
            );
        }
        let narrow = self
            .narrow
            .unwrap_or(f32::from(window.viewport_size().width) < layout::NARROW_BELOW);
        let (pad_top, pad_right, pad_bottom, pad_left) = if self.fill {
            fill_padding(fills_compact(f32::from(window.viewport_size().width)))
        } else if narrow {
            (
                layout::NARROW_PAD_TOP,
                layout::NARROW_PAD_RIGHT,
                layout::NARROW_PAD_BOTTOM,
                layout::NARROW_PAD_LEFT,
            )
        } else {
            (
                layout::PAD_TOP,
                layout::PAD_RIGHT,
                layout::PAD_BOTTOM,
                layout::PAD_LEFT,
            )
        };

        // The close button: a 36px ring in `--control-edge` with the x, ESC under it. With no activity bar it sits at the
        // panel's top right (the prototype's 22px from the top, 16px from the right); with one, it is the bar's last item,
        // centred on the bar and clear of its divider (live bug T9b, Jonas 2026-12-04: it straddled the line).
        let close_click = close_with.clone();
        let close = div()
            .id((self.id.clone(), "close"))
            .a11y(Role::Button, self.close_label.clone())
            .aria_keyshortcuts("Escape")
            .debug_selector(|| "settings-close".to_owned())
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(4.0))
            .rounded(radius::MD)
            .cursor_pointer()
            .tab_index(0)
            .text_color(color::FG_2)
            .hover(|s| s.text_color(color::FG))
            .focus_visible(|s| s.shadow(focus_ring()))
            .on_click(move |_, window, cx| close_click(window, cx))
            .tooltip(super::super::tooltip::tooltip(
                self.close_label.clone(),
                &["Esc"],
            ))
            .tooltip_show_delay(super::super::tooltip::SHOW_DELAY)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .debug_selector(|| "settings-close-ring".to_owned())
                    .size(px(layout::CLOSE_SIZE))
                    .rounded(radius::PILL)
                    .border_1()
                    .border_color(layout::CLOSE_EDGE)
                    .bg(layout::CLOSE_FILL)
                    .child(Icon::new(IconName::X).size(px(16.0)).color(color::FG_2)),
            )
            .child(
                line(
                    "ESC",
                    text::CHIP,
                    line_height(text::CHIP, 1.5),
                    layout::ESC_COLOR,
                )
                .tracking(layout::ESC_TRACKING),
            );

        // The pane: the activity bar, the scrolling body, the sticky footer.
        let mut pane = div()
            .debug_selector(|| "settings-pane".to_owned())
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full();
        let mut close = Some(close);
        if let Some(activity) = self.activity {
            pane = pane.child(
                div()
                    .debug_selector(|| "settings-bar".to_owned())
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .flex_none()
                    .pl(px(40.0))
                    .pr(px(CLOSE_RIGHT))
                    .py(px(BAR_PAD_Y))
                    .border_b_1()
                    .border_color(color::HAIRLINE)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.0))
                            .flex_1()
                            .min_w_0()
                            // The 72px the bar kept clear of the close button before, less the button's 36px and the gap.
                            .pr(px(72.0 - CLOSE_RIGHT - 36.0 - 12.0))
                            .child(activity),
                    )
                    .children(close.take()),
            );
        }
        // The return-to-call bar: the first thing in the pane, 20 above the header; it scrolls with the content.
        let call_bar = self.call_bar.map(|bar| {
            div()
                .debug_selector(|| "settings-call-bar".to_owned())
                .flex()
                .items_center()
                .flex_none()
                .w_full()
                .max_w(px(layout::CALL_BAR_MAX))
                .mb(px(layout::CALL_BAR_GAP))
                .pt(px(layout::CALL_BAR_PAD))
                .pr(px(layout::CALL_BAR_PAD))
                .pb(px(layout::CALL_BAR_PAD))
                .pl(px(layout::CALL_BAR_PAD_LEFT))
                .rounded(px(layout::CALL_BAR_RADIUS))
                .border_1()
                .border_color(color::OK_BORDER)
                .bg(color::OK_SOFT)
                .child(div().flex_1().min_w_0().child(bar))
        });
        pane = pane.child(
            div()
                .id((self.id.clone(), "body"))
                .track_scroll(&body_scroll)
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .pt(px(pad_top))
                .pr(px(pad_right))
                .pb(px(pad_bottom))
                .pl(px(pad_left))
                .children(call_bar)
                // SettingsFrame.css:30: the section rises in (`d-up` over `--duration-slow`) each time a section opens, not
                // when its own content redraws: the entrance is keyed to the section's title.
                .child(crate::motion::up_in(
                    div()
                        .debug_selector(|| "settings-column".to_owned())
                        .flex()
                        .flex_col()
                        .map(|column| match self.fill {
                            true => column.flex_1().min_h(px(layout::FILL_MIN)),
                            false => column.flex_none(),
                        })
                        .gap(px(14.0))
                        .w_full()
                        .max_w(px(section_width(self.wide)))
                        .children(self.body),
                    ElementId::from(SharedString::from(format!(
                        "settings-section-{}",
                        self.title
                    ))),
                    std::time::Duration::ZERO,
                    motion::SLOW,
                    motion::EASE_OUT,
                    cx,
                )),
        );
        if let Some(footer) = self.footer {
            pane = pane.child(
                div()
                    .flex_none()
                    .px(px(40.0))
                    .py(px(10.0))
                    .bg(color::BG)
                    .border_t_1()
                    .border_color(color::HAIRLINE)
                    .child(footer),
            );
        }

        // The draft bar floats over the bottom of the content column, fixed to the frame (not the scrolling body).
        let draft_bar = self.draft_bar.map(|bar| {
            let (left, right) = if narrow {
                (layout::DRAFT_LEFT_NARROW, layout::DRAFT_RIGHT_NARROW)
            } else {
                (layout::DRAFT_LEFT, layout::DRAFT_RIGHT)
            };
            div()
                .absolute()
                .bottom(px(layout::DRAFT_BOTTOM))
                .left(px(left))
                .right(px(right))
                .flex()
                .child(div().w_full().max_w(px(layout::DRAFT_MAX)).child(bar))
        });
        let (next_panel, prev_panel) = (panel.clone(), panel.clone());
        let frame = root
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .bg(color::BG)
            .occlude()
            // Seasonal effects: the settings cover the whole window, whatever was under them.
            .child(ledge::occluder(FRAME_LAYER))
            .child(crate::motion::modal_in_unless(
                div()
                    .id((self.id.clone(), "panel"))
                    .debug_selector(|| "settings-panel".to_owned())
                    .modal_dialog(self.title.clone())
                    .track_focus(&panel)
                    .key_context(OVERLAY_CONTEXT)
                    .relative()
                    .flex()
                    .w_full()
                    .max_w(px(layout::FRAME_MAX))
                    .h_full()
                    .on_action(move |_: &TrapNext, window, cx| {
                        trap_tab(&next_panel, true, window, cx)
                    })
                    .on_action(move |_: &TrapPrevious, window, cx| {
                        trap_tab(&prev_panel, false, window, cx)
                    })
                    .on_key_down(move |event, window, cx| {
                        if event.keystroke.key == "escape" {
                            cx.stop_propagation();
                            if !on_escape.as_ref().is_some_and(|h| h(window, cx)) {
                                close_with(window, cx);
                            }
                        }
                    })
                    .child(side)
                    .child(pane)
                    .children(draft_bar)
                    .children(
                        close.map(|c| c.absolute().top(px(CLOSE_TOP)).right(px(CLOSE_RIGHT))),
                    ),
                // SettingsFrame.css:5: the panel's `d-modal` over `--duration-modal`; none for a handoff (css:6).
                (self.id.clone(), "panel-enter"),
                motion::MODAL,
                handoff,
                cx,
            ));
        deferred(frame)
            .with_priority(FRAME_LAYER)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_content_column_is_720_or_920_wide() {
        assert_eq!(section_width(false), 720.0);
        assert_eq!(section_width(true), 920.0);
    }

    /// The frame open in a 1280x800 window, with a 32px "Return to call" as its activity or none.
    fn frame_bounds(
        cx: &mut gpui::TestAppContext,
        in_call: bool,
    ) -> (
        Option<gpui::Bounds<gpui::Pixels>>,
        gpui::Bounds<gpui::Pixels>,
        gpui::Bounds<gpui::Pixels>,
    ) {
        use gpui::{Context, Render};

        struct Host(bool);
        impl Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let mut frame = SettingsFrame::new("frame", "Close settings")
                    .title("Notifications")
                    .open(true)
                    .nav(div().h(px(200.0)));
                if self.0 {
                    frame = frame.activity(div().w(px(140.0)).h(px(32.0)));
                }
                div()
                    .debug_selector(|| "settings-window".to_owned())
                    .size_full()
                    .child(frame)
            }
        }

        cx.update(|cx| cx.set_reduce_motion(true));
        let (_, vcx) = cx.add_window_view(|_, _| Host(in_call));
        vcx.simulate_resize(gpui::size(px(1280.0), px(800.0)));
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        let bar = vcx.debug_bounds("settings-bar");
        let close = vcx
            .debug_bounds("settings-close")
            .expect("the close button is drawn");
        let window = vcx
            .debug_bounds("settings-window")
            .expect("the window is drawn");
        (bar, close, window)
    }

    /// Live bug T9b (Jonas, 2026-12-04): in a call, the close button and its ESC sit inside the activity bar, centred on
    /// it, and the bar's divider (its 1px bottom border) runs under them, not through the ring.
    #[gpui::test]
    fn in_a_call_the_close_button_sits_in_the_bar_clear_of_its_divider(
        cx: &mut gpui::TestAppContext,
    ) {
        let (bar, close, window) = frame_bounds(cx, true);
        let bar = bar.expect("the activity bar is drawn");
        let divider_top = f32::from(bar.bottom()) - 1.0;
        assert!(
            f32::from(close.bottom()) <= divider_top,
            "the close button ({close:?}) ends above the divider at {divider_top}"
        );
        assert!(
            close.top() >= bar.top(),
            "the close button starts inside the bar"
        );
        let bar_mid = (f32::from(bar.top()) + divider_top) / 2.0;
        let close_mid = (f32::from(close.top()) + f32::from(close.bottom())) / 2.0;
        assert!(
            (bar_mid - close_mid).abs() <= 0.5,
            "centred on the bar: {close_mid} vs {bar_mid}"
        );
        assert_eq!(
            f32::from(window.right()) - f32::from(close.right()),
            CLOSE_RIGHT,
            "16px from the right, as without a call"
        );
    }

    /// With no call there is no bar: the close button keeps the prototype's place, 22px down and 16px in.
    #[gpui::test]
    fn without_a_call_the_close_button_keeps_its_place(cx: &mut gpui::TestAppContext) {
        let (bar, close, window) = frame_bounds(cx, false);
        assert!(bar.is_none(), "no activity bar");
        assert_eq!(f32::from(close.top()) - f32::from(window.top()), CLOSE_TOP);
        assert_eq!(
            f32::from(window.right()) - f32::from(close.right()),
            CLOSE_RIGHT
        );
    }

    /// SettingsFrame.css:6: a frame opened as the other's replacement (marked) has no entrance and clears the mark; one opened
    /// fresh has none to take.
    #[gpui::test]
    fn the_mark_is_taken_once_by_the_arriving_frame(cx: &mut gpui::TestAppContext) {
        let window = cx.add_empty_window();
        assert!(
            !window.update(|w, cx| take_handoff(w, cx)),
            "a fresh open has no mark"
        );
        window.update(|w, cx| mark_handoff(w, cx));
        assert!(
            window.update(|w, cx| take_handoff(w, cx)),
            "the arriving frame takes it"
        );
        assert!(
            !window.update(|w, cx| take_handoff(w, cx)),
            "and it is gone"
        );
    }
}
