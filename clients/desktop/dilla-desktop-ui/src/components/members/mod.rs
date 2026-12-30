//! Task 14's components (`components/members/`): the member list (packages/ui MemberList, Signal §5.7), the profile card
//! (ProfileCard) and the role chip. They draw plain data handed in by the members screen; every gate (which actions a
//! card offers) is decided by the client's `features::members::menu_for` before it reaches here.

pub mod role_editor;

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, BoxShadow, ClickEvent, Div, ElementId, FocusHandle, Hsla,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, ParentElement,
    Pixels, Point, RenderOnce, Rgba, SharedString, StatefulInteractiveElement, Styled, Window, div,
    point, px, rgb,
};

use crate::a11y::{Accessible, Role};
use crate::components::avatar::{
    Animate, Avatar, AvatarPicture, AvatarShape, AvatarSize, Presence, colour_of,
};
use crate::components::dialog::{TrapNext, TrapPrevious, trap_tab};
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::ledge::LedgeKind;
use crate::metrics::{Density, LABEL_TRACKING, LABEL_TRACKING_WIDE, OPACITY_MUTED};
use crate::roving::{Roving, opens_context_menu};
use crate::text::{flow_paragraph, line, line_height};
use crate::tokens::{color, font, layout, motion, radius, text};

/// What a group of the list is (MemberList.tsx `kind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupKind {
    Role,
    Online,
    Offline,
    Bots,
    /// Whose presence is not known: drawn without a heading.
    Unknown,
}

/// One row (MemberList.tsx `MemberListMember`).
#[derive(Clone, Debug)]
pub struct ListMember {
    /// The member's id, handed to the callbacks (the row's element id is `member-<name>`, as a channel row's is its name).
    pub id: SharedString,
    pub name: SharedString,
    pub is_owner: bool,
    pub is_bot: bool,
    /// The line under the name: a custom status, where they are in voice, or the presence word.
    pub status: SharedString,
    /// The top coloured role's 0xRRGGBB, when it has one.
    pub color: Option<u32>,
    /// `None`: not known, and no dot is drawn.
    pub presence: Option<Presence>,
    /// The member's profile picture, once decoded (a Bot has none).
    pub picture: Option<AvatarPicture>,
}

/// One section (MemberList.tsx `MemberListGroup`).
#[derive(Clone, Debug)]
pub struct ListGroup {
    pub id: SharedString,
    pub kind: GroupKind,
    /// The section's raw name; the heading reads `{title} — {n}`.
    pub title: SharedString,
    pub color: Option<u32>,
    pub members: Vec<ListMember>,
}

