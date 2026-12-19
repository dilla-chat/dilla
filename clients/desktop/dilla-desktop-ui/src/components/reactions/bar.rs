//! `ReactionBar` (packages/ui/src/ReactionBar): a message's reactions, one pressed-state chip per emoji, then the add
//! button. One roving tab stop across the chips and the add button (arrows wrap, Home and End jump); a chip toggles on a
//! click, Enter or Space. A pressed chip is the accent chip (README 6.5). The add button (a dashed 26 x 22 smile) shows
//! while the bar is under the pointer or holds focus, or when the host says so (the message row is hovered).
//!
//! The geometry is the CSS's (ReactionBar.css): 22px chips with a radius of `--r-row`, 7px sides, a 6px gap between the
//! emoji and the count, 4px between chips and between wrapped lines. [`wrap_lines`] and [`bar_height`] are the same
//! arithmetic as pure functions, so a host can lay out the bar's height before it is drawn.

use std::rc::Rc;

use gpui::{
    AnyElement, AnyView, App, ElementId, Entity, ImageSource, InteractiveElement, IntoElement,
    ObjectFit, ParentElement, Pixels, RenderOnce, SharedString, StatefulInteractiveElement, Styled,
    Task, Window, div, px,
};

use super::super::avatar::{Animate, AvatarPicture, picture_to_draw, track_hover};
use super::super::tooltip::{Placement, SHOW_DELAY, tip_layer};
use crate::picture::rounded_picture;

use crate::a11y::{Accessible, Role};
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::ledge::{self, LedgeKind, LedgeShape};
use crate::metrics::focus_ring;
use crate::roving::{Roving, focus_handles};
use crate::text::{MONO_ADVANCE, line, line_height};
use crate::tokens::{color, font, motion, radius, text};

/// A chip's height (`1.375rem`).
pub const CHIP_HEIGHT: f32 = 22.0;
/// A chip's side padding (`0.4375rem`) and its border.
pub const CHIP_PAD_X: f32 = 7.0;
pub const CHIP_BORDER: f32 = 1.0;
/// The gap between a chip's emoji and its count (`0.375rem`).
pub const CHIP_INNER_GAP: f32 = 6.0;
/// The gap between chips, and between wrapped lines (`0.25rem`), and the bar's margin above.
pub const BAR_GAP: f32 = 4.0;
pub const BAR_MARGIN_TOP: f32 = 4.0;
/// The add button's width (`1.625rem`).
pub const ADD_WIDTH: f32 = 26.0;

/// The picture a custom emoji's chip draws in place of text.
#[derive(Clone, PartialEq, Eq)]
pub enum ChipPicture {
    /// Decoded: drawn at `--emoji-chip`, playing while the pointer is over it.
    Ready(AvatarPicture),
    /// Still downloading or decoding: an empty box of the same size, so the chip never reflows when it lands.
    Pending,
}

/// One reaction chip.
#[derive(Clone, PartialEq, Eq)]
pub struct Chip {
    /// The emoji as the person sees it (`reactionDisplay`); for a custom emoji with no picture, its `:name:`.
    pub display: SharedString,
    pub count: u32,
    /// This account reacted with it: the pressed accent chip.
    pub mine: bool,
    /// The accessible name, `{name}, {count}`.
    pub name: SharedString,
    /// What a toggle sends (the raw emoji).
    pub emoji: SharedString,
    /// A custom emoji's picture, drawn instead of `display`.
    pub picture: Option<ChipPicture>,
}

/// Never prints the emoji, which is message content.
impl std::fmt::Debug for Chip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Chip")
            .field("count", &self.count)
            .field("mine", &self.mine)
            .field("picture", &self.picture.is_some())
            .finish_non_exhaustive()
    }
}

/// A custom emoji's picture in a chip: `--emoji-chip` square (scaled with the chip's pop), or an empty box while it decodes.
#[derive(IntoElement)]
struct ChipArt {
    id: ElementId,
    picture: ChipPicture,
    scale: f32,
}

