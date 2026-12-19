//! `Tooltip` (packages/ui/src/Tooltip): the label (and the chord) of an icon control, 11px in a `--surface-2` box with the
//! `--line-strong` edge, shown 400 ms after the pointer enters (R15, WCAG 1.4.13) and hidden when it leaves.
//!
//! Use [`tooltip`] with `StatefulInteractiveElement::tooltip` and [`SHOW_DELAY`] with `tooltip_show_delay`; GPUI keeps the
//! tooltip while the pointer is on its owner, hides it on leave, and a press dismisses it. GPUI places that tooltip at the
//! pointer; [`WithTooltip`] places it against its control as Tooltip.tsx does ([`place`]: above, centred, 6px off, below
//! when there is no room above, kept 8px inside the window).

use std::time::Duration;

use gpui::{
    AnyElement, AnyView, App, AppContext, AvailableSpace, Bounds, Context, Div, Edges, Element,
    ElementId, GlobalElementId, InspectorElementId, InteractiveElement, IntoElement, LayoutId,
    MouseButton, ParentElement, Pixels, Point, Position, Render, RenderOnce, SharedString, Size,
    StatefulInteractiveElement, Style, Styled, Task, Window, div, point, px,
};

use crate::metrics::shadow_1;
use crate::text::{line, line_height};
use crate::tokens::{color, motion, radius, text};

/// Tooltip.tsx `SHOW_MS`.
pub const SHOW_DELAY: Duration = Duration::from_millis(400);
/// Tooltip.tsx `HIDE_MS`.
pub const HIDE_DELAY: Duration = Duration::from_millis(100);

pub struct TooltipView {
    label: SharedString,
    keys: Vec<SharedString>,
}

impl TooltipView {
    pub fn new(label: impl Into<SharedString>, keys: &[&str]) -> Self {
        Self {
            label: label.into(),
            keys: keys
                .iter()
                .map(|k| SharedString::from((*k).to_owned()))
                .collect(),
        }
    }

    /// The text of the chord as the tooltip shows it: the keys joined with `+`.
    pub fn chord(&self) -> String {
        self.keys
            .iter()
            .map(SharedString::as_ref)
            .collect::<Vec<_>>()
            .join("+")
    }
}

impl Render for TooltipView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        fade(
            tip_box(self.label.clone(), &self.chord()),
            "tooltip-fade",
            cx,
        )
    }
}

/// The tooltip's box (`.d-tooltip`: padding 4px 8px, gap 8px, 11px on 16px lines, the `--line-strong` edge), the chord
/// (when there is one) after the label in `--fg-3`.
fn tip_box(label: SharedString, chord: &str) -> Div {
    let mut root = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .max_w(px(320.0))
        .px(px(8.0))
        .py(px(4.0))
        .bg(color::SURFACE_2)
        .border_1()
        .border_color(color::LINE_STRONG)
        .rounded(radius::MD)
        .shadow(shadow_1())
        .child(line(label, text::XS, 16.0, color::FG));
    if !chord.is_empty() {
        root = root.child(line(
            chord.to_owned(),
            text::XS,
            line_height(text::XS, 1.5),
            color::FG_3,
        ));
    }
    root
}

/// The tooltip's own box (fill, edge, radius, shadow, `.d-tooltip`'s 4px 8px) around `content`: a tooltip that lists
/// (a share's watchers, [`WithTooltip::content`]).
fn content_box(content: AnyElement) -> Div {
    div()
        .flex()
        .flex_col()
        .max_w(px(320.0))
        .px(px(TIP_PAD_X))
        .py(px(TIP_PAD_Y))
        .bg(color::SURFACE_2)
        .border_1()
        .border_color(color::LINE_STRONG)
        .rounded(radius::MD)
        .shadow(shadow_1())
        .child(content)
}

/// The draw priority a tooltip's box takes by default: over the stage's tiles and their overlays.
pub const TIP_PRIORITY: usize = 2;

/// The details tooltip's width (voice panel spec, "Connection details": "the existing `Tooltip`, 200px wide").
pub const DETAILS_W: f32 = 200.0;
/// The tooltip box's side and top/bottom padding (`.d-tooltip`: 4px 8px) and its 16px lines.
const TIP_PAD_X: f32 = 8.0;
const TIP_PAD_Y: f32 = 4.0;
const TIP_LINE: f32 = 16.0;
/// The details footer's rule is 1px high, with this much above and below it.
const FOOTER_RULE: f32 = 1.0;
pub const FOOTER_RULE_GAP: f32 = 6.0;

