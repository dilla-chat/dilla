//! `ScreenSourcePicker` (packages/ui/src/ScreenSourcePicker, beta.5's desktop picker window): "Share your screen" in a
//! 700px Signal dialog, Windows and Screens tabs (Jonas 2026-11-29: Windows first, and it opens there) over a grid of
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
//! The share-flow redesign (docs/design/signal/share/share.html): under the grid the sound others hear
//! ([`SoundPills`]), and in the footer the quality button ([`QualityButton`], its popover above it), Cancel and a
//! primary button that says what it will do ([`PrimaryLabel`]). Each tile carries a 13px glyph before its name and,
//! when selected, an 18px check. Where the system picks the source ([`SystemPicks`]), the tabs and the grid give way
//! to a monitor tile saying so; the sound, the quality and the footer stay. It opens on the open tab's first tile.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, Bounds, ElementId, ImageSource, InteractiveElement, IntoElement,
    ParentElement, Pixels, RenderImage, RenderOnce, SharedString, StatefulInteractiveElement,
    Styled, Window, canvas, deferred, div, px,
};

use super::button::{Button, ButtonSize, ButtonVariant};
use super::dialog::{Dialog, InitialFocus};
use super::icon_button::{IconButton, IconButtonSize};
use super::quality_popover::QualityButton;
use super::sound_pills::SoundPills;
use crate::a11y::{Accessible, Role};
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::metrics::focus_ring;
use crate::roving::focus_handles;
use crate::text::{line, line_height};
use crate::tokens::{color, font, radius, text};

/// The dialog's width (share.html: 700px).
pub const WIDTH: f32 = 700.0;
/// The most characters of a source's name the primary button shows; a longer one is cut with an ellipsis.
pub const PRIMARY_NAME_MAX: usize = 24;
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

/// What the primary button will do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PrimaryLabel {
    /// Nothing is selected: disabled, and it says so.
    Choose,
    /// A source is selected: "Share {name}".
    Share(SharedString),
    /// The system picks the source: "Continue".
    Continue,
}

/// The primary button's three texts. `share` holds `{name}`.
#[derive(Clone, Debug)]
pub struct PrimaryTexts {
    pub choose: SharedString,
    pub share: SharedString,
    pub cont: SharedString,
}

impl PrimaryLabel {
    /// The button's label. A name past [`PRIMARY_NAME_MAX`] characters is cut to one fewer and an ellipsis.
    pub fn text(&self, texts: &PrimaryTexts) -> SharedString {
        match self {
            Self::Choose => texts.choose.clone(),
            Self::Continue => texts.cont.clone(),
            Self::Share(name) => {
                let name = if name.chars().count() > PRIMARY_NAME_MAX {
                    let mut cut: String = name.chars().take(PRIMARY_NAME_MAX - 1).collect();
                    cut.push('…');
                    cut
                } else {
                    name.to_string()
                };
                texts.share.replace("{name}", &name).into()
            }
        }
    }

    /// Disabled only when nothing is selected.
    pub fn disabled(&self) -> bool {
        matches!(self, Self::Choose)
    }
}

/// The picker's copy and the parts the caller composes.
#[derive(Clone)]
pub struct PickerLabels {
    pub title: SharedString,
    pub screens: SharedString,
    pub windows: SharedString,
    /// The counts after the tabs' names, in `--fg-3`.
    pub windows_count: usize,
    pub screens_count: usize,
    pub primary: PrimaryLabel,
    pub primary_texts: PrimaryTexts,
    pub cancel: SharedString,
    /// The header's close button's name ("Close").
    pub close: SharedString,
    pub empty: SharedString,
    /// The sound pills under the grid; `None` draws none.
    pub sound: Option<SoundPills>,
    /// The quality button at the footer's left; `None` draws none.
    pub quality: Option<QualityButton>,
}

/// The system-picks form's tile: what happens instead of a grid where the system's own dialog picks the source.
#[derive(Clone, Debug)]
pub struct SystemPicks {
    pub title: SharedString,
    pub body: SharedString,
}