impl RenderOnce for ChipArt {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let side = f32::from(crate::tokens::emoji::CHIP) * self.scale;
        let slot = div().id(self.id.clone()).flex_none().size(px(side));
        match &self.picture {
            ChipPicture::Ready(picture) => {
                let (frames, hover) =
                    picture_to_draw(picture, &self.id, Animate::OnHover, window, cx);
                let slot = match hover {
                    Some(hover) => slot.on_hover(track_hover(hover)),
                    None => slot,
                };
                slot.child(
                    rounded_picture(
                        ImageSource::Render(frames),
                        Pixels::ZERO,
                        Pixels::ZERO,
                        ObjectFit::Contain,
                    )
                    .id((self.id, "picture")),
                )
                .into_any_element()
            }
            ChipPicture::Pending => slot
                .rounded(radius::SM)
                .bg(color::SURFACE_HI)
                .into_any_element(),
        }
    }
}

/// A chip's width from the width of its emoji glyph and the digits of its count (`tabular-nums` mono).
pub fn chip_width(emoji_width: f32, count: u32) -> f32 {
    let digits = count.to_string().len() as f32;
    2.0 * CHIP_BORDER
        + 2.0 * CHIP_PAD_X
        + emoji_width
        + CHIP_INNER_GAP
        + digits * f32::from(text::META) * MONO_ADVANCE
}

/// How many lines `flex-wrap: wrap` makes of items of `widths` (in order) in `available` px, with [`BAR_GAP`] between
/// them. An item wider than a line sits alone on one; no items make no lines.
pub fn wrap_lines(widths: &[f32], available: f32) -> usize {
    let mut lines = 0;
    let mut used = 0.0_f32;
    for &w in widths {
        if lines == 0 {
            lines = 1;
            used = w;
        } else if used + BAR_GAP + w <= available + 1e-3 {
            used += BAR_GAP + w;
        } else {
            lines += 1;
            used = w;
        }
    }
    lines
}

/// The bar's height with `lines` lines: the margin above, the chips' lines and the gaps between lines.
pub fn bar_height(lines: usize) -> f32 {
    if lines == 0 {
        return 0.0;
    }
    BAR_MARGIN_TOP + lines as f32 * CHIP_HEIGHT + (lines - 1) as f32 * BAR_GAP
}

/// Which element of the bar a decorator wraps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Chip(usize),
    Add,
}

/// Wraps an element of the bar, given the focus handle it holds (the host's automation ids).
pub type Decorate = Rc<dyn Fn(Slot, &gpui::FocusHandle, AnyElement) -> AnyElement>;
type OnToggle = Rc<dyn Fn(&str, &mut Window, &mut App)>;
type OnAdd = Rc<dyn Fn(&mut Window, &mut App)>;
/// Builds the tooltip of chip `i` (see [`ReactionBar::focus_tooltip`]).
pub type FocusTip = Rc<dyn Fn(usize, &mut Window, &mut App) -> AnyView>;

/// Whether one chip's focus tooltip is waiting, shown or dismissed. It lives while the chip holds the focus.
#[derive(Default)]
pub(crate) struct FocusTipState {
    /// The chip has held the focus since it last lost it: one tooltip per focus, so Escape keeps it dismissed.
    pub(crate) armed: bool,
    pub(crate) shown: bool,
    timer: Option<Task<()>>,
}

#[derive(IntoElement)]
pub struct ReactionBar {
    id: ElementId,
    label: SharedString,
    add_label: SharedString,
    chips: Vec<Chip>,
    tabbable: bool,
    revealed: bool,
    on_toggle: Option<OnToggle>,
    on_add: Option<OnAdd>,
    decorate: Option<Decorate>,
    focus_tip: Option<FocusTip>,
    /// The log the bar is drawn in ([`crate::motion::scope`]): its chips' pops are remembered under it.
    scope: SharedString,
}

/// The key prefix of a bar's chips in [`crate::motion::entered_age`]: the log's scope, then the bar's id.
pub fn pop_prefix(scope: &str, id: &ElementId) -> String {
    crate::motion::scoped(scope, &format!("{id:?}-pop-"))
}

