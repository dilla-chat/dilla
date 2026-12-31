//! Task 14's components (`components/members/`): the member list (packages/ui MemberList, Signal §5.7), the profile card
//! (ProfileCard) and the role chip. They draw plain data handed in by the members screen; every gate (which actions a
//! card offers) is decided by the client's `features::members::menu_for` before it reaches here.

pub mod role_editor;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, BoxShadow, ClickEvent, Div, ElementId, FocusHandle, Hsla,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, ParentElement,
    Pixels, Point, RenderOnce, Rgba, ScrollHandle, SharedString, StatefulInteractiveElement,
    Styled, Window, div, point, px, rgb,
};

use crate::a11y::{Accessible, Role};
use crate::components::avatar::{
    Animate, Avatar, AvatarPicture, AvatarShape, AvatarSize, Presence, colour_of,
};
use crate::components::button::{Button, ButtonSize, ButtonVariant, ClickHandler};
use crate::components::dialog::{TrapNext, TrapPrevious, trap_tab};
use crate::components::voice::{Mark, PersonMarks, person_marks};
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::ledge::LedgeKind;
use crate::metrics::{Density, LABEL_TRACKING, LABEL_TRACKING_WIDE, OPACITY_MUTED};
use crate::roving::{Follow, Roving, opens_context_menu};
use crate::text::{flow_paragraph, line, line_height};
use crate::tokens::{color, font, layout, motion, radius, text};

/// What a group of the list is (MemberList.tsx `kind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupKind {
    /// The people of the call the list stands beside.
    Voice,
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
    /// The member's id, handed to the callbacks and in the row's element id (its probe is `member-<name>`, as a channel
    /// row's is its name).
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
    /// Their voice marks, for someone in the call the list stands beside.
    pub voice: Option<PersonMarks>,
    /// Which other voice channel they are in: "in Upstairs".
    pub in_channel: Option<SharedString>,
    /// The row's accessible name.
    pub said: SharedString,
}

/// Where a list's keyboard is and how far it is scrolled. A handle follows its member when the order changes.
#[derive(Default)]
pub struct ListKeys {
    rows: HashMap<SharedString, FocusHandle>,
    /// The member who last had the focus: the list's tab stop.
    last: Option<SharedString>,
    /// Each row as last laid out.
    laid_out: Rc<RefCell<HashMap<SharedString, Bounds<Pixels>>>>,
    /// The member with the focus, their row's place and the body's height as last drawn: a change brings the row into
    /// view when the keyboard is in use, and nothing else does, so the wheel may leave it.
    follow: Follow<(SharedString, usize, Pixels)>,
    scroll: ScrollHandle,
    /// Which list was scrolled ([`MemberList::keys`]).
    of: SharedString,
    retry: Option<FocusHandle>,
    /// The line in the place of the rows: it holds the keyboard while there is none.
    nobody: Option<FocusHandle>,
    /// The list that is to take the keyboard at its next draw.
    wish: Option<SharedString>,
}

impl ListKeys {
    /// The list `of` ([`MemberList::keys`]) takes the keyboard at its next draw, on the row it was last on (the first row
    /// the first time). If another one is drawn first, neither does.
    pub fn take_focus(&mut self, of: impl Into<SharedString>) {
        self.wish = Some(of.into());
    }

    /// The row that takes the focus when the list does: the last one that had it, else the first.
    pub fn stop(&self) -> Option<&FocusHandle> {
        self.rows.get(self.last.as_ref()?)
    }