/// The sRGB relative luminance of 0xRRGGBB (WCAG).
fn luminance(c: Rgba) -> f32 {
    let lin = |v: f32| {
        if v <= 0.040_45 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
}

fn contrast(a: Rgba, b: Rgba) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// `roleNameColor`: the role colour as drawn on a name or a heading, when it keeps 4.5:1 against both surfaces a row
/// sits on (`--surface` and `--surface-2`) after `opacity` (an offline row's dimming); else `None` (the text token).
pub fn role_tint(colour: Option<u32>, opacity: f32) -> Option<Hsla> {
    let colour = colour.filter(|c| *c != 0)?;
    let c = rgb(colour);
    let over = |bg: Hsla| {
        let bg = Rgba::from(bg);
        let painted = Rgba {
            r: c.r * opacity + bg.r * (1.0 - opacity),
            g: c.g * opacity + bg.g * (1.0 - opacity),
            b: c.b * opacity + bg.b * (1.0 - opacity),
            a: 1.0,
        };
        contrast(painted, bg)
    };
    (over(color::SURFACE) >= 4.5 && over(color::SURFACE_2) >= 4.5).then(|| c.into())
}

/// MemberList.css `.d-member-list__group[data-kind="offline"] .d-member-list__avatar { filter: grayscale(0.7) }`.
pub const OFFLINE_GRAYSCALE: f32 = 0.7;
/// The free room above a member row's avatar that its ledge reports (the row's own padding).
const MEMBER_AVATAR_ROOM: f32 = 6.0;

/// CSS `grayscale(amount)` (Filter Effects: the luminance matrix) applied to `c`.
pub fn grayscale(c: Hsla, amount: f32) -> Hsla {
    let c = Rgba::from(c);
    let s = 1. - amount.clamp(0., 1.);
    let r = (0.2126 + 0.7874 * s) * c.r + (0.7152 - 0.7152 * s) * c.g + (0.0722 - 0.0722 * s) * c.b;
    let g = (0.2126 - 0.2126 * s) * c.r + (0.7152 + 0.2848 * s) * c.g + (0.0722 - 0.0722 * s) * c.b;
    let b = (0.2126 - 0.2126 * s) * c.r + (0.7152 - 0.7152 * s) * c.g + (0.0722 + 0.9278 * s) * c.b;
    Rgba { r, g, b, a: c.a }.into()
}

/// The picture a member row draws: an offline row's is desaturated like its fill (`filter: grayscale(0.7)`), an online
/// row's is as it is.
pub fn row_picture(
    picture: Option<&super::avatar::AvatarPicture>,
    offline: bool,
) -> Option<super::avatar::AvatarPicture> {
    picture.map(|p| if offline { p.offline() } else { p.clone() })
}

type OnId = Rc<dyn Fn(&str, &mut Window, &mut App)>;
/// A row's open: its member's id, and the row's laid-out bounds when the keyboard opened it (`None` for a click, which
/// has the pointer).
type OnOpen = Rc<dyn Fn(&str, Option<Bounds<Pixels>>, &mut Window, &mut App)>;
type OnMenu = Rc<dyn Fn(&str, Point<Pixels>, &mut Window, &mut App)>;
type OnClose = Rc<dyn Fn(&mut Window, &mut App)>;
/// Draws an extra child into the element named by its id (the app's automation bounds probe).
pub type Probe = Rc<dyn Fn(&str) -> AnyElement>;

/// The members of a server (Signal §5.7): an optional 44px head ("Members" and a close ×), then one section per
/// non-empty group, each a heading in the role colour with a 3×10 bar and "— n", then 44px rows. A click opens the
/// member's card (`on_open`), a right-click the person menu (`on_menu`).
#[derive(IntoElement)]
pub struct MemberList {
    id: ElementId,
    label: Option<SharedString>,
    close_label: Option<SharedString>,
    groups: Vec<ListGroup>,
    loading: bool,
    loading_label: SharedString,
    instead: Option<AnyElement>,
    empty_label: SharedString,
    bot_label: SharedString,
    open_id: Option<SharedString>,
    on_open: Option<OnOpen>,
    on_menu: Option<OnMenu>,
    on_close: Option<OnClose>,
    probe: Option<Probe>,
    in_section: bool,
    open_row: Option<Rc<Cell<Option<Bounds<Pixels>>>>>,
}

impl MemberList {
    pub fn new(id: impl Into<ElementId>, groups: Vec<ListGroup>) -> Self {
        Self {
            id: id.into(),
            label: None,
            close_label: None,
            groups,
            loading: false,
            loading_label: SharedString::default(),
            instead: None,
            empty_label: SharedString::default(),
            bot_label: "bot".into(),
            open_id: None,
            on_open: None,
            on_menu: None,
            on_close: None,
            probe: None,
            in_section: false,
            open_row: None,
        }
    }

    /// The list drawn in a settings section (Server settings -> Members): `.dw-settings-section h3 { margin: 0 }` takes the
    /// group headings' 10px/4px margins away.
    pub fn in_settings_section(mut self) -> Self {
        self.in_section = true;
        self
    }

    /// The 44px head, with its close × when `close_label` is given.
    pub fn head(
        mut self,
        label: impl Into<SharedString>,
        close_label: Option<SharedString>,
    ) -> Self {
        self.label = Some(label.into());
        self.close_label = close_label;
        self
    }

    pub fn loading(mut self, loading: bool, label: impl Into<SharedString>) -> Self {
        self.loading = loading;
        self.loading_label = label.into();
        self
    }

    /// What stands where the members would, under the head: that they could not be read.
    pub fn instead(mut self, of_the_list: Option<AnyElement>) -> Self {
        self.instead = of_the_list;
        self
    }

    pub fn empty_label(mut self, label: impl Into<SharedString>) -> Self {
        self.empty_label = label.into();
        self
    }

    pub fn bot_label(mut self, label: impl Into<SharedString>) -> Self {
        self.bot_label = label.into();
        self
    }

    /// The member whose card is open: its row keeps the hover fill.
    pub fn open_id(mut self, id: Option<SharedString>) -> Self {
        self.open_id = id;
        self
    }

    pub fn on_open(mut self, f: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_open = Some(Rc::new(move |id, _, window, cx| f(id, window, cx)));
        self
    }

    /// [`MemberList::on_open`], told where the row is when the keyboard opened it (Enter on the row): the card goes
    /// beside the row then, not at a pointer that may be anywhere (final review R4b).
    pub fn on_open_from(
        mut self,
        f: impl Fn(&str, Option<Bounds<Pixels>>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open = Some(Rc::new(f));
        self
    }

    /// Where the open member's row was last laid out: a press on it is the row's own (it toggles the card), not a press
    /// outside the card (ProfileCard.tsx skips `anchor.contains(target)`).
    pub fn open_row_bounds(mut self, cell: Rc<Cell<Option<Bounds<Pixels>>>>) -> Self {
        self.open_row = Some(cell);
        self
    }

    pub fn on_menu(
        mut self,
        f: impl Fn(&str, Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_menu = Some(Rc::new(f));
        self
    }

    pub fn on_close(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(f));
        self
    }

    /// Draws `probe(element id)` into each row and the close ×, so the app's automation can find them.
    pub fn probe(mut self, probe: Probe) -> Self {
        self.probe = Some(probe);
        self
    }
}

fn row(
    m: &ListMember,
    kind: GroupKind,
    bot_label: &SharedString,
    on_open: Option<OnOpen>,
    on_menu: Option<OnMenu>,
    probe: Option<&Probe>,
    focus: RowFocus,
) -> AnyElement {
    let dim = kind == GroupKind::Offline;
    let tint = role_tint(m.color, if dim { OPACITY_MUTED } else { 1.0 });
    let mut line1 = div().flex().items_center().gap(px(5.)).min_w_0().child(
        div().flex_initial().min_w_0().flex().child(
            line(
                m.name.clone(),
                text::SM,
                line_height(text::SM, 1.3),
                tint.unwrap_or(color::FG),
            )
            .ellipsis(),
        ),
    );
    if m.is_owner {
        line1 = line1.child(Icon::new(IconName::Crown).size(px(11.)).color(color::WARN));
    }
    if m.is_bot {
        line1 = line1.child(
            div()
                .flex_none()
                .px(px(4.))
                .h(px(15.))
                .flex()
                .items_center()
                .rounded(radius::TAG)
                .bg(color::ACCENT_CHIP)
                .child(
                    line(bot_label.to_uppercase(), text::BADGE, 15.0, color::ACCENT_2)
                        .weight(font::WEIGHT_DISPLAY)
                        .tracking(LABEL_TRACKING),
                ),
        );
    }
    if dim {
        line1 = line1.opacity(OPACITY_MUTED);
    }
    let mut words = div().flex().flex_col().flex_1().min_w_0().child(line1);
    if !m.status.is_empty() {
        words = words.child(
            line(
                m.status.clone(),
                text::META,
                line_height(text::META, 1.3),
                color::FG_3,
            )
            .ellipsis(),
        );
    }
    // The row's accessible name: the person, then their status (what the row shows under the name).
    let row_name = if m.status.is_empty() {
        m.name.to_string()
    } else {
        format!("{}, {}", m.name, m.status)
    };
    let id: SharedString = format!("member-{}", m.name).into();
    let (open_id, menu_id, key_id) = (m.id.clone(), m.id.clone(), m.id.clone());
    let on_open_key = on_open.clone();
    // The row's painted bounds, for a menu the keyboard opens under it.
    let laid_out: Rc<std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>> = Rc::default();
    let record = laid_out.clone();
    let open_row = focus.open_row.clone().filter(|_| focus.open);
    let selector = format!("member-row-{}", m.id);
    div()
        .child(
            gpui::canvas(
                move |b, _, _| {
                    record.set(Some(b));
                    if let Some(cell) = &open_row {
                        cell.set(Some(b));
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        .id(id.clone())
        .debug_selector(move || selector)
        .a11y(Role::Button, row_name)
        .aria_expanded(focus.open)
        .h(layout::ROW_H_2)
        .px(px(8.))
        .flex()
        .items_center()
        .gap(px(10.))
        .rounded(radius::MD)
        .when_open(focus.open)
        .hover(|s| s.bg(color::HOVER))
        .cursor_pointer()
        .child({
            let avatar = Avatar::new(SharedString::from(format!("{id}-avatar")), m.name.clone())
                .size(AvatarSize::Member)
                .ledge(LedgeKind::MemberAvatar, px(MEMBER_AVATAR_ROOM))
                .shape(if m.is_bot {
                    AvatarShape::Bot
                } else {
                    AvatarShape::Circle
                })
                .presence(m.presence)
                .picture(row_picture(m.picture.as_ref(), dim));
            // MemberList.css: an offline row's avatar is desaturated, `filter: grayscale(0.7)`.
            if dim && !m.is_bot {
                let (h, s, l) = colour_of(&m.name);
                avatar.fill(grayscale(
                    gpui::hsla(
                        f32::from(h) / 360.,
                        f32::from(s) / 100.,
                        f32::from(l) / 100.,
                        1.,
                    ),
                    OFFLINE_GRAYSCALE,
                ))
            } else {
                avatar
            }
        })
        .child(words)
        .relative()
        .children(probe.map(|p| p(&id)))
        .on_click(move |_: &ClickEvent, window, cx| {
            if let Some(f) = &on_open {
                f(&open_id, None, window, cx);
            }
        })
        .on_mouse_down(MouseButton::Right, {
            let on_menu = on_menu.clone();
            let menu_id = menu_id.clone();
            move |e: &MouseDownEvent, window, cx| {
                if let Some(f) = &on_menu {
                    f(&menu_id, e.position, window, cx);
                }
            }
        })
        // The list is one tab stop (useRovingFocus): Up and Down step, Home and End jump; Enter opens the card and
        // Shift+F10 or the Menu key the person menu, under the row at its left edge. Enter is handled here and stops
        // propagation, so the key-up does not click the row again (the vendored GPUI's activation patch).
        .track_focus(&focus.handles[focus.index].clone().tab_stop(focus.stop))
        .focus_visible(|s| s.shadow(crate::metrics::focus_ring()))
        .on_key_down(move |e: &KeyDownEvent, window, cx| {
            let key = &e.keystroke;
            if let Some(next) = Roving::List.next(key, focus.index, focus.handles.len()) {
                window.focus(&focus.handles[next], cx);
                cx.stop_propagation();
            } else if opens_context_menu(key) {
                // From the keyboard the person menu opens under the row, at its left edge (MemberCardHost.tsx anchors it
                // to the row; the menu keeps itself inside the window).
                if let Some(f) = &on_menu {
                    let at = laid_out
                        .get()
                        .map_or_else(|| window.mouse_position(), |b| b.bottom_left());
                    f(&menu_id, at, window, cx);
                }
                cx.stop_propagation();
            } else if key.key == "enter" && !key.modifiers.modified() {
                if let Some(f) = &on_open_key {
                    f(&key_id, laid_out.get(), window, cx);
                }
                cx.stop_propagation();
            }
        })
        .into_any_element()
}

/// One row's place in the list's single tab stop.
#[derive(Clone)]
struct RowFocus {
    handles: Rc<Vec<FocusHandle>>,
    index: usize,
    /// This row is the list's tab stop.
    stop: bool,
    /// Its member's card is open: the row keeps the hover fill.
    open: bool,
    /// Where the open row records its bounds ([`MemberList::open_row_bounds`]).
    open_row: Option<Rc<Cell<Option<Bounds<Pixels>>>>>,
}

trait OpenFill {
    fn when_open(self, open: bool) -> Self;
}

impl OpenFill for gpui::Stateful<gpui::Div> {
    fn when_open(self, open: bool) -> Self {
        if open { self.bg(color::HOVER) } else { self }
    }
}

impl RenderOnce for MemberList {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // Every row of every group, in order: one handle each, and one tab stop (the focused row, else the open one,
        // else the first).
        let order: Vec<SharedString> = self
            .groups
            .iter()
            .flat_map(|g| g.members.iter().map(|m| m.id.clone()))
            .collect();
        let handles = Rc::new(crate::roving::focus_handles(
            (self.id.clone(), "rows"),
            order.len(),
            window,
            cx,
        ));
        let focused = handles.iter().position(|h| h.is_focused(window));
        let open = self
            .open_id
            .as_ref()
            .and_then(|id| order.iter().position(|o| o == id));
        let stop = Roving::stop(focused, open, order.len());
        let mut next_row = 0usize;
        let mut root = div().id(self.id).flex().flex_col().min_w_0();
        if let Some(label) = self.label {
            let mut bar = div()
                .flex_none()
                .h(layout::BAR)
                .pl(px(16.))
                .pr(px(8.))
                .flex()
                .items_center()
                .border_b_1()
                .border_color(color::HAIRLINE)
                .child(
                    div().flex_1().min_w_0().flex().child(
                        line(
                            label,
                            text::UI,
                            crate::text::root_line_height(text::UI),
                            color::FG,
                        )
                        .weight(font::WEIGHT_DISPLAY)
                        .ellipsis(),
                    ),
                );
            if let (Some(close_label), Some(on_close)) = (self.close_label, self.on_close.clone()) {
                bar = bar.child(
                    div()
                        .id("members-close")
                        .a11y(Role::Button, close_label)
                        .tab_index(0)
                        .focus_visible(|s| s.shadow(crate::metrics::focus_ring()))
                        .size(px(32.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(radius::MD)
                        .hover(|s| s.bg(color::HOVER))
                        .cursor_pointer()
                        .child(Icon::new(IconName::X).size(px(15.)).color(color::FG_2))
                        .on_click(move |_: &ClickEvent, window, cx| on_close(window, cx))
                        .relative()
                        .children(self.probe.as_ref().map(|p| p("members-close"))),
                );
            }
            root = root.child(bar);
        }
        let note = |s: SharedString| {
            div().px(px(8.)).py(px(10.)).child(line(
                s,
                text::UI,
                crate::text::root_line_height(text::UI),
                color::FG_3,
            ))
        };
        let shown: Vec<&ListGroup> = self
            .groups
            .iter()
            .filter(|g| !g.members.is_empty())
            .collect();
        let mut body = div().id("members-body").p(px(8.)).flex().flex_col();
        if let Some(instead) = self.instead {
            body = body.child(instead);
        } else if self.loading {
            body = body.child(note(self.loading_label));
        } else if shown.is_empty() {
            body = body.child(note(self.empty_label));
        } else {
            for g in shown {
                let tint = if g.kind == GroupKind::Role {
                    role_tint(g.color, 1.0)
                } else {
                    None
                };
                let mut heading = div()
                    .mt(px(if self.in_section { 0. } else { 10. }))
                    .mb(px(if self.in_section { 0. } else { 4. }))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(6.));
                if let Some(t) = tint {
                    heading =
                        heading.child(div().flex_none().w(px(3.)).h(px(10.)).rounded(px(2.)).bg(t));
                }
                heading = heading.child(
                    line(
                        format!("{} — {}", g.title, g.members.len()).to_uppercase(),
                        text::MICRO,
                        // MemberList.css sets the heading no line height: the root's `--line-height`.
                        line_height(text::MICRO, Density::of(window, cx).line_height()),
                        tint.unwrap_or(color::FG_3),
                    )
                    .weight(font::WEIGHT_LABEL)
                    .tracking(LABEL_TRACKING_WIDE),
                );
                let mut rows = Vec::with_capacity(g.members.len());
                for m in &g.members {
                    let index = next_row;
                    next_row += 1;
                    rows.push(row(
                        m,
                        g.kind,
                        &self.bot_label,
                        self.on_open.clone(),
                        self.on_menu.clone(),
                        self.probe.as_ref(),
                        RowFocus {
                            handles: handles.clone(),
                            index,
                            stop: index == stop,
                            open: self.open_id.as_ref() == Some(&m.id),
                            open_row: self.open_row.clone(),
                        },
                    ));
                }
                if g.kind == GroupKind::Unknown {
                    body = body.child(div().mt(px(10.)).flex().flex_col().children(rows));
                    continue;
                }
                body = body.child(
                    div()
                        .id(SharedString::from(format!("members-group-{}", g.id)))
                        .a11y(Role::Group, format!("{} — {}", g.title, g.members.len()))
                        .flex()
                        .flex_col()
                        .child(heading)
                        .children(rows),
                );
            }
        }
        root.child(body)
    }
}

/// A role chip of the profile card: 2px 8px, 4px corners in the `--control-edge-field` line, 10.5px `--fg-chip`, a 6px
/// dot in the role's colour (`--fg-2` without one).
pub fn role_chip(name: impl Into<SharedString>, colour: u32) -> AnyElement {
    let dot = if colour == 0 {
        color::FG_2
    } else {
        rgb(colour).into()
    };
    div()
        .flex()
        .items_center()
        .gap(px(5.))
        .px(px(8.))
        .py(px(2.))
        .border_1()
        .border_color(color::CONTROL_EDGE_FIELD)
        .rounded(radius::SM)
        .child(div().size(px(6.)).flex_none().rounded(radius::PILL).bg(dot))
        .child(line(
            name,
            text::META,
            crate::text::root_line_height(text::META),
            color::FG_CHIP,
        ))
        .into_any_element()
}

/// One glyph action of the card (34px, `--r-seg`, the `--control-edge-field` line).
#[derive(Clone, Debug)]
pub struct CardAction {
    /// Stable: `profile-action-<id>`.
    pub id: SharedString,
    pub label: SharedString,
    pub icon: IconName,
    pub danger: bool,
}

/// `--shadow-profile`: `0 24px 60px rgba(0,0,0,0.6)`.
fn shadow_profile() -> Vec<BoxShadow> {
    crate::metrics::css_shadow(gpui::hsla(0., 0., 0., 0.6), 24.0, 60.0)
}

/// The key context of an open profile card: Tab and Shift+Tab stay inside it ([`TrapNext`], [`TrapPrevious`], bound by
/// the members area), as ProfileCard.tsx's Tab trap. Not the dialog's overlay context: the card is no modal, so push to
/// talk and the window's keys go on working under it.
pub const CARD_CONTEXT: &str = "ProfileCard";

/// The card's 56px band in the person's hue (ProfileCard.css `.d-profile-card__band`). GPUI clips a child to its parent's
/// square bounds, never to its rounded corners, so the band rounds its own top corners to the card's inner radius (the
/// card's 12px less its 1px edge, the padding box CSS clips to): no square of band shows outside the round edge.
pub fn band(hue: f32, saturation: f32) -> Div {
    div()
        .h(px(56.))
        .rounded_t(space::CARD_INNER_R)
        .bg(gpui::linear_gradient(
            135.,
            gpui::linear_color_stop(gpui::hsla(hue, saturation, 0.30, 1.), 0.),
            gpui::linear_color_stop(gpui::hsla(hue, saturation, 0.16, 1.), 1.),
        ))
}

/// The avatar's 4px `--surface-2` ring (ProfileCard.css: a `box-shadow` on the `.d-avatar` itself), so it follows the
/// avatar's shape: a circle, or a Bot's rounded square.
pub fn ring(is_bot: bool) -> Div {
    div()
        .rounded(if is_bot {
            AvatarSize::Card.bot_radius()
        } else {
            radius::PILL
        })
        .shadow(vec![BoxShadow {
            color: color::SURFACE_2,
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(4.),
            inset: false,
        }])
}

/// The profile card (Signal §5.7): 300px, `--surface-2` in the `--control-edge-field` line, 12px corners; the 56px band
/// in the person's hue, the 56px avatar over it, the name (15px 700, wrapping) with the crown, the status line, the bio
/// (at most 8rem, then it scrolls), the role chips, then Message and the glyph actions. It is at most the window's height
/// less 16px, and scrolls past it.
///
/// With [`ProfileCard::focus`] its buttons are tab stops and Tab stays inside; with [`ProfileCard::on_close`] Escape closes
/// it and the keyboard's close × is drawn, seen only while it has the keyboard focus (ProfileCard.css `__close`).
#[derive(IntoElement)]
pub struct ProfileCard {
    id: ElementId,
    name: SharedString,
    sub: SharedString,
    bio: SharedString,
    is_owner: bool,
    is_bot: bool,
    client: Option<SharedString>,
    hue: u16,
    roles: Vec<(SharedString, u32)>,
    message: Option<SharedString>,
    actions: Vec<CardAction>,
    on_action: Option<OnId>,
    on_close: Option<(SharedString, OnClose)>,
    focus: Option<(FocusHandle, Vec<FocusHandle>)>,
    picture: Option<AvatarPicture>,
}

impl ProfileCard {
    /// `sub` is the line under the name (`@username · status`).
    pub fn new(
        id: impl Into<ElementId>,
        name: impl Into<SharedString>,
        sub: impl Into<SharedString>,
        hue: u16,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            sub: sub.into(),
            bio: SharedString::default(),
            is_owner: false,
            is_bot: false,
            client: None,
            hue,
            roles: Vec::new(),
            message: None,
            actions: Vec::new(),
            on_action: None,
            on_close: None,
            focus: None,
            picture: None,
        }
    }

    /// The person's profile picture, once decoded; an animated one plays in the card.
    pub fn picture(mut self, picture: Option<AvatarPicture>) -> Self {
        self.picture = picture;
        self
    }

    pub fn bio(mut self, bio: impl Into<SharedString>) -> Self {
        self.bio = bio.into();
        self
    }

    pub fn owner(mut self, owner: bool) -> Self {
        self.is_owner = owner;
        self
    }

    /// The client tag after the name (`WEB`, ProfileCard.css `.d-profile-card__client`); a Bot has none.
    pub fn client(mut self, label: impl Into<SharedString>) -> Self {
        self.client = Some(label.into());
        self
    }

    pub fn bot(mut self, bot: bool) -> Self {
        self.is_bot = bot;
        self
    }

    pub fn roles(mut self, roles: Vec<(SharedString, u32)>) -> Self {
        self.roles = roles;
        self
    }

    /// The filled Message button, when the card offers it.
    pub fn message(mut self, label: impl Into<SharedString>) -> Self {
        self.message = Some(label.into());
        self
    }

    pub fn actions(mut self, actions: Vec<CardAction>) -> Self {
        self.actions = actions;
        self
    }

    /// Called with `message` or an action's id.
    pub fn on_action(mut self, f: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_action = Some(Rc::new(f));
        self
    }

    /// Escape and the keyboard's close × (named `label`) call `f`.
    pub fn on_close(
        mut self,
        label: impl Into<SharedString>,
        f: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_close = Some((label.into(), Rc::new(f)));
        self
    }

    /// The card's own focus handle and one per button in tab order (Message, the glyph actions, then the close ×): at
    /// least [`ProfileCard::focusables`] of them.
    pub fn focus(mut self, root: FocusHandle, items: Vec<FocusHandle>) -> Self {
        self.focus = Some((root, items));
        self
    }

    /// How many buttons the card draws, in tab order (Message, the glyph actions, the close ×).
    pub fn focusables(&self) -> usize {
        usize::from(self.message.is_some())
            + self.actions.len()
            + usize::from(self.on_close.is_some())
    }
}

/// How many extra frames a bio asks for while it has no layout yet (one is enough to lay it out; a few more are slack).
const ABOUT_LAYOUT_RETRIES: u8 = 3;

/// Whether the bio asks for one more frame: only until it was laid out (`laid_out`), and at most
/// [`ABOUT_LAYOUT_RETRIES`] times, so a bio that is drawn at zero height (a collapsed card) cannot request frames
/// for ever. A laid-out bio resets the count.
fn wants_another_frame(laid_out: bool, tries: &Cell<u8>) -> bool {
    if laid_out {
        tries.set(0);
        return false;
    }
    if tries.get() >= ABOUT_LAYOUT_RETRIES {
        return false;
    }
    tries.set(tries.get() + 1);
    true
}

/// The bio's scroll position, its focus handle and its layout retries, kept for the card `id` while it is drawn.
fn about_state(
    id: &ElementId,
    window: &mut Window,
    cx: &mut App,
) -> (gpui::ScrollHandle, FocusHandle, Rc<Cell<u8>>) {
    let state = window.use_keyed_state((id.clone(), "about"), cx, |_, cx| {
        (
            gpui::ScrollHandle::new(),
            cx.focus_handle(),
            Rc::new(Cell::new(0)),
        )
    });
    state.read(cx).clone()
}

/// A card button's tab stop and its keyboard ring, when the card has focus handles.
fn stop(el: gpui::Stateful<Div>, handle: Option<&FocusHandle>) -> gpui::Stateful<Div> {
    match handle {
        Some(h) => el
            .track_focus(h)
            .focus_visible(|s| s.shadow(crate::metrics::focus_ring())),
        None => el,
    }
}

impl RenderOnce for ProfileCard {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let hue = f32::from(self.hue) / 360.;
        // `hsl(var(--avatar-hue) var(--avatar-s, 45%) ...)`: the saturation of the person's avatar palette entry (the
        // name's), 45% for a hue that is not the name's.
        let saturation = match super::avatar::colour_of(&self.name) {
            (h, s, _) if h == self.hue => f32::from(s) / 100.,
            _ => 0.45,
        };
        let mut stops = self
            .focus
            .as_ref()
            .map(|(_, items)| items.clone())
            .unwrap_or_default()
            .into_iter();
        // `.d-profile-card__name { min-width: 0; overflow-wrap: anywhere }`: a long name wraps; the crown and the tag
        // stay beside it.
        let mut title = div()
            .mt(px(10.))
            .flex()
            .items_center()
            .gap(px(6.))
            .min_w_0()
            .child(
                div()
                    .debug_selector(|| "profile-name".into())
                    .min_w_0()
                    .child(
                        flow_paragraph(
                            self.name.clone(),
                            text::CARD,
                            line_height(text::CARD, 1.5),
                            color::FG,
                        )
                        .weight(font::WEIGHT_DISPLAY),
                    ),
            );
        if self.is_owner {
            title = title.child(
                div()
                    .flex_none()
                    .child(Icon::new(IconName::Crown).size(px(13.)).color(color::WARN)),
            );
        }
        if let Some(client) = self.client.clone() {
            title = title.child(
                div()
                    .flex_none()
                    .px(px(4.))
                    .border_1()
                    .border_color(color::CONTROL_EDGE_KEY)
                    .rounded(radius::TAG)
                    .child(line(client, text::BADGE, 14.0, color::FG_2).tracking(LABEL_TRACKING)),
            );
        }
        let mut body = div()
            .mt(px(-28.))
            .px(px(16.))
            .pb(px(16.))
            .flex()
            .flex_col()
            .child(
                div().flex().child(
                    ring(self.is_bot).child(
                        Avatar::new("profile-avatar", self.name.clone())
                            .size(AvatarSize::Card)
                            .picture(self.picture.clone())
                            .animate(Animate::Always)
                            .shape(if self.is_bot {
                                AvatarShape::Bot
                            } else {
                                AvatarShape::Circle
                            }),
                    ),
                ),
            )
            .child(title)
            .child(line(
                self.sub,
                text::XS,
                crate::text::root_line_height(text::XS),
                color::FG_2,
            ));
        if !self.bio.is_empty() {
            // `.d-profile-card__about { max-height: 8rem; overflow-y: auto }`, the bio `pre-wrap`. A bio that overflows
            // is a tab stop the keyboard scrolls (ProfileCard.tsx `tabIndex={overflowing ? 0 : undefined}`; final review
            // R4d), placed before the buttons as in the web's order.
            let (scroll, handle, tries) = about_state(&self.id, window, cx);
            let laid_out = scroll.bounds().size.height > Pixels::ZERO;
            if wants_another_frame(laid_out, &tries) {
                // Whether it overflows is known once it was laid out: one more frame draws the tab stop (a bounded
                // number: a bio drawn at zero height never lays out).
                window.on_next_frame(|window, _| window.refresh());
            }
            let overflows = scroll.max_offset().y > Pixels::ZERO;
            let mut about =
                div()
                    .id("profile-about")
                    .debug_selector(|| "profile-about".into())
                    .mt(px(10.))
                    .min_w_0()
                    .max_h(space::CARD_BIO_MAX_H)
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .child(div().debug_selector(|| "profile-about-text".into()).child(
                        flow_paragraph(
                            self.bio.clone(),
                            text::UI,
                            crate::text::root_line_height(text::UI),
                            color::FG_STRONG,
                        ),
                    ));
            if overflows {
                let line = px(crate::text::root_line_height(text::UI));
                about = about
                    .track_focus(&handle.tab_stop(true))
                    .focus_visible(|s| s.shadow(crate::metrics::focus_ring()))
                    .on_key_down(move |e: &KeyDownEvent, window, cx| {
                        if e.keystroke.modifiers.modified() {
                            return;
                        }
                        let page = scroll.bounds().size.height;
                        let by = match e.keystroke.key.as_str() {
                            "down" => -line,
                            "up" => line,
                            "pagedown" | "space" => -page,
                            "pageup" => page,
                            "home" => px(f32::MAX),
                            "end" => px(-f32::MAX),
                            _ => return,
                        };
                        let max = scroll.max_offset().y;
                        let mut at = scroll.offset();
                        at.y = (at.y + by).clamp(-max, Pixels::ZERO);
                        scroll.set_offset(at);
                        cx.stop_propagation();
                        window.refresh();
                    });
            }
            body = body.child(about);
        }
        if !self.roles.is_empty() {
            body = body.child(
                div()
                    .mt(px(12.))
                    .flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .children(self.roles.into_iter().map(|(n, c)| role_chip(n, c))),
            );
        }
        let mut row = div().mt(px(14.)).flex().justify_end().gap(px(6.));
        if let Some(label) = self.message {
            let on = self.on_action.clone();
            let button = div()
                .id("profile-action-message")
                .debug_selector(|| "profile-action-message".into())
                .flex_1()
                .h(px(34.))
                .px(px(12.))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .rounded(radius::SEG)
                .bg(color::ACCENT)
                .cursor_pointer()
                .child(
                    Icon::new(IconName::MessageSquare)
                        .size(px(14.))
                        .color(color::ACCENT_INK),
                )
                .child(
                    line(
                        label,
                        text::UI,
                        crate::text::root_line_height(text::UI),
                        color::ACCENT_INK,
                    )
                    .weight(font::WEIGHT_DISPLAY),
                )
                .on_click(move |_: &ClickEvent, window, cx| {
                    if let Some(f) = &on {
                        f("message", window, cx);
                    }
                });
            row = row.child(stop(button, stops.next().as_ref()));
        }
        for a in self.actions {
            let on = self.on_action.clone();
            let id = a.id.clone();
            let selector = format!("profile-action-{}", a.id);
            let icon_selector = format!("profile-action-{}-icon", a.id);
            let button = div()
                .id(SharedString::from(selector.clone()))
                .debug_selector(move || selector)
                .a11y(Role::Button, a.label.clone())
                .size(px(34.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(radius::SEG)
                .border_1()
                .border_color(color::CONTROL_EDGE_FIELD)
                .hover(|s| s.border_color(color::ACCENT))
                .cursor_pointer()
                // ProfileCard.tsx: a glyph action's icon is 15px (Message's own is 14).
                .child(
                    div()
                        .flex_none()
                        .debug_selector(move || icon_selector)
                        .child(
                            Icon::new(a.icon)
                                .size(space::CARD_GLYPH)
                                .color(if a.danger {
                                    color::DANGER
                                } else {
                                    color::FG_CHIP
                                }),
                        ),
                )
                .on_click(move |_: &ClickEvent, window, cx| {
                    if let Some(f) = &on {
                        f(&id, window, cx);
                    }
                });
            row = row.child(stop(button, stops.next().as_ref()));
        }
        let enter_id = (self.id.clone(), "enter");
        // `max-height: calc(100dvh - 16px)` of the content box (`box-sizing: content-box`), plus its 1px edges; past it
        // the card scrolls (`overflow: hidden auto`).
        let max_h = window.viewport_size().height - space::CARD_EDGE * 2. + space::CARD_BORDER * 2.;
        let mut card = div()
            .id(self.id)
            .relative()
            .w(space::CARD_OUTER_W)
            .max_h(max_h)
            .overflow_x_hidden()
            .overflow_y_scroll()
            .bg(color::SURFACE_2)
            .border_1()
            .border_color(color::CONTROL_EDGE_FIELD)
            .rounded(radius::XXL)
            .shadow(shadow_profile())
            .occlude()
            .child(band(hue, saturation))
            .child(body.child(row));
        if let Some((root, _)) = &self.focus {
            let (next, prev) = (root.clone(), root.clone());
            card = card
                .track_focus(root)
                .key_context(CARD_CONTEXT)
                .on_action(move |_: &TrapNext, window, cx| trap_tab(&next, true, window, cx))
                .on_action(move |_: &TrapPrevious, window, cx| trap_tab(&prev, false, window, cx));
        }
        if let Some((label, on_close)) = self.on_close {
            let on_key = on_close.clone();
            card = card.on_key_down(move |e: &KeyDownEvent, window, cx| {
                if e.keystroke.key == "escape" && !e.keystroke.modifiers.modified() {
                    cx.stop_propagation();
                    on_key(window, cx);
                }
            });
            // The keyboard's close (ProfileCard.css `.d-profile-card__close`): a 28px × over the band's corner, drawn only
            // while it has the keyboard focus; the prototype draws none.
            let close = div()
                .id("profile-close")
                .debug_selector(|| "profile-close".into())
                .a11y(Role::Button, label)
                .absolute()
                .top(px(8.))
                .right(px(8.))
                .size(space::CARD_CLOSE)
                .flex()
                .items_center()
                .justify_center()
                .rounded(radius::MD)
                .bg(color::SURFACE_2)
                .cursor_pointer()
                .opacity(0.)
                .child(
                    Icon::new(IconName::X)
                        .size(space::CARD_GLYPH)
                        .color(color::FG),
                )
                .on_click(move |_: &ClickEvent, window, cx| on_close(window, cx));
            let close = match stops.next() {
                Some(h) => close.track_focus(&h).focus_visible(|s| s.opacity(1.)),
                None => close,
            };
            card = card.child(close);
        }
        // ProfileCard.css:6: `d-modal` over `--duration-profile`.
        crate::motion::modal_in(card, enter_id, motion::PROFILE, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An offline row draws the desaturated still (and no animation); an online row draws the picture as it is; a row with
    /// no picture draws none.
    #[gpui::test]
    fn an_offline_row_draws_the_desaturated_picture(cx: &mut gpui::TestAppContext) {
        use super::super::avatar::Lazy;
        use std::sync::Arc;
        let colour = crate::picture::testing::decoded(cx, 4, 4);
        let gray = crate::picture::testing::decoded(cx, 5, 5);
        let (frames, g) = (colour.clone(), gray.clone());
        let picture = AvatarPicture {
            animation: Some(Lazy::new(move || Some(frames.clone()))),
            offline: Some(Lazy::new(move || Some(g.clone()))),
            ..AvatarPicture::new(colour.clone())
        };
        let online = row_picture(Some(&picture), false).expect("picture");
        assert!(Arc::ptr_eq(&online.still, &colour) && online.animation.is_some());
        let offline = row_picture(Some(&picture), true).expect("picture");
        assert!(Arc::ptr_eq(&offline.still, &gray), "the gray still");
        assert!(offline.animation.is_none(), "an offline row does not play");
        assert!(row_picture(None, true).is_none());
    }

    #[test]
    fn a_role_colour_is_drawn_only_while_it_keeps_4_5_to_1() {
        assert!(role_tint(Some(0x5A_A8E6), 1.0).is_some());
        assert!(role_tint(Some(0x10_1010), 1.0).is_none());
        assert!(role_tint(None, 1.0).is_none());
        assert!(role_tint(Some(0), 1.0).is_none());
    }

    #[test]
    fn a_bio_drawn_at_zero_height_stops_asking_for_frames() {
        let tries = Cell::new(0);
        let asked = (0..100)
            .filter(|_| wants_another_frame(false, &tries))
            .count();
        assert_eq!(asked, usize::from(ABOUT_LAYOUT_RETRIES));
        // Laid out at last: no frame, and a later collapse gets its retries again.
        assert!(!wants_another_frame(true, &tries));
        assert!(wants_another_frame(false, &tries));
    }
}

/// The members screens' spacing and sizes, from the web's CSS (MemberList.css, ProfileCard.css, PersonContextMenu.css,
/// the roles and settings sections): the screen code composes these, never literals (R21).
pub mod space {
    use gpui::{Pixels, px};

    pub const S2: Pixels = px(2.);
    pub const S4: Pixels = px(4.);
    pub const S6: Pixels = px(6.);
    pub const S8: Pixels = px(8.);
    pub const S10: Pixels = px(10.);
    pub const S12: Pixels = px(12.);
    pub const S14: Pixels = px(14.);
    pub const S16: Pixels = px(16.);
    /// A role's colour dot in the roles list.
    pub const ROLE_DOT: Pixels = px(10.);
    /// A colour swatch of the role editor.
    pub const SWATCH: Pixels = px(22.);
    /// The person menu (PersonContextMenu.css `.d-person-menu`).
    pub const PERSON_MENU_W: Pixels = px(236.);
    /// The profile card's width (ProfileCard.css).
    pub const CARD_W: Pixels = px(300.);
    /// Its laid-out width: `box-sizing: content-box`, so the 300px content plus its 1px edges (`offsetWidth`, which
    /// ProfileCard.tsx places by).
    pub const CARD_OUTER_W: Pixels = px(302.);
    /// The card's distance from the window's edges and from the aside (`calc(100vw - 16px)`).
    pub const CARD_EDGE: Pixels = px(8.);
    /// ProfileCard.tsx: the card sits 14px beside the pointer and 24px above it.
    pub const POINTER_GAP: Pixels = px(14.);
    pub const POINTER_RISE: Pixels = px(24.);
    /// The card's edge (`border: 1px`).
    pub const CARD_BORDER: Pixels = px(1.);
    /// The band's top corners: the card's 12px (`--r-xxl`) less its 1px edge, the padding box `overflow: hidden` clips
    /// to.
    pub const CARD_INNER_R: Pixels = px(11.);
    /// A glyph action's icon and the close × (ProfileCard.tsx `size={15}`).
    pub const CARD_GLYPH: Pixels = px(15.);
    /// The bio's box (`.d-profile-card__about { max-height: 8rem }`).
    pub const CARD_BIO_MAX_H: Pixels = px(128.);
    /// The keyboard's close (`.d-profile-card__close`).
    pub const CARD_CLOSE: Pixels = px(28.);
}

#[cfg(test)]
mod shadow_tests {
    /// Review m6: `--shadow-profile`'s 60px blur is drawn as GPUI's deviation, half of it (`metrics::css_blur`).
    #[test]
    fn the_profile_card_shadow_blurs_as_css_does() {
        assert_eq!(super::shadow_profile()[0].blur_radius, gpui::px(30.0));
    }
}

/// Task 9 (2026-11-26): the card's band follows its round corners, a Bot's ring its rounded square, and the smaller
/// differences from ProfileCard.tsx/.css (15px glyphs, a wrapping name, the 8rem bio, the window-high card).
#[cfg(test)]
mod card_tests {
    use gpui::{AbsoluteLength, Context, Render, TestAppContext, VisualTestContext, Window, size};

    use super::*;

    #[test]
    fn the_band_rounds_its_top_corners_to_the_card_s_inner_radius() {
        let mut b = band(0.5, 0.45);
        let r = b.style().corner_radii.clone();
        let inner: Option<AbsoluteLength> = Some(px(11.).into());
        assert_eq!(r.top_left, inner);
        assert_eq!(r.top_right, inner);
        assert_eq!(r.bottom_left, None, "the band's foot is square");
        assert_eq!(space::CARD_INNER_R, radius::XXL - space::CARD_BORDER);
    }

    #[test]
    fn a_bot_s_ring_follows_its_rounded_square() {
        let bot: Option<AbsoluteLength> = Some(AvatarSize::Card.bot_radius().into());
        let pill: Option<AbsoluteLength> = Some(radius::PILL.into());
        assert_eq!(ring(true).style().corner_radii.top_left, bot);
        assert_eq!(ring(false).style().corner_radii.top_left, pill);
    }

    struct Host {
        name: &'static str,
        bio: String,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().flex().items_start().child(
                div()
                    .flex_none()
                    .debug_selector(|| "test-card".into())
                    .child(
                        ProfileCard::new("profile-card", self.name, "@someone · online", 200)
                            .bio(self.bio.clone())
                            .client("WEB")
                            .message("Message")
                            .actions(vec![CardAction {
                                id: "compare".into(),
                                label: "Compare".into(),
                                icon: IconName::Shield,
                                danger: false,
                            }]),
                    ),
            )
        }
    }

    fn draw<'a>(
        cx: &'a mut TestAppContext,
        name: &'static str,
        bio: String,
        height: f32,
    ) -> &'a mut VisualTestContext {
        cx.update(|cx| cx.set_reduce_motion(true));
        let (_, vcx) = cx.add_window_view(move |_, _| Host { name, bio });
        vcx.simulate_resize(size(px(800.), px(height)));
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        vcx
    }

    fn lines(n: usize) -> String {
        (0..n)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[gpui::test]
    fn a_glyph_action_s_icon_is_15px(cx: &mut TestAppContext) {
        let vcx = draw(cx, "Ada", String::new(), 600.);
        let icon = vcx
            .debug_bounds("profile-action-compare-icon")
            .expect("the glyph");
        assert_eq!(icon.size, size(px(15.), px(15.)));
    }

    #[gpui::test]
    fn a_long_name_wraps_inside_the_card(cx: &mut TestAppContext) {
        let vcx = draw(
            cx,
            "Astrid Ingeborg Sigrunsdotter Lindqvist-Ekstrom",
            String::new(),
            600.,
        );
        let name = vcx.debug_bounds("profile-name").expect("the name");
        let card = vcx.debug_bounds("test-card").expect("the card");
        assert!(
            f32::from(name.size.height) > line_height(text::CARD, 1.5) + 1.,
            "more than one line: {name:?}"
        );
        assert!(
            name.right() <= card.right() - px(16.),
            "inside the body: {name:?} {card:?}"
        );
        assert_eq!(card.size.width, space::CARD_OUTER_W);
    }

    #[gpui::test]
    fn the_bio_is_at_most_8rem_high(cx: &mut TestAppContext) {
        let vcx = draw(cx, "Ada", lines(20), 900.);
        let about = vcx.debug_bounds("profile-about").expect("the bio");
        assert_eq!(about.size.height, px(128.));
    }

    /// Final review R4d (ProfileCard.tsx: an overflowing bio is a tab stop): a bio longer than its 8rem box takes the
    /// keyboard and its arrows scroll it; a bio that fits is no tab stop.
    #[gpui::test]
    fn an_overflowing_bio_is_a_tab_stop_the_keyboard_scrolls(cx: &mut TestAppContext) {
        let vcx = draw(cx, "Ada", lines(20), 900.);
        vcx.update(|window, cx| window.focus_next(cx));
        vcx.run_until_parked();
        assert!(
            vcx.update(|window, cx| window.focused(cx).is_some()),
            "the bio takes the focus"
        );
        let top = |vcx: &mut VisualTestContext| {
            vcx.debug_bounds("profile-about-text")
                .expect("the bio's text")
                .top()
        };
        let before = top(vcx);
        vcx.simulate_keystrokes("down down");
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(top(vcx) < before, "Down scrolls the bio");

        let short = draw(cx, "Ada", lines(2), 900.);
        short.update(|window, cx| window.focus_next(cx));
        short.run_until_parked();
        assert!(
            short.update(|window, cx| window.focused(cx).is_none()),
            "a bio that fits is no tab stop"
        );
    }

    #[gpui::test]
    fn the_card_is_at_most_the_window_less_16px_high(cx: &mut TestAppContext) {
        let vcx = draw(cx, "Ada", lines(20), 200.);
        let card = vcx.debug_bounds("test-card").expect("the card");
        // The content box's `calc(100dvh - 16px)`, plus its two 1px edges.
        assert_eq!(card.size.height, px(200. - 16. + 2.));
    }
}
