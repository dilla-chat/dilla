//! The settings `row` (packages/ui/src/SettingsRow): at least 56px, 10px 16px of padding, wrapping on narrow widths: the
//! label (12.5/600) over its hint (11px `--fg-2`), and the control at the right. Consecutive
//! rows draw one group with a 10px radius and hairlines between them: the host says where a row sits ([`GroupPosition`]), the
//! first adds the top edge, the last the bottom edge, and a group of n is `56n + 2` tall.
//!
//! The redesign (METRICS.md, Rows): a row is 58px tall at least with 13px 16px of padding, no border of its own (the card
//! draws the hairlines between rows), a 20px gap from the text to the controls and 8px between controls; it adds a leading
//! picture, a "Saved" slot, a failed state with Try again, a reason in `--warn`, and the Tight and Action-only variants.
//! A row that still says `.position(..)` keeps the old bordered shell and metrics: the DM screens' rows and the Keyboard
//! table, which the redesign has not reached.
//!
//! A row with a `menu` is a tab stop that opens its context menu with a right click, Shift+F10 or the Menu key; a button
//! label adds a visible `⋯` trigger as well.

use std::rc::Rc;
use std::time::Instant;

use gpui::{
    AnyElement, App, ElementId, InteractiveElement, IntoElement, MouseButton, ParentElement,
    Pixels, Point, RenderOnce, SharedString, Styled, Window, canvas, div, px,
};

use super::super::action_menu::{ActionMenu, MenuItem, opens_context_menu};
use super::super::button::{Button, ButtonSize, ButtonVariant};
use super::super::tag::{SettingsTag, TagTone};
use super::states::SavedSlot;
use crate::a11y::{Accessible, Role};
use crate::icon_names::IconName;
use crate::metrics::{LABEL_TRACKING, focus_ring};
use crate::text::{line, line_height, paragraph};
use crate::tokens::{color, font, radius, settings, text};
use gpui::StatefulInteractiveElement as _;
use gpui::prelude::FluentBuilder as _;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Layout {
    /// The control at the right of the text.
    #[default]
    Inline,
    /// The control under the text, full width (a field, a list).
    Stacked,
    /// A dense row (Channels): 46px at least, 8 / 10 / 8 / 16 of padding, a label at weight 400.
    Tight,
    /// A row that is only a button, left aligned, 12px 16px of padding.
    ActionOnly,
}

impl Layout {
    /// The label's weight: 600, and 400 in a Tight row.
    pub fn label_weight(self) -> gpui::FontWeight {
        if self == Self::Tight {
            font::WEIGHT_BODY
        } else {
            font::WEIGHT_LABEL
        }
    }
}

/// The colour of the line under the label: `--danger` for a failed change, `--warn` for a reason, else `--fg-2`.
pub fn hint_color(failed: bool, reason: bool) -> gpui::Hsla {
    if failed {
        color::DANGER
    } else if reason {
        color::WARN
    } else {
        color::FG_2
    }
}

/// The picture before a row's text, 20px from it.
pub enum Leading {
    /// An avatar, 32 x 32.
    Avatar(AnyElement),
    /// A profile picture, 44 x 44.
    Picture(AnyElement),
    /// A server icon, 44 x 44 with a 12px radius.
    ServerIcon(AnyElement),
    /// An emoji tile, 32 x 32 with an 8px radius.
    Emoji(AnyElement),
}

impl Leading {
    fn draw(self) -> AnyElement {
        let (side, round, child) = match self {
            Self::Avatar(e) => (settings::AVATAR, None, e),
            Self::Picture(e) => (settings::PICTURE, None, e),
            Self::ServerIcon(e) => (settings::SERVER_ICON, Some(radius::XXL), e),
            Self::Emoji(e) => (settings::EMOJI_TILE, Some(radius::LG), e),
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(side)
            .map_round(round)
            .child(child)
            .into_any_element()
    }
}

trait MapRound: Styled + Sized {
    fn map_round(self, r: Option<Pixels>) -> Self {
        match r {
            Some(r) => self.rounded(r).overflow_hidden(),
            None => self,
        }
    }
}
impl<T: Styled + Sized> MapRound for T {}

/// What a Try again button runs.
pub type RetryHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// What a row says about its own change: nothing, a short "Saved", or that the change failed.
#[derive(Clone)]
pub enum RowStatus {
    Idle,
    /// The change was kept at `since`: the slot shows `label` for about 1.8 s (once per `since`) and says it politely.
    Saved {
        since: Instant,
        label: SharedString,
    },
    /// The change was not kept: `message` replaces the hint in `--danger`, with a "Try again" button named `retry_label`.
    Failed {
        message: SharedString,
        retry_label: SharedString,
        on_retry: RetryHandler,
    },
}

/// Where a row sits in a group of consecutive rows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GroupPosition {
    #[default]
    Only,
    First,
    Middle,
    Last,
}

