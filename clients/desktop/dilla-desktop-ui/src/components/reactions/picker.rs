//! `EmojiPicker`: the full emoji picker (2026-12-16 spec, "The picker"): a search field over a category bar, one scrolling
//! grid of nine-cell rows (the person's recent emoji, this server's custom emoji, then the nine Unicode groups) and a footer
//! that names the emoji under the pointer or the cursor next to the skin-tone choice.
//!
//! The picker is keyboard operable from end to end and keeps one real focus target besides its search field: the cursor
//! (which cell, which category, which tone) is the [`PickerModel`]'s, so a grid of nearly two thousand cells needs no handle
//! per cell. Tab walks the four zones (search, categories, grid, tone); arrows move in two dimensions without wrapping, Home
//! and End go to the ends, Enter or Space picks, typing goes to the search, Escape closes.

use std::ops::Range;
use std::rc::Rc;

use dilla_emoji::{Category, Tone};
use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, ElementId, Entity, EventEmitter,
    FocusHandle, Focusable, ImageSource, InteractiveElement, IntoElement, ObjectFit, ParentElement,
    Pixels, Render, ScrollStrategy, SharedString, StatefulInteractiveElement, Styled, Subscription,
    UniformListScrollHandle, Window, div, px, uniform_list,
};
use gpui_component::input::{Input, InputEvent, InputState};

use crate::a11y::{Accessible, Role};
use crate::components::avatar::{Animate, AvatarPicture, picture_to_draw};
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::ledge::{self, LedgeKind, LedgeShape};
use crate::metrics::{LABEL_TRACKING_WIDE, focus_ring, shadow_2};
use crate::picture::rounded_picture;
use crate::text::{line, line_height, root_line_height};
use crate::tokens::{color, font, motion, radius, text};

/// The panel's width and height, the columns of its grid and a cell's side (`--emoji-picker-w`, `-h`, `-cell`).
pub const PICKER_WIDTH: f32 = 352.0;
pub const PICKER_HEIGHT: f32 = 420.0;
pub const COLUMNS: usize = 9;
pub const CELL: f32 = 34.0;

/// A section of the grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SectionId {
    Recent,
    Custom,
    Unicode(Category),
}

/// One cell: a Unicode emoji (with its skin tone applied) or a custom emoji of the server.
#[derive(Clone, PartialEq, Eq)]
pub enum PickerItem {
    Unicode {
        emoji: SharedString,
        /// What a screen reader says, "thumbs up: medium skin tone".
        name: SharedString,
        shortcode: Option<SharedString>,
    },
    Custom {
        id: [u8; 16],
        /// The name as it is typed between colons.
        shown: SharedString,
        picture: Option<AvatarPicture>,
    },
}

/// Never prints a name or an id.
impl std::fmt::Debug for PickerItem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Unicode { .. } => "PickerItem::Unicode",
            Self::Custom { .. } => "PickerItem::Custom",
        })
    }
}

/// What the picker tells its host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PickerEvent {
    Pick(PickerItem),
    /// The default skin tone changed (`None`: no tone).
    Tone(Option<Tone>),
    /// Escape: the host closes the picker and gives the focus back to the opener.
    Close,
    /// A press outside: the host closes the picker, and gives the focus back to the opener only if the press put it
    /// nowhere else ([`EmojiPicker::holds_focus`]).
    Outside,
}

/// The four places the keyboard can be, in Tab order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    Search,
    Categories,
    Grid,
    Tone,
}

/// One row of the grid: a section's heading, or up to [`COLUMNS`] cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    Header(SectionId),
    Cells { start: usize, len: usize },
}

/// The pure state of the picker: what it shows, where the cursor is. No GPUI.
pub struct PickerModel {
    sections: Vec<(SectionId, Vec<PickerItem>)>,
    query: String,
    results: Option<Vec<PickerItem>>,
    flat: Vec<PickerItem>,
    rows: Vec<Row>,
    zone: Zone,
    cell: usize,
    category: usize,
    tone: Option<Tone>,
    tone_cursor: usize,
    hover: Option<usize>,
    scroll_to: Option<usize>,
    /// The cell and the section a screen reader was last told of ([`Self::cursor_words`]); cleared off the grid.
    said: Option<(usize, Option<SectionId>)>,
}

impl PickerModel {
    pub fn new(sections: Vec<(SectionId, Vec<PickerItem>)>) -> Self {
        let mut model = Self {
            sections: Vec::new(),
            query: String::new(),
            results: None,
            flat: Vec::new(),
            rows: Vec::new(),
            zone: Zone::Search,
            cell: 0,
            category: 0,
            tone: None,
            tone_cursor: 0,
            hover: None,
            scroll_to: None,
            said: None,
        };
        model.set_sections(sections);
        model
    }

    /// Replaces the sections (the recent list or a picture changed), keeping the cursor where it is. A section with no
    /// cell is left out.
    pub fn set_sections(&mut self, sections: Vec<(SectionId, Vec<PickerItem>)>) {
        self.sections = sections
            .into_iter()
            .filter(|(_, items)| !items.is_empty())
            .collect();
        self.relayout();
    }

    /// The flat cells and the rows they are drawn in, from the query's results or the sections.
    fn relayout(&mut self) {
        self.flat.clear();
        self.rows.clear();
        match &self.results {
            Some(found) => {
                self.flat.extend(found.iter().cloned());
                push_rows(&mut self.rows, 0, found.len());
            }
            None => {
                for (id, items) in &self.sections {
                    self.rows.push(Row::Header(*id));
                    let start = self.flat.len();
                    self.flat.extend(items.iter().cloned());
                    push_rows(&mut self.rows, start, items.len());
                }
            }
        }
        self.cell = self.cell.min(self.flat.len().saturating_sub(1));
        self.hover = self.hover.filter(|h| *h < self.flat.len());
        self.category = self.category.min(self.sections.len().saturating_sub(1));
    }

