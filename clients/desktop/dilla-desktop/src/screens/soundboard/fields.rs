//! The name and icon of a sound's dialog: the icon button with its popover of 24 icons beside the name field (at most
//! 24 characters, with a counter; the field takes no more). The part holds what is entered and draws the row; its dialog subscribes to
//! [`SoundFields::name`], says what stands against the name ([`SoundFields::problem`]) and saves.

use dilla_client::features::server_admin::nfc;
use dilla_client::features::soundboard::{AssetId, name_key, normalise_name};
use dilla_client::state::soundboard::Catalog;
use dilla_desktop_ui::IconName;
use dilla_desktop_ui::a11y::{Accessible, Live, Role};
use dilla_desktop_ui::components::POPOVER_PRIORITY;
use dilla_desktop_ui::components::dialog::Dialog;
use dilla_desktop_ui::components::icon_button::{IconButton, IconButtonSize};
use dilla_desktop_ui::icon::Icon;
use dilla_desktop_ui::metrics::{focus_ring, shadow_menu};
use dilla_desktop_ui::text::{flow_paragraph, line, root_line_height};
use dilla_desktop_ui::tokens::{color, font, radius, text};
use gpui::{
    AnyElement, App, AppContext, Context, Entity, EntityInputHandler, FocusHandle, Focusable, Hsla,
    InteractiveElement, IntoElement, ParentElement, Pixels, SharedString,
    StatefulInteractiveElement, Styled, Window, WindowId, anchored, deferred, div,
    prelude::FluentBuilder, px,
};
use gpui_component::input::{Input, InputState, Position};
use unicode_segmentation::UnicodeSegmentation;

use super::{m, ui_mut, ui_of};
use crate::strings::t;

/// The 24 icons a sound may carry, in the popover's order (interface spec, Icon).
pub const ICONS: [&str; 24] = [
    "megaphone",
    "bell",
    "music",
    "drum",
    "zap",
    "flame",
    "star",
    "heart",
    "smile",
    "frown",
    "trophy",
    "thumbs-up",
    "thumbs-down",
    "clock",
    "crown",
    "gift",
    "sparkles",
    "bug",
    "wind",
    "disc",
    "arrow-up",
    "activity",
    "x",
    "check",
];

/// The icon named `name`, or the speaker for a name that is not one of the app's icons (what a tile shows for an icon
/// it does not know).
pub fn icon_of(name: &str) -> IconName {
    IconName::ALL
        .iter()
        .copied()
        .find(|i| i.name() == name)
        .unwrap_or(IconName::Volume2)
}

/// The longest name, in characters (spec § Limits).
pub const NAME_MAX: usize = 24;

/// The longest name as it is typed, in bytes: a client refuses a longer one unread.
const NAME_BYTES: usize = NAME_MAX * 4;

/// The characters of `value` that count: after NFC and trimming, as the name is saved.
fn length(value: &str) -> usize {
    nfc(value).chars().count()
}

/// The field holds `value` as it stands: within the limits, and one line.
fn fits(value: &str) -> bool {
    length(value) <= NAME_MAX && value.len() <= NAME_BYTES && !value.contains(char::is_control)
}

/// What of `text` the field takes between `before` and `after`: its line breaks and other controls go, then its end is
/// cut, never inside a character as a person sees it, until the whole fits.
pub(super) fn cut(before: &str, text: &str, after: &str) -> String {
    let one_line: String = text.chars().filter(|c| !c.is_control()).collect();
    let one_line = if before.trim().is_empty() {
        one_line.trim_start()
    } else {
        &one_line
    };
    // No more than this can fit, and each step below reads all of what is left.
    let mut parts: Vec<&str> = one_line.graphemes(true).take(NAME_BYTES).collect();
    while !parts.is_empty() && !fits(&format!("{before}{}{after}", parts.concat())) {
        parts.pop();
    }
    parts.concat()
}

/// Why a name cannot be saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameProblem {
    Empty,
    TooLong,
    Taken,
}

