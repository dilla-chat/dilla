//! `RoleEditor` (packages/ui/src/RoleEditor, README §5.9): Server settings → Roles as the prototype draws it. A 200px list of
//! roles (colour dot, name, member count, then "New role") beside the selected role's editor: its name, the colour
//! swatches (`ColorSwatches`) and the permission groups of toggle rows (`PermissionGrid` in `toggle` mode). Every change
//! is reported at once; the screen saves it.
//!
//! The list is a CSS grid whose one implicit column is as wide as its widest row's content (`.d-role-editor__list`), in
//! a 200px track: a role whose name is longer than the track leaves its row wider than the column, under the editor, as
//! the web draws it. Here the rows sit in a track that does not shrink below its content and is at least the column wide.

use std::rc::Rc;

use gpui::{
    App, ClickEvent, ElementId, Entity, FocusHandle, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, ParentElement, Pixels, Point, RenderOnce, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px, rgb,
};
use gpui_component::input::InputState;

use crate::a11y::{Accessible, Role};
use crate::components::check_list::check_box;
use crate::components::text_field::TextField;
use crate::components::toggle::{Fit, Toggle};
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::metrics::{LABEL_TRACKING_WIDE, focus_ring};
use crate::roving::opens_context_menu;
use crate::text::{flow_paragraph, line, line_height};
use crate::tokens::{color, font, radius, text};

/// RoleEditor.css: the list column, the gap beside it, the editor's gaps.
pub const LIST_W: Pixels = px(200.);
pub const GRID_GAP: Pixels = px(18.);
pub const EDITOR_GAP: Pixels = px(16.);
/// `.d-role-editor__list`: rows 2px apart, 36px high, 10px in; the dot 10px; "New role"'s plus 14px, 8px from its label.
const LIST_GAP: Pixels = px(2.);
const ROW_PAD_X: Pixels = px(10.);
const ROW_GAP: Pixels = px(10.);
/// `.d-role-editor__role { height: 2.25rem }`.
const ROW_H: Pixels = px(36.);
const DOT: Pixels = px(10.);
const NEW_GAP: Pixels = px(8.);
const NEW_ICON: Pixels = px(14.);
/// `.d-role-editor__field { flex: 1 1 200px }`.
const FIELD_BASIS: Pixels = px(200.);
/// ColorSwatches.css: 24px squares 6px apart under the 6px-spaced label; the chosen one ringed by 2px of `--bg`, then
/// 1.5px more of its own colour (`0 0 0 2px var(--bg), 0 0 0 3.5px var(--d-swatch)`).
const SWATCH: Pixels = px(24.);
const SWATCH_GAP: Pixels = px(6.);
const RING_INNER: f32 = 2.;
const RING_OUTER: f32 = 3.5;
/// PermissionGrid.css: a group's heading padded 10px 14px 6px; a row 6px 14px, 12px between its text and its switch.
/// In the role editor a row is `box-sizing: content-box` (RoleEditor.css): 46px of content, the padding and the hairline.
const PAD_X: Pixels = px(14.);
const TITLE_TOP: Pixels = px(10.);
const TITLE_BOTTOM: Pixels = px(6.);
const ROW_PAD_Y: Pixels = px(6.);
const ROW_CONTENT_H: f32 = 46.;
const ROW_INNER_GAP: Pixels = px(12.);
/// The display options' check boxes: 8px between box and text, rows at least 32px high (as `CheckList`'s), the 18px box
/// centred on a first line of 24px (`--text-base`'s line is 1.5).
const OPTION_GAP: Pixels = px(8.);
const OPTION_MIN_H: Pixels = px(32.);
const OPTION_BOX_TOP: Pixels = px(3.);
/// `.d-permission-grid__text { line-height: 1.35 }`.
const TEXT_LEADING: f32 = 1.35;
/// A toggle row's switch is centred on its name and description (`.d-toggle`'s grid areas "name sw" "hint sw"). Chromium
/// truncates the half-difference that centres it onto its 1/64px layout unit: with the name at 16.875px (1080 units) and
/// one line of description at 14.171875px (907 units), (31.046875 - 24) / 2 is 3.515625 and not the 3.5234375 GPUI keeps,
/// which lands the switch on 234.5 where the web has 234.484375. The layout snaps to whole px and rounds a tie up, so
/// GPUI's switch sits a pixel under the web's. A margin of one unit (it also shrinks the switch's outer box, so half of
/// it is the shift) takes it just under the tie, as the truncation does. It is only a half unit when the description has
/// an odd number of lines (the name's lines are even units); two lines are 45.21875px and centre exactly.
const SWITCH_NUDGE: f32 = 1.0 / 64.0;
/// The text column of a toggle row at the section's width: the editor (the content column less the list and its gap), its
/// 1px edges, the row's side padding, the gap and the 36px track.
const TEXT_COLUMN_W: f32 = 720. - 200. - 18. - 2. - 28. - 12. - 36.;

/// How far a row's switch is lifted so that its half-difference truncates as Chromium's does (see [`SWITCH_NUDGE`]).
fn switch_nudge(hint: &str, text_column: f32) -> f32 {
    let lines = if hint.is_empty() {
        0
    } else {
        crate::text::wrap_mono(hint, crate::text::columns(text::META, text_column)).len()
    };
    if lines % 2 == 1 { SWITCH_NUDGE } else { 0.0 }
}

