//! The settings `frame` (packages/ui/src/SettingsFrame): Settings covers the window on `--bg`. A 240px side column (the
//! identity, the search, the nav) and the content pane sit in a grid of at most 1280px, centred; the close button is the
//! window's, at its top right, with ESC under it.
//!
//! The content pane is a column: an optional call-activity bar, the scrolling body (36px 40px 60px; the section inside at
//! most 720px, `wide` 1024px) and the sticky footer. **Focus** goes to the frame on opening and Tab stays inside; Escape
//! and the close button call `on_close` (the host's dirty-draft guard, `edit_state`, decides); closing hands focus back to
//! what had it. The frame fills its parent: render it last in the window's root.
//!
//! [`section_header`] and [`group_heading`] draw the section rhythm the CSS gives a section's children; rows that touch
//! (one group) go in their own column with no gap, as [`super::row::GroupPosition`] describes.

use std::rc::Rc;

use gpui::{
    AnyElement, App, ElementId, FocusHandle, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Window, deferred,
    div, px,
};

use super::super::dialog::{
    HasOpenFocus, OVERLAY_CONTEXT, OpenFocus, TrapNext, TrapPrevious, sync_open_focus, trap_tab,
};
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

impl HasOpenFocus for Memory {
    fn open_focus(&mut self) -> &mut OpenFocus {
        &mut self.focus
    }
}

/// The content column's width: 720px, `wide` 1024px, never more than the pane.
pub fn section_width(wide: bool) -> f32 {
    if wide { 1024.0 } else { 720.0 }
}

#[derive(IntoElement)]
pub struct SettingsFrame {
    id: ElementId,
    open: bool,
    close_label: SharedString,
    nav: Option<AnyElement>,
    identity: Option<AnyElement>,
    search: Option<AnyElement>,
    activity: Option<AnyElement>,
    body: Vec<AnyElement>,
    footer: Option<AnyElement>,
    wide: bool,
    on_close: Option<CloseHandler>,
    /// The dialog's accessible name (the web's `aria-labelledby` title).
    title: SharedString,
}

impl SettingsFrame {
    pub fn new(id: impl Into<ElementId>, close_label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            open: true,
            close_label: close_label.into(),
            nav: None,
            identity: None,
            search: None,
            activity: None,
            body: Vec::new(),
            footer: None,
            wide: false,
            on_close: None,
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

    pub fn on_close(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(handler));
        self
    }
}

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

        // The side column: identity, search, nav. Its scroll handle lets the nav bring its current item into view.
        let side_scroll = window
            .use_keyed_state((self.id.clone(), "side-scroll"), cx, |_, _| {
                ScrollHandle::new()
            })
            .read(cx)
            .clone();
        super::nav::register_side(&side_scroll, window, cx);
        let mut side = div()
            .id((self.id.clone(), "side"))
            .track_scroll(&side_scroll)
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(2.0))
            .w(px(240.0))
            .h_full()
            .px(px(14.0))
            .py(px(28.0))
            .border_r_1()
            .border_color(color::HAIRLINE)
            .overflow_y_scroll();
        for part in [self.identity, self.search, self.nav].into_iter().flatten() {
            side = side.child(div().flex_none().min_w_0().child(part));
        }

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
                    .size(px(36.0))
                    .rounded(radius::PILL)
                    .border_1()
                    .border_color(color::CONTROL_EDGE)
                    .child(Icon::new(IconName::X).size(px(16.0)).color(color::FG_2)),
            )
            .child(
                line("ESC", text::CHIP, line_height(text::CHIP, 1.5), color::FG_2).tracking(0.1),
            );

        // The pane: the activity bar, the scrolling body, the sticky footer.
        let mut pane = div()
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
        pane = pane.child(
            div()
                .id((self.id.clone(), "body"))
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(40.0))
                .pt(px(36.0))
                .pb(px(60.0))
                // SettingsFrame.css:30: the section rises in (`d-up` over `--duration-slow`) each time a section opens, not
                // when its own content redraws: the entrance is keyed to the section's title.
                .child(crate::motion::up_in(
                    div()
                        .flex()
                        .flex_col()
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
                    .modal_dialog(self.title.clone())
                    .track_focus(&panel)
                    .key_context(OVERLAY_CONTEXT)
                    .relative()
                    .flex()
                    .w_full()
                    .max_w(px(1280.0))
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
                            close_with(window, cx);
                        }
                    })
                    .child(side)
                    .child(pane)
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
    fn the_content_column_is_720_or_1024_wide() {
        assert_eq!(section_width(false), 720.0);
        assert_eq!(section_width(true), 1024.0);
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