/// The details tooltip's box: [`DETAILS_W`] wide, one row per `(label, value)`, the label left in `--fg-2` and the value
/// right in `--fg`, 11px on 16px lines, in the tooltip's own box (fill, edge, radius, shadow).
fn details_box(rows: &[(SharedString, SharedString)], footer: Option<&SharedString>) -> Div {
    div()
        .debug_selector(|| "tip-details".to_owned())
        .flex()
        .flex_col()
        .w(px(DETAILS_W))
        .px(px(TIP_PAD_X))
        .py(px(TIP_PAD_Y))
        .bg(color::SURFACE_2)
        .border_1()
        .border_color(color::LINE_STRONG)
        .rounded(radius::MD)
        .shadow(shadow_1())
        .children(rows.iter().enumerate().map(|(i, (label, value))| {
            div()
                .flex()
                .justify_between()
                .gap(px(TIP_PAD_X))
                .child(
                    line(label.clone(), text::XS, TIP_LINE, color::FG_2)
                        .ellipsis()
                        .probe(format!("tip-row-label-{i}")),
                )
                .child(
                    line(value.clone(), text::XS, TIP_LINE, color::FG)
                        .probe(format!("tip-row-value-{i}")),
                )
        }))
        .children(footer.map(|text| {
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .debug_selector(|| "tip-footer-rule".to_owned())
                        .flex_none()
                        .h(px(FOOTER_RULE))
                        .my(px(FOOTER_RULE_GAP))
                        .bg(color::CARD_EDGE),
                )
                .child(line(text.clone(), text::XS, TIP_LINE, color::FG_2).probe("tip-footer"))
        }))
}

/// The tooltip fading in as `.d-tooltip` does (Tooltip.css:9: `d-fade` over `--duration-press`, the CSS's default curve),
/// each time it is shown (a hidden tooltip is no element, so its state ends with it).
fn fade(tip: Div, id: impl Into<ElementId>, cx: &App) -> AnyElement {
    crate::motion::fade_in(tip, id, motion::PRESS, crate::motion::EASE, cx)
}

/// Tooltip.tsx `placement`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    Top,
    Bottom,
    Right,
}

/// Tooltip.tsx `GAP`: between the control and the tooltip.
pub const GAP: f32 = 6.0;
/// Tooltip.tsx `MARGIN`: the tooltip stays this far inside the window.
pub const MARGIN: f32 = 8.0;

/// Tooltip.tsx `place`: where a tooltip `tip` big goes against the control at `anchor` in a window `viewport` big.
pub fn place(
    anchor: Bounds<Pixels>,
    tip: Size<Pixels>,
    viewport: Size<Pixels>,
    placement: Placement,
) -> Point<Pixels> {
    let (a, t) = (anchor, tip);
    let (gap, margin) = (px(GAP), px(MARGIN));
    let (left, top) = match placement {
        Placement::Right => (
            a.right() + gap,
            a.top() + a.size.height / 2.0 - t.height / 2.0,
        ),
        Placement::Top | Placement::Bottom => {
            let left = a.left() + a.size.width / 2.0 - t.width / 2.0;
            let mut top = if placement == Placement::Top {
                a.top() - t.height - gap
            } else {
                a.bottom() + gap
            };
            // A top tooltip with no room above its control opens below it instead.
            if placement == Placement::Top && top < margin {
                top = a.bottom() + gap;
            }
            (left, top)
        }
    };
    let left = left.min(viewport.width - t.width - margin).max(margin);
    let top = top.min(viewport.height - t.height - margin).max(margin);
    point(left, top)
}

#[derive(Default)]
struct TipState {
    hovered: bool,
    shown: bool,
    timer: Option<Task<()>>,
}

/// A control with a tooltip placed as Tooltip.tsx places it ([`place`]): shown [`SHOW_DELAY`] after the pointer enters,
/// hidden when it leaves and on a press.
#[derive(IntoElement)]
pub struct WithTooltip {
    id: ElementId,
    label: SharedString,
    chord: String,
    placement: Placement,
    delay: Duration,
    child: AnyElement,
    /// The details rows ([`WithTooltip::rows`]): drawn in place of the label.
    rows: Option<Vec<(SharedString, SharedString)>>,
    /// What the box holds in place of the label ([`WithTooltip::content`]).
    content: Option<AnyElement>,
    /// Whether the control holds the focus ([`WithTooltip::focus`]); `None`: the focus shows no tooltip.
    focused: Option<bool>,
    /// The wrapper fills a flex row and may shrink below its content ([`WithTooltip::fill`]).
    fill: bool,
    /// The box's draw priority ([`TIP_PRIORITY`] unless set).
    priority: usize,
    /// Held shown ([`WithTooltip::open`]).
    open: bool,
    /// The last line under the details rows ([`WithTooltip::footer`]).
    footer: Option<SharedString>,
    /// Never shown ([`WithTooltip::hidden`]).
    hidden: bool,
}