    /// Scrolls the row whose top is `top` in the list into view, a ring's width clear of the edges. The first brings its
    /// section's heading with it.
    fn reveal(&self, top: Pixels, first: bool) {
        // Not laid out yet: the height is a change of its own at the next draw.
        if self.scroll.bounds().size.height == px(0.) {
            return;
        }
        let mut at = self.scroll.offset();
        let lowest = REVEAL - top;
        let highest = self.scroll.bounds().size.height - REVEAL - layout::ROW_H_2 - top;
        if first {
            at.y = px(0.);
        } else if at.y < lowest {
            at.y = lowest.min(px(0.));
        } else if at.y > highest {
            at.y = highest;
        }
        self.scroll.set_offset(at);
    }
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
/// The body's padding, and a section heading's room above and below it.
const BODY_PAD: f32 = 8.0;
const HEADING_ROOM: (f32, f32) = (10.0, 4.0);
/// The rows drawn beyond either edge of what is in sight.
const SPARE_ROWS: f32 = 4.0;
/// How far inside the scrolled body a row the keyboard went to stands.
const REVEAL: Pixels = px(4.);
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
    empty_label: SharedString,
    bot_label: SharedString,
    open_id: Option<SharedString>,
    on_open: Option<OnOpen>,
    on_menu: Option<OnMenu>,
    on_close: Option<OnClose>,
    probe: Option<Probe>,
    in_section: bool,
    open_row: Option<Rc<Cell<Option<Bounds<Pixels>>>>>,
    alone: bool,
    trouble: Option<Trouble>,
    mark_label: fn(Mark) -> &'static str,
    keys: Option<Rc<RefCell<ListKeys>>>,
    of: SharedString,
}

/// A list that did not load: what it says, its note, its button and the press.
struct Trouble {
    text: SharedString,
    note: SharedString,
    retry: SharedString,
    on_retry: ClickHandler,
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
            empty_label: SharedString::default(),
            bot_label: "bot".into(),
            open_id: None,
            on_open: None,
            on_menu: None,
            on_close: None,
            probe: None,
            in_section: false,
            open_row: None,
            alone: false,
            trouble: None,
            mark_label: |_| "",
            keys: None,
            of: SharedString::default(),
        }
    }

    /// The rest of the list did not load: an alert under the sections that are there, with its retry.
    pub fn trouble(
        mut self,
        text: impl Into<SharedString>,
        note: impl Into<SharedString>,
        retry: impl Into<SharedString>,
        on_retry: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.trouble = Some(Trouble {
            text: text.into(),
            note: note.into(),
            retry: retry.into(),
            on_retry: Box::new(on_retry),
        });
        self
    }

    /// Nobody but the reader is a member: the empty line stands under their row.
    pub fn alone(mut self, alone: bool) -> Self {
        self.alone = alone;
        self
    }

    /// What the voice marks' glyphs are called.
    pub fn mark_label(mut self, label: fn(Mark) -> &'static str) -> Self {
        self.mark_label = label;
        self
    }

    /// Keeps the list's keyboard and scroll with the caller, so that they outlive a list that is closed.
    /// `of` says which list it is: another one starts at its top.
    pub fn keys(mut self, keys: Rc<RefCell<ListKeys>>, of: impl Into<SharedString>) -> Self {
        self.keys = Some(keys);
        self.of = of.into();
        self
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
    // The name in full, for one that is cut, and where they are.
    let tip = match &m.in_channel {
        Some(place) => format!("{}, {place}", m.name).into(),
        None => m.name.clone(),
    };
    let (open_id, menu_id, key_id) = (m.id.clone(), m.id.clone(), m.id.clone());
    let on_open_key = on_open.clone();
    // The row's painted bounds, for a menu the keyboard opens under it.
    let laid_out = focus.laid_out.clone();
    let bounds_of = {
        let id = m.id.clone();
        move || laid_out.borrow().get(&id).copied()
    };
    let selector = format!("member-row-{}", m.id);
    div()
        .child(focus.recorder(m))
        .id(SharedString::from(format!("member-{}", m.id)))
        .debug_selector(move || selector)
        .a11y(Role::Button, m.said.clone())
        .aria_expanded(focus.open)
        .tooltip(crate::components::tooltip::tooltip(tip, &[]))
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
            let avatar = Avatar::new("avatar", m.name.clone())
                .size(AvatarSize::Member)
                .ledge(LedgeKind::MemberAvatar, px(MEMBER_AVATAR_ROOM))
                .shape(if m.is_bot {
                    AvatarShape::Bot
                } else {
                    AvatarShape::Circle
                })
                .presence(m.presence)
                .speaking(m.voice.is_some_and(|v| v.speaking))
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
        .children(marks_or_place(m, focus.mark_label))
        .relative()
        .children(probe.map(|p| p(&format!("member-{}", m.name))))
        // Not GPUI's press at the row's middle: scrolled away, that is another control.
        .a11y_activate(focus.press(m, on_open.clone()))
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
                focus.keys.borrow_mut().follow.again();
                window.focus(&focus.handles[next], cx);
                window.refresh();
                cx.stop_propagation();
            } else if opens_context_menu(key) {
                // From the keyboard the person menu opens under the row, at its left edge (MemberCardHost.tsx anchors it
                // to the row; the menu keeps itself inside the window).
                if let Some(f) = &on_menu {
                    let at =
                        bounds_of().map_or_else(|| window.mouse_position(), |b| b.bottom_left());
                    f(&menu_id, at, window, cx);
                }
                cx.stop_propagation();
            } else if key.key == "enter" && !key.modifiers.modified() {
                if let Some(f) = &on_open_key {
                    f(&key_id, bounds_of(), window, cx);
                }
                cx.stop_propagation();
            }
        })
        .into_any_element()
}