impl GroupPosition {
    /// The row's minimum height: 58 alone, 57 at either end of a group, 56 between.
    pub fn min_height(self) -> f32 {
        match self {
            Self::Only => 58.0,
            Self::First | Self::Last => 57.0,
            Self::Middle => 56.0,
        }
    }

    /// Whether the row draws its bottom edge (a row with another below it leaves it to that row's top edge).
    pub fn bottom_edge(self) -> bool {
        matches!(self, Self::Only | Self::Last)
    }

    /// Positions of `n` consecutive rows.
    pub fn of(index: usize, n: usize) -> Self {
        match (index, n) {
            (_, 0 | 1) => Self::Only,
            (0, _) => Self::First,
            (i, n) if i + 1 == n => Self::Last,
            _ => Self::Middle,
        }
    }
}

type SelectHandler = std::rc::Rc<dyn Fn(&str, &mut Window, &mut App) + 'static>;

struct RowMenu {
    label: SharedString,
    items: Vec<MenuItem>,
    button_label: Option<SharedString>,
    on_select: SelectHandler,
}

struct Memory {
    open: bool,
    at: Option<Point<Pixels>>,
    focus: gpui::FocusHandle,
    /// Where the `⋯` button was last laid out (its menu's anchor).
    more: Option<gpui::Bounds<Pixels>>,
}

type CloseHook = std::rc::Rc<dyn Fn(&mut Window, &mut App) + 'static>;
type OpenHook = std::rc::Rc<dyn Fn(Point<Pixels>, &mut Window, &mut App) + 'static>;

#[derive(IntoElement)]
pub struct SettingsRow {
    id: ElementId,
    label: SharedString,
    hint: Option<SharedString>,
    tag: Option<SharedString>,
    tag_tone: TagTone,
    layout: Layout,
    position: Option<GroupPosition>,
    leading: Option<Leading>,
    status: RowStatus,
    reason: Option<SharedString>,
    menu: Option<RowMenu>,
    menu_opened: Option<OpenHook>,
    menu_closed: Option<CloseHook>,
    /// Tags after the first (`tag`), each with its tone.
    more_tags: Vec<(SharedString, TagTone)>,
    hint_width: Option<f32>,
    dot: Option<gpui::Hsla>,
    full_measure: bool,
    ring: bool,
    control: Vec<AnyElement>,
}

