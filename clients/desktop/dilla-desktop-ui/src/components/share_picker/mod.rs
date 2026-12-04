//! `ScreenSourcePicker` (packages/ui/src/ScreenSourcePicker, beta.5's desktop picker window): "Share your screen" in a
//! 680px Signal dialog, Windows and Screens tabs (Jonas 2026-11-29: Windows first, and it opens there) over a grid of
//! 16:9 thumbnails with each source's name under it. A tile is selected by a press or the arrows (selection follows
//! focus); Share, Enter or a double press shares it; Cancel or Escape shares nothing.
//!
//! ScreenSourcePicker.css: the tabs 16px apart over a `--hairline` (12px `--fg-3`, the open one `--fg` bold on a 2px
//! `--accent` underline, 8px under the label); the panel at most `min(52vh, 420px)`, 2px in; the grid
//! `repeat(auto-fill, minmax(180px, 1fr))` 12px apart; a tile 6px in a 1px edge, 10px corners, 6px between the thumbnail
//! and the name, `--hover` under the pointer, the selected one `--surface-2` in the `--accent` edge; the thumbnail
//! `--bg-2` in a `--hairline-2` edge, 6px corners, the image contained (no image: the monitor or app-window glyph in
//! `--fg-3`); the name 12.5px `--fg-2` (selected `--fg`) on one line with an ellipsis.
//!
//! #37 (Jonas 2026-12-04): with a tile selected, a sound row follows the panel ([`SoundRow`]): No sound and each
//! application that plays. A whole screen's Share waits for a choice there; a window's does not.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    App, ElementId, ImageSource, InteractiveElement, IntoElement, ParentElement, RenderImage,
    RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};

use super::button::{Button, ButtonSize, ButtonVariant};
use super::dialog::{Dialog, InitialFocus};
use crate::a11y::{Accessible, Role};
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::metrics::focus_ring;
use crate::roving::focus_handles;
use crate::text::{line, line_height};
use crate::tokens::{color, font, radius, text};

/// `.d-dialog:has(.d-screen-picker)`'s width.
pub const WIDTH: f32 = 680.0;
/// `minmax(180px, 1fr)` and the grid's gap.
pub const MIN_TILE: f32 = 180.0;
pub const GAP: f32 = 12.0;
/// The panel's most height: `min(52vh, 420px)`.
pub fn panel_max_height(viewport_height: f32) -> f32 {
    (viewport_height * 0.52).min(420.0)
}

/// A screen or a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TileKind {
    Screen,
    Window,
}

/// One source offered for sharing. `key` is stable across refreshes (a refresh keeps the selection).
#[derive(Clone)]
pub struct PickerTile {
    pub key: SharedString,
    pub name: SharedString,
    pub kind: TileKind,
    pub thumbnail: Option<Arc<RenderImage>>,
}

/// The picker's copy.
#[derive(Clone)]
pub struct PickerLabels {
    pub title: SharedString,
    pub screens: SharedString,
    pub windows: SharedString,
    pub share: SharedString,
    pub cancel: SharedString,
    pub empty: SharedString,
}

/// #37: the sound row under the tiles (Jonas 2026-12-04): "Sound", then No sound and each application that plays, as
/// toggles; one is chosen at most. A whole screen shares only once one is chosen (`required`); a window without one
/// brings its own application's sound.
#[derive(Clone)]
pub struct SoundRow {
    pub label: SharedString,
    /// What the row says under its choices (what a window without a choice brings, or that nothing plays).
    pub note: Option<SharedString>,
    /// No sound's key and label.
    pub none: (SharedString, SharedString),
    /// Each application that plays: its key and name.
    pub apps: Vec<(SharedString, SharedString)>,
    /// The chosen key (No sound's or an application's), `None` while nothing is chosen.
    pub chosen: Option<SharedString>,
    /// Share waits for a choice.
    pub required: bool,
}

type OnTab = Rc<dyn Fn(TileKind, &mut Window, &mut App)>;
type OnTile = Rc<dyn Fn(SharedString, &mut Window, &mut App)>;
type OnCancel = Rc<dyn Fn(&mut Window, &mut App)>;