/// One role of the list.
#[derive(Clone, Debug)]
pub struct EditorRole {
    /// The screen's key for the role, handed to the callbacks; the row's element id is `role-<id>`.
    pub id: SharedString,
    pub name: SharedString,
    /// 0xRRGGBB, or 0 for none (drawn in `--fg-2`).
    pub color: u32,
    pub count: u32,
}

/// One permission row: on is allow, off is inherit.
#[derive(Clone, Debug)]
pub struct PermToggle {
    pub id: SharedString,
    pub label: SharedString,
    pub hint: SharedString,
    pub on: bool,
    pub disabled: bool,
    /// Why it is disabled, drawn under it (`disabledHint`).
    pub reason: Option<SharedString>,
}

#[derive(Clone, Debug)]
pub struct PermGroup {
    pub title: SharedString,
    pub rows: Vec<PermToggle>,
}

/// The editor's fixed copy.
#[derive(Clone, Debug)]
pub struct EditorLabels {
    pub new_role: SharedString,
    pub name: SharedString,
    pub color: SharedString,
    /// The two display options: "show separately in the member list", "anyone can mention this role" and its hint.
    pub hoist: SharedString,
    pub mentionable: SharedString,
    pub mentionable_hint: SharedString,
}

/// The editor's display options: the two check boxes' states, and whether they may be changed (else shown read-only).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayOptions {
    pub hoist: bool,
    pub mentionable: bool,
    pub editable: bool,
}

type OnId = Rc<dyn Fn(&str, &mut Window, &mut App)>;
type OnMenu = Rc<dyn Fn(&str, Point<Pixels>, &mut Window, &mut App)>;
type HasMenu = Rc<dyn Fn(&str) -> bool>;
type OnColor = Rc<dyn Fn(u32, &mut Window, &mut App)>;
type OnPermission = Rc<dyn Fn(&str, bool, &mut Window, &mut App)>;
type OnOption = Rc<dyn Fn(&str, bool, &mut Window, &mut App)>;
type OnNew = Rc<dyn Fn(&mut Window, &mut App)>;
/// The automation build's bounds probe, laid over an element by its id.
pub type Probe = Rc<dyn Fn(&str) -> gpui::AnyElement>;

#[derive(IntoElement)]
pub struct RoleEditor {
    id: ElementId,
    roles: Vec<EditorRole>,
    selected: SharedString,
    /// The focus handles of the rows, then "New role" (the screen keeps them, so the arrows can move between them).
    focus: Vec<FocusHandle>,
    on_select: Option<OnId>,
    on_new: Option<OnNew>,
    /// Which rows have a context menu, and the handler that opens it.
    menu: Option<(HasMenu, OnMenu)>,
    name: Entity<InputState>,
    name_read_only: bool,
    name_error: Option<SharedString>,
    name_overlay: Option<gpui::AnyElement>,
    /// The swatches (value, name); none for @everyone, which has no colour.
    colors: Option<Vec<(u32, SharedString)>>,
    color: u32,
    on_color: Option<OnColor>,
    options: Option<DisplayOptions>,
    option_focus: Vec<FocusHandle>,
    on_option: Option<OnOption>,
    groups: Vec<PermGroup>,
    on_permission: Option<OnPermission>,
    labels: EditorLabels,
    status: Option<(SharedString, bool)>,
    probe: Option<Probe>,
    /// The settings redesign (Task 18): the list's note under it, and the editor column the screen builds (its header
    /// and accordions) in place of the name, colours, options and permission grid.
    list_note: Option<SharedString>,
    editor: Option<gpui::AnyElement>,
}

impl RoleEditor {
    pub fn new(
        id: impl Into<ElementId>,
        roles: Vec<EditorRole>,
        selected: impl Into<SharedString>,
        name: &Entity<InputState>,
        labels: EditorLabels,
    ) -> Self {
        Self {
            id: id.into(),
            roles,
            selected: selected.into(),
            focus: Vec::new(),
            on_select: None,
            on_new: None,
            menu: None,
            name: name.clone(),
            name_read_only: false,
            name_error: None,
            name_overlay: None,
            colors: None,
            color: 0,
            on_color: None,
            options: None,
            option_focus: Vec::new(),
            on_option: None,
            groups: Vec::new(),
            on_permission: None,
            labels,
            status: None,
            probe: None,
            list_note: None,
            editor: None,
        }
    }

    /// The settings redesign's layout (METRICS.md §6): a 220px list, highest first, with `note` under it, 24 from
    /// `editor`, which the screen builds.
    pub fn redesign(mut self, note: impl Into<SharedString>, editor: impl IntoElement) -> Self {
        self.list_note = Some(note.into());
        self.editor = Some(editor.into_any_element());
        self
    }

    /// One focus handle per role, then one for "New role" when it is offered.
    pub fn focus(mut self, handles: Vec<FocusHandle>) -> Self {
        self.focus = handles;
        self
    }