impl WithTooltip {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        keys: &[&str],
        child: impl IntoElement,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            chord: keys.join("+"),
            placement: Placement::Top,
            delay: SHOW_DELAY,
            child: child.into_any_element(),
            rows: None,
            content: None,
            focused: None,
            fill: false,
            priority: TIP_PRIORITY,
            open: false,
            footer: None,
            hidden: false,
        }
    }

    /// A last line under the details rows ([`WithTooltip::rows`]), after a 1px `--card-edge` rule with
    /// [`FOOTER_RULE_GAP`] above and below it, in `--fg-2` ("Press for more" on the voice panel's bars).
    pub fn footer(mut self, text: SharedString) -> Self {
        self.footer = Some(text);
        self
    }

    /// The tooltip never shows, whatever the pointer and the focus do (the bars' while the statistics they open are up).
    pub fn hidden(mut self, hidden: bool) -> Self {
        self.hidden = hidden;
        self
    }

    /// The tooltip's box holds `content` in place of the label (a list: a share's watchers), in the tooltip's own fill,
    /// edge, radius and shadow.
    pub fn content(mut self, content: impl IntoElement) -> Self {
        self.content = Some(content.into_any_element());
        self
    }

    /// The tooltip is held shown (`open`), whatever the pointer and the focus do (a screenshot's state).
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    /// The box's draw priority: over what the control sits in (a full-screen view draws at its own, higher one).
    pub fn priority(mut self, priority: usize) -> Self {
        self.priority = priority;
        self
    }

    /// A details tooltip: a [`DETAILS_W`]-wide box with one row per `(label, value)` in place of the label (the voice
    /// panel's connection details).
    pub fn rows(mut self, rows: Vec<(SharedString, SharedString)>) -> Self {
        self.rows = Some(rows);
        self
    }

    /// WCAG 1.4.13: the control's keyboard focus (`focused`: it holds the focus now) shows the tooltip too, [`SHOW_DELAY`]
    /// after the focus arrives, as a reaction chip's does; Escape dismisses it until the focus leaves and comes back. A
    /// click's focus shows none (the pointer's own tooltip is the hover's).
    pub fn focus(mut self, focused: bool) -> Self {
        self.focused = Some(focused);
        self
    }

    /// The wrapper takes the rest of its flex row and may shrink below its content (`flex: 1; min-width: 0`), so a long
    /// text inside it can be cut.
    pub fn fill(mut self) -> Self {
        self.fill = true;
        self
    }

    /// How long the pointer rests before the tooltip shows ([`SHOW_DELAY`] unless set).
    pub fn delay(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }

    pub fn placement(mut self, placement: Placement) -> Self {
        self.placement = placement;
        self
    }
}

impl RenderOnce for WithTooltip {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let fade_id = (self.id.clone(), "tip-fade");
        let state = window.use_keyed_state(self.id.clone(), cx, |_, _| TipState::default());
        let focus_tip = self.focused.map(|focused| {
            let st = window.use_keyed_state((self.id.clone(), "focus-tip"), cx, |_, _| {
                super::reactions::bar::FocusTipState::default()
            });
            let shown = super::reactions::bar::track_focus_tip(&st, focused, window, cx);
            (st, shown)
        });
        let focus_shown = focus_tip.as_ref().is_some_and(|(_, shown)| *shown);
        let shown = !self.hidden && (self.open || state.read(cx).shown || focus_shown);
        let (on_hover, on_press) = (state.clone(), state);
        let delay = self.delay;
        let mut root = div()
            .id(self.id)
            .relative()
            .on_hover(move |hovered, _, cx| {
                let hovered = *hovered;
                on_hover.update(cx, |st, cx| {
                    st.hovered = hovered;
                    if !hovered {
                        st.timer = None;
                        if st.shown {
                            st.shown = false;
                            cx.notify();
                        }
                    } else if !st.shown && st.timer.is_none() {
                        st.timer = Some(cx.spawn(async move |this, cx| {
                            cx.background_executor().timer(delay).await;
                            let _ = this.update(cx, |st, cx| {
                                st.timer = None;
                                if st.hovered {
                                    st.shown = true;
                                    cx.notify();
                                }
                            });
                        }));
                    }
                });
            })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                on_press.update(cx, |st, cx| {
                    st.timer = None;
                    if st.shown {
                        st.shown = false;
                        cx.notify();
                    }
                });
            })
            .child(self.child);
        if self.fill {
            root = root.flex().flex_1().min_w_0();
        }
        if let Some((focus_state, _)) = focus_tip {
            // Escape dismisses a shown focus tooltip (WCAG 1.4.13) and goes no further.
            root = root.on_key_down(move |event, _, cx| {
                if event.keystroke.key == "escape" && focus_state.read(cx).shown {
                    focus_state.update(cx, |st, cx| {
                        st.shown = false;
                        cx.notify();
                    });
                    cx.stop_propagation();
                }
            });
        }
        if shown {
            let tip = match (self.content, &self.rows) {
                (Some(content), _) => content_box(content),
                (None, Some(rows)) => details_box(rows, self.footer.as_ref()),
                (None, None) => tip_box(self.label, &self.chord),
            };
            root = root.child(TipLayer {
                tip: Some(fade(tip, fade_id, cx)),
                placement: self.placement,
                priority: self.priority,
            });
        }
        root
    }
}