impl Trouble {
    fn draw(self, focus: &FocusHandle) -> AnyElement {
        let words = flow_paragraph(self.text.clone(), text::SM, 18.0, color::FG);
        div()
            .id("members-trouble")
            .debug_selector(|| "members-trouble".into())
            .a11y(Role::Alert, format!("{} {}", self.text, self.note))
            .flex_none()
            .mt(px(12.))
            .px(px(8.))
            .py(px(12.))
            .border_t_1()
            .border_color(color::HAIRLINE)
            .flex()
            .flex_col()
            .items_start()
            .gap(px(8.))
            .child(
                div()
                    .w_full()
                    .flex()
                    .gap(px(8.))
                    .child(
                        div().flex_none().mt(px(2.)).child(
                            Icon::new(IconName::TriangleAlert)
                                .size(px(13.))
                                .color(color::WARN),
                        ),
                    )
                    .child(div().flex_1().min_w_0().child(words)),
            )
            .child(line(self.note, text::META, 16.0, color::FG_3))
            .child(
                div().debug_selector(|| "members-retry".into()).child(
                    Button::new("members-retry", self.retry)
                        .variant(ButtonVariant::Default)
                        .size(ButtonSize::Row)
                        .icon(IconName::RefreshCw)
                        .focus_handle(focus)
                        .on_click(self.on_retry),
                ),
            )
            .into_any_element()
    }
}

/// A row's right end: the marks of someone in the call beside the list, or a speaker for someone in another one (the
/// row's name and tooltip say which).
fn marks_or_place(m: &ListMember, words: fn(Mark) -> &'static str) -> Option<AnyElement> {
    let end = div().flex_none().flex().items_center().gap(px(6.));
    if let Some(marks) = m.voice.filter(|v| v.live || v.glyphs().next().is_some()) {
        let marks = person_marks("member-voice", &m.id, &marks, words);
        return Some(end.children(marks).into_any_element());
    }
    m.in_channel.as_ref()?;
    let speaker = Icon::new(IconName::Volume2)
        .size(px(12.))
        .color(color::FG_3);
    let selector = format!("member-elsewhere-{}", m.id);
    Some(
        end.debug_selector(move || selector)
            .child(speaker)
            .into_any_element(),
    )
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
    laid_out: Rc<RefCell<HashMap<SharedString, Bounds<Pixels>>>>,
    keys: Rc<RefCell<ListKeys>>,
    mark_label: fn(Mark) -> &'static str,
    /// Where the open row records its bounds ([`MemberList::open_row_bounds`]).
    open_row: Option<Rc<Cell<Option<Bounds<Pixels>>>>>,
}