    pub fn on_select(mut self, f: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(f));
        self
    }

    /// Offers "New role" (absent when this account may not make roles).
    pub fn on_new(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_new = Some(Rc::new(f));
        self
    }

    /// A row's context menu (Ruling X): `has` says which rows have one; `open` opens it at a point.
    pub fn menu(
        mut self,
        has: impl Fn(&str) -> bool + 'static,
        open: impl Fn(&str, Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.menu = Some((Rc::new(has), Rc::new(open)));
        self
    }

    pub fn name_read_only(mut self, read_only: bool) -> Self {
        self.name_read_only = read_only;
        self
    }

    /// An element laid over the name field's text (the automation build's typed-text probe).
    pub fn name_overlay(mut self, overlay: impl IntoElement) -> Self {
        self.name_overlay = Some(overlay.into_any_element());
        self
    }

    pub fn name_error(mut self, error: Option<SharedString>) -> Self {
        self.name_error = error;
        self
    }

    pub fn colors(mut self, colors: Option<Vec<(u32, SharedString)>>, chosen: u32) -> Self {
        self.colors = colors;
        self.color = chosen;
        self
    }

    pub fn on_color(mut self, f: impl Fn(u32, &mut Window, &mut App) + 'static) -> Self {
        self.on_color = Some(Rc::new(f));
        self
    }

    /// The display options block between the colours and the permissions: absent for `None` (@everyone), read-only
    /// when `editable` is false.
    pub fn options(mut self, options: Option<DisplayOptions>) -> Self {
        self.options = options;
        self
    }

    /// The focus handles of the two option check boxes (show separately, mentionable).
    pub fn option_focus(mut self, handles: Vec<FocusHandle>) -> Self {
        self.option_focus = handles;
        self
    }

    /// A check box toggled: the option (`"hoist"` or `"mentionable"`) and its new state.
    pub fn on_option(mut self, f: impl Fn(&str, bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_option = Some(Rc::new(f));
        self
    }

    pub fn groups(mut self, groups: Vec<PermGroup>) -> Self {
        self.groups = groups;
        self
    }

    pub fn on_permission(
        mut self,
        f: impl Fn(&str, bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_permission = Some(Rc::new(f));
        self
    }

    /// The automation build's probe: each role row (`role-<id>`, and `role-open-<id>` for the open one), "New role"
    /// (`role-new`), the name field (`role-name`) and each switch (`perm-<key>`, with `perm-<key>-on` while it is on and
    /// `perm-<key>-locked` while it is disabled) report their bounds, and so does each display check box
    /// (`role-opt-hoist`, `role-opt-mentionable`, with `-on` while checked and `-locked` while read-only).
    pub fn probe(mut self, probe: Probe) -> Self {
        self.probe = Some(probe);
        self
    }

    /// The live line under the editor (saving, saved, refused); `true` is a refusal, in the danger colour.
    pub fn status(mut self, status: Option<(SharedString, bool)>) -> Self {
        self.status = status;
        self
    }
}

/// The chosen swatch's ring: its own colour outside, `--bg` between (the first CSS shadow is painted on top, GPUI paints
/// them in order).
/// The chosen swatch's ring, `box-shadow: 0 0 0 2px var(--bg), 0 0 0 3.5px var(--d-swatch)`: a shadow's corners grow with
/// its spread (the swatch's 6px radius is 8px at the `--bg` ring and 9.5px at the outer one), where GPUI's spread keeps
/// the element's own radius. So the rings are two rounded squares behind the swatch.
fn ringed(c: gpui::Hsla, swatch: impl IntoElement) -> impl IntoElement {
    let layer = |inset: f32, fill: gpui::Hsla| {
        div()
            .absolute()
            .top(px(-inset))
            .left(px(-inset))
            .size(SWATCH + px(2. * inset))
            .rounded(radius::MD + px(inset))
            .bg(fill)
    };
    div()
        .relative()
        .flex_none()
        .size(SWATCH)
        .child(layer(RING_OUTER, c))
        .child(layer(RING_INNER, color::BG))
        .child(swatch)
}

impl RenderOnce for RoleEditor {
    fn render(mut self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let redesign = self.editor.is_some();
        let id_text: SharedString = format!("{:?}", self.id).into();
        let rows_n = self.roles.len() + usize::from(self.on_new.is_some());
        let focus = Rc::new(self.focus);
        let handle = |i: usize| focus.get(i).cloned();
        // Up and Down move between the rows and "New role", wrapping (RoleEditor.tsx `onListKey`).
        let arrows = {
            let focus = focus.clone();
            move |i: usize, e: &KeyDownEvent, window: &mut Window, cx: &mut App| -> bool {
                let m = &e.keystroke.modifiers;
                if m.modified() || rows_n == 0 || focus.len() < rows_n {
                    return false;
                }
                let next = match e.keystroke.key.as_str() {
                    "down" => (i + 1) % rows_n,
                    "up" => (i + rows_n - 1) % rows_n,
                    _ => return false,
                };
                window.focus(&focus[next], cx);
                true
            }
        };
        let arrows = Rc::new(arrows);

        let mut track = div()
            .flex_none()
            .min_w_full()
            .flex()
            .flex_col()
            .gap(LIST_GAP);
        for (i, role) in self.roles.iter().enumerate() {
            let dot = if role.color == 0 {
                color::FG_2
            } else {
                rgb(role.color).into()
            };
            let selected = role.id == self.selected;
            let has_menu = self.menu.as_ref().is_some_and(|(has, _)| has(&role.id));
            let laid_out: Rc<std::cell::Cell<Option<gpui::Bounds<Pixels>>>> = Rc::default();
            let record = laid_out.clone();
            let mut row = div()
                .id(SharedString::from(format!("role-{}", role.id)))
                .relative()
                .h(if redesign {
                    crate::tokens::settings::ROLE_ROW_H
                } else {
                    ROW_H
                })
                .px(if redesign {
                    crate::tokens::settings::ROLE_ROW_PAD_X
                } else {
                    ROW_PAD_X
                })
                .flex()
                .items_center()
                .gap(ROW_GAP)
                .rounded(radius::MD)
                .cursor_pointer()
                .hover(|s| s.bg(color::HOVER))
                .focus_visible(|s| s.shadow(focus_ring()))
                .child(
                    gpui::canvas(move |b, _, _| record.set(Some(b)), |_, _, _, _| {})
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                )
                .child(
                    div()
                        .flex_none()
                        .size(if redesign {
                            crate::tokens::settings::ROLE_DOT
                        } else {
                            DOT
                        })
                        .rounded(radius::PILL)
                        .bg(dot),
                )
                .child(div().flex_1().min_w_0().flex().child({
                    let name = line(
                        role.name.clone(),
                        text::SM,
                        crate::text::root_line_height(text::SM),
                        color::FG,
                    )
                    .ellipsis();
                    // The current role is bold in the redesign.
                    if redesign && selected {
                        name.weight(font::WEIGHT_LABEL)
                    } else {
                        name
                    }
                }))
                .child(line(
                    role.count.to_string(),
                    text::META,
                    crate::text::root_line_height(text::META),
                    color::FG_3,
                ));
            if selected {
                row = row.bg(color::SURFACE_HI);
                if redesign {
                    // A 2px inset accent bar at the left.
                    row = row.child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left_0()
                            .w(crate::tokens::settings::ROLE_BAR)
                            .bg(color::ACCENT),
                    );
                }
            }
            if let Some(p) = &self.probe {
                row = row.child(p(&format!("role-{}", role.id)));
                if selected {
                    row = row.child(p(&format!("role-open-{}", role.id)));
                }
            }
            if let Some(h) = handle(i) {
                row = row.track_focus(&h.tab_stop(true));
            }
            row = row
                .a11y(Role::Button, format!("{}, {}", role.name, role.count))
                .aria_selected(selected);
            if let Some(f) = self.on_select.clone() {
                let key = role.id.clone();
                row = row.on_click(move |_: &ClickEvent, window, cx| f(&key, window, cx));
            }
            let menu = has_menu
                .then(|| self.menu.as_ref().map(|(_, open)| open.clone()))
                .flatten();
            if let Some(open) = menu.clone() {
                let key = role.id.clone();
                row =
                    row.on_mouse_down(MouseButton::Right, move |e: &MouseDownEvent, window, cx| {
                        open(&key, e.position, window, cx);
                        cx.stop_propagation();
                    });
            }
            let (arrows, key) = (arrows.clone(), role.id.clone());
            row = row.on_key_down(move |e: &KeyDownEvent, window, cx| {
                if arrows(i, e, window, cx) {
                    cx.stop_propagation();
                } else if opens_context_menu(&e.keystroke)
                    && let Some(open) = &menu
                {
                    // From the keyboard the menu opens under the row (RoleEditor.tsx anchors it to the row).
                    let at = laid_out
                        .get()
                        .map_or_else(|| window.mouse_position(), |b| b.bottom_left());
                    open(&key, at, window, cx);
                    cx.stop_propagation();
                }
            });
            track = track.child(row);
        }
        if let Some(on_new) = self.on_new.clone() {
            let i = self.roles.len();
            let mut row = div()
                .id(SharedString::from(format!("{id_text}-new")))
                .debug_selector(|| "role-new".to_owned())
                .h(ROW_H)
                .px(ROW_PAD_X)
                .flex()
                .items_center()
                .gap(NEW_GAP)
                .rounded(radius::MD)
                .cursor_pointer()
                .hover(|s| s.bg(color::HOVER))
                .focus_visible(|s| s.shadow(focus_ring()))
                .child(
                    Icon::new(IconName::Plus)
                        .size(NEW_ICON)
                        .color(color::ACCENT),
                )
                .child(line(
                    self.labels.new_role.clone(),
                    text::UI,
                    crate::text::root_line_height(text::UI),
                    color::ACCENT,
                ))
                .relative()
                .children(self.probe.as_ref().map(|p| p("role-new")))
                .on_click(move |_: &ClickEvent, window, cx| on_new(window, cx))
                .a11y(Role::Button, self.labels.new_role.clone());
            if let Some(h) = handle(i) {
                row = row.track_focus(&h.tab_stop(true));
            }
            let arrows = arrows.clone();
            row = row.on_key_down(move |e: &KeyDownEvent, window, cx| {
                if arrows(i, e, window, cx) {
                    cx.stop_propagation();
                }
            });
            track = track.child(row);
        }
        if let Some(editor) = self.editor.take() {
            let mut column = div()
                .flex_none()
                .w(crate::tokens::settings::ROLES_LIST_W)
                .flex()
                .flex_col()
                .gap(crate::tokens::settings::NOTE_GAP)
                .child(div().flex().child(track));
            if let Some(note) = self.list_note.take() {
                column = column.child(crate::a11y::paragraph(
                    note.clone(),
                    flow_paragraph(
                        note,
                        text::XS,
                        crate::text::root_line_height(text::XS),
                        color::FG_3,
                    ),
                ));
            }
            return div()
                .id(self.id)
                .flex()
                .items_start()
                .gap(crate::tokens::settings::ROLES_GAP)
                .child(column)
                .child(div().flex_1().min_w_0().child(editor))
                .into_any_element();
        }
        // The column is 200px; the track is at least that, and as wide as its widest row's content.
        let list = div().flex_none().w(LIST_W).flex().child(track);

        // The head: the name field (flex 1 1 200px) and the colours, wrapping, bottom aligned.
        let mut field = TextField::new(
            SharedString::from(format!("{id_text}-name")),
            self.labels.name.clone(),
            &self.name,
        )
        .disabled(self.name_read_only);
        if let Some(overlay) = self.name_overlay.take() {
            field = field.text_overlay(overlay);
        }
        if let Some(e) = self.name_error.clone() {
            field = field.error(e);
        }
        let mut head = div().flex().flex_wrap().items_end().gap(EDITOR_GAP).child(
            div()
                .flex_grow(1.)
                .flex_shrink(1.)
                .flex_basis(FIELD_BASIS)
                .min_w_0()
                .relative()
                .child(field)
                .children(self.probe.as_ref().map(|p| p("role-name"))),
        );
        if let Some(colors) = self.colors.clone() {
            let chosen = self.color;
            let mut group = div().flex().flex_wrap().gap(SWATCH_GAP);
            for (value, name) in colors {
                let c: gpui::Hsla = rgb(value).into();
                let mut swatch = div()
                    .id(SharedString::from(format!("role-colour-{value:06x}")))
                    .a11y(Role::RadioButton, name.clone())
                    .toggled(value == chosen)
                    .flex_none()
                    .size(SWATCH)
                    .rounded(radius::MD)
                    .bg(c)
                    .cursor_pointer()
                    .tab_index(0)
                    .focus_visible(|s| s.shadow(focus_ring()))
                    .tooltip(crate::components::tooltip::tooltip(name.clone(), &[]));
                if let Some(f) = self.on_color.clone() {
                    swatch = swatch.on_click(move |_: &ClickEvent, window, cx| {
                        if value != chosen {
                            f(value, window, cx);
                        }
                    });
                }
                group = group.child(if value == chosen {
                    ringed(c, swatch).into_any_element()
                } else {
                    swatch.into_any_element()
                });
            }
            head = head.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(SWATCH_GAP)
                    .min_w_0()
                    .child(line(
                        self.labels.color.clone(),
                        text::XS,
                        crate::text::root_line_height(text::XS),
                        color::FG_2,
                    ))
                    .child(group),
            );
        }

        // The permission groups: one 10px-radius card with a hairline edge.
        let mut grid = div()
            .flex()
            .flex_col()
            .min_w_0()
            .overflow_hidden()
            .border_1()
            .border_color(color::HAIRLINE)
            .rounded(radius::XL);
        for (g, group) in self.groups.into_iter().enumerate() {
            let mut title = div()
                .pt(TITLE_TOP)
                .pb(TITLE_BOTTOM)
                .px(PAD_X)
                .bg(color::BG_2)
                .child(
                    line(
                        group.title.to_uppercase(),
                        text::MICRO,
                        crate::text::root_line_height(text::MICRO),
                        color::FG_3,
                    )
                    .weight(font::WEIGHT_LABEL)
                    .tracking(LABEL_TRACKING_WIDE),
                );
            if g > 0 {
                title = title.border_t_1().border_color(color::HAIRLINE);
            }
            grid = grid.child(title);
            for row in group.rows {
                grid = grid.child(perm_row(
                    &id_text,
                    row,
                    self.on_permission.clone(),
                    self.probe.clone(),
                ));
            }
        }

        let mut editor = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(EDITOR_GAP)
            .child(head);
        if let Some(o) = self.options {
            let rows = [
                ("hoist", self.labels.hoist.clone(), None, o.hoist),
                (
                    "mentionable",
                    self.labels.mentionable.clone(),
                    Some(self.labels.mentionable_hint.clone()),
                    o.mentionable,
                ),
            ];
            let mut block = div().flex().flex_col().min_w_0();
            for (i, (key, label, hint, checked)) in rows.into_iter().enumerate() {
                block = block.child(option_row(
                    key,
                    label,
                    hint,
                    checked,
                    o.editable,
                    self.option_focus.get(i).cloned(),
                    self.on_option.clone(),
                    self.probe.clone(),
                ));
            }
            editor = editor.child(block);
        }
        editor = editor.child(grid);
        if let Some((status, alert)) = self.status
            && !status.is_empty()
        {
            editor = editor.child(line(
                status,
                text::XS,
                crate::text::root_line_height(text::XS),
                if alert { color::DANGER } else { color::FG_2 },
            ));
        }

        div()
            .id(self.id)
            .flex()
            .items_start()
            .gap(GRID_GAP)
            .child(list)
            .child(editor)
            .into_any_element()
    }
}