/// Covers its control (absolute, inset 0) so its bounds are the control's, and draws the tooltip over everything at the
/// place [`place`] gives.
struct TipLayer {
    tip: Option<AnyElement>,
    placement: Placement,
    priority: usize,
}

/// A layer that draws `tip` above its parent (the parent is positioned), placed as [`place`] places a tooltip: the tooltip
/// of a control that shows without the pointer (keyboard focus).
pub(crate) fn tip_layer(tip: impl IntoElement, placement: Placement) -> impl IntoElement {
    TipLayer {
        tip: Some(tip.into_any_element()),
        placement,
        priority: TIP_PRIORITY,
    }
}

impl IntoElement for TipLayer {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for TipLayer {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = Style {
            position: Position::Absolute,
            inset: Edges::all(px(0.).into()),
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(mut tip) = self.tip.take() else {
            return;
        };
        let size = tip.layout_as_root(AvailableSpace::min_size(), window, cx);
        let origin = place(bounds, size, window.viewport_size(), self.placement);
        window.defer_draw(tip, origin, self.priority, None);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }
}

/// The builder `tooltip(...)` takes: a tooltip of `label` and the chord `keys`.
pub fn tooltip(
    label: impl Into<SharedString>,
    keys: &[&str],
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let label: SharedString = label.into();
    let keys: Vec<String> = keys.iter().map(|k| (*k).to_owned()).collect();
    move |_window, cx| {
        let refs: Vec<&str> = keys.iter().map(String::as_str).collect();
        let view = TooltipView::new(label.clone(), &refs);
        cx.new(|_| view).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_delays_are_the_webs() {
        assert_eq!(SHOW_DELAY.as_millis(), 400);
        assert_eq!(HIDE_DELAY.as_millis(), 100);
    }

    fn b(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), gpui::size(px(w), px(h)))
    }

    #[test]
    fn a_tooltip_is_placed_as_the_webs() {
        let view = gpui::size(px(1280.), px(800.));
        let tip = gpui::size(px(60.), px(26.));
        // Centred, 6px above.
        assert_eq!(
            place(b(600., 100., 40., 28.), tip, view, Placement::Top),
            point(px(590.), px(68.))
        );
        // At the right edge: 8px inside.
        assert_eq!(
            place(b(1240., 52., 30., 28.), tip, view, Placement::Top),
            point(px(1212.), px(20.))
        );
        // No room above (under 8px): below.
        assert_eq!(
            place(b(600., 10., 40., 28.), tip, view, Placement::Top),
            point(px(590.), px(44.))
        );
        assert_eq!(
            place(b(10., 100., 20., 20.), tip, view, Placement::Right),
            point(px(36.), px(97.))
        );
    }