impl SettingsRow {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            hint: None,
            tag: None,
            tag_tone: TagTone::Accent,
            layout: Layout::Inline,
            position: None,
            leading: None,
            status: RowStatus::Idle,
            reason: None,
            menu: None,
            menu_opened: None,
            menu_closed: None,
            more_tags: Vec::new(),
            hint_width: None,
            dot: None,
            full_measure: false,
            ring: false,
            control: Vec::new(),
        }
    }

    pub fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// The measure the hint wraps at, when the text column is narrower than the hint's 60ch (a wide control beside it,
    /// `max-width: none` sections): the host knows the column's width from its own layout.
    pub fn hint_width(mut self, width: f32) -> Self {
        self.hint_width = Some(width);
        self
    }

    /// A role's colour dot (9 x 9) before the label, 8 from it, on the label's line (server-06-selfroles.png).
    pub fn dot(mut self, colour: gpui::Hsla) -> Self {
        self.dot = Some(colour);
        self
    }

    /// The row sits in a `data-measure="full"` section (`section[data-measure="full"] .d-settings-row__hint { max-width:
    /// none }`): its hint wraps at the text column's laid-out width, not at 60ch.
    pub fn full_measure(mut self) -> Self {
        self.full_measure = true;
        self
    }

    /// Search opened this row (README §8): the 2px `--accent` focus ring around it while `true`. The host keeps it on for
    /// 1.2 s and never sets it under reduced motion; the ring is drawn inside the row's box, so a card's clipping never
    /// hides it.
    pub fn ring(mut self, ring: bool) -> Self {
        self.ring = ring;
        self
    }

    /// A small chip after the label, on the label line; it leads the row's description, so it is said with the row.
    pub fn tag(mut self, tag: impl Into<SharedString>) -> Self {
        self.tag = Some(tag.into());
        self
    }

    /// The tag's tone (METRICS.md, Tag); Accent unless set. The legacy shell keeps its own accent chip.
    pub fn tag_tone(mut self, tone: TagTone) -> Self {
        self.tag_tone = tone;
        self
    }

    pub fn layout(mut self, layout: Layout) -> Self {
        self.layout = layout;
        self
    }

    /// The old bordered shell (Task 21 removes it): the row draws its own edges and takes the old metrics. Without it the
    /// row is the redesign's, borderless, for a card.
    pub fn position(mut self, position: GroupPosition) -> Self {
        self.position = Some(position);
        self
    }

    /// A picture before the text.
    pub fn leading(mut self, leading: Leading) -> Self {
        self.leading = Some(leading);
        self
    }

    /// The row's status: the Saved slot beside the control, or the failed state under the label.
    pub fn status(mut self, status: RowStatus) -> Self {
        self.status = status;
        self
    }

    /// "Off with a reason": the hint is replaced by `text` in `--warn`.
    pub fn reason(mut self, text: SharedString) -> Self {
        self.reason = Some(text);
        self
    }

    /// The row's context menu: a visible `⋯` button (30 x 30, named `button_label`, else the row's label) and the context
    /// menu of a right click, Shift+F10 or the Menu key.
    pub fn menu(
        mut self,
        label: impl Into<SharedString>,
        items: Vec<MenuItem>,
        button_label: Option<&str>,
        on_select: impl Fn(&str, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.menu = Some(RowMenu {
            label: label.into(),
            items,
            button_label: button_label.map(|l| SharedString::from(l.to_owned())),
            on_select: std::rc::Rc::new(on_select),
        });
        self
    }
}

impl SettingsRow {
    /// Called as the row's menu closes, after a choice's own handler (Escape, a click outside, or a choice).
    pub fn on_menu_close(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.menu_closed = Some(std::rc::Rc::new(f));
        self
    }

    /// One more tag after the label's first (an "Owner" and a "You" on one member).
    pub fn also_tag(mut self, tag: impl Into<SharedString>, tone: TagTone) -> Self {
        self.more_tags.push((tag.into(), tone));
        self
    }

    /// Called as the row's menu opens, with where it opens: the pointer for a right click, else under the `⋯` button.
    /// The focus is still on what opened it (the `⋯` button or the row), so a dialog the menu opens can go back to it.
    pub fn on_menu_open(
        mut self,
        f: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.menu_opened = Some(std::rc::Rc::new(f));
        self
    }
}

impl ParentElement for SettingsRow {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.control.extend(elements);
    }
}

/// A tag tone's name in debug selectors (`settings-row-<id>-tag-<tone>`).
fn tone_name(tone: TagTone) -> &'static str {
    match tone {
        TagTone::Neutral => "neutral",
        TagTone::Accent => "accent",
        TagTone::Ok => "ok",
        TagTone::Danger => "danger",
        TagTone::Warn => "warn",
    }
}

/// The search ring's width: the focus ring's 2px (METRICS.md "Focus ring").
pub const RING_WIDTH: f32 = 2.0;

/// `max-width: 60ch` at the hint's 11px mono advance.
fn hint_width() -> f32 {
    60.0 * f32::from(text::XS) * crate::text::MONO_ADVANCE
}