/// The name check (Review Focus 2): a name is taken when another sound of the catalog than `except` has it, compared
/// after NFC, trimming and case folding (`name_key`). The length is counted after NFC and trimming.
fn name_problem(value: &str, catalog: &Catalog, except: Option<AssetId>) -> Option<NameProblem> {
    if value.trim().is_empty() {
        return Some(NameProblem::Empty);
    }
    let key = name_key(value);
    if catalog
        .entries
        .iter()
        .any(|e| Some(e.asset) != except && name_key(&e.name) == key)
    {
        return Some(NameProblem::Taken);
    }
    normalise_name(value)
        .is_none()
        .then_some(NameProblem::TooLong)
}

/// Brings the field back to a name it can hold: what was typed before the cursor is cut to the room there is, as a paste
/// is. Not while an input method composes: the letters typed for a word count for nothing until the word is chosen, so
/// the field cannot refuse them itself (`InputState::validate` would). Its undo history ends here.
pub(super) fn fit(s: &mut InputState, window: &mut Window, cx: &mut Context<InputState>) {
    let value = s.value();
    if fits(&value) || s.marked_text_range(window, cx).is_some() {
        return;
    }
    let (before, after) = value.split_at(s.cursor());
    let after = after.to_owned();
    let mut kept: String = before.chars().filter(|c| !c.is_control()).collect();
    while !kept.is_empty() && !fits(&format!("{kept}{after}")) {
        let last = kept.grapheme_indices(true).next_back();
        kept.truncate(last.map_or(0, |(at, _)| at));
    }
    let at = kept.chars().count() as u32;
    let focused = s.focus_handle(cx).is_focused(window);
    let mut whole = format!("{kept}{after}");
    if !fits(&whole) {
        // A value that was set, not typed.
        whole = cut("", &whole, "");
    }
    s.set_value(whole, window, cx);
    if focused {
        s.set_cursor_position(Position::new(0, at), window, cx);
    }
}

/// The frame of the add and the edit dialog: its width, the close button in its header and its Cancel, which wait while
/// `busy`. `ids`: the dialog's and the close button's.
pub(super) fn dialog_frame(
    w: WindowId,
    ids: (&'static str, &'static str),
    title: &'static str,
    cancel: &'static str,
    busy: bool,
    close: fn(WindowId, &mut App),
) -> Dialog {
    let (id, close_id) = ids;
    // The header close button (add-sound.png): closes as Cancel and Escape do.
    let x = IconButton::new(close_id, IconName::X, t("dialog.close"))
        .size(IconButtonSize::S28)
        .disabled(busy)
        .on_click(move |_, _, cx| close(w, cx));
    Dialog::new(id, title, cancel)
        .width(m::DIALOG_W)
        .can_close(!busy)
        .trail(div().debug_selector(move || close_id.to_owned()).child(x))
        .on_close(move |_, cx| close(w, cx))
}

/// A line of words behind a warning triangle, read out as it arrives; the same words again under another `nr`.
pub(super) fn alert(
    id: &'static str,
    nr: usize,
    words: String,
    tone: Hsla,
    boxed: bool,
) -> AnyElement {
    let (size, lh, glyph, gap, fg): (Pixels, _, _, _, _) = if boxed {
        (
            text::BTN,
            m::ALERT_LH,
            m::ALERT_GLYPH,
            m::ALERT_GAP,
            color::FG,
        )
    } else {
        (text::XS, m::HINT_LH, m::NOTE_GLYPH, m::NOTE_GAP, tone)
    };
    let mut row = div()
        .id((id, nr))
        .debug_selector(move || id.to_owned())
        .a11y(Role::Alert, words.clone())
        .live(Live::Assertive)
        .flex()
        .items_start()
        .gap(px(gap))
        .child(
            div().flex_none().pt(px(m::GLYPH_DROP)).child(
                Icon::new(IconName::TriangleAlert)
                    .size(px(glyph))
                    .color(tone),
            ),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(flow_paragraph(words, size, lh, fg)),
        );
    if boxed {
        row = row
            .py(px(m::ALERT_PAD_Y))
            .px(px(m::ALERT_PAD_X))
            .bg(color::BG_3)
            .border_1()
            .border_color(tone)
            .rounded(radius::SEG);
    }
    row.into_any_element()
}