    /// The typed query: empty shows the sections, anything else the cells `search` finds, the cursor on the first.
    pub fn set_query(&mut self, q: &str, search: &dyn Fn(&str) -> Vec<PickerItem>) {
        let q = q.trim();
        if q == self.query {
            return;
        }
        self.query = q.to_owned();
        self.results = (!q.is_empty()).then(|| search(q));
        self.cell = 0;
        self.hover = None;
        self.scroll_to = Some(0);
        self.relayout();
    }

    /// Finds the results of the standing query again (the cells' data changed), the cursor staying where it is.
    pub fn requery(&mut self, search: &dyn Fn(&str) -> Vec<PickerItem>) {
        if self.results.is_some() {
            self.results = Some(search(&self.query));
            self.relayout();
        }
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    /// The cell under the pointer.
    pub fn hover(&self) -> Option<usize> {
        self.hover
    }

    /// The default skin tone the tone row marks.
    pub fn set_tone(&mut self, tone: Option<Tone>) {
        self.tone = tone;
        self.tone_cursor = TONES.iter().position(|t| *t == tone).unwrap_or(0);
    }

    /// One key (a GPUI key name, no modifier) for the zone the cursor is in. A pick, a tone and Escape come back as events.
    pub fn key(&mut self, key: &str) -> Option<PickerEvent> {
        if key == "escape" {
            // A search with text is cleared first; the next Escape closes.
            if !self.query.is_empty() {
                self.set_query("", &|_| Vec::new());
                self.zone = Zone::Search;
                return None;
            }
            return Some(PickerEvent::Close);
        }
        match self.zone {
            Zone::Search => match key {
                "down" if !self.flat.is_empty() => self.zone = Zone::Grid,
                "enter" if self.results.is_some() => {
                    return self.flat.first().cloned().map(PickerEvent::Pick);
                }
                _ => {}
            },
            Zone::Categories => {
                let n = self.sections.len();
                match key {
                    "left" => self.category = self.category.saturating_sub(1),
                    "right" => self.category = (self.category + 1).min(n.saturating_sub(1)),
                    "home" => self.category = 0,
                    "end" => self.category = n.saturating_sub(1),
                    "up" => self.zone = Zone::Search,
                    "down" if !self.flat.is_empty() => self.zone = Zone::Grid,
                    "enter" | "space" => {
                        self.jump_to_category(self.category);
                    }
                    _ => {}
                }
            }
            Zone::Grid => return self.grid_key(key),
            Zone::Tone => match key {
                "left" => self.tone_cursor = self.tone_cursor.saturating_sub(1),
                "right" => self.tone_cursor = (self.tone_cursor + 1).min(TONES.len() - 1),
                "home" => self.tone_cursor = 0,
                "end" => self.tone_cursor = TONES.len() - 1,
                "down" => {
                    self.zone = if self.flat.is_empty() {
                        Zone::Categories
                    } else {
                        Zone::Grid
                    }
                }
                "enter" | "space" => {
                    let tone = TONES[self.tone_cursor];
                    self.tone = tone;
                    return Some(PickerEvent::Tone(tone));
                }
                _ => {}
            },
        }
        None
    }

    fn grid_key(&mut self, key: &str) -> Option<PickerEvent> {
        let n = self.flat.len();
        if n == 0 {
            return None;
        }
        let r = self.row_of_cell_opt()?;
        let Row::Cells { start, len } = self.rows[r] else {
            return None;
        };
        let col = self.cell - start;
        let cells = |row: &Row| match *row {
            Row::Cells { start, len } => Some((start, len)),
            Row::Header(_) => None,
        };
        match key {
            "right" if col + 1 < len => self.cell += 1,
            "left" if col > 0 => self.cell -= 1,
            "down" => {
                if let Some((s, l)) = self.rows[r + 1..].iter().find_map(cells) {
                    self.cell = s + col.min(l - 1);
                }
            }
            "up" => {
                if let Some((s, l)) = self.rows[..r].iter().rev().find_map(cells) {
                    self.cell = s + col.min(l - 1);
                }
            }
            "home" => self.cell = 0,
            "end" => self.cell = n - 1,
            "enter" | "space" => return self.flat.get(self.cell).cloned().map(PickerEvent::Pick),
            _ => {}
        }
        None
    }

    /// Tab (`forward`) or Shift-Tab: the next zone, wrapping. The grid is skipped while it has no cell.
    pub fn focus_zone(&mut self, forward: bool) {
        const ZONES: [Zone; 4] = [Zone::Search, Zone::Tone, Zone::Categories, Zone::Grid];
        let at = ZONES.iter().position(|z| *z == self.zone).unwrap_or(0);
        let step = |i: usize| {
            if forward {
                (i + 1) % ZONES.len()
            } else {
                (i + ZONES.len() - 1) % ZONES.len()
            }
        };
        let mut next = step(at);
        if ZONES[next] == Zone::Grid && self.flat.is_empty() {
            next = step(next);
        }
        self.zone = ZONES[next];
        match self.zone {
            Zone::Categories => {
                let section = self.current_section();
                self.category = self
                    .sections
                    .iter()
                    .position(|(id, _)| Some(*id) == section)
                    .unwrap_or(self.category);
            }
            Zone::Tone => {
                self.tone_cursor = TONES.iter().position(|t| *t == self.tone).unwrap_or(0)
            }
            _ => {}
        }
    }

    pub fn zone(&self) -> Zone {
        self.zone
    }

    pub fn set_zone(&mut self, zone: Zone) {
        self.zone = zone;
    }

    /// The item the footer names: the one under the pointer, else the cursor's.
    pub fn footer(&self) -> Option<&PickerItem> {
        self.flat.get(self.hover.unwrap_or(self.cell))
    }

    /// What a screen reader is told after a move, while the cursor is in the grid: the cell's name and `:shortcode:`, with
    /// its section first when that changed. `None` when the cursor did not move to another cell (or is not in the grid).
    pub fn cursor_words(&mut self, labels: &PickerLabels) -> Option<String> {
        if self.zone != Zone::Grid {
            self.said = None;
            return None;
        }
        let item = self.flat.get(self.cell)?;
        let section = self.current_section();
        let before = self.said.replace((self.cell, section));
        if before.is_some_and(|(cell, _)| cell == self.cell) {
            return None;
        }
        let mut words = Vec::new();
        if let Some(id) = section.filter(|s| before.is_none_or(|(_, b)| b != Some(*s))) {
            words.push((labels.section)(id).to_string());
        }
        words.push(cell_name(item, labels).to_string());
        if let Some(code) = cell_code(item) {
            words.push(code);
        }
        Some(words.join(", "))
    }

    pub fn items(&self) -> &[PickerItem] {
        &self.flat
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn cell(&self) -> usize {
        self.cell
    }

    /// The cell under the pointer (the footer names it).
    pub fn set_hover(&mut self, hover: Option<usize>) {
        self.hover = hover.filter(|h| *h < self.flat.len());
    }

    pub fn sections(&self) -> &[(SectionId, Vec<PickerItem>)] {
        &self.sections
    }

    pub fn category(&self) -> usize {
        self.category
    }

    pub fn tone_cursor(&self) -> usize {
        self.tone_cursor
    }

    pub fn is_searching(&self) -> bool {
        self.results.is_some()
    }

    fn row_of_cell_opt(&self) -> Option<usize> {
        self.rows.iter().position(|r| match r {
            Row::Cells { start, len } => (*start..start + len).contains(&self.cell),
            Row::Header(_) => false,
        })
    }

    /// The grid row the cursor's cell is in.
    pub fn row_of_cell(&self) -> usize {
        self.row_of_cell_opt().unwrap_or(0)
    }

    /// The grid row to bring into view after the last change of the query or a category jump, once.
    pub fn take_scroll(&mut self) -> Option<usize> {
        self.scroll_to.take()
    }

    /// Puts the cursor on the first cell of category `i` (an index into [`Self::sections`]), dropping the query, and answers
    /// the grid row of its heading.
    pub fn jump_to_category(&mut self, i: usize) -> Option<usize> {
        if i >= self.sections.len() {
            return None;
        }
        self.results = None;
        self.query.clear();
        self.relayout();
        self.cell = self.sections[..i]
            .iter()
            .map(|(_, items)| items.len())
            .sum();
        self.category = i;
        self.hover = None;
        let heading = self.row_of_cell().saturating_sub(1);
        self.scroll_to = Some(heading);
        Some(heading)
    }

    /// The section the cursor's cell is in (what the category bar marks); none while a search shows its results.
    pub fn current_section(&self) -> Option<SectionId> {
        if self.results.is_some() {
            return None;
        }
        let mut end = 0;
        for (id, items) in &self.sections {
            end += items.len();
            if self.cell < end {
                return Some(*id);
            }
        }
        None
    }

    /// Moves the cursor to cell `i` and into the grid (a pointer press).
    pub fn set_cell(&mut self, i: usize) {
        if i < self.flat.len() {
            self.cell = i;
            self.zone = Zone::Grid;
        }
    }
}

/// A cell's accessible name: a Unicode emoji's name, "custom emoji {name}" for a custom one.
fn cell_name(item: &PickerItem, labels: &PickerLabels) -> SharedString {
    match item {
        PickerItem::Unicode { name, .. } => name.clone(),
        PickerItem::Custom { shown, .. } => (labels.custom)(shown),
    }
}

/// A cell's `:shortcode:`, if it has one.
fn cell_code(item: &PickerItem) -> Option<String> {
    match item {
        PickerItem::Unicode { shortcode, .. } => shortcode.as_ref().map(|c| format!(":{c}:")),
        PickerItem::Custom { shown, .. } => Some(format!(":{shown}:")),
    }
}

/// The rows of `len` cells from `start`, [`COLUMNS`] to a row.
fn push_rows(rows: &mut Vec<Row>, start: usize, len: usize) {
    let mut at = 0;
    while at < len {
        let n = COLUMNS.min(len - at);
        rows.push(Row::Cells {
            start: start + at,
            len: n,
        });
        at += n;
    }
}

/// The tones in the tone row's order: none, then light to dark.
pub const TONES: [Option<Tone>; 6] = [
    None,
    Some(Tone::Light),
    Some(Tone::MediumLight),
    Some(Tone::Medium),
    Some(Tone::MediumDark),
    Some(Tone::Dark),
];

/// The search head's padding and its field's height, the category bar's and the footer's heights, the grid's side padding and
/// the gap that spreads [`COLUMNS`] cells of [`CELL`] across the rest of the width.
const HEAD_PAD: f32 = 8.0;
const SEARCH_HEIGHT: f32 = 30.0;
const BAR_HEIGHT: f32 = 34.0;
const FOOT_HEIGHT: f32 = 46.0;
const GRID_PAD: f32 = 8.0;
const CELL_GAP: f32 =
    (PICKER_WIDTH - 2.0 - 2.0 * GRID_PAD - COLUMNS as f32 * CELL) / (COLUMNS as f32 - 1.0);
/// A Unicode emoji's size in a cell, a custom emoji's picture (`--emoji-picker`), and the footer's.
pub const CELL_FONT: f32 = 20.0;
const CUSTOM_SIZE: f32 = 28.0;
const FOOT_FONT: f32 = 22.0;
/// A skin-tone swatch's side.
const SWATCH: f32 = 22.0;

/// The words the picker shows and says, from the host's strings.
#[derive(Clone)]
pub struct PickerLabels {
    /// The panel's name ("Pick an emoji").
    pub label: SharedString,
    pub search: SharedString,
    /// The skin tones' group name.
    pub tone: SharedString,
    /// What the grid says when a search finds nothing.
    pub empty: SharedString,
    pub section: Rc<dyn Fn(SectionId) -> SharedString>,
    pub tone_name: Rc<dyn Fn(Option<Tone>) -> SharedString>,
    /// "{n} emoji", announced after a search.
    pub count: Rc<dyn Fn(usize) -> String>,
    /// A custom cell's name, "custom emoji {name}".
    pub custom: Rc<dyn Fn(&str) -> SharedString>,
}

/// The sections for a skin tone (the person's recent emoji, this server's custom emoji, the nine groups).
pub type Build = Rc<dyn Fn(Option<Tone>, &App) -> Vec<(SectionId, Vec<PickerItem>)>>;
/// The cells a typed query finds, for a skin tone.
pub type Finder = Rc<dyn Fn(&str, Option<Tone>, &App) -> Vec<PickerItem>>;

/// Which element of the picker a decorator wraps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// The search field's frame (with the field's focus handle).
    Search,
    /// The whole panel (with the handle that holds the focus outside the search).
    Body,
    /// The `n`th cell shown.
    Cell(usize),
}

/// Wraps an element of the picker, given the focus handle it holds, if it holds one (the host's automation ids).
pub type Decorate = Rc<dyn Fn(Part, Option<&FocusHandle>, AnyElement) -> AnyElement>;

pub struct EmojiPicker {
    id: SharedString,
    labels: PickerLabels,
    model: PickerModel,
    input: Entity<InputState>,
    /// What holds the focus while the cursor is outside the search field.
    body: FocusHandle,
    scroll: UniformListScrollHandle,
    tone: Option<Tone>,
    build: Build,
    finder: Finder,
    last_row: usize,
    /// The opener's bounds, so a press on it is its own toggle and not an outside press.
    opener: Option<Bounds<Pixels>>,
    /// The tallest the panel may be (the room its host has in the window); `None`, [`PICKER_HEIGHT`].
    max_height: Option<f32>,
    /// The deferred priority the picker is drawn at (its ledge's layer).
    layer: usize,
    decorate: Option<Decorate>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<PickerEvent> for EmojiPicker {}

impl Focusable for EmojiPicker {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.read(cx).focus_handle(cx)
    }
}

/// The icon of a section's button in the category bar.
fn section_icon(id: SectionId) -> IconName {
    match id {
        SectionId::Recent => IconName::Clock,
        SectionId::Custom => IconName::Star,
        SectionId::Unicode(c) => IconName::ALL
            .into_iter()
            .find(|i| i.name() == c.icon())
            .unwrap_or(IconName::Smile),
    }
}

/// The hand a skin-tone swatch shows (the wave, in the tone).
fn swatch(tone: Option<Tone>) -> &'static str {
    dilla_emoji::by_shortcode("wave").map_or("👋", |e| dilla_emoji::with_tone(e, tone))
}