/// The settings redesign's swatch (METRICS.md "Colour swatch"): 22 x 22, radius 6, 8 apart.
const ROW_SWATCH: Pixels = px(22.);
const ROW_SWATCH_GAP: Pixels = px(8.);
/// The "no colour" swatch's ban glyph.
const NONE_GLYPH: Pixels = px(12.);

/// The chosen row swatch's ring (METRICS.md "Colour swatch"): a 2px `--surface` gap, then a 2px `--accent` ring, as two
/// rounded squares behind the swatch (see [`ringed`]).
fn row_ringed(swatch: impl IntoElement) -> impl IntoElement {
    let layer = |inset: f32, fill: gpui::Hsla| {
        div()
            .absolute()
            .top(px(-inset))
            .left(px(-inset))
            .size(ROW_SWATCH + px(2. * inset))
            .rounded(radius::MD + px(inset))
            .bg(fill)
    };
    div()
        .relative()
        .flex_none()
        .size(ROW_SWATCH)
        .child(layer(4., color::ACCENT))
        .child(layer(2., color::SURFACE))
        .child(swatch)
}

/// The colour swatches of the Roles Colour row as one radio group (server-05b-roles-all-open.png): 22px squares 8px
/// apart, the chosen one ringed, each named and with its name as a tooltip. Colour `0` is "no colour": a 1px `--edge`
/// square with the ban glyph. `on_color` hears a swatch other than the chosen one.
pub fn swatches(
    colors: Vec<(u32, SharedString)>,
    chosen: u32,
    on_color: Option<impl Fn(u32, &mut Window, &mut App) + 'static>,
) -> gpui::AnyElement {
    let on_color: Option<OnColor> = on_color.map(|f| Rc::new(f) as OnColor);
    let mut group = div().flex().flex_none().items_center().gap(ROW_SWATCH_GAP);
    for (value, name) in colors {
        let mut swatch = div()
            .id(SharedString::from(format!("role-colour-{value:06x}")))
            .a11y(Role::RadioButton, name.clone())
            .toggled(value == chosen)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(ROW_SWATCH)
            .rounded(radius::MD)
            .cursor_pointer()
            .tab_index(0)
            .focus_visible(|s| s.shadow(focus_ring()))
            .tooltip(crate::components::tooltip::tooltip(name.clone(), &[]));
        swatch = if value == 0 {
            swatch
                .border_1()
                .border_color(color::EDGE)
                .bg(color::SURFACE)
                .child(Icon::new(IconName::Ban).size(NONE_GLYPH).color(color::FG_2))
        } else {
            swatch.bg(gpui::Hsla::from(rgb(value)))
        };
        if let Some(f) = on_color.clone() {
            swatch = swatch.on_click(move |_: &ClickEvent, window, cx| {
                if value != chosen {
                    f(value, window, cx);
                }
            });
        }
        group = group.child(if value == chosen {
            row_ringed(swatch).into_any_element()
        } else {
            swatch.into_any_element()
        });
    }
    group.into_any_element()
}