/// How many tiles a row holds in a grid `width` wide (`auto-fill`), and each tile's width.
pub fn columns(width: f32) -> (usize, f32) {
    let n = ((width + GAP) / (MIN_TILE + GAP)).floor().max(1.0) as usize;
    (n, (width - GAP * (n as f32 - 1.0)) / n as f32)
}

/// The tile the key moves to from `from` in a grid of `len` tiles, `columns` a row (ScreenSourcePicker `onTileKey`):
/// the arrows step (Up and Down by a row) and stop at the ends; Home and End jump.
pub fn grid_next(key: &str, from: usize, len: usize, columns: usize) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let last = len - 1;
    let c = columns.max(1);
    match key {
        "home" => Some(0),
        "end" => Some(last),
        "right" => Some((from + 1).min(last)),
        "left" => Some(from.saturating_sub(1)),
        "down" => Some((from + c).min(last)),
        "up" => Some(from.saturating_sub(c)),
        _ => None,
    }
}

/// The tabs in their order, left to right (and for assistive technology): Windows, then Screens.
pub const KINDS: [TileKind; 2] = [TileKind::Window, TileKind::Screen];

/// `kind`'s place among the tabs.
fn tab_index(kind: TileKind) -> usize {
    KINDS.iter().position(|k| *k == kind).unwrap_or(0)
}

/// The tab a key moves to from tab `i`: the arrows to the other one (two tabs), Home the first, End the last.
fn tab_next(key: &str, i: usize) -> Option<usize> {
    match key {
        "right" | "left" => Some(1 - i),
        "home" => Some(0),
        "end" => Some(KINDS.len() - 1),
        _ => None,
    }
}

#[derive(IntoElement)]
pub struct SharePicker {
    id: ElementId,
    tiles: Vec<PickerTile>,
    tab: TileKind,
    selected: Option<SharedString>,
    labels: PickerLabels,
    sound: Option<SoundRow>,
    on_tab: Option<OnTab>,
    on_select: Option<OnTile>,
    on_sound: Option<OnTile>,
    on_share: Option<OnTile>,
    on_cancel: Option<OnCancel>,
}

impl SharePicker {
    pub fn new(id: impl Into<ElementId>, labels: PickerLabels) -> Self {
        Self {
            id: id.into(),
            tiles: Vec::new(),
            tab: TileKind::Window,
            selected: None,
            labels,
            sound: None,
            on_tab: None,
            on_select: None,
            on_sound: None,
            on_share: None,
            on_cancel: None,
        }
    }

    /// The sound row under the tiles (`None`: none, where application audio does not exist or no tile is selected).
    pub fn sound(mut self, row: Option<SoundRow>) -> Self {
        self.sound = row;
        self
    }