type OnTab = Rc<dyn Fn(TileKind, &mut Window, &mut App)>;
type OnTile = Rc<dyn Fn(SharedString, &mut Window, &mut App)>;
type OnCancel = Rc<dyn Fn(&mut Window, &mut App)>;
type OnContinue = Rc<dyn Fn(&mut Window, &mut App)>;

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
    on_tab: Option<OnTab>,
    on_select: Option<OnTile>,
    on_share: Option<OnTile>,
    on_cancel: Option<OnCancel>,
    on_continue: Option<OnContinue>,
    quality_popover: Option<AnyElement>,
    on_quality_dismiss: Option<OnContinue>,
    system: Option<SystemPicks>,
    empty_action: Option<AnyElement>,
}

impl SharePicker {
    /// The dialog's width.
    pub const WIDTH: f32 = WIDTH;

    pub fn new(id: impl Into<ElementId>, labels: PickerLabels) -> Self {
        Self {
            id: id.into(),
            tiles: Vec::new(),
            tab: TileKind::Window,
            selected: None,
            labels,
            on_tab: None,
            on_select: None,
            on_share: None,
            on_cancel: None,
            on_continue: None,
            quality_popover: None,
            on_quality_dismiss: None,
            system: None,
            empty_action: None,
        }
    }

    /// The system picks the source: the tabs and the grid give way to `system`'s tile.
    pub fn system_picks(mut self, system: Option<SystemPicks>) -> Self {
        self.system = system;
        self
    }

    /// A control under the empty state's line (macOS without Screen Recording: Open System Settings).
    pub fn empty_action(mut self, action: Option<AnyElement>) -> Self {
        self.empty_action = action;
        self
    }

    /// The open quality popover is to close: Escape on it or on its button, or a press outside both. Focus goes back
    /// to the quality button.
    pub fn on_quality_dismiss(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_quality_dismiss = Some(Rc::new(f));
        self
    }

    /// The open quality popover (`quality_popover`), drawn above the quality button.
    pub fn quality_popover(mut self, popover: Option<AnyElement>) -> Self {
        self.quality_popover = popover;
        self
    }