/// A round play button, a preview to this device only. `look`: its size, its glyph's size and its edge. Off (`on`
/// false) where nothing can play: a preview goes through the call's own player.
pub(super) fn round_play(
    id: &'static str,
    label: &'static str,
    focus: &FocusHandle,
    (size, glyph, edge): (f32, f32, Hsla),
    on: bool,
    play: impl Fn(&mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .a11y(Role::Button, label)
        .track_focus(&focus.clone().tab_stop(on))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(size))
        .rounded(radius::PILL)
        .border_1()
        .border_color(edge)
        .focus_visible(|s| s.shadow(focus_ring()))
        .child(Icon::new(IconName::Play).size(px(glyph)).color(color::FG))
        .map(|b| {
            if on {
                b.cursor_pointer()
                    .hover(|s| s.bg(color::HOVER_ACTION))
                    .on_click(move |_, _, cx| play(cx))
            } else {
                b.opacity(m::FIELDS_OFF).node_props(|n| n.set_disabled())
            }
        })
}

/// The counter's colour for `count` characters typed.
fn counter_colour(count: usize) -> Hsla {
    if count >= NAME_MAX {
        color::WARN
    } else {
        color::FG_3
    }
}

/// The name's field, the icon and the icon's popover.
pub struct SoundFields {
    pub name: Entity<InputState>,
    /// The icon picked, one of [`ICONS`], or empty for an icon this app does not know. [`SoundFields::icon`] is what the
    /// sound carries.
    pub icon: &'static str,
    /// The icon the fields opened with when it is none of [`ICONS`]: kept until another is picked.
    kept: Option<String>,
    pub icon_open: bool,
    pub icon_sel: usize,
    pub icon_focus: FocusHandle,
    pub cells: Vec<FocusHandle>,
    enabled: bool,
}

/// The fields of `window`'s open dialog, the add dialog's or the edit dialog's.
pub(super) fn fields_of(w: WindowId, cx: &App) -> Option<&SoundFields> {
    let ui = ui_of(w, cx)?;
    let add = ui.add.as_ref().map(|d| &d.fields);
    add.or_else(|| ui.edit.as_ref().map(|d| &d.fields))
}

fn fields_mut(w: WindowId, cx: &mut App) -> Option<&mut SoundFields> {
    let ui = ui_mut(w, cx);
    let add = ui.add.as_mut().map(|d| &mut d.fields);
    add.or_else(|| ui.edit.as_mut().map(|d| &mut d.fields))
}