impl EmojiPicker {
    pub fn new(
        id: impl Into<SharedString>,
        labels: PickerLabels,
        tone: Option<Tone>,
        build: Build,
        finder: Finder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(labels.search.clone()));
        let subscription = cx.subscribe_in(&input, window, Self::on_input);
        let mut model = PickerModel::new(build(tone, cx));
        model.set_tone(tone);
        Self {
            id: id.into(),
            labels,
            model,
            input,
            body: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            tone,
            build,
            finder,
            last_row: 0,
            opener: None,
            max_height: None,
            layer: super::super::POPOVER_PRIORITY,
            decorate: None,
            _subscriptions: vec![subscription],
        }
    }

    /// The deferred priority the picker is drawn at: its ledge and what it covers sit in this layer.
    pub fn set_layer(&mut self, layer: usize) {
        self.layer = layer;
    }

    /// Where the opener is, so a press on it does not count as an outside press.
    pub fn set_opener(&mut self, bounds: Option<Bounds<Pixels>>) {
        self.opener = bounds;
    }

    /// Caps the panel at `max` px (the room in the window); the grid takes what is left and scrolls.
    pub fn set_max_height(&mut self, max: Option<f32>) {
        self.max_height = max;
    }

    /// Lets the host wrap the search field, the panel and the cells (its automation ids).
    pub fn set_decorate(&mut self, decorate: Decorate) {
        self.decorate = Some(decorate);
    }

    /// The panel's label (`aria-label`).
    pub fn label(&self) -> &SharedString {
        &self.labels.label
    }

    /// Puts the focus in the search field.
    pub fn focus_first(&self, window: &mut Window, cx: &mut App) {
        self.input.read(cx).focus_handle(cx).focus(window, cx);
    }

    /// The host's data changed (a recent pick, a picture that decoded): the cells are built again, the cursor stays.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.model.set_sections((self.build)(self.tone, cx));
        let (finder, tone) = (self.finder.clone(), self.tone);
        self.model.requery(&|q| finder(q, tone, cx));
        cx.notify();
    }

    /// The host's data moved on (a newer state): where the cells and the search find their emoji from now on. Call
    /// [`Self::refresh`] after.
    pub fn set_sources(&mut self, build: Build, finder: Finder) {
        self.build = build;
        self.finder = finder;
    }

    /// The model, for a host that reads the cursor.
    pub fn model(&self) -> &PickerModel {
        &self.model
    }

    fn on_input(
        &mut self,
        input: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                let value = input.read(cx).value().to_string();
                self.query(&value, window, cx);
            }
            InputEvent::PressEnter { .. } => self.key("enter", window, cx),
            _ => {}
        }
    }

    /// The typed query changed: the cells are the search's, and the count is read out.
    fn query(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (finder, tone) = (self.finder.clone(), self.tone);
        let before = self.model.query().to_owned();
        self.model.set_query(value, &|q| finder(q, tone, cx));
        if self.model.query() != before {
            if self.model.is_searching() {
                let count = (self.labels.count)(self.model.items().len());
                crate::a11y::announce(count, window, cx);
            }
            self.model.set_zone(Zone::Search);
        }
        cx.notify();
    }

    /// Tab (`forward`) or Shift-Tab: the next zone. The host calls it from its `FocusNext` and `FocusPrevious`.
    pub fn tab(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.model.focus_zone(forward);
        self.sync_focus(window, cx);
        self.say_cursor(window, cx);
        cx.notify();
    }

    /// A screen reader hears the cell the cursor moved to (final fixes D8: the cells are not focusable nodes of their own).
    fn say_cursor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(words) = self.model.cursor_words(&self.labels) {
            crate::a11y::announce(words, window, cx);
        }
    }

    /// One key (a GPUI key name) for the zone the cursor is in.
    pub fn key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let event = self.model.key(key);
        match event {
            Some(PickerEvent::Tone(tone)) => self.set_tone(tone, cx),
            Some(event) => cx.emit(event),
            None => {}
        }
        // A category chosen with the query typed drops the query: the field follows.
        if self.model.query().is_empty() && !self.input.read(cx).value().is_empty() {
            self.input.update(cx, |s, cx| s.set_value("", window, cx));
        }
        self.sync_focus(window, cx);
        self.say_cursor(window, cx);
        cx.notify();
    }

    fn set_tone(&mut self, tone: Option<Tone>, cx: &mut Context<Self>) {
        self.tone = tone;
        self.model.set_tone(tone);
        self.refresh(cx);
        cx.emit(PickerEvent::Tone(tone));
    }

    /// Whether the focus is in the picker (its search field or its panel).
    pub fn holds_focus(&self, window: &Window, cx: &App) -> bool {
        self.input.read(cx).focus_handle(cx).is_focused(window)
            || self.body.contains_focused(window, cx)
    }

    /// Puts the real focus where the cursor is: the search field, or the panel.
    fn sync_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.model.zone() == Zone::Search {
            self.input.read(cx).focus_handle(cx).focus(window, cx);
        } else {
            self.body.focus(window, cx);
        }
    }

    /// A key typed in the grid or the category bar goes to the search.
    fn type_into_search(&mut self, typed: &str, window: &mut Window, cx: &mut Context<Self>) {
        let next = format!("{}{typed}", self.input.read(cx).value());
        self.input
            .update(cx, |s, cx| s.set_value(next.clone(), window, cx));
        self.model.set_zone(Zone::Search);
        self.sync_focus(window, cx);
        self.query(&next, window, cx);
    }

    fn on_key(&mut self, event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        if k.modifiers.control || k.modifiers.alt || k.modifiers.platform {
            return;
        }
        let key = k.key.as_str();
        let zone = self.model.zone();
        // The search field takes its own typing and Enter (its event); the picker keeps Down and Escape.
        if zone == Zone::Search {
            if matches!(key, "down" | "escape") {
                cx.stop_propagation();
                self.key(key, window, cx);
            }
            return;
        }
        let typed = k.key_char.as_deref().filter(|c| {
            let mut chars = c.chars();
            matches!(zone, Zone::Grid | Zone::Categories)
                && chars.next().is_some_and(|ch| !ch.is_control() && ch != ' ')
                && chars.next().is_none()
        });
        if let Some(typed) = typed {
            cx.stop_propagation();
            self.type_into_search(typed, window, cx);
            return;
        }
        if matches!(
            key,
            "left" | "right" | "up" | "down" | "home" | "end" | "enter" | "space" | "escape"
        ) {
            cx.stop_propagation();
            self.key(key, window, cx);
        }
    }

    fn pick(&mut self, index: usize, cx: &mut Context<Self>) {
        self.model.set_cell(index);
        if let Some(item) = self.model.items().get(index).cloned() {
            cx.emit(PickerEvent::Pick(item));
        }
        cx.notify();
    }

    fn jump(&mut self, category: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.model.jump_to_category(category);
        self.model.set_zone(Zone::Grid);
        self.input.update(cx, |s, cx| s.set_value("", window, cx));
        self.sync_focus(window, cx);
        cx.notify();
    }

    fn header(&self, id: SectionId) -> AnyElement {
        div()
            .flex()
            .items_end()
            .h(px(CELL))
            .px(px(GRID_PAD + 4.0))
            .pb(px(6.0))
            .child(
                line(
                    (self.labels.section)(id).to_uppercase(),
                    text::MICRO,
                    root_line_height(text::MICRO),
                    color::FG_3,
                )
                .weight(font::WEIGHT_LABEL)
                .tracking(LABEL_TRACKING_WIDE),
            )
            .into_any_element()
    }

    fn cell(
        &self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let item = self.model.items().get(index)?.clone();
        let zone = self.model.zone();
        let cursor = index == self.model.cell();
        let selected =
            cursor && (zone == Zone::Grid || (zone == Zone::Search && self.model.is_searching()));
        let ringed = cursor && zone == Zone::Grid;
        let (name, content): (SharedString, AnyElement) = match &item {
            PickerItem::Unicode { emoji, name, .. } => (
                name.clone(),
                super::emoji_text(emoji.clone(), px(CELL_FONT)),
            ),
            PickerItem::Custom { picture, .. } => (
                cell_name(&item, &self.labels),
                custom_picture(
                    (SharedString::from(format!("{}-pic", self.id)), index).into(),
                    picture.as_ref(),
                    CUSTOM_SIZE,
                    window,
                    cx,
                ),
            ),
        };
        let view = cx.entity();
        let hover_view = view.clone();
        let mut cell = div()
            .id((SharedString::from(format!("{}-cell", self.id)), index))
            .a11y(Role::Button, name)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(CELL))
            .rounded(radius::MD)
            .cursor_pointer()
            .hover(|s| s.bg(color::HOVER))
            .on_hover(move |hovered, _window, cx| {
                hover_view.update(cx, |this, cx| {
                    let want = hovered.then_some(index);
                    // Leaving a cell clears the footer only if this cell is the one it names.
                    if *hovered || this.model.hover() == Some(index) {
                        this.model.set_hover(want);
                        cx.notify();
                    }
                });
            })
            .on_click(move |_, _window, cx| view.update(cx, |this, cx| this.pick(index, cx)))
            .child(content);
        if selected {
            cell = cell.bg(color::ACCENT_SOFT);
        }
        if ringed {
            cell = cell.shadow(focus_ring());
        }
        let cell = cell.into_any_element();
        Some(match &self.decorate {
            Some(d) => d(Part::Cell(index), None, cell),
            None => cell,
        })
    }

    fn rows_in(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let rows: Vec<Row> = range
            .filter_map(|i| self.model.rows().get(i).copied())
            .collect();
        rows.into_iter()
            .map(|row| match row {
                Row::Header(id) => self.header(id),
                Row::Cells { start, len } => {
                    let cells: Vec<AnyElement> = (start..start + len)
                        .filter_map(|n| self.cell(n, window, cx))
                        .collect();
                    div()
                        .flex()
                        .items_center()
                        .gap(px(CELL_GAP))
                        .h(px(CELL))
                        .px(px(GRID_PAD))
                        .children(cells)
                        .into_any_element()
                }
            })
            .collect()
    }

    fn category_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let zone = self.model.zone();
        let current = self.model.current_section();
        let mut bar = div()
            .id(SharedString::from(format!("{}-categories", self.id)))
            .a11y(Role::Toolbar, self.labels.label.clone())
            .flex()
            .items_center()
            .h(px(BAR_HEIGHT))
            .px(px(HEAD_PAD))
            .gap(px(2.0))
            .border_b_1()
            .border_color(color::HAIRLINE);
        for (i, (id, _)) in self.model.sections().iter().enumerate() {
            let (here, cursor) = (
                current == Some(*id),
                zone == Zone::Categories && i == self.model.category(),
            );
            let view = cx.entity();
            let mut button = div()
                .id((SharedString::from(format!("{}-category", self.id)), i))
                .a11y(Role::Button, (self.labels.section)(*id))
                .toggled(here)
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .h(px(26.0))
                .rounded(radius::MD)
                .cursor_pointer()
                .hover(|s| s.bg(color::HOVER))
                .on_click(move |_, window, cx| {
                    view.update(cx, |this, cx| this.jump(i, window, cx));
                })
                .child(Icon::new(section_icon(*id)).size(px(15.0)).color(if here {
                    color::ACCENT
                } else {
                    color::FG_3
                }));
            if here {
                button = button.bg(color::ACCENT_SOFT);
            }
            if cursor {
                button = button.shadow(focus_ring());
            }
            bar = bar.child(button);
        }
        bar.into_any_element()
    }

    fn footer(&self) -> AnyElement {
        let named: Option<AnyElement> = self.model.footer().map(|item| match item {
            PickerItem::Unicode {
                emoji,
                name,
                shortcode,
            } => div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .min_w_0()
                .child(super::emoji_text(emoji.clone(), px(FOOT_FONT)))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .child(
                            line(
                                name.clone(),
                                text::SM,
                                line_height(text::SM, 1.3),
                                color::FG,
                            )
                            .ellipsis(),
                        )
                        .children(shortcode.as_ref().map(|code| {
                            line(
                                format!(":{code}:"),
                                text::XS,
                                line_height(text::XS, 1.3),
                                color::FG_3,
                            )
                            .ellipsis()
                        })),
                )
                .into_any_element(),
            PickerItem::Custom { shown, .. } => div()
                .flex()
                .items_center()
                .min_w_0()
                .child(
                    line(
                        format!(":{shown}:"),
                        text::SM,
                        line_height(text::SM, 1.3),
                        color::FG,
                    )
                    .ellipsis(),
                )
                .into_any_element(),
        });
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .h(px(FOOT_HEIGHT))
            .px(px(12.0))
            .border_t_1()
            .border_color(color::HAIRLINE)
            .child(div().flex_1().min_w_0().children(named))
            .into_any_element()
    }

    /// The default skin tone choice, beside the search field.
    fn tone_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let zone = self.model.zone();
        let mut tones = div()
            .id(SharedString::from(format!("{}-tones", self.id)))
            .a11y_group(self.labels.tone.clone())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.0));
        for (i, tone) in TONES.into_iter().enumerate() {
            let view = cx.entity();
            let (chosen, cursor) = (
                tone == self.tone,
                zone == Zone::Tone && i == self.model.tone_cursor(),
            );
            let mut button = div()
                .id((SharedString::from(format!("{}-tone", self.id)), i))
                .a11y(Role::Button, (self.labels.tone_name)(tone))
                .toggled(chosen)
                .flex()
                .items_center()
                .justify_center()
                .size(px(SWATCH))
                .rounded(radius::MD)
                .cursor_pointer()
                .hover(|s| s.bg(color::HOVER))
                .on_click(move |_, _window, cx| {
                    view.update(cx, |this, cx| {
                        this.model.set_zone(Zone::Tone);
                        this.set_tone(tone, cx);
                        cx.notify();
                    });
                })
                .child(super::emoji_text(swatch(tone), px(14.0)));
            if chosen {
                button = button.bg(color::ACCENT_SOFT);
            }
            if cursor {
                button = button.shadow(focus_ring());
            }
            tones = tones.child(button);
        }
        tones.into_any_element()
    }
}