impl RowFocus {
    /// Writes down where the row is laid out.
    fn recorder(&self, m: &ListMember) -> impl IntoElement + use<> {
        let (record, id) = (self.laid_out.clone(), m.id.clone());
        let open_row = self.open_row.clone().filter(|_| self.open);
        gpui::canvas(
            move |b, _, _| {
                record.borrow_mut().insert(id.clone(), b);
                if let Some(cell) = &open_row {
                    cell.set(Some(b));
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    /// A screen reader's press: the focus and the member's card.
    fn press(
        &self,
        m: &ListMember,
        on_open: Option<OnOpen>,
    ) -> impl Fn(&mut Window, &mut App) + use<> {
        let (row, id) = (self.handles[self.index].clone(), m.id.clone());
        let laid_out = self.laid_out.clone();
        move |window, cx| {
            window.focus(&row, cx);
            let bounds = laid_out.borrow().get(&id).copied();
            if let Some(f) = &on_open {
                f(&id, bounds, window, cx);
            }
        }
    }
}

/// A row out of sight, for a screen reader alone: its name, its place and its press.
fn unseen_row(m: &ListMember, on_open: Option<OnOpen>, focus: &RowFocus) -> AnyElement {
    div()
        .id(SharedString::from(format!("member-{}", m.id)))
        .a11y(Role::Button, m.said.clone())
        .aria_expanded(false)
        .relative()
        .h(layout::ROW_H_2)
        .child(focus.recorder(m))
        .track_focus(&focus.handles[focus.index])
        .a11y_activate(focus.press(m, on_open))
        .into_any_element()
}

/// Where the rows of a list are, before they are laid out: every row and every heading has one height.
struct Rows {
    /// Each section's first row: its number and its top.
    sections: Vec<(usize, f32)>,
    /// The end of the last section, with the body's padding.
    bottom: f32,
}

impl Rows {
    /// `sizes`: each section's rows, and whether it has a heading.
    fn new(sizes: impl Iterator<Item = (usize, bool)>, heading: f32) -> Self {
        let (mut first, mut y) = (0, BODY_PAD);
        let mut sections = Vec::new();
        for (n, headed) in sizes {
            y += if headed {
                HEADING_ROOM.0 + heading + HEADING_ROOM.1
            } else {
                HEADING_ROOM.0
            };
            sections.push((first, y));
            first += n;
            y += n as f32 * f32::from(layout::ROW_H_2);
        }
        Self {
            sections,
            bottom: y + BODY_PAD,
        }
    }

    fn top(&self, row: usize) -> f32 {
        let section = self.sections.iter().rfind(|(first, _)| *first <= row);
        section.map_or(0.0, |(first, y)| {
            y + (row - first) as f32 * f32::from(layout::ROW_H_2)
        })
    }

    /// Whether `row` is in sight or near it: `scroll` is the body's offset (0 or less) and height, `most` the greatest
    /// height it can have.
    fn near(&self, row: usize, scroll: (f32, f32), most: f32) -> bool {
        let spare = SPARE_ROWS * f32::from(layout::ROW_H_2);
        // A list that got shorter is moved back when it is laid out.
        let from = (-scroll.0).min(self.bottom - scroll.1);
        let top = self.top(row);
        top + f32::from(layout::ROW_H_2) > from - spare && top < most - scroll.0 + spare
    }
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
        let held = self.keys.unwrap_or_else(|| {
            let own = window.use_keyed_state((self.id.clone(), "keys"), cx, |_, _| {
                Rc::<RefCell<ListKeys>>::default()
            });
            own.read(cx).clone()
        });
        let mut keys = held.borrow_mut();
        let place: HashMap<&SharedString, usize> =
            order.iter().enumerate().map(|(at, id)| (id, at)).collect();
        let had = keys.last.as_ref().and_then(|id| keys.rows.get(id));
        let had = had.is_some_and(|row| row.is_focused(window));
        // Where the focus goes when its row is not in this list: another list starts at its top, and so does its
        // keyboard; else to the one who took the place of the person who left, or to the last.
        let mut to = None;
        if keys.of != self.of {
            keys.of = self.of;
            keys.scroll.set_offset(Point::default());
            to = had.then_some(0);
        } else if had && !keys.last.as_ref().is_some_and(|id| place.contains_key(id)) {
            to = keys.follow.last().map(|(_, at, _)| *at);
        }
        keys.rows.retain(|id, _| place.contains_key(id));
        keys.laid_out
            .borrow_mut()
            .retain(|id, _| place.contains_key(id));
        let handles: Rc<Vec<FocusHandle>> = Rc::new(
            order
                .iter()
                .map(|id| {
                    let handle = keys.rows.entry(id.clone());
                    handle.or_insert_with(|| cx.focus_handle()).clone()
                })
                .collect(),
        );
        let at_last = keys.last.as_ref().and_then(|id| place.get(id)).copied();
        let retry = keys
            .retry
            .get_or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone();
        let nobody = keys.nobody.get_or_insert_with(|| cx.focus_handle()).clone();
        // Where the keyboard stands while there is no row: on what is drawn in their place.
        let in_place = if self.trouble.is_some() && !self.loading {
            &retry
        } else {
            &nobody
        };
        let stood = [&retry, &nobody].into_iter().find(|h| h.is_focused(window));
        // The retry went with its alert, or there are rows again.
        let moves = stood.is_some_and(|h| h != in_place || (h == &nobody && !handles.is_empty()));
        if keys.wish.take().is_some_and(|of| of == keys.of) {
            // After this draw: what has the keyboard now is drawn too, and a screen reader is told of one focus.
            let row = handles.get(at_last.unwrap_or(0));
            let to = row.unwrap_or(in_place).clone();
            window.defer(cx, move |window, cx| window.focus(&to, cx));
        }
        if moves {
            to = Some(at_last.unwrap_or(0));
        }
        if let Some(at) = to {
            let row = handles.get(at).or(handles.last());
            window.focus(row.unwrap_or(in_place), cx);
        }
        let open = self.open_id.as_ref().and_then(|id| place.get(id)).copied();
        let mut stop = Roving::stop(at_last, open, order.len());
        if let Some(at) = handles.iter().position(|h| h.is_focused(window)) {
            stop = at;
            keys.last = Some(order[at].clone());
        } else if at_last.is_none() {
            keys.last = order.get(stop).cloned();
        }
        let focused = handles.get(stop).is_some_and(|h| h.is_focused(window));
        // MemberList.css sets a heading no line height: the root's `--line-height`.
        let heading_h = line_height(text::MICRO, Density::of(window, cx).line_height());
        let groups = self.groups.iter().filter(|g| !g.members.is_empty());
        let rows = Rows::new(
            groups.map(|g| (g.members.len(), g.kind != GroupKind::Unknown)),
            heading_h,
        );
        let height = keys.scroll.bounds().size.height;
        let to = focused.then(|| (order[stop].clone(), stop, height));
        if keys.follow.moved(to, window.last_input_was_keyboard()) {
            keys.reveal(px(rows.top(stop)), stop == 0);
        }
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
            let note = div()
                .id("members-note")
                .debug_selector(|| "members-note".into());
            let note = if order.is_empty() {
                note.a11y(Role::Status, s.clone())
                    .track_focus(&nobody)
                    .rounded(radius::MD)
                    .focus_visible(|s| s.shadow(crate::metrics::focus_ring()))
            } else {
                note
            };
            note.px(px(8.)).py(px(10.)).child(flow_paragraph(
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
        let mut body = div()
            .id("members-body")
            .debug_selector(|| "members-body".into())
            .p(px(BODY_PAD))
            .flex()
            .flex_col();
        if !self.in_section {
            // Under its fixed head the list scrolls; in Server settings the page does.
            root = root.flex_1().min_h_0();
            body = body
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&keys.scroll);
        }
        let empty = shown.is_empty();
        // A screen reader is told of everybody. On macOS and Windows this is always so (D3, core/vendor/README.md): the
        // tree is built before a reader asks for it, and must be whole when it does. So there every member costs a node
        // at every draw, and what is saved is the rest of their row.
        let read_out = window.is_a11y_active();
        // The page scrolls a list in Server settings: all of it is drawn. Else the body is no higher than the window.
        let most = if self.in_section {
            f32::INFINITY
        } else {
            f32::from(window.viewport_size().height)
        };
        let scroll = (f32::from(keys.scroll.offset().y), f32::from(height));
        let gap = |rows: usize| {
            let height = layout::ROW_H_2 * rows as f32;
            (rows > 0).then(|| div().flex_none().h(height).into_any_element())
        };
        {
            for (at, g) in shown.into_iter().enumerate() {
                let tint = if g.kind == GroupKind::Role {
                    role_tint(g.color, 1.0)
                } else {
                    None
                };
                let mut heading = div()
                    .mt(px(if self.in_section { 0. } else { HEADING_ROOM.0 }))
                    .mb(px(if self.in_section { 0. } else { HEADING_ROOM.1 }))
                    .h(px(heading_h))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(6.));
                if let Some(t) = tint {
                    heading =
                        heading.child(div().flex_none().w(px(3.)).h(px(10.)).rounded(px(2.)).bg(t));
                }
                if g.kind == GroupKind::Voice {
                    let speaker = Icon::new(IconName::Volume2).size(px(11.));
                    heading = heading.child(
                        div()
                            .debug_selector(|| "members-voice-glyph".into())
                            .child(speaker.color(color::FG_3)),
                    );
                }
                heading = heading.child(
                    div().flex_1().min_w_0().flex().child(
                        line(
                            format!("{} — {}", g.title, g.members.len()).to_uppercase(),
                            text::MICRO,
                            heading_h,
                            tint.unwrap_or(color::FG_3),
                        )
                        .weight(font::WEIGHT_LABEL)
                        .tracking(LABEL_TRACKING_WIDE)
                        .probe(format!("members-heading-{at}"))
                        .ellipsis(),
                    ),
                );
                let mut drawn = Vec::new();
                // The rows out of sight since the last one drawn: one empty box in their place.
                let mut unseen = 0;
                for m in &g.members {
                    let index = next_row;
                    next_row += 1;
                    let open = self.open_id.as_ref() == Some(&m.id);
                    let near = index == stop || open || rows.near(index, scroll, most);
                    if !near && !read_out {
                        unseen += 1;
                        continue;
                    }
                    let focus = RowFocus {
                        handles: handles.clone(),
                        index,
                        stop: index == stop,
                        open,
                        open_row: self.open_row.clone(),
                        laid_out: keys.laid_out.clone(),
                        keys: held.clone(),
                        mark_label: self.mark_label,
                    };
                    if !near {
                        drawn.push(unseen_row(m, self.on_open.clone(), &focus));
                        continue;
                    }
                    drawn.extend(gap(std::mem::take(&mut unseen)));
                    drawn.push(row(
                        m,
                        g.kind,
                        &self.bot_label,
                        self.on_open.clone(),
                        self.on_menu.clone(),
                        self.probe.as_ref(),
                        focus,
                    ));
                }
                drawn.extend(gap(unseen));
                // Of those not known yet nobody is named: no heading, and no group to a reader.
                if g.kind == GroupKind::Unknown {
                    body = body.child(
                        div()
                            .mt(px(HEADING_ROOM.0))
                            .flex()
                            .flex_col()
                            .children(drawn),
                    );
                    continue;
                }
                body = body.child(
                    div()
                        .id(SharedString::from(format!("members-group-{}", g.id)))
                        .a11y(Role::Group, format!("{} — {}", g.title, g.members.len()))
                        .flex_none()
                        .flex()
                        .flex_col()
                        .child(heading)
                        .children(drawn),
                );
            }
        }
        if self.loading {
            body = body.child(note(self.loading_label));
        } else if let Some(trouble) = self.trouble {
            body = body.child(trouble.draw(&retry));
        } else if empty || self.alone {
            body = body.child(note(self.empty_label));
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