impl SoundFields {
    pub fn new(name: &str, icon: &str, window: &mut Window, cx: &mut App) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx));
        if !name.is_empty() {
            let name = name.to_owned();
            input.update(cx, |s, cx| s.set_value(name, window, cx));
        }
        let mut fields = Self {
            name: input,
            icon: "",
            kept: None,
            icon_open: false,
            icon_sel: 0,
            icon_focus: cx.focus_handle().tab_stop(true),
            cells: (0..ICONS.len()).map(|_| cx.focus_handle()).collect(),
            enabled: true,
        };
        fields.set_icon(icon);
        fields
    }

    /// Shows the icon a sound carries; one this app does not know is kept until another is picked.
    pub fn set_icon(&mut self, icon: &str) {
        let known = ICONS.iter().copied().find(|i| *i == icon);
        self.icon = known.unwrap_or_default();
        self.kept = known.is_none().then(|| icon.to_owned());
    }

    /// The name, after NFC and trimming (only trimmed when it cannot be saved).
    pub fn name(&self, cx: &App) -> String {
        let value = self.name.read(cx).value();
        normalise_name(&value).unwrap_or_else(|| value.trim().to_owned())
    }

    pub fn icon(&self) -> &str {
        self.kept.as_deref().unwrap_or(self.icon)
    }

    /// What stands against the name, among the sounds of `catalog` other than `except` (the sound being edited).
    pub fn problem(
        &self,
        catalog: &Catalog,
        except: Option<AssetId>,
        cx: &App,
    ) -> Option<NameProblem> {
        name_problem(&self.name.read(cx).value(), catalog, except)
    }

    /// Whether the name and the icon can be changed (off while a save is out). The icon popover closes with them off.
    pub fn set_enabled(&mut self, on: bool) {
        self.enabled = on;
        self.icon_open &= on;
    }

    /// The row: the icon button, its popover while open, and the name field with its counter. `trouble`: what stands
    /// against the name, for the field's edge and its description; the dialog says it under the row.
    pub fn draw(
        &self,
        w: WindowId,
        trouble: Option<SharedString>,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let lh = root_line_height;
        let enabled = self.enabled;
        let count = length(&self.name.read(cx).value());
        let counter = format!("{count} / {NAME_MAX}");
        let described = match &trouble {
            Some(words) => format!("{counter}. {words}"),
            None => counter.clone(),
        };
        let name_focused = self.name.read(cx).focus_handle(cx).is_focused(window);
        let icon_btn = div()
            .relative()
            .flex_none()
            .child(
                div()
                    .id("add-sound-icon")
                    .debug_selector(|| "add-sound-icon".to_owned())
                    .a11y(Role::Button, t("soundboard.add.icon"))
                    .aria_expanded(self.icon_open)
                    .track_focus(&self.icon_focus.clone().tab_stop(self.enabled))
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(m::ICON_BTN))
                    .rounded(radius::MD)
                    .border_1()
                    .border_color(if self.icon_open {
                        color::ACCENT
                    } else {
                        color::CONTROL_EDGE_FIELD
                    })
                    .bg(color::BG_2)
                    .map(|b| {
                        if enabled {
                            b.cursor_pointer()
                        } else {
                            b.node_props(|n| n.set_disabled())
                        }
                    })
                    .focus_visible(|s| s.shadow(focus_ring()))
                    .child(
                        Icon::new(icon_of(self.icon()))
                            .size(px(m::ICON_BTN_GLYPH))
                            .color(color::FG),
                    )
                    .on_click(move |_, window, cx| {
                        let open = fields_of(w, cx).is_some_and(|f| f.icon_open);
                        set_icon_open(w, !open, window, cx);
                    })
                    .on_key_down(move |e, window, cx| {
                        let k = &e.keystroke;
                        if matches!(k.key.as_str(), "enter" | "space" | "down")
                            && !k.modifiers.modified()
                        {
                            cx.stop_propagation();
                            set_icon_open(w, true, window, cx);
                        }
                    }),
            )
            .children(self.icon_open.then(|| self.icon_popover(w)));
        let field = div()
            .id("add-sound-name")
            .debug_selector(|| "add-sound-name".to_owned())
            .a11y_group(t("soundboard.add.name"))
            .aria_description(described)
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(m::ROW_GAP))
            .h(px(m::NAME_H))
            .px(px(m::NAME_PAD_X))
            .bg(color::BG_2)
            .border_1()
            .border_color(if trouble.is_some() {
                color::DANGER
            } else if name_focused {
                color::ACCENT
            } else {
                color::CONTROL_EDGE_FIELD
            })
            .rounded(radius::MD)
            .text_size(text::INPUT)
            .font_family(font::MONO)
            .text_color(color::FG)
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.name)
                        .appearance(false)
                        .aria_label(t("soundboard.add.name"))
                        .on_paste(move |item, window, cx| paste_name(w, item, window, cx))
                        .disabled(!enabled),
                ),
            )
            .child(line(
                counter,
                text::META,
                lh(text::META),
                counter_colour(count),
            ));
        div()
            .flex()
            .items_center()
            .gap(px(m::ROW_GAP))
            .when(!enabled, |row| row.opacity(m::FIELDS_OFF))
            .child(icon_btn)
            .child(field)
            .into_any_element()
    }

    /// The icon popover under the icon button: 24 icons, eight a row in 30px cells; the chosen one `--accent` on
    /// `--accent-soft` with a 1px ring. A press picks and closes; the arrows move, Enter picks, Escape closes.
    fn icon_popover(&self, w: WindowId) -> AnyElement {
        let cells = ICONS.iter().enumerate().map(|(i, name)| {
            let chosen = *name == self.icon();
            let selector = format!("add-sound-icon-{name}");
            let mut cell = div()
                .id(("add-sound-icon-cell", i))
                .debug_selector(move || selector.clone())
                .a11y(Role::Button, *name)
                .toggled(chosen)
                .track_focus(&self.cells[i])
                .flex()
                .items_center()
                .justify_center()
                .size(px(m::ICON_CELL))
                .rounded(radius::MD)
                .cursor_pointer()
                .focus_visible(|s| s.shadow(focus_ring()))
                .child(
                    Icon::new(icon_of(name))
                        .size(px(m::ICON_CELL_GLYPH))
                        .color(if chosen { color::ACCENT } else { color::FG_2 }),
                )
                .on_click(move |_, window, cx| pick_icon(w, i, window, cx));
            cell = if chosen {
                cell.bg(color::ACCENT_SOFT)
                    .border_1()
                    .border_color(color::ACCENT)
            } else {
                cell.hover(|s| s.bg(color::HOVER_ACTION))
            };
            cell
        });
        let panel = div()
            .id("add-sound-icon-popover")
            .debug_selector(|| "add-sound-icon-popover".to_owned())
            .a11y(Role::Dialog, t("soundboard.add.icons"))
            .occlude()
            .p(px(m::ICON_POP_PAD))
            .bg(color::SURFACE_2)
            .border_1()
            .border_color(color::CARD_EDGE)
            .rounded(radius::XL)
            .shadow(shadow_menu())
            .grid()
            .grid_cols(m::ICON_COLS as u16)
            .gap(px(m::ICON_POP_GAP))
            .children(cells)
            // Seasonal effects: the popover is over the snow, at its deferred priority.
            .child(dilla_desktop_ui::ledge::occluder(POPOVER_PRIORITY))
            .on_key_down(move |e, window, cx| {
                let k = &e.keystroke;
                if k.modifiers.modified() {
                    return;
                }
                let Some(f) = fields_of(w, cx) else {
                    return;
                };
                let from = f.icon_sel;
                let cells = f.cells.clone();
                match k.key.as_str() {
                    "escape" => {
                        cx.stop_propagation();
                        set_icon_open(w, false, window, cx);
                    }
                    "enter" | "space" => {
                        cx.stop_propagation();
                        pick_icon(w, from, window, cx);
                    }
                    key => {
                        if let Some(next) = icon_next(key, from) {
                            cx.stop_propagation();
                            let target = cells[next].clone();
                            if let Some(f) = fields_mut(w, cx) {
                                f.icon_sel = next;
                            }
                            target.focus(window, cx);
                            window.refresh();
                        }
                    }
                }
            })
            .on_mouse_down_out(move |_, window, cx| set_icon_open(w, false, window, cx));
        div()
            .absolute()
            .top(px(m::ICON_BTN + m::ICON_POP_GAP))
            .left_0()
            // Over the dialog's panel, which is a deferred draw itself.
            .child(deferred(anchored().child(panel)).with_priority(POPOVER_PRIORITY))
            .into_any_element()
    }
}