/// One display check box row: the box, its label, and the hint under it as the box's description. One Tab stop, Space
/// and Enter toggle it; read-only, it stays focusable and ignores activation.
#[allow(clippy::too_many_arguments)]
fn option_row(
    key: &'static str,
    label: SharedString,
    hint: Option<SharedString>,
    checked: bool,
    editable: bool,
    focus: Option<FocusHandle>,
    on_option: Option<OnOption>,
    probe: Option<Probe>,
) -> gpui::AnyElement {
    let id = format!("role-opt-{key}");
    let mut text_col = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .child(flow_paragraph(
            label.clone(),
            text::BASE,
            crate::text::root_line_height(text::BASE),
            if editable { color::FG } else { color::FG_2 },
        ));
    if let Some(hint) = hint.clone() {
        text_col = text_col.child(flow_paragraph(
            hint,
            text::META,
            crate::text::root_line_height(text::META),
            color::FG_3,
        ));
    }
    let mut row = div()
        .id(SharedString::from(id.clone()))
        .relative()
        .debug_selector({
            // The test build's name: `-on` while checked, `-locked` while read-only.
            let name = format!(
                "{id}{}{}",
                if checked { "-on" } else { "" },
                if editable { "" } else { "-locked" }
            );
            move || name
        })
        .a11y(Role::CheckBox, label)
        .toggled(checked)
        .flex()
        .items_start()
        .gap(OPTION_GAP)
        .min_h(OPTION_MIN_H)
        .min_w_0()
        .tab_index(0)
        .focus_visible(|s| s.shadow(focus_ring()))
        .child(div().mt(OPTION_BOX_TOP).child(check_box(
            SharedString::from(format!("{id}-box")),
            checked,
            !editable,
        )))
        .child(text_col);
    if let Some(hint) = hint {
        row = row.aria_description(hint);
    }
    if let Some(h) = focus {
        row = row.track_focus(&h.tab_stop(true));
    }
    row = if editable {
        row.cursor_pointer()
    } else {
        row.cursor_not_allowed().node_props(|n| n.set_disabled())
    };
    if let Some(f) = on_option {
        row = row.on_click(move |_: &ClickEvent, window, cx| {
            if editable {
                f(key, !checked, window, cx);
            }
        });
    }
    if let Some(p) = probe {
        row = row.child(p(&id));
        if checked {
            row = row.child(p(&format!("{id}-on")));
        }
        if !editable {
            row = row.child(p(&format!("{id}-locked")));
        }
    }
    row.into_any_element()
}