/// A custom emoji's picture in a `side` px box (playing, unless Reduce Motion is on), or an empty box while it decodes.
fn custom_picture(
    id: ElementId,
    picture: Option<&AvatarPicture>,
    side: f32,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let slot = div().flex_none().size(px(side));
    match picture {
        Some(picture) => {
            let (frames, _) = picture_to_draw(picture, &id, Animate::Always, window, cx);
            slot.child(
                rounded_picture(
                    ImageSource::Render(frames),
                    Pixels::ZERO,
                    Pixels::ZERO,
                    ObjectFit::Contain,
                )
                .id((id, "picture")),
            )
            .into_any_element()
        }
        None => slot
            .rounded(radius::SM)
            .bg(color::SURFACE_HI)
            .into_any_element(),
    }
}

impl Render for EmojiPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Seasonal effects: this view leaves its own ledge and occluder, anew at each draw.
        ledge::begin(window, cx);
        // The zone follows the real focus: a click into the search field, or onto the panel, moves it.
        let search_focus = self.input.read(cx).focus_handle(cx);
        if search_focus.is_focused(window) {
            self.model.set_zone(Zone::Search);
        } else if self.model.zone() == Zone::Search && self.body.is_focused(window) {
            self.model.set_zone(if self.model.items().is_empty() {
                Zone::Categories
            } else {
                Zone::Grid
            });
        }
        if let Some(row) = self.model.take_scroll() {
            self.scroll.scroll_to_item(row, ScrollStrategy::Top);
            self.last_row = self.model.row_of_cell();
        } else if self.model.row_of_cell() != self.last_row {
            self.last_row = self.model.row_of_cell();
            self.scroll
                .scroll_to_item(self.last_row, ScrollStrategy::Nearest);
        }

        let view = cx.entity();
        let outside = view.clone();
        let opener = self.opener;
        let height = self.max_height.map_or(PICKER_HEIGHT, |m| {
            m.clamp(BAR_HEIGHT + FOOT_HEIGHT + 120.0, PICKER_HEIGHT)
        });

        let field = div()
            .id(SharedString::from(format!("{}-search", self.id)))
            .flex()
            .items_center()
            .w_full()
            .h(px(SEARCH_HEIGHT))
            .bg(color::BG_2)
            .border_1()
            .border_color(if search_focus.contains_focused(window, cx) {
                color::ACCENT
            } else {
                color::HAIRLINE_2
            })
            .rounded(radius::MD)
            .text_size(text::INPUT)
            .font_family(font::MONO)
            .text_color(color::FG)
            .child(Input::new(&self.input).appearance(false))
            .into_any_element();
        let field = match &self.decorate {
            Some(d) => d(Part::Search, Some(&search_focus), field),
            None => field,
        };
        let head = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .p(px(HEAD_PAD))
            .border_b_1()
            .border_color(color::HAIRLINE)
            .child(div().flex_1().min_w_0().child(field))
            .child(self.tone_row(cx));

        let rows = self.model.rows().len();
        let grid: AnyElement = if rows == 0 {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(line(
                    self.labels.empty.clone(),
                    text::SM,
                    line_height(text::SM, 1.3),
                    color::FG_3,
                ))
                .into_any_element()
        } else {
            div()
                .id(SharedString::from(format!("{}-cells", self.id)))
                .a11y(Role::List, self.labels.label.clone())
                .flex_1()
                .min_h_0()
                .child(
                    uniform_list(
                        SharedString::from(format!("{}-rows", self.id)),
                        rows,
                        cx.processor(|this, range: Range<usize>, window, cx| {
                            this.rows_in(range, window, cx)
                        }),
                    )
                    .track_scroll(&self.scroll)
                    .size_full(),
                )
                .into_any_element()
        };

        let panel = div()
            .id(self.id.clone())
            .track_focus(&self.body)
            .a11y(Role::Dialog, self.labels.label.clone())
            .relative()
            .flex()
            .flex_col()
            .w(px(PICKER_WIDTH))
            .max_w_full()
            .h(px(height))
            .overflow_hidden()
            .bg(color::SURFACE)
            .border_1()
            .border_color(color::LINE_STRONG)
            .rounded(radius::XL)
            .shadow(shadow_2())
            .occlude()
            .on_mouse_down_out(move |event, _window, cx| {
                if opener.is_some_and(|b| b.contains(&event.position)) {
                    return;
                }
                outside.update(cx, |_, cx| cx.emit(PickerEvent::Outside));
            })
            .on_key_down(cx.listener(|this, event, window, cx| this.on_key(event, window, cx)))
            .child(head)
            .child(self.category_bar(cx))
            .child(grid)
            .child(self.footer())
            .into_any_element();
        let panel = match &self.decorate {
            Some(d) => d(Part::Body, Some(&self.body), panel),
            None => panel,
        };
        let _ = view;
        // Seasonal effects: the panel's top edge is a ledge (outside its own overflow box), and it covers what is under it.
        let marks = div()
            .absolute()
            .size_full()
            .child(ledge::ledge(
                LedgeKind::Popover,
                LedgeShape::Rounded(radius::XL),
                // The picker hangs against what it opens from (the bar's edge, the composer), so there is no room above.
                Pixels::ZERO,
                self.layer,
            ))
            .child(ledge::occluder(self.layer));
        // The pop-in the other popovers use (`d-modal` over `--duration-spin`).
        crate::motion::modal_in(
            div().child(panel).child(marks),
            SharedString::from(format!("{}-enter", self.id)),
            motion::SPIN,
            cx,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unicode(i: usize) -> PickerItem {
        PickerItem::Unicode {
            emoji: format!("e{i}").into(),
            name: format!("name {i}").into(),
            shortcode: None,
        }
    }

    fn model(n: usize) -> PickerModel {
        PickerModel::new(vec![(
            SectionId::Unicode(Category::Smileys),
            (0..n).map(unicode).collect(),
        )])
    }

    fn picked(event: Option<PickerEvent>) -> String {
        match event {
            Some(PickerEvent::Pick(PickerItem::Unicode { emoji, .. })) => emoji.to_string(),
            other => format!("{other:?}"),
        }
    }

    #[test]
    fn picker_keys_and_zones() {
        let mut m = model(30);
        // The picker opens in the search; Tab walks search -> tone -> categories -> grid and round again.
        assert_eq!(m.zone(), Zone::Search);
        for want in [Zone::Tone, Zone::Categories, Zone::Grid, Zone::Search] {
            m.focus_zone(true);
            assert_eq!(m.zone(), want);
        }
        m.focus_zone(false);
        assert_eq!(m.zone(), Zone::Grid);
        // Right stops at column 8 (the row's end); Down moves a row of nine; Left and Up stop at the edges.
        for _ in 0..12 {
            m.key("right");
        }
        assert_eq!(picked(m.key("enter")), "e8", "Right at column 8 stays");
        m.key("down");
        assert_eq!(picked(m.key("enter")), "e17");
        m.key("down");
        assert_eq!(picked(m.key("enter")), "e26");
        m.key("down");
        assert_eq!(
            picked(m.key("enter")),
            "e29",
            "the last row is short: Down lands on its last cell"
        );
        m.key("down");
        assert_eq!(picked(m.key("enter")), "e29", "and stays there");
        m.key("home");
        assert_eq!(picked(m.key("space")), "e0");
        m.key("up");
        m.key("left");
        assert_eq!(picked(m.key("enter")), "e0", "no wrapping at the start");
        m.key("end");
        assert_eq!(picked(m.key("enter")), "e29");
        assert_eq!(m.key("escape"), Some(PickerEvent::Close));
    }

    #[test]
    fn the_tone_row_picks_none_or_a_tone() {
        let mut m = model(3);
        m.focus_zone(true);
        assert_eq!(m.zone(), Zone::Tone);
        m.key("right");
        m.key("right");
        assert_eq!(
            m.key("enter"),
            Some(PickerEvent::Tone(Some(Tone::MediumLight)))
        );
        m.key("home");
        assert_eq!(m.key("enter"), Some(PickerEvent::Tone(None)));
    }

    #[test]
    fn search_announces_its_count() {
        let mut m = model(12);
        let search = |q: &str| -> Vec<PickerItem> {
            dilla_emoji::search(q, 200)
                .into_iter()
                .map(|e| PickerItem::Unicode {
                    emoji: e.base.into(),
                    name: e.name.into(),
                    shortcode: e.shortcodes.first().map(|s| (*s).into()),
                })
                .collect()
        };
        assert_eq!(m.items().len(), 12);
        m.set_query("heart", &search);
        let n = m.items().len();
        assert!(n > 5, "{n}");
        // Enter in the search picks the best match.
        assert!(matches!(m.key("enter"), Some(PickerEvent::Pick(_))));
        m.set_query("", &search);
        assert_eq!(m.items().len(), 12);
    }

    /// Final fixes D16: Escape with text in the search clears the search first; the next Escape closes.
    #[test]
    fn escape_clears_the_search_before_it_closes() {
        let mut m = model(12);
        m.set_query("name 1", &|_| (0..3).map(unicode).collect());
        assert_eq!(m.items().len(), 3);
        m.focus_zone(false);
        assert_eq!(m.key("escape"), None, "the first Escape clears the search");
        assert_eq!(m.query(), "");
        assert_eq!(m.items().len(), 12);
        assert_eq!(m.zone(), Zone::Search);
        assert_eq!(m.key("escape"), Some(PickerEvent::Close));
    }

    fn labels() -> PickerLabels {
        PickerLabels {
            label: "Pick".into(),
            search: "Search".into(),
            tone: "Tone".into(),
            empty: "None".into(),
            section: Rc::new(|id| format!("{id:?}").into()),
            tone_name: Rc::new(|_| "tone".into()),
            count: Rc::new(|n| format!("{n} emoji")),
            custom: Rc::new(|name| format!("custom emoji {name}").into()),
        }
    }

    /// Final fixes D8: every move of the cursor in the grid says the cell (its name and `:shortcode:`), and the section
    /// when it changes; a custom cell is "custom emoji {name}".
    #[test]
    fn a_move_in_the_grid_says_the_cell() {
        let custom = PickerItem::Custom {
            id: [1; 16],
            shown: "party".into(),
            picture: None,
        };
        let coded = PickerItem::Unicode {
            emoji: "e".into(),
            name: "grinning face".into(),
            shortcode: Some("grinning".into()),
        };
        let mut m = PickerModel::new(vec![
            (SectionId::Custom, vec![custom]),
            (
                SectionId::Unicode(Category::Smileys),
                vec![coded, unicode(1)],
            ),
        ]);
        let l = labels();
        assert_eq!(m.cursor_words(&l), None, "nothing in the search");
        m.key("down");
        assert_eq!(
            m.cursor_words(&l).as_deref(),
            Some("Custom, custom emoji party, :party:")
        );
        assert_eq!(m.cursor_words(&l), None, "said once");
        m.key("down");
        assert_eq!(
            m.cursor_words(&l).as_deref(),
            Some("Unicode(Smileys), grinning face, :grinning:")
        );
        m.key("right");
        assert_eq!(
            m.cursor_words(&l).as_deref(),
            Some("name 1"),
            "same section: the cell alone"
        );
        // Out of the grid and back: said again, with its section.
        m.focus_zone(true);
        assert_eq!(m.cursor_words(&l), None);
        m.focus_zone(false);
        assert_eq!(
            m.cursor_words(&l).as_deref(),
            Some("Unicode(Smileys), name 1")
        );
    }

    #[test]
    fn empty_sections_are_left_out_and_a_category_jump_finds_its_heading() {
        let mut m = PickerModel::new(vec![
            (SectionId::Recent, Vec::new()),
            (SectionId::Custom, (0..10).map(unicode).collect()),
            (
                SectionId::Unicode(Category::Flags),
                (10..12).map(unicode).collect(),
            ),
        ]);
        assert_eq!(m.sections().len(), 2);
        // Heading, 9 cells, 1 cell, heading, 2 cells.
        assert_eq!(m.rows().len(), 5);
        assert_eq!(m.jump_to_category(1), Some(3));
        assert_eq!(m.cell(), 10);
        assert_eq!(
            m.current_section(),
            Some(SectionId::Unicode(Category::Flags))
        );
    }
}