    /// The primary button's press in the system-picks form ([`PrimaryLabel::Continue`]).
    pub fn on_continue(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_continue = Some(Rc::new(f));
        self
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
            let count = match kind {
                TileKind::Screen => self.labels.screens_count,
                TileKind::Window => self.labels.windows_count,
            };
            let (pick, key_pick) = (on_tab.clone(), on_tab.clone());
            let handles = tab_handles.clone();
            tabs = tabs.child(
                div()
                    .id((id.clone(), format!("tab-{i}")))
                    .a11y(Role::Tab, format!("{label} {count}"))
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
                    .flex()
                    .items_baseline()
                    .gap(px(4.0))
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
                    .child(
                        line(
                            count.to_string(),
                            text::UI,
                            line_height(text::UI, 1.3),
                            color::FG_3,
                        )
                        .weight(font::WEIGHT_BODY),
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
        let empty_action = self.empty_action;
        let panel = if shown.is_empty() {
            div()
                .py(px(24.0))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(12.0))
                .child(line(
                    self.labels.empty.clone(),
                    text::UI,
                    crate::text::root_line_height(text::UI),
                    color::FG_3,
                ))
                .children(empty_action)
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
                let name = div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .min_w_0()
                    .child(
                        Icon::new(match tile.kind {
                            TileKind::Window => IconName::AppWindow,
                            TileKind::Screen => IconName::Monitor,
                        })
                        .size(px(13.0))
                        .color(color::FG_3),
                    )
                    .child(
                        div().flex_1().min_w_0().overflow_hidden().child(
                            line(
                                tile.name.clone(),
                                text::SM,
                                line_height(text::SM, 1.3),
                                if chosen { color::FG } else { color::FG_2 },
                            )
                            .ellipsis(),
                        ),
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
                        .relative()
                        .child(thumb)
                        .child(name)
                        .when(chosen, |t| {
                            t.child(
                                div().absolute().top(px(12.0)).right(px(12.0)).child(
                                    Icon::new(IconName::CircleCheck)
                                        .size(px(18.0))
                                        .color(color::ACCENT),
                                ),
                            )
                        })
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
                            // Enter shares the selected tile; on another (the dialog opens on the first tile, not
                            // selected) it selects it first, so nothing is shared that was not chosen.
                            if key == "enter" {
                                cx.stop_propagation();
                                let f = if chosen { &share_keys } else { &sel_keys };
                                if let Some(f) = f {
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
        let body = div().flex().flex_col().gap(px(12.0));
        let body = match self.system.clone() {
            // share.html, "Where the system picks": a 44px monitor tile, the title and what happens next, centred.
            Some(system) => body.child(
                div()
                    .id((id.clone(), "system"))
                    .py(px(12.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .size(px(44.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(radius::XL)
                            .bg(color::SURFACE_HI)
                            .child(
                                Icon::new(IconName::Monitor)
                                    .size(px(20.0))
                                    .color(color::FG_3),
                            ),
                    )
                    .child(
                        line(
                            system.title,
                            text::INPUT,
                            line_height(text::INPUT, 1.3),
                            color::FG,
                        )
                        .weight(font::WEIGHT_LABEL),
                    )
                    .child(div().max_w(px(420.0)).text_center().child(
                        crate::text::flow_paragraph(
                            system.body,
                            text::BTN,
                            line_height(text::BTN, 17.0 / 11.5),
                            color::FG_3,
                        ),
                    )),
            ),
            None => body.child(tabs).child(
                div()
                    .id((id.clone(), "panel"))
                    .a11y(Role::TabPanel, tab_name.clone())
                    .max_h(px(panel_max_height(f32::from(viewport.height))))
                    .overflow_y_scroll()
                    .p(px(2.0))
                    .child(panel),
            ),
        };
        let body = body.when_some(self.labels.sound.clone(), |b, sound| {
            b.child(
                div()
                    .border_t_1()
                    .border_color(color::HAIRLINE)
                    .pt(px(14.0))
                    .child(sound),
            )
        });
        // The dialog opens on the open tab's first tile (on the tab while nothing is listed yet); tiles that land after
        // the open take the focus from that tab, once. The system-picks form opens on itself.
        let initial = if self.system.is_some() {
            InitialFocus::Dialog
        } else {
            let tab = tab_handles[tab_index(self.tab)].clone();
            let moved = window.use_keyed_state((id.clone(), "first-tile"), cx, |_, _| false);
            match tile_handles.first() {
                Some(first) => {
                    if !*moved.read(cx) {
                        moved.update(cx, |m, _| *m = true);
                        if tab.is_focused(window) {
                            let first = first.clone();
                            window.defer(cx, move |window, cx| first.focus(window, cx));
                        }
                    }
                    InitialFocus::Handle(first.clone())
                }
                None => InitialFocus::Handle(tab),
            }
        };
        let primary = self.labels.primary.clone();
        let enabled = !primary.disabled();
        let continuing = primary == PrimaryLabel::Continue;
        let share_key = selected.clone();
        let share = self.on_share.clone();
        let on_continue = self.on_continue.clone();
        let action = PrimaryAction {
            enabled,
            continuing,
            key: share_key,
            share,
            on_continue,
        };
        let (primary_action, click_action) = (action.clone(), action);
        let cancel = self.on_cancel.clone();
        // share.html: the header's 28px close button, `aria-label="Close"`; it closes as Cancel and Escape do.
        let close_press = self.on_cancel.clone();
        let close = div()
            .debug_selector(|| "share-picker-close".to_owned())
            .child(
                IconButton::new(
                    (id.clone(), "close"),
                    IconName::X,
                    self.labels.close.clone(),
                )
                .size(IconButtonSize::S28)
                .on_click(move |_, window, cx| {
                    if let Some(f) = &close_press {
                        f(window, cx);
                    }
                }),
            );
        let quality_focus = window
            .use_keyed_state((id.clone(), "quality-focus"), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let quality_bounds = window
            .use_keyed_state((id.clone(), "quality-bounds"), cx, |_, _| {
                Rc::new(Cell::new(None::<Bounds<Pixels>>))
            })
            .read(cx)
            .clone();
        let open = self.quality_popover.is_some();
        let dismiss = self.on_quality_dismiss.clone().map(|f| {
            let focus = quality_focus.clone();
            Rc::new(move |window: &mut Window, cx: &mut App| {
                f(window, cx);
                focus.focus(window, cx);
            }) as OnContinue
        });
        let lead = self.labels.quality.clone().map(|button| {
            let (on_key, on_out) = (dismiss.clone(), dismiss.clone());
            let (record, button_at) = (quality_bounds.clone(), quality_bounds.clone());
            div()
                .relative()
                // The quality button and its open popover keep their own Enter (a press, a segment); Escape closes the
                // open popover, not the dialog.
                .on_key_down(move |event, window, cx| {
                    let key = event.keystroke.key.as_str();
                    if key == "enter" {
                        cx.stop_propagation();
                    } else if key == "escape" && open {
                        cx.stop_propagation();
                        if let Some(f) = &on_key {
                            f(window, cx);
                        }
                    }
                })
                .child(
                    canvas(move |b, _, _| record.set(Some(b)), |_, _, _, _| {})
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                )
                .child(button.focus(quality_focus.clone()))
                .when_some(self.quality_popover, |d, popover| {
                    d.child(
                        deferred(
                            div()
                                .absolute()
                                .left_0()
                                .bottom(px(42.0))
                                // A press outside the popover closes it; one on its button is the button's own toggle.
                                .on_mouse_down_out(move |event, window, cx| {
                                    let on_button = button_at
                                        .get()
                                        .is_some_and(|b| b.contains(&event.position));
                                    if !on_button && let Some(f) = &on_out {
                                        f(window, cx);
                                    }
                                })
                                .child(popover),
                        )
                        // Above the dialog's own layer (10): at a lower priority it is painted under the panel.
                        .with_priority(super::POPOVER_PRIORITY),
                    )
                })
        });
        Dialog::new(
            id.clone(),
            self.labels.title.clone(),
            self.labels.cancel.clone(),
        )
        .width(WIDTH)
        // SharePicker.css:8: `d-modal` over `--duration-popover`, not the dialog's `--duration-dialog`.
        .enter_run(crate::tokens::motion::POPOVER)
        .initial_focus(initial)
        // The title centred beside the 28px close button, as share.html's header row aligns them.
        .heading_min(28.0)
        .trail(close)
        .body(body)
        .when_some(lead, |d, lead| d.footer_lead(lead))
        .on_enter(move |window, cx| press(&primary_action, window, cx))
        .footer(
            // The focused primary presses itself on Enter; it must not also reach the dialog's default action.
            div()
                .on_key_down(|event, _, cx| {
                    if event.keystroke.key == "enter" {
                        cx.stop_propagation();
                    }
                })
                .child(
                    Button::new(
                        (id.clone(), "share"),
                        primary.text(&self.labels.primary_texts),
                    )
                    .variant(ButtonVariant::Accent)
                    .size(ButtonSize::Dialog)
                    .disabled(!enabled)
                    .on_click(move |_, window, cx| press(&click_action, window, cx)),
                ),
        )
        .on_close(move |window, cx| {
            if let Some(f) = &cancel {
                f(window, cx);
            }
        })
    }
}

/// What the primary button does, for its press and the dialog's Enter.
#[derive(Clone)]
struct PrimaryAction {
    enabled: bool,
    continuing: bool,
    key: Option<SharedString>,
    share: Option<OnTile>,
    on_continue: Option<OnContinue>,
}

/// Runs the primary's action: nothing while disabled, `on_continue` in the system-picks form, else shares the selection.
fn press(action: &PrimaryAction, window: &mut Window, cx: &mut App) {
    if !action.enabled {
        return;
    }
    if action.continuing {
        if let Some(f) = &action.on_continue {
            f(window, cx);
        }
    } else if let (Some(k), Some(f)) = (&action.key, &action.share) {
        f(k.clone(), window, cx);
    }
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

    fn labels() -> PickerLabels {
        PickerLabels {
            title: "".into(),
            screens: "".into(),
            windows: "".into(),
            windows_count: 0,
            screens_count: 0,
            primary: PrimaryLabel::Choose,
            primary_texts: texts(),
            cancel: "".into(),
            close: "Close".into(),
            empty: "".into(),
            sound: None,
            quality: None,
        }
    }

    fn texts() -> PrimaryTexts {
        PrimaryTexts {
            choose: "Choose what to share".into(),
            share: "Share {name}".into(),
            cont: "Continue".into(),
        }
    }

    #[test]
    fn three_tiles_fill_a_row_of_the_700px_dialog() {
        // 700 - 2 (edge) - 32 (body) - 4 (panel) = 662: three tiles 12px apart, (662 - 24) / 3 wide.
        assert_eq!(SharePicker::WIDTH, 700.0);
        let (n, w) = columns(662.0);
        assert_eq!(n, 3);
        assert!((w - 638.0 / 3.0).abs() < 1e-4);
        assert!((tile_width(1280.0) - w).abs() < 1e-4);
        // A narrow window: one column.
        assert_eq!(columns(150.0).0, 1);
        assert_eq!(panel_max_height(600.0), 312.0);
        assert_eq!(panel_max_height(1200.0), 420.0);
    }

    /// Jonas 2026-11-29: Windows is the first tab and the one a picker opens on; Screens comes after it.
    #[test]
    fn the_windows_tab_comes_first_and_is_where_the_picker_opens() {
        assert_eq!(KINDS, [TileKind::Window, TileKind::Screen]);
        let labels = labels();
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

    /// The primary button says what it will do, and is disabled only when nothing is selected.
    #[test]
    fn the_primary_names_what_it_will_do() {
        let t = texts();
        assert_eq!(PrimaryLabel::Choose.text(&t), "Choose what to share");
        assert!(PrimaryLabel::Choose.disabled());
        let share = PrimaryLabel::Share("Firefox".into());
        assert_eq!(share.text(&t), "Share Firefox");
        assert!(!share.disabled());
        assert_eq!(PrimaryLabel::Continue.text(&t), "Continue");
        assert!(!PrimaryLabel::Continue.disabled());
        // Up to 24 characters whole; past that, 23 and an ellipsis.
        let name24 = "abcdefghijklmnopqrstuvwx";
        assert_eq!(
            PrimaryLabel::Share(name24.into()).text(&t),
            format!("Share {name24}")
        );
        assert_eq!(
            PrimaryLabel::Share(format!("{name24}y").into()).text(&t),
            "Share abcdefghijklmnopqrstuvw…"
        );
        // Characters, not bytes.
        let wide = "é".repeat(30);
        assert_eq!(
            PrimaryLabel::Share(wide.into()).text(&t),
            format!("Share {}…", "é".repeat(23))
        );
    }

    /// Enter presses the primary from anywhere in the dialog (a tab, a sound pill), and does nothing while it reads
    /// "Choose what to share"; in the system-picks form it continues.
    #[gpui::test]
    fn enter_presses_the_primary_from_anywhere(cx: &mut gpui::TestAppContext) {
        use crate::components::sound_pills::{SoundChoice, SoundPills};
        use std::cell::RefCell;
        struct Host(Box<dyn Fn() -> gpui::AnyElement>);
        impl gpui::Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
                (self.0)()
            }
        }
        let focused = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|window, cx| {
                window.activate_a11y_for_test();
                window.refresh();
                window.draw(cx).clear(cx);
                window.refresh();
                window.draw(cx).clear(cx);
                let u = window.a11y_tree_update().expect("a tree");
                u.nodes
                    .iter()
                    .find(|(id, _)| *id == u.focus)
                    .and_then(|(_, n)| n.label().map(str::to_owned))
            })
        };
        // (primary, with a selected tile, enter on a pill, expected presses)
        for (primary, selected, on_pill, shared, continued) in [
            (PrimaryLabel::Share("Firefox".into()), true, true, 1, 0),
            (PrimaryLabel::Share("Firefox".into()), true, false, 1, 0),
            (PrimaryLabel::Continue, false, true, 0, 1),
            (PrimaryLabel::Continue, false, false, 0, 1),
            (PrimaryLabel::Choose, false, true, 0, 0),
            (PrimaryLabel::Choose, false, false, 0, 0),
        ] {
            let shares = Rc::new(RefCell::new(Vec::<SharedString>::new()));
            let continues = Rc::new(RefCell::new(0));
            let (sh, co) = (shares.clone(), continues.clone());
            let (_host, vcx) = cx.add_window_view(move |_, _| {
                let (sh, co, primary) = (sh.clone(), co.clone(), primary.clone());
                Host(Box::new(move || {
                    let (sh, co) = (sh.clone(), co.clone());
                    let mut l = labels();
                    l.primary = primary.clone();
                    l.sound = Some(
                        SoundPills::new("sound", vec![SoundChoice::new("No sound", true)], 0)
                            .label("Sound"),
                    );
                    SharePicker::new("share", l)
                        .tiles(vec![PickerTile {
                            key: "w1".into(),
                            name: "Firefox".into(),
                            kind: TileKind::Window,
                            thumbnail: None,
                        }])
                        .selected(selected.then(|| "w1".into()))
                        .on_share(move |k, _, _| sh.borrow_mut().push(k))
                        .on_continue(move |_, _| *co.borrow_mut() += 1)
                        .system_picks((primary == PrimaryLabel::Continue).then(|| SystemPicks {
                            title: "Your system picks".into(),
                            body: "".into(),
                        }))
                        .into_any_element()
                }))
            });
            vcx.simulate_resize(gpui::size(px(1280.0), px(800.0)));
            vcx.run_until_parked();
            if on_pill {
                for _ in 0..12 {
                    if focused(vcx).as_deref() == Some("No sound") {
                        break;
                    }
                    vcx.update(|window, cx| window.focus_next(cx));
                }
                assert_eq!(focused(vcx).as_deref(), Some("No sound"));
            }
            vcx.simulate_keystrokes("enter");
            assert_eq!(shares.borrow().len(), shared);
            assert_eq!(*continues.borrow(), continued);
        }
    }

    /// Share flow (Accessibility): the dialog opens on the open tab's first tile; tiles that land after it opened take
    /// the focus from the tab once.
    #[gpui::test]
    fn the_dialog_opens_on_the_first_tile(cx: &mut gpui::TestAppContext) {
        use std::cell::RefCell;
        struct Host(Box<dyn Fn() -> gpui::AnyElement>);
        impl gpui::Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
                (self.0)()
            }
        }
        let focused = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|window, cx| {
                window.activate_a11y_for_test();
                window.refresh();
                window.draw(cx).clear(cx);
                window.refresh();
                window.draw(cx).clear(cx);
                let u = window.a11y_tree_update().expect("a tree");
                u.nodes
                    .iter()
                    .find(|(id, _)| *id == u.focus)
                    .and_then(|(_, n)| n.label().map(str::to_owned))
            })
        };
        let tile = |name: &str| PickerTile {
            key: name.into(),
            name: name.to_owned().into(),
            kind: TileKind::Window,
            thumbnail: None,
        };
        for late in [false, true] {
            let tiles = Rc::new(RefCell::new(if late {
                Vec::new()
            } else {
                vec![tile("Firefox"), tile("Notes")]
            }));
            let shown = tiles.clone();
            let (_host, vcx) = cx.add_window_view(move |_, _| {
                let shown = shown.clone();
                Host(Box::new(move || {
                    let mut l = labels();
                    l.windows = "Windows".into();
                    SharePicker::new("share", l)
                        .tiles(shown.borrow().clone())
                        .into_any_element()
                }))
            });
            vcx.simulate_resize(gpui::size(px(1280.0), px(800.0)));
            vcx.run_until_parked();
            if late {
                assert_eq!(focused(vcx).as_deref(), Some("Windows 0"), "the tab first");
                *tiles.borrow_mut() = vec![tile("Firefox"), tile("Notes")];
                vcx.update(|window, _| window.refresh());
                vcx.run_until_parked();
            }
            assert_eq!(focused(vcx).as_deref(), Some("Firefox"), "late: {late}");
        }
    }

    /// share.html's header holds a 28px close button named "Close"; its press closes the dialog as Cancel does.
    #[gpui::test]
    fn the_header_close_button_cancels(cx: &mut gpui::TestAppContext) {
        struct Host(Box<dyn Fn() -> gpui::AnyElement>);
        impl gpui::Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
                (self.0)()
            }
        }
        let cancelled = Rc::new(Cell::new(0));
        let seen = cancelled.clone();
        let (_host, vcx) = cx.add_window_view(move |_, _| {
            let seen = seen.clone();
            Host(Box::new(move || {
                let seen = seen.clone();
                SharePicker::new("share", labels())
                    .on_cancel(move |_, _| seen.set(seen.get() + 1))
                    .into_any_element()
            }))
        });
        vcx.simulate_resize(gpui::size(px(1280.0), px(800.0)));
        vcx.run_until_parked();
        let close = vcx
            .debug_bounds("share-picker-close")
            .expect("the header's close button");
        assert_eq!(f32::from(close.size.width), 28.0);
        assert_eq!(f32::from(close.size.height), 28.0);
        let panel = vcx.debug_bounds("dialog-panel").expect("the dialog");
        assert!(
            close.top() < panel.top() + px(60.0),
            "the close button is in the header"
        );
        let named = vcx.update(|window, cx| {
            window.activate_a11y_for_test();
            window.refresh();
            window.draw(cx).clear(cx);
            window.refresh();
            window.draw(cx).clear(cx);
            let u = window.a11y_tree_update().expect("a tree");
            u.nodes.iter().any(|(_, n)| {
                n.role() == gpui::accesskit::Role::Button && n.label() == Some("Close")
            })
        });
        assert!(named, "the button is named Close");
        vcx.simulate_click(close.center(), gpui::Modifiers::none());
        assert_eq!(cancelled.get(), 1);
    }