impl RenderOnce for SettingsRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let legacy = self.position.is_some();
        let position = self.position.unwrap_or_default();
        let stacked = self.layout == Layout::Stacked;
        let action_only = self.layout == Layout::ActionOnly;
        let tight = self.layout == Layout::Tight;
        let memory = window.use_keyed_state((self.id.clone(), "row"), cx, |_, cx| Memory {
            open: false,
            at: None,
            focus: cx.focus_handle().tab_stop(true),
            more: None,
        });

        // What the row says under its label: a failed change, else its reason, else its hint.
        let failed = match &self.status {
            RowStatus::Failed { message, .. } => Some(message.clone()),
            _ => None,
        };
        let shown = failed
            .clone()
            .or_else(|| self.reason.clone())
            .or_else(|| self.hint.clone());
        let shown_color = hint_color(failed.is_some(), self.reason.is_some());

        // The row's label and hint (the web's `<span>` and `<p>`): one node, named by the label, described by its tag and
        // the hint ("{tag}. {hint}"), every tag in order ("Owner. You. {hint}").
        let description: Option<SharedString> = {
            let parts: Vec<SharedString> = self
                .tag
                .iter()
                .cloned()
                .chain(self.more_tags.iter().map(|(t, _)| t.clone()))
                .chain(shown.iter().cloned())
                .collect();
            (!parts.is_empty()).then(|| parts.join(". ").into())
        };
        let label_lh = if legacy {
            line_height(text::SM, 1.4)
        } else {
            line_height(text::SM, 1.6)
        };
        let mut text_col = div()
            .id((self.id.clone(), "text"))
            .debug_selector({
                let selector = format!("settings-row-{}-text", self.id);
                move || selector.clone()
            })
            .a11y(Role::Label, self.label.clone())
            .when_some(description, |d, text| d.aria_description(text))
            .flex()
            .flex_col()
            .min_w_0();
        if !stacked {
            text_col = text_col
                .flex_1()
                .min_w(px(if legacy { 220.0 } else { 0.0 }));
        }
        let label_weight = self.layout.label_weight();
        let label_line = line(self.label.clone(), text::SM, label_lh, color::FG)
            .weight(label_weight)
            .probe(format!("settings-row-{}-label", self.id));
        let mut label = div().flex().items_center().gap(px(8.0));
        if let Some(c) = self.dot {
            // The dot, then the name in a box of its own (the tests' `settings-row-<id>-label`).
            let dot = format!("settings-row-{}-dot", self.id);
            let name = format!("settings-row-{}-label", self.id);
            label = label
                .child(
                    div()
                        .debug_selector(move || dot.clone())
                        .flex_none()
                        .size(settings::ROLE_DOT)
                        .rounded(radius::PILL)
                        .bg(c),
                )
                .child(div().debug_selector(move || name.clone()).child(label_line));
        } else {
            label = label.child(label_line);
        }
        if let Some(tag) = &self.tag {
            label = label.child(if legacy {
                div()
                    .px(px(5.0))
                    .rounded(radius::TAG)
                    .bg(color::ACCENT_TAG)
                    .child(
                        line(
                            tag.to_uppercase(),
                            text::CHIP,
                            line_height(text::CHIP, 1.4),
                            color::ACCENT_2,
                        )
                        .weight(font::WEIGHT_LABEL)
                        .tracking(0.06),
                    )
                    .into_any_element()
            } else {
                let tagged = format!("settings-row-{}-tag", self.id);
                let toned = format!("{tagged}-{}", tone_name(self.tag_tone));
                div()
                    .flex_none()
                    .debug_selector(move || tagged.clone())
                    .child(
                        div()
                            .debug_selector(move || toned.clone())
                            .child(SettingsTag::new(
                                (self.id.clone(), "tag"),
                                tag.clone(),
                                self.tag_tone,
                            )),
                    )
                    .into_any_element()
            });
        }
        for (i, (tag, tone)) in self.more_tags.iter().enumerate() {
            let tagged = format!("settings-row-{}-tag{}-{}", self.id, i + 2, tone_name(*tone));
            label = label.child(
                div()
                    .flex_none()
                    .debug_selector(move || tagged.clone())
                    .child(SettingsTag::new(
                        ElementId::from(SharedString::from(format!("{}-tag{}", self.id, i + 2))),
                        tag.clone(),
                        *tone,
                    )),
            );
        }
        text_col = text_col.child(label);
        let mut text_h = label_lh;
        let flow = legacy && self.full_measure && self.hint_width.is_none() && failed.is_none();
        let (hint_size, hint_lh) = if legacy {
            (text::XS, line_height(text::XS, 1.4))
        } else {
            (text::BTN, f32::from(settings::HINT_LINE))
        };
        if let Some(hint) = shown.as_ref().filter(|_| flow) {
            text_col = text_col.child(crate::text::flow_paragraph(
                hint.clone(),
                hint_size,
                hint_lh,
                shown_color,
            ));
        } else if let Some(hint) = shown.as_ref().filter(|_| !legacy) {
            // The redesign's hint wraps where the column lays out, never wider than 460, so it cannot run under a
            // control that has squeezed the column.
            text_col = text_col.child(
                div()
                    .mt(settings::HINT_GAP)
                    .w_full()
                    .max_w(px(self.hint_width.unwrap_or(f32::from(settings::HINT_MAX))))
                    .debug_selector({
                        let selector = format!("settings-row-{}-hint", self.id);
                        move || selector.clone()
                    })
                    .child(crate::text::flow_paragraph(
                        hint.clone(),
                        hint_size,
                        hint_lh,
                        shown_color,
                    )),
            );
        } else if let Some(hint) = &shown {
            let measure = self.hint_width.unwrap_or_else(hint_width);
            let lines = paragraph(hint, hint_size, hint_lh, shown_color, measure);
            // Each line at its own fractional top (15.390625 apart), as the web lays them out: GPUI's device-pixel line
            // boxes (15.5) would put the third line a pixel low.
            let block = lines.len() as f32 * hint_lh;
            text_h += block;
            let hint_box = div()
                .relative()
                .w_full()
                .max_w(px(measure))
                .h(px(block))
                .debug_selector({
                    let selector = format!("settings-row-{}-hint", self.id);
                    move || selector.clone()
                })
                .children(
                    lines
                        .into_iter()
                        .enumerate()
                        .map(|(k, l)| l.exact(0.0, k as f32 * hint_lh)),
                );
            text_col = text_col.child(hint_box);
        }
        // The text sizes the row (its fractional line boxes, on Chromium's layout unit; the layout snap puts the row's
        // edges where the web paints them).
        if legacy && (!flow || shown.is_none()) {
            text_col = text_col.h(px(text_h));
        }

        let mut control = div()
            .id((self.id.clone(), "control"))
            .debug_selector({
                let selector = format!("settings-row-{}-control", self.id);
                move || selector.clone()
            })
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(if legacy {
                10.0
            } else {
                f32::from(settings::CONTROL_GAP)
            }))
            .min_w_0();
        control = if stacked && legacy {
            // `.d-settings-row--stacked .d-settings-row__control`: one grid column, `justify-content: flex-end` (the base
            // rule's) keeps the track at its content's width on the row's right, its items at the track's start.
            // A grid track never grows past its row (`minmax(auto, ...)` in a row narrower than its content: the
            // content wraps), so the track is at most the row's width (Task 28, review m9).
            control
                .flex_col()
                .items_start()
                .self_end()
                .gap(px(16.0))
                .max_w(gpui::relative(1.0))
        } else if stacked {
            control.flex_nowrap().w_full()
        } else if action_only {
            control.justify_start()
        } else if legacy {
            control.justify_end().ml_auto()
        } else {
            control.flex_nowrap().justify_end()
        };
        control = control.children(self.control);

        let (open, at, focus) = memory.read_with(cx, |m, _| (m.open, m.at, m.focus.clone()));
        let mut menus: Vec<AnyElement> = Vec::new();
        let set = {
            let memory = memory.clone();
            let hook = self.menu_opened.clone();
            let closed = self.menu_closed.clone();
            move |open: bool, at: Option<Point<Pixels>>, window: &mut Window, cx: &mut App| {
                let more = memory.read(cx).more;
                memory.update(cx, |m, cx| {
                    m.open = open;
                    m.at = at;
                    cx.notify();
                });
                if !open && let Some(closed) = &closed {
                    closed(window, cx);
                }
                if open && let Some(hook) = &hook {
                    let anchor = at
                        .or_else(|| more.map(|b| b.bottom_right()))
                        .unwrap_or_else(|| window.mouse_position());
                    hook(anchor, window, cx);
                }
            }
        };
        if let Some(menu) = &self.menu {
            let on_select = menu.on_select.clone();
            let close = set.clone();
            let more_set = set.clone();
            // The context menu (right click, Shift+F10, the Menu key): no trigger, anchored under the row or at the pointer.
            let mut context = ActionMenu::new(
                (self.id.clone(), "context"),
                menu.label.clone(),
                menu.items.clone(),
            )
            .no_trigger(Some(&focus))
            .priority(super::super::POPOVER_PRIORITY)
            .open(open && at.is_some())
            .on_select({
                let on_select = on_select.clone();
                move |id, window, cx| on_select(id, window, cx)
            })
            .on_open_change(move |open, window, cx| close(open, None, window, cx));
            if let Some(at) = at {
                context = context.at(at);
            }
            menus.push(context.into_any_element());
            // The visible `⋯` button: 30 x 30, named, drawn without a hover; its menu opens 34px under its top, right
            // edges aligned.
            let name = menu
                .button_label
                .clone()
                .unwrap_or_else(|| menu.label.clone());
            control = control.child(
                div()
                    .relative()
                    .debug_selector({
                        let selector = format!("settings-row-{}-more", self.id);
                        move || selector.clone()
                    })
                    .child(
                        ActionMenu::new((self.id.clone(), "more"), name, menu.items.clone())
                            .icon(IconName::Ellipsis)
                            .icon_size(settings::MORE_GLYPH)
                            .trigger_size(settings::ICON_BUTTON)
                            .popup_gap(settings::MENU_TOP - settings::ICON_BUTTON)
                            .priority(super::super::POPOVER_PRIORITY)
                            .open(open && at.is_none())
                            .on_select(move |id, window, cx| on_select(id, window, cx))
                            .on_open_change(move |open, window, cx| {
                                more_set(open, None, window, cx)
                            }),
                    )
                    .child({
                        let memory = memory.clone();
                        canvas(
                            move |b, _, cx| memory.update(cx, |m, _| m.more = Some(b)),
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                    }),
            );
        }

        // The status slot, 8px before the controls: the Saved check, or the failed row's Try again.
        let slot = match self.status {
            RowStatus::Idle => None,
            RowStatus::Saved { since, label } => {
                Some(SavedSlot::new((self.id.clone(), "saved"), since, label).into_any_element())
            }
            RowStatus::Failed {
                retry_label,
                on_retry,
                ..
            } => Some(
                Button::new((self.id.clone(), "retry"), retry_label)
                    .variant(ButtonVariant::Default)
                    .size(ButtonSize::SettingsRow)
                    .on_click(move |_, window, cx| on_retry(window, cx))
                    .into_any_element(),
            ),
        };

        let mut row = div()
            .id(self.id.clone())
            .debug_selector({
                let selector = format!("settings-row-{}", self.id);
                move || selector.clone()
            })
            .relative()
            .flex()
            .w_full()
            .min_w_0();
        if self.ring {
            // Out of the flow (no gap is made for it) and without a hitbox (clicks reach the controls under it).
            let selector = format!("settings-row-{}-ring", self.id);
            let ring = div()
                .debug_selector(move || selector.clone())
                .absolute()
                .inset_0()
                .border(px(RING_WIDTH))
                .border_color(color::ACCENT);
            row = row.child(if legacy {
                match position {
                    GroupPosition::Only => ring.rounded(radius::XL),
                    GroupPosition::First => ring.rounded_t(radius::XL),
                    GroupPosition::Middle => ring,
                    GroupPosition::Last => ring.rounded_b(radius::XL),
                }
            } else {
                ring
            });
        }
        if legacy {
            row = row
                .flex_wrap()
                .gap_x(px(14.0))
                .gap_y(px(10.0))
                .min_h(px(position.min_height()))
                .px(px(16.0))
                .py(px(10.0))
                .border_1()
                .border_color(color::HAIRLINE);
            row = match position {
                GroupPosition::Only => row.rounded(radius::XL),
                GroupPosition::First => row.rounded_t(radius::XL).border_b_0(),
                GroupPosition::Middle => row.border_b_0(),
                GroupPosition::Last => row.rounded_b(radius::XL),
            };
            row = if stacked {
                row.flex_col().gap(px(14.0)).p(px(16.0))
            } else {
                row.items_center()
            };
        } else {
            let (top, right, bottom, left) = match self.layout {
                Layout::Stacked => (
                    settings::STACKED_TOP,
                    settings::ROW_PAD_X,
                    settings::STACKED_BOTTOM,
                    settings::ROW_PAD_X,
                ),
                Layout::Tight => (
                    settings::TIGHT_PAD_Y,
                    settings::TIGHT_PAD_RIGHT,
                    settings::TIGHT_PAD_Y,
                    settings::ROW_PAD_X,
                ),
                Layout::ActionOnly => (
                    settings::ACTION_PAD_Y,
                    settings::ROW_PAD_X,
                    settings::ACTION_PAD_Y,
                    settings::ROW_PAD_X,
                ),
                Layout::Inline => (
                    settings::ROW_PAD_Y,
                    settings::ROW_PAD_X,
                    settings::ROW_PAD_Y,
                    settings::ROW_PAD_X,
                ),
            };
            row = row
                .min_h(if tight {
                    settings::TIGHT_MIN
                } else if action_only {
                    px(0.0)
                } else {
                    settings::ROW_MIN
                })
                .pt(top)
                .pr(right)
                .pb(bottom)
                .pl(left);
            row = if stacked {
                row.flex_col().gap(settings::STACKED_GAP)
            } else {
                row.flex_wrap()
                    .items_center()
                    .gap_x(settings::TEXT_GAP)
                    .gap_y(px(10.0))
            };
        }
        if self.menu.is_some() {
            let key_set = set.clone();
            let mouse_set = set.clone();
            // A row with a menu is one tab stop (Shift+F10 opens it): named by its label.
            row = row
                .a11y(Role::Group, self.label.clone())
                .node_props(|n| n.set_has_popup(gpui::accesskit::HasPopup::Menu))
                .track_focus(&focus)
                .tab_stop(true)
                .focus_visible(|s| s.shadow(focus_ring()))
                .on_key_down(move |event, window, cx| {
                    if opens_context_menu(&event.keystroke) {
                        cx.stop_propagation();
                        key_set(true, None, window, cx);
                    }
                })
                .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                    mouse_set(true, Some(event.position), window, cx);
                });
        }
        if legacy {
            return row.child(text_col).child(control).children(menus);
        }
        // The context menu's host draws nothing and takes no room: out of the flow, so no gap is made for it.
        let menus = div().absolute().top_0().left_0().children(menus);
        if let Some(leading) = self.leading {
            row = row.child(leading.draw());
        }
        if stacked {
            // The status sits on the label line, at the right; the control is full width under them.
            let head = div()
                .flex()
                .items_start()
                .justify_between()
                .gap(settings::TEXT_GAP)
                .w_full()
                .child(text_col.flex_1())
                .children(slot);
            return row.child(head).child(control).child(menus);
        }
        if action_only {
            let mut row = row.child(
                div()
                    .flex()
                    .items_center()
                    .gap(settings::SAVED_GAP)
                    .children(slot)
                    .child(control),
            );
            // The row has no label of its own, but its line (a failure, else a reason, else its hint) is said beside
            // the button, a paragraph a reader reads.
            if let Some(message) = shown.clone() {
                row = row.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .max_w(settings::HINT_MAX)
                        .debug_selector({
                            let selector = format!("settings-row-{}-hint", self.id);
                            move || selector.clone()
                        })
                        .child(crate::a11y::paragraph(
                            message.clone(),
                            crate::text::flow_paragraph(message, hint_size, hint_lh, shown_color),
                        )),
                );
            }
            return row.child(menus);
        }
        let right = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(settings::SAVED_GAP)
            .ml_auto()
            .children(slot)
            .child(control);
        row.child(text_col).child(right).child(menus)
    }
}