/// The icon popover's next cell for `key` from `i` (eight a row, no wrapping), or `None` when the key is not its.
pub fn icon_next(key: &str, i: usize) -> Option<usize> {
    let (n, cols) = (ICONS.len(), m::ICON_COLS);
    Some(match key {
        "right" => (i + 1).min(n - 1),
        "left" => i.saturating_sub(1),
        "down" if i + cols < n => i + cols,
        "up" if i >= cols => i - cols,
        "down" | "up" => i,
        "home" => 0,
        "end" => n - 1,
        _ => return None,
    })
}

/// A paste into the name of `w`'s open dialog: as much of it as there is room for ([`cut`]). `true`: it was taken here.
fn paste_name(w: WindowId, item: &gpui::ClipboardItem, window: &mut Window, cx: &mut App) -> bool {
    let (Some(text), Some(f)) = (item.text(), fields_of(w, cx)) else {
        return true;
    };
    if !f.enabled {
        return true;
    }
    f.name.clone().update(cx, |s, cx| {
        let (value, at) = (s.value(), s.selected_range());
        let part = cut(&value[..at.start], &text, &value[at.end..]);
        if !part.is_empty() {
            s.replace(part, window, cx);
        }
    });
    true
}

pub(super) fn set_icon_open(w: WindowId, open: bool, window: &mut Window, cx: &mut App) {
    let Some(f) = fields_mut(w, cx) else {
        return;
    };
    if open && !f.enabled {
        return;
    }
    f.icon_open = open;
    let target = if open {
        f.icon_sel = ICONS.iter().position(|i| *i == f.icon()).unwrap_or(0);
        f.cells[f.icon_sel].clone()
    } else {
        f.icon_focus.clone()
    };
    window.defer(cx, move |window, cx| target.focus(window, cx));
    cx.refresh_windows();
}