    /// The voice panel's connection details: a 200px box, each row's label at its left padding and its value at its right.
    #[gpui::test]
    fn details_rows_are_200_wide_with_label_and_value(cx: &mut gpui::TestAppContext) {
        struct Host;
        impl Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().p(px(20.0)).child(details_box(
                    &[
                        ("Ping".into(), "3 ms".into()),
                        ("Packet loss".into(), "0 %".into()),
                    ],
                    None,
                ))
            }
        }
        let (_, vcx) = cx.add_window_view(|_, _| Host);
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        let tip = vcx.debug_bounds("tip-details").expect("the box");
        assert_eq!(f32::from(tip.size.width), DETAILS_W);
        // Inside the 1px edge and the side padding.
        let inner = 1.0 + TIP_PAD_X;
        for i in 0..2 {
            let label = vcx
                .debug_bounds(format!("tip-row-label-{i}").leak())
                .expect("a label");
            let value = vcx
                .debug_bounds(format!("tip-row-value-{i}").leak())
                .expect("a value");
            assert_eq!(f32::from(label.left() - tip.left()), inner, "row {i}");
            assert_eq!(f32::from(tip.right() - value.right()), inner, "row {i}");
            assert_eq!(f32::from(value.size.height), TIP_LINE);
            assert_eq!(label.top(), value.top());
        }
    }

    /// Share quality badge Task 3, fix round 1 (WCAG 1.4.13): a tooltip the pointer opened is dismissed by Escape too,
    /// with no focus on its control; it shows again once the pointer leaves and comes back. gpui does it: a key press
    /// switches the window to keyboard input, which ends the hover (`InputModality::Keyboard`), so every tooltip that
    /// hover opened closes on Escape without a handler of its own.
    #[gpui::test]
    fn escape_hides_a_hovered_tooltip(cx: &mut gpui::TestAppContext) {
        struct Host;
        impl Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().p(px(60.0)).child(
                    WithTooltip::new("tip", "", &[], div().w(px(40.0)).h(px(20.0)))
                        .rows(vec![("Ping".into(), "3 ms".into())]),
                )
            }
        }
        let (_, vcx) = cx.add_window_view(|_, _| Host);
        vcx.run_until_parked();
        let shown = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
            vcx.debug_bounds("tip-details").is_some()
        };
        assert!(!shown(vcx));
        vcx.simulate_mouse_move(point(px(70.0), px(70.0)), None, gpui::Modifiers::none());
        vcx.executor().advance_clock(SHOW_DELAY);
        vcx.run_until_parked();
        assert!(shown(vcx), "the pointer shows it");
        vcx.simulate_keystrokes("escape");
        vcx.run_until_parked();
        assert!(!shown(vcx), "Escape hides it");
        vcx.simulate_mouse_move(point(px(5.0), px(5.0)), None, gpui::Modifiers::none());
        vcx.simulate_mouse_move(point(px(70.0), px(70.0)), None, gpui::Modifiers::none());
        vcx.executor().advance_clock(SHOW_DELAY);
        vcx.run_until_parked();
        assert!(shown(vcx), "back again");
    }

    /// Keyboard focus on the control shows its tooltip after [`SHOW_DELAY`]; Escape hides it; a pointer-free focus that
    /// never arrives shows none.
    #[gpui::test]
    fn keyboard_focus_shows_the_tooltip_and_escape_hides_it(cx: &mut gpui::TestAppContext) {
        struct Host(gpui::FocusHandle);
        impl Render for Host {
            fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let focused = self.0.is_focused(window);
                div().p(px(60.0)).child(
                    WithTooltip::new(
                        "tip",
                        "",
                        &[],
                        div().track_focus(&self.0).w(px(40.0)).h(px(20.0)),
                    )
                    .rows(vec![("Ping".into(), "3 ms".into())])
                    .focus(focused),
                )
            }
        }
        let (host, vcx) = cx.add_window_view(|_, cx| Host(cx.focus_handle().tab_stop(true)));
        vcx.run_until_parked();
        let shown = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
            vcx.debug_bounds("tip-details").is_some()
        };
        assert!(!shown(vcx), "no focus, no tooltip");
        // Focus that the keyboard brought (the app binds Tab to the next stop; here a key, then the focus moves).
        vcx.simulate_keystrokes("a");
        let handle = host.read_with(vcx, |h, _| h.0.clone());
        vcx.update(|window, cx| handle.focus(window, cx));
        vcx.run_until_parked();
        assert!(!shown(vcx), "not before the delay");
        vcx.executor().advance_clock(SHOW_DELAY);
        vcx.run_until_parked();
        assert!(shown(vcx), "the keyboard's focus shows it");
        vcx.simulate_keystrokes("escape");
        vcx.run_until_parked();
        assert!(!shown(vcx), "Escape hides it");
    }

    #[test]
    fn the_chord_joins_with_plus() {
        assert_eq!(
            TooltipView::new("Mute", &["Ctrl", "Shift", "M"]).chord(),
            "Ctrl+Shift+M"
        );
        assert_eq!(TooltipView::new("Mute", &[]).chord(), "");
    }
}