#[allow(dead_code)]
const _: f32 = LABEL_TRACKING;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_group_of_n_rows_is_56n_plus_2_tall() {
        for n in 1..6 {
            let total: f32 = (0..n).map(|i| GroupPosition::of(i, n).min_height()).sum();
            assert_eq!(total, 56.0 * n as f32 + 2.0, "n = {n}");
        }
    }

    #[test]
    fn a_failed_change_is_danger_a_reason_warn_and_a_hint_fg_2() {
        assert_eq!(hint_color(true, true), color::DANGER);
        assert_eq!(hint_color(false, true), color::WARN);
        assert_eq!(hint_color(false, false), color::FG_2);
    }

    #[test]
    fn a_tight_row_has_a_regular_label() {
        assert_eq!(Layout::Tight.label_weight(), font::WEIGHT_BODY);
        assert_eq!(Layout::Inline.label_weight(), font::WEIGHT_LABEL);
    }

    #[test]
    fn only_the_last_row_closes_a_group() {
        assert!(GroupPosition::Only.bottom_edge() && GroupPosition::Last.bottom_edge());
        assert!(!GroupPosition::First.bottom_edge() && !GroupPosition::Middle.bottom_edge());
    }

    #[test]
    fn the_hint_measure_is_sixty_characters() {
        assert!((hint_width() - 396.0).abs() < 0.01);
    }
}