    /// A press on one of the sound row's choices, with its key.
    pub fn on_sound(mut self, f: impl Fn(SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_sound = Some(Rc::new(f));
        self
    }

    /// Whether Share starts a share: a tile is selected, and the sound row (if it requires one) has a choice.
    fn shareable(&self, selected: &Option<SharedString>) -> bool {
        selected.is_some()
            && self
                .sound
                .as_ref()
                .is_none_or(|row| !row.required || row.chosen.is_some())
    }

    /// Every source, both kinds.
    pub fn tiles(mut self, tiles: Vec<PickerTile>) -> Self {
        self.tiles = tiles;
        self
    }

    pub fn tab(mut self, tab: TileKind) -> Self {
        self.tab = tab;
        self
    }

    /// The chosen tile; one the current tab does not show selects nothing.
    pub fn selected(mut self, key: Option<SharedString>) -> Self {
        self.selected = key;
        self
    }

    pub fn on_tab(mut self, f: impl Fn(TileKind, &mut Window, &mut App) + 'static) -> Self {
        self.on_tab = Some(Rc::new(f));
        self
    }

    pub fn on_select(mut self, f: impl Fn(SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(f));
        self
    }

    pub fn on_share(mut self, f: impl Fn(SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_share = Some(Rc::new(f));
        self
    }

    pub fn on_cancel(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_cancel = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for SharePicker {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let viewport = window.viewport_size();
        let dialog_w = WIDTH.min(f32::from(viewport.width) - 24.0);
        // The body inside the dialog's 1px edge and 16px padding, the panel 2px in from that.
        let grid_w = dialog_w - 2.0 - 32.0 - 4.0;
        let (cols, tile_w) = columns(grid_w);
        let shown: Vec<PickerTile> = self
            .tiles
            .iter()
            .filter(|t| t.kind == self.tab)
            .cloned()
            .collect();
        let selected = self
            .selected
            .clone()
            .filter(|k| shown.iter().any(|t| &t.key == k));
        let id = self.id.clone();
        let tab_handles = focus_handles((id.clone(), "tab-focus"), KINDS.len(), window, cx);
        let tile_handles = focus_handles((id.clone(), "tile-focus"), shown.len(), window, cx);
        let on_tab = self.on_tab.clone();
        let on_select = self.on_select.clone();
        let on_share = self.on_share.clone();

        // The tabs: Windows, Screens; the arrows, Home and End move between them (and show the other kind).
        let tab_name = match self.tab {
            TileKind::Screen => self.labels.screens.clone(),
            TileKind::Window => self.labels.windows.clone(),
        };
        let mut tabs = div()
            .id((id.clone(), "tabs"))
            .a11y(Role::TabList, self.labels.title.clone())
            .flex()
            .gap(px(16.0))
            .border_b_1()
            .border_color(color::HAIRLINE);
        for (i, kind) in KINDS.into_iter().enumerate() {
            let open = kind == self.tab;
            let label = match kind {
                TileKind::Screen => self.labels.screens.clone(),
                TileKind::Window => self.labels.windows.clone(),
            };
            let (pick, key_pick) = (on_tab.clone(), on_tab.clone());
            let handles = tab_handles.clone();
            tabs = tabs.child(
                div()
                    .id((id.clone(), format!("tab-{i}")))
                    .a11y(Role::Tab, label.clone())
                    .aria_selected(open)
                    .track_focus(&tab_handles[i].clone().tab_stop(open))
                    .mb(px(-1.0))
                    .pb(px(8.0))
                    .border_b_2()
                    .border_color(if open {
                        color::ACCENT
                    } else {
                        gpui::transparent_black()
                    })
                    .cursor_pointer()
                    .focus_visible(|s| s.shadow(focus_ring()))
                    .child(
                        line(
                            label,
                            text::UI,
                            line_height(text::UI, 1.3),
                            if open { color::FG } else { color::FG_3 },
                        )
                        .weight(if open {
                            font::WEIGHT_DISPLAY
                        } else {
                            font::WEIGHT_BODY
                        }),
                    )
                    .on_click(move |_, window, cx| {
                        if let Some(f) = &pick {
                            f(kind, window, cx);
                        }
                    })
                    .on_key_down(move |event, window, cx| {
                        let to = tab_next(event.keystroke.key.as_str(), i);
                        if let Some(to) = to {
                            cx.stop_propagation();
                            handles[to].focus(window, cx);
                            if let Some(f) = &key_pick {
                                f(KINDS[to], window, cx);
                            }
                        }
                    }),
            );
        }

        let thumb_w = tile_w - 14.0;
        let thumb_h = thumb_w * 9.0 / 16.0;
        let panel = if shown.is_empty() {
            div().py(px(24.0)).flex().justify_center().child(line(
                self.labels.empty.clone(),
                text::UI,
                crate::text::root_line_height(text::UI),
                color::FG_3,
            ))
        } else {
            let mut grid = div()
                .id((id.clone(), "grid"))
                .a11y(Role::ListBox, tab_name.clone())
                .flex()
                .flex_wrap()
                .gap(px(GAP));
            let tab_stop = selected
                .clone()
                .or_else(|| shown.first().map(|t| t.key.clone()));
            let len = shown.len();
            for (index, tile) in shown.iter().enumerate() {
                let chosen = selected.as_ref() == Some(&tile.key);
                let thumb = div()
                    .w(px(thumb_w))
                    .h(px(thumb_h))
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .bg(color::BG_2)
                    .border_1()
                    .border_color(color::HAIRLINE_2)
                    .rounded(radius::MD)
                    .child(match &tile.thumbnail {
                        // The thumbnail carries its box's rounded corners itself (GPUI clips no child to them).
                        Some(image) => crate::picture::rounded_picture(
                            ImageSource::Render(image.clone()),
                            radius::MD,
                            px(1.0),
                            gpui::ObjectFit::Contain,
                        )
                        .into_any_element(),
                        None => Icon::new(match tile.kind {
                            TileKind::Window => IconName::AppWindow,
                            TileKind::Screen => IconName::Monitor,
                        })
                        .color(color::FG_3)
                        .into_any_element(),
                    });
                let name = div().min_w_0().overflow_hidden().child(
                    line(
                        tile.name.clone(),
                        text::SM,
                        line_height(text::SM, 1.3),
                        if chosen { color::FG } else { color::FG_2 },
                    )
                    .ellipsis(),
                );
                let (key_click, key_double, key_keys) =
                    (tile.key.clone(), tile.key.clone(), tile.key.clone());
                let (sel, share, sel_keys, share_keys) = (
                    on_select.clone(),
                    on_share.clone(),
                    on_select.clone(),
                    on_share.clone(),
                );
                let handles = tile_handles.clone();
                let keys: Vec<SharedString> = shown.iter().map(|t| t.key.clone()).collect();
                let stop = tab_stop.as_ref() == Some(&tile.key);
                grid = grid.child(
                    div()
                        // The tile's own key: an id that stays with its source across refreshes.
                        .id((id.clone(), format!("tile-{}", tile.key)))
                        .a11y(Role::ListBoxOption, tile.name.clone())
                        .aria_selected(chosen)
                        .track_focus(&tile_handles[index].clone().tab_stop(stop))
                        .w(px(tile_w))
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .min_w_0()
                        .p(px(6.0))
                        .border_1()
                        .border_color(if chosen {
                            color::ACCENT
                        } else {
                            gpui::transparent_black()
                        })
                        .rounded(radius::XL)
                        .when_chosen(chosen)
                        .cursor_pointer()
                        .focus_visible(|s| s.shadow(focus_ring()))
                        .child(thumb)
                        .child(name)
                        .on_click(move |event, window, cx| {
                            if event.click_count() >= 2 {
                                if let Some(f) = &share {
                                    f(key_double.clone(), window, cx);
                                }
                            } else if let Some(f) = &sel {
                                f(key_click.clone(), window, cx);
                            }
                        })
                        .on_key_down(move |event, window, cx| {
                            let key = event.keystroke.key.as_str();
                            if key == "enter" {
                                cx.stop_propagation();
                                if let Some(f) = &share_keys {
                                    f(key_keys.clone(), window, cx);
                                }
                                return;
                            }
                            if key == "space" {
                                cx.stop_propagation();
                                if let Some(f) = &sel_keys {
                                    f(key_keys.clone(), window, cx);
                                }
                                return;
                            }
                            let m = &event.keystroke.modifiers;
                            if m.alt || m.control || m.platform || m.shift {
                                return;
                            }
                            if let Some(to) = grid_next(key, index, len, cols) {
                                cx.stop_propagation();
                                handles[to].focus(window, cx);
                                if let Some(f) = &sel_keys {
                                    f(keys[to].clone(), window, cx);
                                }
                            }
                        }),
                );
            }
            div().child(grid)
        };
        let mut body = div().flex().flex_col().gap(px(12.0)).child(tabs).child(
            div()
                .id((id.clone(), "panel"))
                .a11y(Role::TabPanel, tab_name.clone())
                .max_h(px(panel_max_height(f32::from(viewport.height))))
                .overflow_y_scroll()
                .p(px(2.0))
                .child(panel),
        );
        if let Some(row) = self.sound.clone().filter(|_| selected.is_some()) {
            body = body.child(sound_row(&id, row, self.on_sound.clone()));
        }
        let shareable = self.shareable(&selected);
        let share_key = selected.clone();
        let share = self.on_share.clone();
        let cancel = self.on_cancel.clone();
        Dialog::new(
            id.clone(),
            self.labels.title.clone(),
            self.labels.cancel.clone(),
        )
        .width(WIDTH)
        // SharePicker.css:8: `d-modal` over `--duration-popover`, not the dialog's `--duration-dialog`.
        .enter_run(crate::tokens::motion::POPOVER)
        .initial_focus(InitialFocus::Handle(
            tab_handles[tab_index(self.tab)].clone(),
        ))
        .body(body)
        .footer(
            Button::new((id.clone(), "share"), self.labels.share.clone())
                .variant(ButtonVariant::Accent)
                .size(ButtonSize::Dialog)
                .disabled(!shareable)
                .on_click(move |_, window, cx| {
                    if !shareable {
                        return;
                    }
                    if let (Some(k), Some(f)) = (&share_key, &share) {
                        f(k.clone(), window, cx);
                    }
                }),
        )
        .on_close(move |window, cx| {
            if let Some(f) = &cancel {
                f(window, cx);
            }
        })
    }
}

/// The sound row: its label, the choices as toggles in a wrapping row 6px apart, and its note.
/// The sound row on its own, for another dialog that asks for the sound (#37: the portal's pre-step): the same label,
/// toggles and note as the picker's. `on_sound` hears a press on a choice, with its key.
pub fn sound_choices(
    id: impl Into<ElementId>,
    row: SoundRow,
    on_sound: impl Fn(SharedString, &mut Window, &mut App) + 'static,
) -> gpui::AnyElement {
    sound_row(&id.into(), row, Some(Rc::new(on_sound)))
}

fn sound_row(id: &ElementId, row: SoundRow, on_sound: Option<OnTile>) -> gpui::AnyElement {
    let mut choices = div()
        .id((id.clone(), "sound"))
        .a11y(Role::Group, row.label.clone())
        .flex()
        .flex_wrap()
        .gap(px(6.0));
    for (key, label) in std::iter::once(row.none.clone()).chain(row.apps.iter().cloned()) {
        let pressed = row.chosen.as_ref() == Some(&key);
        let f = on_sound.clone();
        choices = choices.child(
            Button::new((id.clone(), format!("sound-{key}")), label)
                .size(ButtonSize::Sm)
                .pressed(pressed)
                .on_click(move |_, window, cx| {
                    if let Some(f) = &f {
                        f(key.clone(), window, cx);
                    }
                }),
        );
    }
    let mut section = div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(line(
            row.label.clone(),
            text::SM,
            line_height(text::SM, 1.3),
            color::FG_2,
        ))
        .child(choices);
    // The note's line is kept when there is no note (a choice was made), so the dialog and its buttons do not move
    // (Jonas 2026-12-04).
    section = section.child(match row.note {
        Some(note) => {
            line(note, text::META, line_height(text::META, 1.35), color::FG_3).into_any_element()
        }
        None => div()
            .h(px(line_height(text::META, 1.35)))
            .into_any_element(),
    });
    section.into_any_element()
}

/// The selected tile's colours: `--surface-2` under it; the pointer's `--hover` otherwise.
trait ChosenTile {
    fn when_chosen(self, chosen: bool) -> Self;
}

impl ChosenTile for gpui::Stateful<gpui::Div> {
    fn when_chosen(self, chosen: bool) -> Self {
        if chosen {
            self.bg(color::SURFACE_2)
        } else {
            self.hover(|s| s.bg(color::HOVER))
        }
    }
}

/// The tile width the picker lays out at `viewport_width` (tests and parity fixtures).
pub fn tile_width(viewport_width: f32) -> f32 {
    columns(WIDTH.min(viewport_width - 24.0) - 38.0).1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_tiles_fill_a_row_of_the_680px_dialog() {
        // 680 - 2 (edge) - 32 (body) - 4 (panel) = 642: three 206px tiles 12px apart.
        assert_eq!(columns(642.0), (3, 206.0));
        assert_eq!(tile_width(1280.0), 206.0);
        // A narrow window: one column.
        assert_eq!(columns(150.0).0, 1);
        assert_eq!(panel_max_height(600.0), 312.0);
        assert_eq!(panel_max_height(1200.0), 420.0);
    }

    /// Jonas 2026-11-29: Windows is the first tab and the one a picker opens on; Screens comes after it.
    #[test]
    fn the_windows_tab_comes_first_and_is_where_the_picker_opens() {
        assert_eq!(KINDS, [TileKind::Window, TileKind::Screen]);
        let labels = PickerLabels {
            title: "".into(),
            screens: "".into(),
            windows: "".into(),
            share: "".into(),
            cancel: "".into(),
            empty: "".into(),
        };
        assert_eq!(SharePicker::new("share", labels).tab, TileKind::Window);
        assert_eq!(tab_index(TileKind::Window), 0, "focus starts on Windows");
        assert_eq!(tab_index(TileKind::Screen), 1);
        assert_eq!(tab_next("right", 0), Some(1), "Windows → Screens");
        assert_eq!(tab_next("left", 1), Some(0), "Screens → Windows");
        assert_eq!(
            tab_next("home", 1).map(|i| KINDS[i]),
            Some(TileKind::Window)
        );
        assert_eq!(tab_next("end", 0).map(|i| KINDS[i]), Some(TileKind::Screen));
        assert_eq!(tab_next("a", 0), None);
    }

    /// #37: Share needs a selected tile, and a choice in a sound row that requires one (a whole screen); a window's row
    /// does not hold it back.
    #[test]
    fn share_waits_for_a_required_sound_choice() {
        let labels = PickerLabels {
            title: "".into(),
            screens: "".into(),
            windows: "".into(),
            share: "".into(),
            cancel: "".into(),
            empty: "".into(),
        };
        let row = |required: bool, chosen: Option<&str>| SoundRow {
            label: "Sound".into(),
            note: None,
            none: ("none".into(), "No sound".into()),
            apps: vec![],
            chosen: chosen.map(|c| SharedString::from(c.to_owned())),
            required,
        };
        let tile = Some(SharedString::from("screen:1"));
        let picker =
            |sound: Option<SoundRow>| SharePicker::new("share", labels.clone()).sound(sound);
        assert!(!picker(None).shareable(&None), "no tile");
        assert!(picker(None).shareable(&tile), "no row: nothing to choose");
        assert!(
            !picker(Some(row(true, None))).shareable(&tile),
            "a screen waits"
        );
        assert!(
            picker(Some(row(true, Some("none")))).shareable(&tile),
            "No sound"
        );
        assert!(
            picker(Some(row(false, None))).shareable(&tile),
            "a window does not wait"
        );
    }

    #[test]
    fn the_arrows_move_through_the_grid_by_tile_and_by_row() {
        assert_eq!(grid_next("right", 0, 5, 3), Some(1));
        assert_eq!(grid_next("right", 4, 5, 3), Some(4), "stops at the end");
        assert_eq!(grid_next("left", 0, 5, 3), Some(0));
        assert_eq!(grid_next("down", 1, 5, 3), Some(4));
        assert_eq!(grid_next("down", 3, 5, 3), Some(4), "the last row's end");
        assert_eq!(grid_next("up", 4, 5, 3), Some(1));
        assert_eq!(grid_next("home", 3, 5, 3), Some(0));
        assert_eq!(grid_next("end", 0, 5, 3), Some(4));
        assert_eq!(grid_next("a", 0, 5, 3), None);
        assert_eq!(grid_next("down", 0, 0, 3), None);
    }

    /// A thumbnail follows its box's rounded corners (radius `md` inside its 1px border).
    #[gpui::test]
    fn a_thumbnail_follows_its_rounded_corners(cx: &mut gpui::TestAppContext) {
        use crate::picture::{
            inner_radius,
            testing::{decoded, picture_corner},
        };
        let frame = decoded(cx, 160, 90);
        let labels = PickerLabels {
            title: "".into(),
            screens: "".into(),
            windows: "".into(),
            share: "".into(),
            cancel: "".into(),
            empty: "".into(),
        };
        let corner = picture_corner(cx, move |_, _| {
            SharePicker::new("share", labels.clone())
                .tiles(vec![PickerTile {
                    key: "a".into(),
                    name: "".into(),
                    // The tab the picker opens on.
                    kind: TileKind::Window,
                    thumbnail: Some(frame.clone()),
                }])
                .into_any_element()
        });
        assert_eq!(corner, inner_radius(radius::MD, px(1.0)));
    }
}