impl ReactionBar {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        add_label: impl Into<SharedString>,
        chips: Vec<Chip>,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            add_label: add_label.into(),
            chips,
            tabbable: true,
            revealed: false,
            on_toggle: None,
            on_add: None,
            decorate: None,
            focus_tip: None,
            scope: SharedString::default(),
        }
    }

    /// The log the bar is drawn in.
    pub fn scope(mut self, scope: impl Into<SharedString>) -> Self {
        self.scope = scope.into();
        self
    }

    /// False: no element of the bar is a tab stop (its row is not the active one).
    pub fn tabbable(mut self, tabbable: bool) -> Self {
        self.tabbable = tabbable;
        self
    }

    /// True: the add button shows although the bar is neither hovered nor focused (the row is).
    pub fn revealed(mut self, revealed: bool) -> Self {
        self.revealed = revealed;
        self
    }

    pub fn on_toggle(mut self, f: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(f));
        self
    }

    pub fn on_add(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_add = Some(Rc::new(f));
        self
    }

    pub fn decorate(mut self, f: Decorate) -> Self {
        self.decorate = Some(f);
        self
    }

    /// WCAG 1.4.13: a chip the keyboard focuses shows the tooltip `f` builds for it, [`SHOW_DELAY`] after the focus
    /// arrives, above the chip; Escape dismisses it and the focus moving on hides it. A click's focus shows none (the
    /// pointer's own tooltip is the hover's).
    pub fn focus_tooltip(mut self, f: FocusTip) -> Self {
        self.focus_tip = Some(f);
        self
    }

    /// The label of the group.
    pub fn label(&self) -> &SharedString {
        &self.label
    }
}

/// Moves one chip's focus tooltip along with the chip's focus and says whether it is shown. Focus the keyboard brought
/// starts the [`SHOW_DELAY`] timer; focus lost resets everything. One tooltip per focus: once dismissed it stays so.
pub(crate) fn track_focus_tip(
    state: &Entity<FocusTipState>,
    focused: bool,
    window: &Window,
    cx: &mut App,
) -> bool {
    let keyboard = window.last_input_was_keyboard();
    state.update(cx, |st, cx| {
        if focused {
            if !st.armed {
                st.armed = true;
                if keyboard {
                    st.timer = Some(cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(SHOW_DELAY).await;
                        let _ = this.update(cx, |st, cx| {
                            st.timer = None;
                            st.shown = true;
                            cx.notify();
                        });
                    }));
                }
            }
        } else if st.armed || st.shown {
            *st = FocusTipState::default();
        }
        st.shown
    })
}

fn chip_view(
    id: ElementId,
    chip: &Chip,
    handle: &gpui::FocusHandle,
    tab: bool,
    on_toggle: Option<OnToggle>,
    pop: crate::motion::Pop,
) -> gpui::AnyElement {
    let scale = pop.scale();
    let (bg, edge, count) = if chip.mine {
        (color::ACCENT_CHIP, color::ACCENT, color::ACCENT_2)
    } else {
        (color::SURFACE_2, color::HAIRLINE_2, color::FG_2)
    };
    let emoji = chip.emoji.clone();
    let s = scale;
    let body = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(CHIP_INNER_GAP * s))
        .h(px(CHIP_HEIGHT * s))
        .px(px(CHIP_PAD_X * s))
        .border(px(s))
        .border_color(edge)
        .bg(bg)
        .rounded(radius::ROW * s)
        .child(match &chip.picture {
            Some(picture) => ChipArt {
                id: (id.clone(), "art").into(),
                picture: picture.clone(),
                scale: s,
            }
            .into_any_element(),
            None => super::emoji_text(chip.display.clone(), text::BTN * s),
        })
        .child(
            line(
                chip.count.to_string(),
                text::META * s,
                line_height(text::META, 1.0) * s,
                count,
            )
            .weight(font::WEIGHT_LABEL),
        );
    // Seasonal effects: the chip's top edge is a ledge; the room above it is the gap between lines. The hidden copy that
    // holds the place during a pop leaves none.
    let body = if pop.live() {
        body.child(ledge::ledge(
            LedgeKind::ReactionChip,
            LedgeShape::Rounded(radius::ROW * s),
            px(BAR_GAP),
            0,
        ))
    } else {
        body
    };
    // The hidden copy that holds the chip's place while it pops is the picture alone: no id, focus, tab stop or press (a hidden
    // element is not painted, so it could be neither focused nor pressed). The chip itself, at rest or scaled, is the button.
    if !pop.live() {
        return body.into_any_element();
    }
    body.id(id)
        .a11y(Role::Button, chip.name.clone())
        .toggled(chip.mine)
        .track_focus(handle)
        .tab_stop(tab)
        .cursor_pointer()
        .focus_visible(|s| s.shadow(focus_ring()))
        .on_click(move |_, window, cx| {
            if let Some(f) = &on_toggle {
                f(&emoji, window, cx);
            }
        })
        .into_any_element()
}