    /// A disabled primary stays in the accessibility tree under its name, disabled; with a tile it reads "Share {name}".
    #[gpui::test]
    fn a_disabled_primary_keeps_its_name(cx: &mut gpui::TestAppContext) {
        struct Host(Box<dyn Fn() -> gpui::AnyElement>);
        impl gpui::Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
                (self.0)()
            }
        }
        for (primary, name, disabled) in [
            (PrimaryLabel::Choose, "Choose what to share", true),
            (
                PrimaryLabel::Share("Firefox".into()),
                "Share Firefox",
                false,
            ),
            (PrimaryLabel::Continue, "Continue", false),
        ] {
            let (_host, vcx) = cx.add_window_view(move |_, _| {
                let primary = primary.clone();
                Host(Box::new(move || {
                    let mut l = labels();
                    l.primary = primary.clone();
                    SharePicker::new("share", l).into_any_element()
                }))
            });
            vcx.simulate_resize(gpui::size(px(1280.0), px(800.0)));
            vcx.run_until_parked();
            let found = vcx.update(|window, cx| {
                window.activate_a11y_for_test();
                window.refresh();
                window.draw(cx).clear(cx);
                window.refresh();
                window.draw(cx).clear(cx);
                let u = window.a11y_tree_update().expect("a tree");
                u.nodes
                    .iter()
                    .find(|(_, n)| {
                        n.role() == gpui::accesskit::Role::Button && n.label() == Some(name)
                    })
                    .map(|(_, n)| n.is_disabled())
            });
            assert_eq!(found, Some(disabled), "{name}");
        }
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

    /// Share flow Task 3's M2: Escape (from the quality button or inside the popover) and a press outside the popover
    /// close it, keep the dialog open, and give the focus back to "Stream quality".
    #[gpui::test]
    fn the_quality_popover_closes_by_escape_or_an_outside_press(cx: &mut gpui::TestAppContext) {
        use super::super::quality_popover::{QualityOptions, quality_popover};
        use std::cell::{Cell, RefCell};
        struct Host(Box<dyn Fn() -> gpui::AnyElement>);
        impl gpui::Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
                (self.0)()
            }
        }
        let focused = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|window, cx| {
                window.activate_a11y_for_test();
                window.refresh();
                window.draw(cx).clear(cx);
                window.refresh();
                window.draw(cx).clear(cx);
                let u = window.a11y_tree_update().expect("a tree");
                u.nodes
                    .iter()
                    .find(|(id, _)| *id == u.focus)
                    .and_then(|(_, n)| n.label().map(str::to_owned))
            })
        };
        let options = || QualityOptions {
            name: "Stream quality".into(),
            resolution_label: "Resolution".into(),
            frame_rate_label: "Frame rate".into(),
            resolutions: ["720p", "1080p"].map(|r| (r.into(), r.into())).to_vec(),
            resolution: "1080p".into(),
            frame_rates: vec![15, 30],
            frame_rate: 30,
            estimate: "About 4 Mb/s up".into(),
            heavy: false,
        };
        // (how it is dismissed)
        for how in ["escape on the button", "escape inside", "outside press"] {
            let open = Rc::new(Cell::new(true));
            let cancelled = Rc::new(RefCell::new(0));
            let (shown, cancels) = (open.clone(), cancelled.clone());
            let (_host, vcx) = cx.add_window_view(move |_, _| {
                let (shown, cancels) = (shown.clone(), cancels.clone());
                Host(Box::new(move || {
                    let (toggle, dismiss, cancels) =
                        (shown.clone(), shown.clone(), cancels.clone());
                    let mut l = labels();
                    l.title = "Share your screen".into();
                    l.quality = Some(
                        QualityButton::new("quality", "1080p · 30 fps", "Stream quality")
                            .expanded(shown.get())
                            .on_click(move |_, _, _| toggle.set(!toggle.get())),
                    );
                    SharePicker::new("share", l)
                        .quality_popover(shown.get().then(|| {
                            div()
                                .debug_selector(|| "popover".to_owned())
                                .child(quality_popover("q", options(), |_, _, _| {}))
                                .into_any_element()
                        }))
                        .on_quality_dismiss(move |_, _| dismiss.set(false))
                        .on_cancel(move |_, _| *cancels.borrow_mut() += 1)
                        .into_any_element()
                }))
            });
            vcx.simulate_resize(gpui::size(px(1280.0), px(800.0)));
            vcx.run_until_parked();
            match how {
                "outside press" => {
                    // Inside the dialog, outside the popover and its button: the dialog's top-left corner.
                    let panel = vcx.debug_bounds("dialog-panel").expect("the dialog");
                    let at = panel.origin + gpui::point(px(8.0), px(8.0));
                    vcx.simulate_click(at, gpui::Modifiers::none());
                }
                "escape inside" => {
                    // A press on the first resolution segment (14px in, under the 14px heading and its 10px gap)
                    // focuses it.
                    let pop = vcx.debug_bounds("popover").expect("the popover");
                    let at = pop.origin + gpui::point(px(30.0), px(52.0));
                    vcx.simulate_click(at, gpui::Modifiers::none());
                    assert!(open.get(), "a press inside keeps it open");
                    assert_ne!(focused(vcx).as_deref(), Some("Stream quality"));
                    vcx.simulate_keystrokes("escape");
                }
                _ => {
                    for _ in 0..30 {
                        if focused(vcx).as_deref() == Some("Stream quality") {
                            break;
                        }
                        vcx.update(|window, cx| window.focus_next(cx));
                    }
                    assert_eq!(focused(vcx).as_deref(), Some("Stream quality"), "{how}");
                    vcx.simulate_keystrokes("escape");
                }
            }
            vcx.update(|window, _| window.refresh());
            vcx.run_until_parked();
            assert!(!open.get(), "{how}: the popover closed");
            assert_eq!(*cancelled.borrow(), 0, "{how}: the dialog stays");
            assert_eq!(
                focused(vcx).as_deref(),
                Some("Stream quality"),
                "{how}: focus back"
            );
        }
    }

    /// A thumbnail follows its box's rounded corners (radius `md` inside its 1px border).
    #[gpui::test]
    fn a_thumbnail_follows_its_rounded_corners(cx: &mut gpui::TestAppContext) {
        use crate::picture::{
            inner_radius,
            testing::{decoded, picture_corner},
        };
        let frame = decoded(cx, 160, 90);
        let labels = labels();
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