fn pick_icon(w: WindowId, i: usize, window: &mut Window, cx: &mut App) {
    if let Some(f) = fields_mut(w, cx) {
        f.icon = ICONS[i.min(ICONS.len() - 1)];
        f.kept = None;
    }
    set_icon_open(w, false, window, cx);
}

#[cfg(test)]
mod tests {
    use dilla_client::state::UserId;
    use dilla_client::state::soundboard::SoundEntry;

    use super::super::add::DEFAULT_ICON;
    use super::*;

    fn catalog(names: &[&str]) -> Catalog {
        Catalog {
            entries: names
                .iter()
                .zip(1u8..)
                .map(|(name, i)| SoundEntry {
                    asset: AssetId([i; 16]),
                    name: (*name).to_owned(),
                    icon: "megaphone".to_owned(),
                    duration_ms: 2_000,
                    uploader: UserId([0; 16]),
                    suffix: 0,
                    edit_rev: 0,
                    editor: None,
                    cached: true,
                    bad: false,
                    favourite: false,
                })
                .collect(),
            ..Catalog::default()
        }
    }

    #[test]
    fn a_name_is_not_taken_by_itself() {
        let c = catalog(&["Caf\u{e9}", "airhorn"]);
        let itself = Some(AssetId([1; 16]));
        for typed in ["Caf\u{e9}", "  CAFE\u{301} "] {
            assert_eq!(name_problem(typed, &c, None), Some(NameProblem::Taken));
            assert_eq!(name_problem(typed, &c, itself), None);
        }
        assert_eq!(
            name_problem("AIRHORN", &c, itself),
            Some(NameProblem::Taken)
        );
        assert_eq!(name_problem("   ", &c, itself), Some(NameProblem::Empty));
        assert_eq!(
            name_problem("abcdefghijklmnopqrstuvwxy", &c, itself),
            Some(NameProblem::TooLong)
        );
        // 28 characters as typed, 25 once trimmed, 24 after NFC.
        assert_eq!(
            name_problem("  abcdefghijklmnopqrstuvwe\u{301} ", &c, itself),
            None
        );
    }

    /// What a paste keeps: the room there is after NFC and trimming, on one line, and whole characters only.
    #[test]
    fn a_paste_is_cut_to_the_room_there_is() {
        let long = "abcdefghijklmnopqrstuvwxyz";
        assert_eq!(cut("", long, ""), long[..24]);
        assert_eq!(cut("vuvu", long, "zela"), long[..16]);
        assert_eq!(cut(&long[..24], "1", ""), "");
        assert_eq!(cut("", "air\r\nhorn\u{7}", ""), "airhorn");
        assert_eq!(cut(" ", &format!("{}horn", " ".repeat(200)), ""), "horn");
        // A family of five code points is kept whole or not at all.
        let family = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}";
        assert_eq!(cut(&long[..19], family, ""), family);
        assert_eq!(cut(&long[..20], family, ""), "");
        assert!(cut("", &"\u{1f468}".repeat(100_000), "").chars().count() == NAME_MAX);
    }

    #[test]
    fn the_counter_warns_at_24() {
        assert_eq!(counter_colour(23), color::FG_3);
        assert_eq!(counter_colour(24), color::WARN);
    }

    #[test]
    fn the_icon_popover_moves_eight_a_row() {
        assert_eq!(icon_next("right", 0), Some(1));
        assert_eq!(icon_next("down", 0), Some(8));
        assert_eq!(icon_next("down", 20), Some(20));
        assert_eq!(icon_next("up", 3), Some(3));
        assert_eq!(icon_next("enter", 3), None);
    }

    #[test]
    fn every_icon_is_one_of_the_apps() {
        for name in ICONS.iter().chain([&DEFAULT_ICON]) {
            assert_eq!(icon_of(name).name(), *name, "{name}");
        }
    }
}