/// A toggle row (`.d-permission-grid__row--toggle`): the name over its description at 1.35, the switch on the right, and
/// the reason it is disabled under both.
fn perm_row(
    id_text: &str,
    row: PermToggle,
    on_change: Option<OnPermission>,
    probe: Option<Probe>,
) -> gpui::AnyElement {
    // `.d-permission-grid__row--toggle .d-toggle__label` is `--fg` whether or not the row is disabled (the grid's
    // disabled `__name` rule does not reach a toggle row's label); the switch dims.
    let name_colour = color::FG;
    let words = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .child(flow_paragraph(
            row.label.clone(),
            text::SM,
            line_height(text::SM, TEXT_LEADING),
            name_colour,
        ))
        .child(flow_paragraph(
            row.hint.clone(),
            text::META,
            line_height(text::META, TEXT_LEADING),
            color::FG_3,
        ));
    let mut toggle = Toggle::new(
        SharedString::from(format!("perm-{}", row.id)),
        row.label.clone(),
        row.on,
    )
    .fit(Fit::Tight)
    .disabled(row.disabled);
    if let Some(f) = on_change {
        let (key, disabled) = (row.id.clone(), row.disabled);
        toggle = toggle.on_change(move |on, window, cx| {
            if !disabled {
                f(&key, on, window, cx);
            }
        });
    }
    let mut out = div()
        .id(SharedString::from(format!("{id_text}-row-{}", row.id)))
        .flex()
        .flex_wrap()
        .items_center()
        .gap(ROW_INNER_GAP)
        .min_h(px(ROW_CONTENT_H) + ROW_PAD_Y * 2. + px(1.))
        .px(PAD_X)
        .py(ROW_PAD_Y)
        .border_t_1()
        .border_color(color::HAIRLINE)
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(ROW_INNER_GAP)
                .child(words)
                .child(
                    div()
                        .flex_none()
                        .relative()
                        .mt(px(-switch_nudge(&row.hint, TEXT_COLUMN_W)))
                        .debug_selector({
                            let (key, on) = (row.id.clone(), row.on);
                            move || {
                                if on {
                                    format!("perm-{key}-on")
                                } else {
                                    format!("perm-{key}")
                                }
                            }
                        })
                        .child(toggle)
                        .children(probe.as_ref().map(|p| p(&format!("perm-{}", row.id))))
                        // The switch's state, for the automation build: on, and disabled.
                        .children(
                            probe
                                .as_ref()
                                .filter(|_| row.on)
                                .map(|p| p(&format!("perm-{}-on", row.id))),
                        )
                        .children(
                            probe
                                .as_ref()
                                .filter(|_| row.disabled)
                                .map(|p| p(&format!("perm-{}-locked", row.id))),
                        ),
                ),
        );
    if let Some(reason) = row.reason {
        out = out.child(div().w_full().child(flow_paragraph(
            reason,
            text::META,
            crate::text::root_line_height(text::META),
            color::FG_2,
        )));
    }
    out.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A row with one line of description (the roles fixture: 31.046875px of text, an odd number of layout units, so
    /// Chromium's centring truncates) lifts its switch; a row of two lines (45.21875px) or none centres exactly and does not.
    /// The parity is what counts: Read history's hint (Part C wave 4) runs to three lines and lifts like one.
    #[test]
    fn a_single_line_switch_centres_on_its_label() {
        let hint = "See text and voice channels";
        assert_eq!(switch_nudge(hint, TEXT_COLUMN_W), SWITCH_NUDGE);
        let two = "Open the files sent in a channel. Members see them only as their roles allow, in every channel they can read.";
        assert_eq!(
            crate::text::wrap_mono(two, crate::text::columns(text::META, TEXT_COLUMN_W)).len(),
            2
        );
        assert_eq!(switch_nudge(two, TEXT_COLUMN_W), 0.0);
        let three = "Open the files sent in a channel. Messages from before someone joined reach them only if a member’s device shares them, within the channel’s history setting.";
        assert_eq!(switch_nudge(three, TEXT_COLUMN_W), SWITCH_NUDGE);
        assert_eq!(switch_nudge("", TEXT_COLUMN_W), 0.0);
    }

    /// The display options' keyboard and screen-reader contract: each box is a checkbox node carrying its checked
    /// state, one Tab stop, and Space toggles it; read-only, the node is disabled and Space does nothing.
    type Seen = Rc<std::cell::RefCell<Vec<(String, bool)>>>;

    struct Host {
        name: Entity<InputState>,
        focus: Vec<FocusHandle>,
        editable: bool,
        seen: Seen,
    }

    impl gpui::Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            let seen = self.seen.clone();
            RoleEditor::new(
                "role-editor",
                vec![EditorRole {
                    id: "a".into(),
                    name: "vip".into(),
                    color: 0,
                    count: 1,
                }],
                "a",
                &self.name,
                EditorLabels {
                    new_role: "New".into(),
                    name: "Name".into(),
                    color: "Colour".into(),
                    hoist: "Show separately".into(),
                    mentionable: "Mentionable".into(),
                    mentionable_hint: "A hint".into(),
                },
            )
            .options(Some(DisplayOptions {
                hoist: true,
                mentionable: false,
                editable: self.editable,
            }))
            .option_focus(self.focus.clone())
            .on_option(move |key, on, _, _| seen.borrow_mut().push((key.to_owned(), on)))
        }
    }

    /// The (role, label, toggled, disabled) of the drawn checkbox nodes, and the focused node's label.
    #[allow(clippy::type_complexity)]
    fn tree(
        vcx: &mut gpui::VisualTestContext,
    ) -> (
        Vec<(String, gpui::accesskit::Toggled, bool)>,
        Option<String>,
    ) {
        vcx.update(|window, cx| {
            window.activate_a11y_for_test();
            window.refresh();
            window.draw(cx).clear(cx);
            window.refresh();
            window.draw(cx).clear(cx);
            let u = window.a11y_tree_update().expect("a tree");
            let boxes = u
                .nodes
                .iter()
                .filter(|(_, n)| n.role() == gpui::accesskit::Role::CheckBox)
                .map(|(_, n)| {
                    (
                        n.label().unwrap_or_default().to_owned(),
                        n.toggled().expect("a checked state"),
                        n.is_disabled(),
                    )
                })
                .collect();
            let focused = u
                .nodes
                .iter()
                .find(|(id, _)| *id == u.focus)
                .and_then(|(_, n)| n.label().map(str::to_owned));
            (boxes, focused)
        })
    }

    /// Space pressed and released on the focused element (GPUI activates a focused element on the key's release).
    fn press_space(vcx: &mut gpui::VisualTestContext) {
        press(vcx, "space");
    }

    fn press(vcx: &mut gpui::VisualTestContext, name: &'static str) {
        use gpui::InputEvent as _;
        let key = gpui::Keystroke::parse(name).unwrap();
        vcx.update(|window, cx| {
            window.dispatch_event(
                gpui::KeyDownEvent {
                    keystroke: key.clone(),
                    is_held: false,
                    prefer_character_input: false,
                }
                .to_platform_input(),
                cx,
            );
            window.dispatch_event(gpui::KeyUpEvent { keystroke: key }.to_platform_input(), cx);
        });
    }

    fn host(cx: &mut gpui::TestAppContext, editable: bool) -> (&mut gpui::VisualTestContext, Seen) {
        use gpui::AppContext as _;
        let seen: Seen = Rc::default();
        let log = seen.clone();
        cx.update(|cx| {
            gpui_component::init(cx);
            cx.set_reduce_motion(true);
        });
        let (_, vcx) = cx.add_window_view(move |window, cx| Host {
            name: cx.new(|cx| InputState::new(window, cx)),
            focus: vec![cx.focus_handle(), cx.focus_handle()],
            editable,
            seen: log,
        });
        (vcx, seen)
    }

    #[gpui::test]
    fn the_option_boxes_are_checkboxes_with_one_tab_stop_each_and_space_toggles(
        cx: &mut gpui::TestAppContext,
    ) {
        use gpui::accesskit::Toggled;
        let (vcx, seen) = host(cx, true);
        let (boxes, _) = tree(vcx);
        assert_eq!(
            boxes,
            [
                ("Show separately".to_owned(), Toggled::True, false),
                ("Mentionable".to_owned(), Toggled::False, false)
            ]
        );
        // Tab walks the stops and wraps: the name field, then each box once, then the name field again.
        let mut stops = Vec::new();
        for _ in 0..7 {
            vcx.update(|window, cx| window.focus_next(cx));
            stops.push(tree(vcx).1.unwrap_or_default());
        }
        assert_eq!(
            stops,
            [
                "Name",
                "Show separately",
                "Mentionable",
                "Name",
                "Show separately",
                "Mentionable",
                "Name"
            ],
            "one Tab stop per box"
        );
        // Space on the focused box toggles it.
        for (label, key, on) in [
            ("Mentionable", "mentionable", true),
            ("Show separately", "hoist", false),
        ] {
            let mut now = None;
            for _ in 0..8 {
                vcx.update(|window, cx| window.focus_next(cx));
                now = tree(vcx).1;
                if now.as_deref() == Some(label) {
                    break;
                }
            }
            assert_eq!(now.as_deref(), Some(label));
            press_space(vcx);
            assert_eq!(seen.borrow().last(), Some(&(key.to_owned(), on)));
        }
        assert_eq!(seen.borrow().len(), 2);
        // Enter activates the focused box too.
        press(vcx, "enter");
        assert_eq!(seen.borrow().last(), Some(&("hoist".to_owned(), false)));
        assert_eq!(seen.borrow().len(), 3);
    }

    #[gpui::test]
    fn read_only_option_boxes_are_disabled_and_ignore_space(cx: &mut gpui::TestAppContext) {
        let (vcx, seen) = host(cx, false);
        let (boxes, _) = tree(vcx);
        assert_eq!(boxes.len(), 2);
        assert!(boxes.iter().all(|(_, _, disabled)| *disabled), "{boxes:?}");
        for _ in 0..8 {
            vcx.update(|window, cx| window.focus_next(cx));
            press_space(vcx);
        }
        assert!(seen.borrow().is_empty(), "{:?}", seen.borrow());
    }
}