impl RenderOnce for ReactionBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let n = self.chips.len();
        let handles = focus_handles((self.id.clone(), "stops"), n + 1, window, cx);
        // The one tab stop follows focus (`stop` in ReactionBar.tsx).
        let memory = window.use_keyed_state((self.id.clone(), "stop"), cx, |_, _| 0usize);
        let focused = handles.iter().position(|h| h.is_focused(window));
        if let Some(i) = focused
            && *memory.read(cx) != i
        {
            memory.update(cx, |m, _| *m = i);
        }
        let stop = Roving::stop(focused, Some(*memory.read(cx)), n + 1);
        let tab = |i: usize| self.tabbable && i == stop;
        // The handle's own flag is what the tab order reads.
        for (i, h) in handles.iter().enumerate() {
            let _ = h.clone().tab_stop(tab(i));
        }
        let group: SharedString = format!("{:?}-bar", self.id).into();

        let mut row = div()
            .id((self.id.clone(), "bar"))
            .group(group.clone())
            .flex()
            .flex_wrap()
            .gap(px(BAR_GAP))
            .mt(px(BAR_MARGIN_TOP));
        // ReactionBar.css:6: a chip pops in (`d-pop` over `--duration-slow`, `ease`) when its reaction first appears. The bar
        // is drawn inside a message row, which the log stops drawing off screen, so the pop is remembered by key.
        let mut popping = false;
        let mut tip_states: Vec<Entity<FocusTipState>> = Vec::new();
        // (A reaction taken down is a chip gone: the screen forgets its pop, so it pops again when it returns.)
        let pop_prefix = pop_prefix(&self.scope, &self.id);
        for (i, chip) in self.chips.iter().enumerate() {
            let build = |pop: crate::motion::Pop| {
                chip_view(
                    (self.id.clone(), format!("chip-{i}")).into(),
                    chip,
                    &handles[i],
                    tab(i),
                    self.on_toggle.clone(),
                    pop,
                )
            };
            let age =
                crate::motion::entered_age(cx, format!("{pop_prefix}{}", chip.emoji), motion::SLOW);
            popping |= age.is_some();
            let view = match age {
                Some(age) => crate::motion::pop_frame(
                    Some(crate::motion::pop_at(
                        age,
                        motion::SLOW,
                        crate::motion::EASE,
                    )),
                    &build,
                )
                .into_any_element(),
                None => build(crate::motion::Pop::Rest),
            };
            let view = match &self.focus_tip {
                Some(build) => {
                    let state = window.use_keyed_state(
                        (self.id.clone(), format!("focus-tip-{i}")),
                        cx,
                        |_, _| FocusTipState::default(),
                    );
                    let shown = track_focus_tip(&state, handles[i].is_focused(window), window, cx);
                    tip_states.push(state);
                    if shown {
                        // The wrapper's bounds are the chip's: the layer covers it and draws the tip above.
                        div()
                            .relative()
                            .flex_none()
                            .child(view)
                            .child(tip_layer(build(i, window, cx), Placement::Top))
                            .into_any_element()
                    } else {
                        view
                    }
                }
                None => view,
            };
            row = row.child(match &self.decorate {
                Some(d) => d(Slot::Chip(i), &handles[i], view),
                None => view,
            });
        }
        if popping {
            window.request_animation_frame();
        }
        let shown = self.revealed || focused.is_some();
        let on_add = self.on_add.clone();
        let add = div()
            .id((self.id.clone(), "add"))
            .a11y(Role::Button, self.add_label.clone())
            .track_focus(&handles[n])
            .tab_stop(tab(n))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(px(ADD_WIDTH))
            .h(px(CHIP_HEIGHT))
            .border_1()
            .border_dashed()
            .border_color(color::LINE_STRONG)
            .rounded(radius::ROW)
            .cursor_pointer()
            .opacity(if shown { 1.0 } else { 0.0 })
            .group_hover(group, |s| s.opacity(1.0))
            .hover(|s| s.border_color(color::ACCENT))
            .focus_visible(|s| s.shadow(focus_ring()))
            .tooltip(super::super::tooltip::tooltip(self.add_label.clone(), &[]))
            .tooltip_show_delay(super::super::tooltip::SHOW_DELAY)
            .child(
                Icon::new(IconName::SmilePlus)
                    .size(px(12.0))
                    .color(color::FG_3),
            )
            .on_click(move |_, window, cx| {
                if let Some(f) = &on_add {
                    f(window, cx);
                }
            })
            .into_any_element();
        row = row.child(match &self.decorate {
            Some(d) => d(Slot::Add, &handles[n], add),
            None => add,
        });
        let key_handles = handles;
        row.on_key_down(move |event, window, cx| {
            let from = key_handles.iter().position(|h| h.is_focused(window));
            let Some(from) = from else { return };
            // Escape dismisses a shown focus tooltip (WCAG 1.4.13) and goes no further.
            if event.keystroke.key == "escape"
                && let Some(state) = tip_states.get(from)
                && state.read(cx).shown
            {
                state.update(cx, |st, cx| {
                    st.shown = false;
                    cx.notify();
                });
                cx.stop_propagation();
                return;
            }
            if let Some(next) =
                (Roving::Radio { both: false }).next(&event.keystroke, from, key_handles.len())
            {
                cx.stop_propagation();
                key_handles[next].focus(window, cx);
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chip_is_its_content_plus_the_css_padding() {
        // 1px borders, 7px sides, the emoji, 6px, one digit of 10.5px mono.
        let w = chip_width(14.0, 3);
        assert!((w - (2.0 + 14.0 + 14.0 + 6.0 + 6.3)).abs() < 1e-4, "{w}");
        // Two digits take one more advance.
        assert!((chip_width(14.0, 12) - w - 6.3).abs() < 1e-4);
    }

    #[test]
    fn chips_wrap_like_a_flex_row() {
        assert_eq!(wrap_lines(&[], 100.0), 0);
        // 30 + 4 + 30 + 4 + 30 = 98 fits in 100; a fourth does not.
        assert_eq!(wrap_lines(&[30.0, 30.0, 30.0], 100.0), 1);
        assert_eq!(wrap_lines(&[30.0, 30.0, 30.0, 30.0], 100.0), 2);
        // An item wider than the line sits alone.
        assert_eq!(wrap_lines(&[200.0, 10.0], 100.0), 2);
        // The first item never starts a line of its own just because it is wide.
        assert_eq!(wrap_lines(&[200.0], 100.0), 1);
    }

    #[test]
    fn the_bar_is_its_margin_its_lines_and_their_gaps() {
        assert_eq!(bar_height(0), 0.0);
        assert_eq!(bar_height(1), 4.0 + 22.0);
        assert_eq!(bar_height(2), 4.0 + 44.0 + 4.0);
        assert_eq!(bar_height(3), 4.0 + 66.0 + 8.0);
    }
}
