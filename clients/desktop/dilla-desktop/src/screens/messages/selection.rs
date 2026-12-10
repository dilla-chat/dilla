//! Text selection in a message body: where a body's glyphs are, in the copy text's own char offsets.

use std::borrow::Cow;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use dilla_client::state::{ChannelId, MessageId};
use gpui::{
    AnyElement, App, Bounds, ClipboardItem, DispatchPhase, Entity, Hsla, InteractiveElement as _,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement as _, Pixels, Point, ScrollHandle, Styled as _, Window, canvas, div, point, px,
    size,
};
use unicode_segmentation::UnicodeSegmentation;

use super::ui::MessageUi;
use crate::strings::t;

/// A run of glyphs that are text: chars `start..start + len` of the copy text, one `advance` apart from `x`, on a line
/// box `top..top + height` (body-local px). `scroller`: the index of the scroll box it sits in (T8), `None` in the body.
/// A run of spaces hung at a soft wrap has `advance` 0: it is text, but takes no room. `offsets`: where the run's text
/// has a glyph the mono face lacks (emoji, CJK), the x of each char boundary from `x` as the line paints it
/// (`text::run_offsets`, `len + 1` entries); `None`: the mono arithmetic.
#[derive(Clone, Debug, PartialEq)]
pub struct GlyphRun {
    pub start: usize,
    pub len: usize,
    pub x: f32,
    pub top: f32,
    pub height: f32,
    pub advance: f32,
    pub offsets: Option<Arc<[f32]>>,
    pub scroller: Option<usize>,
}

impl GlyphRun {
    /// The x of the boundary before the run's char `i` (`i` clamped to the run's end).
    pub fn x_at(&self, i: usize) -> f32 {
        let i = i.min(self.len);
        match &self.offsets {
            Some(o) => self.x + o.get(i).or(o.last()).copied().unwrap_or(0.0),
            None => self.x + i as f32 * self.advance,
        }
    }

    /// How wide the run is drawn.
    pub fn width(&self) -> f32 {
        self.span(0, self.len)
    }

    /// How wide the run's chars `a..b` are drawn (the mono arithmetic exactly as before, where there are no offsets).
    fn span(&self, a: usize, b: usize) -> f32 {
        match &self.offsets {
            None => self.advance * b.min(self.len).saturating_sub(a) as f32,
            Some(_) => self.x_at(b) - self.x_at(a),
        }
    }

    /// Whether the run takes room on its line (a hung space or a hidden code row takes none).
    pub fn takes_room(&self) -> bool {
        self.width() > 0.0
    }

    /// The boundary nearest `dx` px from the run's x; a tie goes to the later one (the mono half-cell rounding). Where
    /// several boundaries share an x (the chars inside a grapheme cluster, [`cluster_offsets`]) the first of them: the
    /// cluster's start.
    pub fn index_at(&self, dx: f32) -> usize {
        match &self.offsets {
            None => ((dx / self.advance + 0.5).floor().max(0.0) as usize).min(self.len),
            Some(_) => {
                // The first boundary at or past the point, or the one before it when that is strictly nearer.
                let after = (0..=self.len)
                    .find(|&i| self.x_at(i) - self.x >= dx)
                    .unwrap_or(self.len);
                let mut i = if after > 0
                    && dx - (self.x_at(after - 1) - self.x) < (self.x_at(after) - self.x) - dx
                {
                    after - 1
                } else {
                    after
                };
                while i > 0 && self.x_at(i - 1) == self.x_at(i) {
                    i -= 1;
                }
                i
            }
        }
    }
}

/// `raw` boundaries (`text`'s chars + 1, as a shaper reports them) with each grapheme cluster given exactly one start
/// and one end: a boundary inside a cluster takes the cluster's start x. A shaper draws a cluster (an emoji with a skin
/// tone, a ZWJ family, a flag, a letter and its combining mark) as one glyph and puts its inner boundaries at either end;
/// on the cluster's start, a point in its right half lands after it and one in its left half before it. `None` when
/// `raw` does not have one boundary per char and one more (the mono arithmetic then).
pub fn cluster_offsets(text: &str, raw: &[f32]) -> Option<Arc<[f32]>> {
    if raw.len() != text.chars().count() + 1 {
        return None;
    }
    let mut out = raw.to_vec();
    let mut at = 0;
    for g in text.graphemes(true) {
        let n = g.chars().count();
        for x in &mut out[at + 1..at + n] {
            *x = raw[at];
        }
        at += n;
    }
    Some(out.into())
}

/// The boundaries of `line` as drawn, one start and one end per grapheme cluster ([`cluster_offsets`]); `None`: the mono
/// arithmetic (`text::run_offsets`).
pub fn glyph_offsets(line: &dilla_desktop_ui::text::Line) -> Option<Arc<[f32]>> {
    let raw = dilla_desktop_ui::text::run_offsets(line)?;
    cluster_offsets(line.text(), &raw)
}

/// A body's copy text and where its glyphs are. `Debug` prints the run count only: the text is a message's.
#[derive(Clone, Default)]
pub struct TextMap {
    pub text: String,
    pub chars: usize,
    pub runs: Vec<GlyphRun>,
}

impl std::fmt::Debug for TextMap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "TextMap({} runs)", self.runs.len())
    }
}

/// The rectangles (body-local px, one a run that `range` touches) a selection of chars `range` fills.
pub fn selection_rects(runs: &[GlyphRun], range: &Range<usize>) -> Vec<Bounds<Pixels>> {
    runs.iter()
        .filter_map(|r| {
            let a = r.start.max(range.start);
            let b = (r.start + r.len).min(range.end);
            let (ia, ib) = (a.saturating_sub(r.start), b.saturating_sub(r.start));
            let w = r.span(ia, ib);
            (a < b && w > 0.0).then(|| Bounds {
                origin: point(px(r.x_at(ia)), px(r.top)),
                size: size(px(w), px(r.height)),
            })
        })
        .collect()
}

/// A point in a message's copy text: the row's key and a char offset. `Debug` prints the offset only: the key is an id.
#[derive(Clone, PartialEq, Eq)]
pub struct TextPoint {
    pub key: String,
    pub offset: usize,
}

impl std::fmt::Debug for TextPoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "TextPoint({})", self.offset)
    }
}

/// What a drag or a shift+click widens to (Decision D6).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Unit {
    #[default]
    Char,
    Word,
    Line,
}

/// Where a selection lives (Decision D11): the channel's log, or the thread pane of the thread rooted at the id.
/// `Debug` prints `Log` or `Thread(..)`: the root is an id and must not reach a log.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Pane {
    Log,
    Thread(MessageId),
}

impl std::fmt::Debug for Pane {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Pane::Log => f.write_str("Log"),
            Pane::Thread(_) => f.write_str("Thread(..)"),
        }
    }
}

/// A selection across the rows of one pane. `anchor_span` is the unit the press selected, on the anchor's row (empty
/// for a char press): a drag by words or lines keeps all of it. `anchor_print` and `head_print` are the endpoint rows'
/// `RowMemo::body_print` when the endpoint was set (R11): the owner calls [`LogSelection::prints_changed`] each frame
/// and clears the selection when it says so, and sets `head_print` after each `extend_to`.
#[derive(Clone)]
pub struct LogSelection {
    pub channel: ChannelId,
    pub pane: Pane,
    pub anchor: TextPoint,
    pub head: TextPoint,
    pub unit: Unit,
    pub dragging: bool,
    pub anchor_span: Range<usize>,
    pub anchor_print: u64,
    pub head_print: u64,
}

impl std::fmt::Debug for LogSelection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LogSelection")
            .field("unit", &self.unit)
            .field("empty", &self.is_empty())
            .finish()
    }
}

impl LogSelection {
    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    /// The endpoints in log order (`order`: the log's keys top to bottom); `None` if either key left the log.
    pub fn ordered<'a>(&'a self, order: &[String]) -> Option<(&'a TextPoint, &'a TextPoint)> {
        let ia = order.iter().position(|k| *k == self.anchor.key)?;
        let ih = order.iter().position(|k| *k == self.head.key)?;
        Some(if (ih, self.head.offset) < (ia, self.anchor.offset) {
            (&self.head, &self.anchor)
        } else {
            (&self.anchor, &self.head)
        })
    }

    /// The selected chars of row `key` whose copy text has `chars` chars; `None` when the row is outside.
    pub fn range_in(&self, key: &str, order: &[String], chars: usize) -> Option<Range<usize>> {
        let (a, b) = self.ordered(order)?;
        let at = order.iter().position(|k| k == key)?;
        let first = order.iter().position(|k| *k == a.key)?;
        let last = order.iter().position(|k| *k == b.key)?;
        if at < first || at > last {
            return None;
        }
        let end = if at == last {
            b.offset.min(chars)
        } else {
            chars
        };
        let start = if at == first { a.offset.min(end) } else { 0 };
        Some(start..end)
    }

    /// Moves the head to `p`, widened to `unit` (the anchor side keeps `anchor_span`). `row_of(key)` is a row's copy
    /// text with its current `body_print` (R31), `None` for an unknown row. The head's print is set on every path
    /// that finds the row, so `prints_changed` stays false after a drag into another row. An unknown row leaves
    /// `head_print` as it was: `prints_changed` reports that row as gone anyway. A row that has left `order` just
    /// takes the head at `p`.
    pub fn extend_to<'r>(
        &mut self,
        p: TextPoint,
        row_of: impl Fn(&str) -> Option<(Cow<'r, str>, u64)>,
        order: &[String],
    ) {
        let Some((text, print)) = row_of(&p.key) else {
            self.head = p;
            return;
        };
        self.head_print = print;
        if self.unit == Unit::Char {
            self.head = p;
            return;
        }
        let span = match self.unit {
            Unit::Word => word_at(&text, p.offset),
            _ => line_at(&text, p.offset),
        };
        let ia = order.iter().position(|k| *k == self.anchor.key);
        let ip = order.iter().position(|k| *k == p.key);
        let (Some(ia), Some(ip)) = (ia, ip) else {
            self.head = p;
            return;
        };
        if (ip, p.offset) < (ia, self.anchor_span.start) {
            self.anchor.offset = self.anchor_span.end;
            self.head = TextPoint {
                key: p.key,
                offset: span.start,
            };
        } else {
            self.anchor.offset = self.anchor_span.start;
            self.head = TextPoint {
                key: p.key,
                offset: span.end,
            };
        }
    }

    /// Whether an endpoint's row changed since the selection was made (R11): `print_of(key)` is its current
    /// `body_print`, `None` when the row is gone. The owner clears the selection when this is true.
    pub fn prints_changed(&self, print_of: impl Fn(&str) -> Option<u64>) -> bool {
        print_of(&self.anchor.key) != Some(self.anchor_print)
            || print_of(&self.head.key) != Some(self.head_print)
    }
}

/// Byte index of char `n` in `text` (the length when `n` is past the end).
fn byte_of(text: &str, n: usize) -> usize {
    text.char_indices().nth(n).map_or(text.len(), |(i, _)| i)
}

/// The grapheme boundary at or before char `offset`, so a selection never splits an emoji sequence or a flag.
pub fn snap_grapheme(text: &str, offset: usize) -> usize {
    let mut at = 0;
    for g in text.graphemes(true) {
        let len = g.chars().count();
        if offset < at + len {
            return at;
        }
        at += len;
    }
    at
}

/// The word-bound segment (a word, or a run of spaces or punctuation) holding char `offset`; the last one at the end.
pub fn word_at(text: &str, offset: usize) -> Range<usize> {
    let mut at = 0;
    let mut last = 0..0;
    for w in text.split_word_bounds() {
        let len = w.chars().count();
        last = at..at + len;
        if offset < at + len {
            return last;
        }
        at += len;
    }
    last
}

/// The line of `text` (between `\n`s, the `\n`s excluded) holding char `offset`.
pub fn line_at(text: &str, offset: usize) -> Range<usize> {
    let chars: Vec<char> = text.chars().collect();
    let offset = offset.min(chars.len());
    let start = chars[..offset]
        .iter()
        .rposition(|c| *c == '\n')
        .map_or(0, |i| i + 1);
    let end = chars[offset..]
        .iter()
        .position(|c| *c == '\n')
        .map_or(chars.len(), |i| offset + i);
    start..end
}

impl TextMap {
    /// The map of a plain paragraph as `text::paragraph` draws it, on its line breaks (`text::wrap_ranges`, the glyphs'
    /// widths): `text` is the copy text, and each wrapped line is one run at `top = k * lh`, `x = 0`, its offsets those of
    /// the line as drawn (where they are not shaped, `advance = size * MONO_ADVANCE` for mono text, else the line's drawn
    /// width shared by its chars). Spaces hung at a soft wrap are in the copy text and are a run of no advance at the end
    /// of their line (R9), as in the log.
    pub fn paragraph(text: &str, size: Pixels, lh: f32, width: f32) -> TextMap {
        use dilla_desktop_ui::text::{MONO_ADVANCE, mono_covers, text_advance, wrap_ranges};
        let chars: Vec<char> = text.chars().collect();
        let mut runs = Vec::new();
        for (k, line) in wrap_ranges(text, size, width).into_iter().enumerate() {
            let run = |start: usize, len: usize, advance: f32, offsets| GlyphRun {
                start,
                len,
                x: 0.0,
                top: k as f32 * lh,
                height: lh,
                advance,
                offsets,
                scroller: None,
            };
            if !line.is_empty() {
                // The line as `text::paragraph` draws it (its colour shapes nothing).
                let shown: String = chars[line.clone()].iter().collect();
                let advance = if shown.chars().all(mono_covers) {
                    f32::from(size) * MONO_ADVANCE
                } else {
                    text_advance(&shown, f32::from(size)) / line.len() as f32
                };
                let offsets = glyph_offsets(&dilla_desktop_ui::text::line(
                    shown,
                    size,
                    lh,
                    gpui::black(),
                ));
                runs.push(run(line.start, line.len(), advance, offsets));
            }
            let hung = chars[line.end..].iter().take_while(|c| **c == ' ').count();
            if hung > 0 {
                runs.push(run(line.end, hung, 0.0, None));
            }
        }
        TextMap {
            text: text.to_owned(),
            chars: chars.len(),
            runs,
        }
    }

    /// The fill rects (body-local) of `range` on this map, for a caller that draws its own highlight (the pane).
    pub fn fill_rects(&self, range: Range<usize>) -> Vec<Bounds<Pixels>> {
        selection_rects(&self.runs, &range)
    }

    /// The offset nearest body-local (`x`, `y`): the nearest line box, then half-cell rounding, then grapheme snap.
    /// `scroll[k]` is scroller k's current offset (T8; empty before): a run in scroller k sits `scroll[k]` earlier.
    ///
    /// Spaces hung at a line end (and hidden code rows, R29) are runs of no advance. They are never what a point
    /// lands in: a point right of the line's last visible glyph lands after that glyph, and a line of nothing but
    /// such runs lands at the first one's start. The next line's offset follows them, so a drag across loses nothing.
    pub fn offset_at(&self, x: f32, y: f32, scroll: &[(f32, f32)]) -> usize {
        // Each run with its shifted x and top.
        let placed: Vec<(&GlyphRun, f32, f32)> = self
            .runs
            .iter()
            .map(|r| {
                let (sx, sy) = r
                    .scroller
                    .and_then(|k| scroll.get(k))
                    .copied()
                    .unwrap_or((0.0, 0.0));
                (r, r.x - sx, r.top - sy)
            })
            .collect();
        let Some(&(best, _, best_top)) = placed.iter().min_by(|a, b| {
            gap(a.2, a.0.height, y)
                .total_cmp(&gap(b.2, b.0.height, y))
                .then(a.2.total_cmp(&b.2))
        }) else {
            return 0;
        };
        let first = placed.iter().map(|p| p.2).fold(f32::MAX, f32::min);
        let bottom = placed
            .iter()
            .map(|p| p.2 + p.0.height)
            .fold(f32::MIN, f32::max);
        let offset = if y < first {
            0
        } else if y > bottom {
            self.chars
        } else {
            let mut line: Vec<_> = placed
                .iter()
                .filter(|p| (p.2 - best_top).abs() < 0.5)
                .collect();
            line.sort_by(|a, b| a.1.total_cmp(&b.1));
            let visible: Vec<_> = line.iter().filter(|p| p.0.takes_room()).collect();
            match visible.iter().find(|p| x < p.1 + p.0.width()) {
                Some(&&&(r, rx, _)) => r.start + r.index_at(x - rx),
                None => match visible.last() {
                    Some(&&&(r, ..)) => r.start + r.len,
                    None => best.start,
                },
            }
        };
        snap_grapheme(&self.text, offset.min(self.chars))
    }
}

/// How far `y` is outside a line box: 0 inside.
fn gap(top: f32, height: f32, y: f32) -> f32 {
    (top - y).max(y - (top + height)).max(0.0)
}

/// A drawn row of a pane in the last frame: its key, its row box and body box (window px), its body's copy text and map,
/// the scroll boxes its runs sit in (T8), and its `RowMemo::body_print`. `Debug` prints counts only.
pub struct RowGeom {
    pub pane: Pane,
    pub key: String,
    pub row: Bounds<Pixels>,
    pub body: Bounds<Pixels>,
    pub map: Rc<TextMap>,
    pub scrollers: Vec<ScrollHandle>,
    pub print: u64,
    /// The part of the window the row is drawn in (its scroll boxes' clip, window px); `None`: not clipped apart from its
    /// pane. A row scrolled out of view is laid out where it would be, under whatever is shown there: [`point_at`] never
    /// resolves a point to the part of a row outside its clip.
    pub clip: Option<Bounds<Pixels>>,
}

impl std::fmt::Debug for RowGeom {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "RowGeom({:?}, {} runs)", self.pane, self.map.runs.len())
    }
}

impl RowGeom {
    /// The part of the row's box that is shown: the box within its clip (`None`: scrolled wholly out of view). What
    /// [`point_at`] hits, sorts and compares rows by, so a row laid out under something else never stands in for it.
    pub fn visible(&self) -> Option<Bounds<Pixels>> {
        let shown = match self.clip {
            Some(clip) => self.row.intersect(&clip),
            None => self.row,
        };
        (!shown.is_empty()).then_some(shown)
    }
}

/// One pane's visible box and the scroll its drag autoscrolls (the log's scroll; the thread pane's replies, T11), with
/// the keys of its selectable rows in order (collapsed rows, the history gap and an open editor left out, Decision D1).
pub struct PaneGeom {
    pub pane: Pane,
    pub bounds: Bounds<Pixels>,
    pub scroll: ScrollHandle,
    pub order: Rc<Vec<String>>,
}

impl std::fmt::Debug for PaneGeom {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PaneGeom({:?}, {} rows)", self.pane, self.order.len())
    }
}

/// What the last frame drew of the panes that select text: rows in each pane's order, refilled each frame.
#[derive(Default)]
pub struct Geometry {
    pub panes: Vec<PaneGeom>,
    pub rows: Vec<RowGeom>,
    /// Boxes drawn over the text that are not text (a row's hover toolbar, [`not_text`]): a press in one starts no
    /// selection. Recorded at paint, so only what is shown counts.
    pub covers: Vec<Bounds<Pixels>>,
    /// The panes' selectable orders of the last frame that drew any: a row's element is built (before the frame's panes
    /// are recorded at paint), so an element that needs the order reads this one ([`Geometry::drawn_order`]).
    drawn: Vec<(Pane, Rc<Vec<String>>)>,
    /// The open row menu's painted box ([`menu_bounds`]): a left press in it clears no selection. Only a menu that
    /// paints records one, so a closed menu leaves nothing behind.
    pub menus: Vec<Bounds<Pixels>>,
    /// This frame's [`press_clearer`] and [`drag_tracker`] have registered their window listeners: the log and the thread
    /// pane each add both, and only the first of each to paint listens (one clearer, one tracker a window).
    clearing: bool,
    tracking: bool,
}

impl std::fmt::Debug for Geometry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Geometry({} panes, {} rows, {} covers)",
            self.panes.len(),
            self.rows.len(),
            self.covers.len()
        )
    }
}

impl Geometry {
    /// Called once a frame, from the log's `render` (the pane is drawn only beside its channel's log, so the log always
    /// draws when the pane does): forgets the last frame's panes and rows. A closed pane records nothing again.
    pub fn begin_frame(&mut self) {
        if !self.panes.is_empty() {
            self.drawn = self
                .panes
                .iter()
                .map(|p| (p.pane, p.order.clone()))
                .collect();
        }
        self.panes.clear();
        self.rows.clear();
        self.covers.clear();
        self.menus.clear();
        self.clearing = false;
        self.tracking = false;
    }

    /// Sets the row box of row `key` of `pane`, recorded by its body ([`underlay`]) earlier in this frame: a thread-pane
    /// row's box is its wrapper's, which paints after the body inside it.
    pub fn set_row_box(&mut self, pane: Pane, key: &str, bounds: Bounds<Pixels>) {
        if let Some(r) = self
            .rows
            .iter_mut()
            .rev()
            .find(|r| r.pane == pane && r.key == key)
        {
            r.row = bounds;
        }
    }

    /// `pane`'s selectable order as of the last frame that painted it: for building an element, before this frame paints.
    pub fn drawn_order(&self, pane: Pane) -> Option<Rc<Vec<String>>> {
        self.pane(pane).map(|p| p.order.clone()).or_else(|| {
            self.drawn
                .iter()
                .find(|(p, _)| *p == pane)
                .map(|(_, o)| o.clone())
        })
    }

    /// The pane's box from the last frame.
    pub fn pane(&self, pane: Pane) -> Option<&PaneGeom> {
        self.panes.iter().find(|p| p.pane == pane)
    }

    /// Row `key` of `pane` from the last frame.
    pub fn row(&self, pane: Pane, key: &str) -> Option<&RowGeom> {
        self.rows.iter().find(|r| r.pane == pane && r.key == key)
    }

    /// Row `key`'s copy text and print (`extend_to`'s row view, R31), from the last frame.
    pub fn text_of(&self, pane: Pane, key: &str) -> Option<(Cow<'_, str>, u64)> {
        self.row(pane, key)
            .map(|r| (Cow::Borrowed(r.map.text.as_str()), r.print))
    }
}

/// Decision D5 within `pane` (D11): the text point under window point `p` among `pane`'s rows only; `None` when that pane
/// drew no row. Rows of other panes are never considered, even under `p`.
///
/// In a row: the body's nearest offset (above the body, the head: 0; below it, the extras: the end). Between rows: the
/// end of the row above. Above every row: the first row's start; below every row: the last row's end.
pub fn point_at(g: &Geometry, pane: Pane, p: Point<Pixels>) -> Option<TextPoint> {
    // Each row as shown ([`RowGeom::visible`]): a row scrolled wholly out of view is not there, and one partly in view
    // is hit, sorted and compared by its shown part only, never by where it is laid out under something else.
    let mut rows: Vec<(&RowGeom, Bounds<Pixels>)> = g
        .rows
        .iter()
        .filter(|r| r.pane == pane)
        .filter_map(|r| Some((r, r.visible()?)))
        .collect();
    rows.sort_by_key(|(_, shown)| shown.top());
    let &(first, first_shown) = rows.first()?;
    let at = |r: &RowGeom, offset: usize| TextPoint {
        key: r.key.clone(),
        offset,
    };
    if let Some((r, _)) = rows.iter().find(|(r, shown)| {
        p.y >= shown.top() && p.y < shown.bottom() && r.clip.is_none_or(|c| c.contains(&p))
    }) {
        let scroll: Vec<(f32, f32)> = r
            .scrollers
            .iter()
            .map(|s| (-f32::from(s.offset().x), -f32::from(s.offset().y)))
            .collect();
        let local = p - r.body.origin;
        return Some(at(
            r,
            r.map
                .offset_at(f32::from(local.x), f32::from(local.y), &scroll),
        ));
    }
    if p.y < first_shown.top() {
        return Some(at(first, 0));
    }
    let above = rows
        .iter()
        .rev()
        .find(|(_, shown)| shown.bottom() <= p.y)
        .map_or(first, |(r, _)| r);
    Some(at(above, above.map.chars))
}

/// `p` held inside `bounds` (the last px row and column in): a pointer outside a pane, or over another pane, resolves
/// to this pane's edge, so a drag only ever selects in its own pane.
fn clamp_into(bounds: &Bounds<Pixels>, p: Point<Pixels>) -> Point<Pixels> {
    let inside =
        |v: Pixels, lo: Pixels, hi: Pixels| v.max(lo).min((hi - Pixels::from(1.0_f32)).max(lo));
    point(
        inside(p.x, bounds.left(), bounds.right()),
        inside(p.y, bounds.top(), bounds.bottom()),
    )
}

/// The unit a press of `click_count` selects by (Decision D6): 1 a char, 2 a word, 3 or more a line.
fn unit_of(click_count: usize) -> Unit {
    match click_count {
        0 | 1 => Unit::Char,
        2 => Unit::Word,
        _ => Unit::Line,
    }
}

/// A left press on a body's text in `pane` of `channel` (R4: the log's body box, and the thread pane's rows in T11). A
/// plain press starts a selection there, by the unit of its click count, widened to the word or line for a double or
/// triple press; with Shift and a selection of this pane and channel before the press, it extends that one instead.
/// The drag that follows is [`drag_tracker`]'s. The press goes on to the row (it still takes the focus).
pub fn press(
    ui: &Entity<MessageUi>,
    pane: Pane,
    channel: ChannelId,
    event: &MouseDownEvent,
    window: &mut Window,
    cx: &mut App,
) {
    ui.update(cx, |u, _| {
        let before = u.shift_from.take();
        let g = u.geometry.clone();
        let g = g.borrow();
        // A toolbar over the text takes its own press (its button acts on the click).
        if g.covers.iter().any(|b| b.contains(&event.position)) {
            return;
        }
        let Some(p) = point_at(&g, pane, event.position) else {
            return;
        };
        let Some((text, print)) = g.text_of(pane, &p.key) else {
            return;
        };
        let order = g.pane(pane).map(|p| p.order.clone()).unwrap_or_default();
        if event.modifiers.shift
            && let Some(mut s) = before.filter(|s| s.channel == channel && s.pane == pane)
        {
            s.extend_to(p, |k| g.text_of(pane, k), &order);
            s.dragging = true;
            u.selection = Some(s);
        } else {
            let unit = unit_of(event.click_count);
            let span = match unit {
                Unit::Char => p.offset..p.offset,
                Unit::Word => word_at(&text, p.offset),
                Unit::Line => line_at(&text, p.offset),
            };
            u.selection = Some(LogSelection {
                channel,
                pane,
                anchor: TextPoint {
                    key: p.key.clone(),
                    offset: span.start,
                },
                head: TextPoint {
                    key: p.key,
                    offset: span.end,
                },
                unit,
                dragging: true,
                anchor_span: span,
                anchor_print: print,
                head_print: print,
            });
        }
        u.drag_at = None;
    });
    window.refresh();
}

/// An overlay for a box drawn over a body's text that is not text (a row's hover toolbar): while it is shown (painted:
/// a hidden box paints nothing), a press in it starts no selection ([`press`]). GPUI's `occlude` cannot do this here:
/// it blocks only hitboxes inserted before it, and the body box comes after the toolbar in its row.
pub fn not_text(ui: &Entity<MessageUi>, cx: &App) -> impl IntoElement {
    let geometry = ui.read(cx).geometry.clone();
    canvas(
        |_, _, _| (),
        move |bounds, _, _, _| geometry.borrow_mut().covers.push(bounds),
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// Put as the `head` of a row menu's popup: records the popup's painted box in [`Geometry::menus`] (R37), so
/// [`clear_on_press`] leaves the selection alone for a press on the menu.
pub fn menu_bounds(ui: &Entity<MessageUi>, cx: &App) -> impl IntoElement {
    let geometry = ui.read(cx).geometry.clone();
    canvas(
        |_, _, _| (),
        move |bounds, _, _, _| geometry.borrow_mut().menus.push(bounds),
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// The left press's capture on a pane's root (Decision D7): any left press clears the selection before the press
/// reaches the rows. With Shift held the selection is kept aside for [`press`] to extend.
pub fn clear_on_press(
    ui: &Entity<MessageUi>,
    event: &MouseDownEvent,
    window: &mut Window,
    cx: &mut App,
) {
    if event.button != MouseButton::Left {
        return;
    }
    // A press on the open row menu (its Copy) is the menu's: the selection it copies stays, highlight and all.
    let on_menu = ui
        .read(cx)
        .geometry
        .borrow()
        .menus
        .iter()
        .any(|b| b.contains(&event.position));
    if on_menu {
        return;
    }
    let had = ui.update(cx, |u, _| {
        let s = u.selection.take();
        let had = s.is_some();
        u.shift_from = s.filter(|_| event.modifiers.shift);
        u.drag_at = None;
        had
    });
    if had {
        window.refresh();
    }
}

/// A window-level capture of the left press (Decisions D7, R14): any left press in the window, in the log's text or out of
/// it (the composer, the sidebar, the header), clears `ui`'s selection before any widget sees the press; a press on a
/// body's text then starts a new one ([`press`]). Returned as a `canvas` element for a pane's root to add once: the log
/// and the thread pane both add it, so it listens while either is drawn, and only the first to paint in a frame listens.
/// It clears a selection of either pane, so a press in the log clears the pane's and a press in the pane the log's.
pub fn press_clearer(ui: &Entity<MessageUi>) -> impl IntoElement {
    let ui = ui.clone();
    canvas(
        |_, _, _| (),
        move |_, _, window, cx| {
            if first_this_frame(&ui, cx, |g| &mut g.clearing) {
                return;
            }
            let ui = ui.clone();
            window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    clear_on_press(&ui, e, window, cx);
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_0()
}

/// Whether this frame's listener flag `flag` was set already (another pane's copy listens); sets it.
fn first_this_frame(
    ui: &Entity<MessageUi>,
    cx: &App,
    flag: impl FnOnce(&mut Geometry) -> &mut bool,
) -> bool {
    let g = ui.read(cx).geometry.clone();
    let mut g = g.borrow_mut();
    std::mem::replace(flag(&mut g), true)
}

/// The autoscroll of a drag `d` px past a pane's edge, a frame: a quarter of it, 2 to 24 px.
fn autoscroll_step(d: f32) -> f32 {
    (d / 4.0).clamp(2.0, 24.0)
}

/// Moves the dragging selection's head to window point `at` (held inside its pane), as the last pointer position. The
/// caller asks for the redraw.
fn drag_to(ui: &Entity<MessageUi>, at: Point<Pixels>, cx: &mut App) {
    ui.update(cx, |u, _| {
        let Some(pane) = u.selection.as_ref().filter(|s| s.dragging).map(|s| s.pane) else {
            return;
        };
        u.drag_at = Some(at);
        let g = u.geometry.clone();
        let g = g.borrow();
        let Some(pg) = g.pane(pane) else {
            return;
        };
        let Some(p) = point_at(&g, pane, clamp_into(&pg.bounds, at)) else {
            return;
        };
        let order = pg.order.clone();
        if let Some(s) = u.selection.as_mut() {
            s.extend_to(p, |k| g.text_of(pane, k), &order);
        }
    });
}

/// While the pointer of a drag is above the top of its pane's scroll box (held inside the pane; only for a drag anchored
/// in that box) or past the pane's bottom: that pane's scroll moves toward it by [`autoscroll_step`] and the head is
/// resolved again at the pointer; another frame is asked for while it moves.
fn autoscroll(ui: &Entity<MessageUi>, window: &mut Window, cx: &mut App) {
    let (pane, at, anchor) = {
        let u = ui.read(cx);
        match (u.selection.as_ref().filter(|s| s.dragging), u.drag_at) {
            (Some(s), Some(at)) => (s.pane, at, s.anchor.key.clone()),
            _ => return,
        }
    };
    let Some((bounds, scroll, anchored_inside)) = ({
        let u = ui.read(cx);
        let g = u.geometry.borrow();
        g.pane(pane).map(|p| {
            let top = p.scroll.bounds().top();
            // The anchor's row is in the scroll box: clipped by it (the log's rows: no clip of their own), or not drawn
            // (scrolled out of it; the thread pane's root is always drawn). The root's clip ends above the replies' box
            // (the rule lies between), a reply's below the box's top: no edges to match, so no slack.
            let inside = g
                .rows
                .iter()
                .find(|r| r.pane == pane && r.key == anchor)
                .is_none_or(|r| r.clip.is_none_or(|c| c.bottom() > top));
            (p.bounds, p.scroll.clone(), inside)
        })
    }) else {
        return;
    };
    // The upper edge is the top of the box that scrolls, held inside the pane: in the log both are one, in the thread pane
    // the root sits above the replies' box, so a pointer over the root scrolls the replies up. Only a drag anchored in the
    // scroll box scrolls it up: a selection wholly in the root never moves the replies.
    let top = bounds.top().max(scroll.bounds().top()).min(bounds.bottom());
    let by = if at.y < top {
        if !anchored_inside {
            return;
        }
        autoscroll_step(f32::from(top - at.y))
    } else if at.y >= bounds.bottom() {
        -autoscroll_step(f32::from(at.y - bounds.bottom()))
    } else {
        return;
    };
    let now = scroll.offset();
    let max = f32::from(scroll.max_offset().y);
    let y = (f32::from(now.y) + by).clamp(-max, 0.0);
    if y == f32::from(now.y) {
        return;
    }
    scroll.set_offset(point(now.x, px(y)));
    ui.update(cx, |u, _| u.drag_scrolled = true);
    drag_to(ui, at, cx);
    window.request_animation_frame();
}

/// The window-level drag listeners, shared by the log and the thread pane (T11): while `ui`'s selection is dragging,
/// moves extend it through [`point_at`] in its own pane, autoscroll that pane's `PaneGeom.scroll`, and the up ends the
/// drag. Returned as a `canvas` element for the pane's root to add once. Unlike `div`'s `on_mouse_move` they are not
/// hover-gated: a drag goes on over the head, a divider, another pane, or outside the window. The log and the thread pane
/// both add it; only the first to paint in a frame listens (two would double the autoscroll).
pub fn drag_tracker(ui: &Entity<MessageUi>) -> impl IntoElement {
    let ui = ui.clone();
    canvas(
        |_, _, _| (),
        move |_, _, window, cx| {
            if !ui.read(cx).selection.as_ref().is_some_and(|s| s.dragging)
                || first_this_frame(&ui, cx, |g| &mut g.tracking)
            {
                return;
            }
            autoscroll(&ui, window, cx);
            let moves = ui.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                if e.pressed_button != Some(MouseButton::Left) {
                    // The up was missed (released outside the window): the drag is over.
                    end_drag(&moves, window, cx);
                    return;
                }
                drag_to(&moves, e.position, cx);
                window.refresh();
            });
            let ups = ui.clone();
            window.on_mouse_event(move |e: &MouseUpEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture || e.button != MouseButton::Left {
                    return;
                }
                drag_to(&ups, e.position, cx);
                end_drag(&ups, window, cx);
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_0()
}

fn end_drag(ui: &Entity<MessageUi>, window: &mut Window, cx: &mut App) {
    ui.update(cx, |u, _| {
        if let Some(s) = u.selection.as_mut() {
            s.dragging = false;
        }
        u.drag_at = None;
    });
    window.refresh();
}

/// Test seam (automation builds): the window point of char `offset` of row `key`, from the last frame: a quarter cell
/// into the char's glyph (half a line down), or just after the last glyph for the end.
#[cfg(feature = "automation")]
pub fn window_point_of(
    window: &Window,
    cx: &App,
    key: &str,
    offset: usize,
) -> Option<Point<Pixels>> {
    point_in_row(window, cx, |r| r.key == key, offset)
}

/// Test seam (automation builds): [`window_point_of`] for row `key` of the thread pane (the root is a row of the log
/// too).
#[cfg(feature = "automation")]
pub fn pane_point_of(window: &Window, cx: &App, key: &str, offset: usize) -> Option<Point<Pixels>> {
    point_in_row(
        window,
        cx,
        |r| r.key == key && matches!(r.pane, Pane::Thread(_)),
        offset,
    )
}

/// A row's shown box and its clip ([`pane_row_boxes`]).
#[cfg(feature = "automation")]
pub type RowBoxes = (Option<Bounds<Pixels>>, Option<Bounds<Pixels>>);

/// Test seam (automation builds): thread-pane row `key`'s shown box ([`RowGeom::visible`]) and its clip, from the last
/// frame.
#[cfg(feature = "automation")]
pub fn pane_row_boxes(window: &Window, cx: &App, key: &str) -> Option<RowBoxes> {
    let ui = super::ui::handle(window, cx)?;
    let g = ui.read(cx).geometry.clone();
    let g = g.borrow();
    let r = g
        .rows
        .iter()
        .find(|r| r.key == key && matches!(r.pane, Pane::Thread(_)))?;
    Some((r.visible(), r.clip))
}

#[cfg(feature = "automation")]
fn point_in_row(
    window: &Window,
    cx: &App,
    which: impl Fn(&RowGeom) -> bool,
    offset: usize,
) -> Option<Point<Pixels>> {
    let ui = super::ui::handle(window, cx)?;
    let g = ui.read(cx).geometry.clone();
    let g = g.borrow();
    let r = g.rows.iter().find(|r| which(r))?;
    let visible = || r.map.runs.iter().filter(|run| run.takes_room());
    let (run, x) = match visible().find(|run| (run.start..run.start + run.len).contains(&offset)) {
        Some(run) => {
            // A quarter into the char's glyph: for a char inside a cluster, a quarter into the cluster (its start x
            // to the next boundary further right).
            let i = offset - run.start;
            let a = run.x_at(i);
            let b = (i + 1..=run.len)
                .map(|j| run.x_at(j))
                .find(|&x| x > a)
                .unwrap_or(a + run.advance);
            (run, a + 0.25 * (b - a))
        }
        None => {
            let run = visible()
                .filter(|run| run.start + run.len <= offset)
                .max_by_key(|run| run.start)?;
            (run, run.x_at(run.len) + 0.25 * run.advance)
        }
    };
    // A run in a scrolled table sits where the table is scrolled to (its offset is 0 or negative).
    let shift = run
        .scroller
        .and_then(|k| r.scrollers.get(k))
        .map_or(0.0, |s| f32::from(s.offset().x));
    Some(r.body.origin + point(px(x + shift), px(run.top + run.height / 2.0)))
}

/// Test seam (automation builds): `pane`'s visible box in the last frame.
#[cfg(feature = "automation")]
pub fn pane_bounds(window: &Window, cx: &App, pane: Pane) -> Option<Bounds<Pixels>> {
    let ui = super::ui::handle(window, cx)?;
    let g = ui.read(cx).geometry.clone();
    g.borrow().pane(pane).map(|p| p.bounds)
}

/// Test seam (automation builds): log row `key`'s body box (window px) in the last frame.
#[cfg(feature = "automation")]
pub fn row_body(window: &Window, cx: &App, key: &str) -> Option<Bounds<Pixels>> {
    let ui = super::ui::handle(window, cx)?;
    let g = ui.read(cx).geometry.clone();
    let g = g.borrow();
    g.rows
        .iter()
        .find(|r| r.key == key && r.pane == Pane::Log)
        .map(|r| r.body)
}

/// Test seam (automation builds): the thread pane's replies' scroll offset (0 at their top) in the last frame.
#[cfg(feature = "automation")]
pub fn thread_scroll_y(window: &Window, cx: &App) -> Option<f32> {
    let ui = super::ui::handle(window, cx)?;
    let g = ui.read(cx).geometry.clone();
    let g = g.borrow();
    g.panes
        .iter()
        .find(|p| matches!(p.pane, Pane::Thread(_)))
        .map(|p| f32::from(p.scroll.offset().y))
}

/// Test seam (automation builds): the keys of the rows the last frame drew, in every pane.
#[cfg(feature = "automation")]
pub fn drawn_rows(window: &Window, cx: &App) -> Vec<String> {
    let Some(ui) = super::ui::handle(window, cx) else {
        return Vec::new();
    };
    let g = ui.read(cx).geometry.clone();
    g.borrow().rows.iter().map(|r| r.key.clone()).collect()
}

/// Decision D9: writes `text` to the clipboard (only an explicit copy does; never the primary selection) and has screen
/// readers announce "Copied". No toast. Shared by the log and the thread pane.
pub fn copy_and_announce(text: String, window: &mut Window, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(text));
    dilla_desktop_ui::a11y::announce(t("shell.code.copied"), window, cx);
}

/// Escape with a non-empty selection in `pane`: clears it and stops the key; `false` (the key goes on) otherwise. For a
/// pane root's bubble-phase `on_key_down` (R44), so a menu or editor deeper in the path takes its Escape first.
pub fn escape_clears(
    ui: &Entity<MessageUi>,
    pane: Pane,
    event: &KeyDownEvent,
    cx: &mut App,
) -> bool {
    let k = &event.keystroke;
    if k.key != "escape" || k.modifiers.modified() {
        return false;
    }
    let cleared = clear_in(ui, pane, cx);
    if cleared {
        cx.stop_propagation();
    }
    cleared
}

/// Clears a non-empty selection in `pane` (the first Escape there: the log's [`escape_clears`], the thread pane's close
/// action, R28); `false` when there was none.
pub fn clear_in(ui: &Entity<MessageUi>, pane: Pane, cx: &mut App) -> bool {
    ui.update(cx, |u, cx| {
        let held = u
            .selection
            .as_ref()
            .is_some_and(|s| s.pane == pane && !s.is_empty());
        if held {
            u.selection = None;
            u.drag_at = None;
            cx.notify();
        }
        held
    })
}

/// What a thread-pane row draws behind its body's lines (Task 11, `ThreadRow::underlay`): the fill of the selected chars
/// `range` in `fill` (the theme's selection colour), a recorder of the row's [`RowGeom`] in `pane` (its body box, `map`
/// and `print`; the row's wrapper sets the row box, [`Geometry::set_row_box`]), and the left press that starts a
/// selection ([`press`], the log's own).
#[allow(clippy::too_many_arguments)]
pub fn underlay(
    ui: &Entity<MessageUi>,
    channel: ChannelId,
    pane: Pane,
    key: &str,
    map: Rc<TextMap>,
    print: u64,
    range: Option<Range<usize>>,
    fill: Hsla,
    cx: &App,
) -> AnyElement {
    let rects = range.map(|r| map.fill_rects(r)).unwrap_or_default();
    let geometry = ui.read(cx).geometry.clone();
    let key = key.to_owned();
    let recorder = canvas(
        move |bounds, window, _| {
            geometry.borrow_mut().rows.push(RowGeom {
                pane,
                key,
                row: bounds,
                body: bounds,
                map,
                scrollers: Vec::new(),
                print,
                // The root's and the replies' scroll boxes clip their rows (prepaint runs inside their content masks).
                clip: Some(window.content_mask().bounds),
            });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full();
    let ui = ui.clone();
    div()
        .relative()
        .size_full()
        .children(rects.into_iter().map(|r| {
            div()
                .absolute()
                .left(r.origin.x)
                .top(r.origin.y)
                .w(r.size.width)
                .h(r.size.height)
                .bg(fill)
        }))
        .child(recorder)
        .on_mouse_down(MouseButton::Left, move |event, window, cx| {
            press(&ui, pane, channel, event, window, cx);
        })
        .into_any_element()
}

/// One row of a pane as a copy reads it (Task 11 gives the thread pane its own source of these).
pub struct RowSource {
    pub author: String,
    pub when: String,
    pub day: String,
    pub text: String,
}

/// The grapheme boundary at or after char `offset` (a selection's end takes a whole emoji).
fn snap_grapheme_up(text: &str, offset: usize) -> usize {
    let mut at = 0;
    for g in text.graphemes(true) {
        at += g.chars().count();
        if offset <= at {
            return at;
        }
    }
    offset
}

/// The text a selection copies (Decision D1) from the model, not from what is drawn: every row of `order` (the pane's
/// selectable rows, top to bottom) the selection spans, each cut to its chars and widened to whole graphemes, joined by
/// [`assemble`]. `row_of(key)` is the row's author, time, day and copy text (`None`: gone, skipped). `None` for an
/// empty selection or one whose ends left `order`.
pub fn selection_copy(
    sel: &LogSelection,
    order: &[String],
    mut row_of: impl FnMut(&str) -> Option<RowSource>,
) -> Option<String> {
    if sel.is_empty() {
        return None;
    }
    let (a, b) = sel.ordered(order)?;
    let first = order.iter().position(|k| *k == a.key)?;
    let last = order.iter().position(|k| *k == b.key)?;
    let rows: Vec<(RowSource, Range<usize>)> = order[first..=last]
        .iter()
        .filter_map(|key| {
            let row = row_of(key)?;
            let r = sel.range_in(key, order, row.text.chars().count())?;
            let range = snap_grapheme(&row.text, r.start)..snap_grapheme_up(&row.text, r.end);
            Some((row, range))
        })
        .collect();
    let copy: Vec<CopyRow<'_>> = rows
        .iter()
        .map(|(r, range)| CopyRow {
            author: &r.author,
            when: &r.when,
            day: &r.day,
            text: &r.text,
            range: range.clone(),
        })
        .collect();
    let text = assemble(&copy);
    (!text.is_empty()).then_some(text)
}

/// One row of a copy: who wrote it, when, on which day, its copy text and the chars selected in it.
pub struct CopyRow<'a> {
    pub author: &'a str,
    pub when: &'a str,
    pub day: &'a str,
    pub text: &'a str,
    pub range: Range<usize>,
}

/// Decision D1: one row is its slice; more rows are "author, when" heads (with `day` when the rows span days).
pub fn assemble(rows: &[CopyRow<'_>]) -> String {
    let rows: Vec<(&CopyRow<'_>, &str)> = rows
        .iter()
        .filter_map(|r| {
            let (a, b) = (byte_of(r.text, r.range.start), byte_of(r.text, r.range.end));
            let slice = r.text.get(a..b.max(a))?;
            (!slice.is_empty()).then_some((r, slice))
        })
        .collect();
    if let [(_, only)] = rows.as_slice() {
        return (*only).to_string();
    }
    let days = rows.windows(2).any(|w| w[0].0.day != w[1].0.day);
    rows.iter()
        .map(|(r, slice)| {
            if days {
                format!("{}, {} {}\n{}", r.author, r.day, r.when, slice)
            } else {
                format!("{}, {}\n{}", r.author, r.when, slice)
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(key: &str, offset: usize) -> TextPoint {
        TextPoint {
            key: key.into(),
            offset,
        }
    }

    fn sel(a: TextPoint, h: TextPoint) -> LogSelection {
        LogSelection {
            channel: ChannelId([1; 16]),
            pane: Pane::Log,
            anchor: a,
            head: h,
            unit: Unit::Char,
            dragging: false,
            anchor_span: 0..0,
            anchor_print: 1,
            head_print: 2,
        }
    }

    /// The body of the pane fixture's reply `key`.
    fn pane_body(key: &str) -> String {
        let raw = include_str!("../../../../parity/fixtures/threads/selection-pane.json");
        let doc: serde_json::Value = serde_json::from_str(raw).expect("fixture parses");
        doc["world"]["messages"]
            .as_array()
            .and_then(|m| m.iter().find(|m| m["key"] == key))
            .and_then(|m| m["body"].as_str())
            .expect("reply in the fixture")
            .to_owned()
    }

    const PANE_SIZE: Pixels = dilla_desktop_ui::components::threads::thread_row::BODY_SIZE;

    fn pane_map(text: &str) -> TextMap {
        use dilla_desktop_ui::components::threads::thread_row::{body_line, body_width};
        TextMap::paragraph(text, PANE_SIZE, body_line(), body_width(340.0))
    }

    fn keys(ks: &[&str]) -> Vec<String> {
        ks.iter().map(|k| (*k).to_string()).collect()
    }

    #[test]
    fn the_endpoints_order_by_the_log_not_by_the_drag() {
        let order = keys(&["a", "b", "c"]);
        let s = sel(pt("c", 1), pt("a", 4));
        let (first, last) = s.ordered(&order).unwrap();
        assert_eq!((first, last), (&pt("a", 4), &pt("c", 1)));
        let s = sel(pt("a", 4), pt("a", 2));
        assert_eq!(s.ordered(&order).unwrap().0, &pt("a", 2));
        assert!(sel(pt("a", 0), pt("gone", 0)).ordered(&order).is_none());
    }

    #[test]
    fn range_in_covers_whole_middle_rows_and_partial_ends() {
        let order = keys(&["a", "b", "c", "d"]);
        let s = sel(pt("a", 3), pt("c", 2));
        assert_eq!(s.range_in("a", &order, 10), Some(3..10));
        assert_eq!(s.range_in("b", &order, 7), Some(0..7));
        assert_eq!(s.range_in("c", &order, 9), Some(0..2));
        assert_eq!(s.range_in("d", &order, 9), None);
        assert_eq!(s.range_in("gone", &order, 9), None);
        let one = sel(pt("b", 5), pt("b", 2));
        assert_eq!(one.range_in("b", &order, 8), Some(2..5));
    }

    #[test]
    fn a_selection_never_splits_a_grapheme() {
        assert_eq!(snap_grapheme("👍🏽 x", 1), 0);
        assert_eq!(snap_grapheme("👍🏽 x", 2), 2);
        let flag = snap_grapheme("🇸🇪", 1);
        assert!(flag == 0 || flag == 2);
        assert_eq!(snap_grapheme("ab", 9), 2);
        assert_eq!(snap_grapheme("e\u{301}x", 1), 0);
    }

    #[test]
    fn a_word_is_a_word_bound_and_spaces_are_their_own_unit() {
        assert_eq!(word_at("hello brave", 7), 6..11);
        assert_eq!(word_at("hello brave", 11), 6..11);
        assert_eq!(word_at("a  b", 1), 1..3);
        assert_eq!(word_at("", 0), 0..0);
    }

    #[test]
    fn a_line_is_between_newlines() {
        assert_eq!(line_at("x\necho hi\ny", 4), 2..9);
        assert_eq!(line_at("x\necho hi\ny", 1), 0..1);
        assert_eq!(line_at("x\necho hi\ny", 11), 10..11);
    }

    fn two_lines() -> TextMap {
        let run = |start, top| GlyphRun {
            start,
            len: 5,
            x: 0.0,
            top,
            height: 10.0,
            advance: 10.0,
            offsets: None,
            scroller: None,
        };
        TextMap {
            text: "helloworld".into(),
            chars: 10,
            runs: vec![run(0, 0.0), run(5, 10.0)],
        }
    }

    #[test]
    fn the_nearest_line_and_half_cell_rounding() {
        let m = two_lines();
        assert_eq!(m.offset_at(20.0, -30.0, &[]), 0);
        assert_eq!(m.offset_at(20.0, 90.0, &[]), 10);
        assert_eq!(m.offset_at(24.0, 5.0, &[]), 2);
        assert_eq!(m.offset_at(26.0, 5.0, &[]), 3);
        assert_eq!(m.offset_at(24.0, 15.0, &[]), 7);
        assert_eq!(m.offset_at(-5.0, 15.0, &[]), 5);
        assert_eq!(m.offset_at(500.0, 5.0, &[]), 5);
        assert_eq!(TextMap::default().offset_at(1.0, 1.0, &[]), 0);
    }

    #[test]
    fn a_hit_snaps_to_a_grapheme_and_follows_a_scroller() {
        let mut m = TextMap {
            text: "👍🏽x".into(),
            chars: 3,
            runs: vec![GlyphRun {
                start: 0,
                len: 3,
                x: 0.0,
                top: 0.0,
                height: 10.0,
                advance: 10.0,
                offsets: None,
                scroller: None,
            }],
        };
        assert_eq!(m.offset_at(14.0, 5.0, &[]), 0);
        m.runs[0].scroller = Some(0);
        assert_eq!(m.offset_at(-27.0, 5.0, &[(40.0, 0.0)]), 0);
        assert_eq!(m.offset_at(-5.0, 5.0, &[(40.0, 0.0)]), 3);
    }

    #[test]
    fn a_hung_space_is_never_hit_and_a_point_past_the_line_lands_after_the_visible_chars() {
        let run = |start, len, x, advance| GlyphRun {
            start,
            len,
            x,
            top: 0.0,
            height: 10.0,
            advance,
            offsets: None,
            scroller: None,
        };
        // "ab" then a hung space (1 char, no advance) at the end of the line.
        let m = TextMap {
            text: "ab c".into(),
            chars: 4,
            runs: vec![run(0, 2, 0.0, 10.0), run(2, 1, 20.0, 0.0)],
        };
        assert_eq!(m.offset_at(20.0, 5.0, &[]), 2);
        assert_eq!(m.offset_at(99.0, 5.0, &[]), 2);
        // A line of only hung runs lands at the first one.
        let only = TextMap {
            text: "x".into(),
            chars: 1,
            runs: vec![run(0, 1, 5.0, 0.0)],
        };
        assert_eq!(only.offset_at(50.0, 5.0, &[]), 0);
    }

    fn row<'a>(
        author: &'a str,
        when: &'a str,
        day: &'a str,
        text: &'a str,
        range: Range<usize>,
    ) -> CopyRow<'a> {
        CopyRow {
            author,
            when,
            day,
            text,
            range,
        }
    }

    #[test]
    fn one_row_copies_its_slice_with_no_head() {
        let rows = [row("Ada", "20:15", "Mon", "brave new world", 6..9)];
        assert_eq!(assemble(&rows), "new");
        assert_eq!(assemble(&[]), "");
    }

    #[test]
    fn two_rows_copy_each_with_author_and_time() {
        let rows = [
            row("Ada", "20:15", "Mon", "brave new world", 0..15),
            row("Björn", "20:16", "Mon", "second thing", 0..6),
        ];
        assert_eq!(
            assemble(&rows),
            "Ada, 20:15\nbrave new world\nBjörn, 20:16\nsecond"
        );
    }

    #[test]
    fn rows_across_days_carry_the_day() {
        let rows = [
            row("Ada", "23:59", "Mon", "late", 0..4),
            row("Bo", "00:01", "Tue", "early", 0..5),
        ];
        assert_eq!(
            assemble(&rows),
            "Ada, Mon 23:59\nlate\nBo, Tue 00:01\nearly"
        );
    }

    #[test]
    fn empty_slices_are_left_out() {
        let rows = [
            row("Ada", "20:15", "Mon", "one", 0..3),
            row("Bo", "20:16", "Mon", "two", 2..2),
            row("Cy", "20:17", "Mon", "three", 0..5),
        ];
        assert_eq!(assemble(&rows), "Ada, 20:15\none\nCy, 20:17\nthree");
        let rows = [
            row("Ada", "20:15", "Mon", "one", 0..3),
            row("Bo", "20:16", "Mon", "two", 1..1),
        ];
        assert_eq!(assemble(&rows), "one");
    }

    #[test]
    fn a_word_drag_keeps_the_anchor_word_and_widens_the_head() {
        let order = keys(&["a"]);
        let text = |_: &str| Some((Cow::Borrowed("one two three"), 0));
        let mut s = sel(pt("a", 4), pt("a", 7));
        s.unit = Unit::Word;
        s.anchor_span = 4..7;
        s.extend_to(pt("a", 9), text, &order);
        assert_eq!((s.anchor.offset, s.head.offset), (4, 13));
        s.extend_to(pt("a", 1), text, &order);
        assert_eq!((s.anchor.offset, s.head.offset), (7, 0));
        s.extend_to(pt("a", 5), text, &order);
        assert_eq!((s.anchor.offset, s.head.offset), (4, 7));
    }

    #[test]
    fn a_line_drag_across_rows_widens_to_whole_lines() {
        let order = keys(&["a", "b"]);
        let text = |k: &str| {
            let t = if k == "a" {
                "x\nfirst line"
            } else {
                "p\nsecond"
            };
            Some((Cow::Borrowed(t), 0))
        };
        let mut s = sel(pt("a", 3), pt("a", 12));
        s.unit = Unit::Line;
        s.anchor_span = 2..12;
        s.extend_to(pt("b", 3), text, &order);
        assert_eq!(
            (s.anchor.offset, s.head.offset, s.head.key.as_str()),
            (2, 8, "b")
        );
        s.extend_to(pt("a", 0), text, &order);
        assert_eq!(
            (s.anchor.offset, s.head.offset, s.head.key.as_str()),
            (12, 0, "a")
        );
    }

    #[test]
    fn a_char_extend_just_moves_the_head() {
        let order = keys(&["a", "b"]);
        let mut s = sel(pt("a", 1), pt("a", 1));
        assert!(s.is_empty());
        s.extend_to(pt("b", 4), |_| None::<(Cow<str>, u64)>, &order);
        assert_eq!(s.head, pt("b", 4));
        assert!(!s.is_empty());
    }

    #[test]
    fn a_drag_into_another_row_keeps_the_selection_and_its_prints() {
        let order = keys(&["a", "b"]);
        let print = |k: &str| Some(if k == "a" { 1 } else { 77 });
        let row = |k: &str| Some((Cow::Borrowed("some text"), print(k).unwrap()));
        for unit in [Unit::Char, Unit::Word, Unit::Line] {
            let mut s = sel(pt("a", 2), pt("a", 2));
            s.unit = unit;
            s.anchor_span = 2..2;
            s.extend_to(pt("b", 4), row, &order);
            assert_eq!(s.head.key, "b");
            assert!(!s.is_empty());
            assert!(!s.prints_changed(print), "{unit:?}");
        }
        // The row changing afterwards clears it.
        let mut s = sel(pt("a", 2), pt("a", 2));
        s.extend_to(pt("b", 4), row, &order);
        assert!(s.prints_changed(|k| Some(if k == "a" { 1 } else { 78 })));
    }

    #[test]
    fn an_endpoint_whose_body_changed_clears_the_selection() {
        let s = sel(pt("a", 1), pt("b", 2));
        assert!(!s.prints_changed(|k| Some(if k == "a" { 1 } else { 2 })));
        assert!(s.prints_changed(|k| Some(if k == "a" { 1 } else { 9 })));
        assert!(s.prints_changed(|k| (k == "a").then_some(1)));
    }

    /// A window point at (`x`, `y`) px.
    fn wp(x: f32, y: f32) -> Point<Pixels> {
        point(px(x), px(y))
    }

    /// A row of `pane` at window (`x`, `y`), 200 wide and 30 high, its body 10px under its top: one line "hello" of
    /// 10px cells.
    fn geom(pane: Pane, key: &str, x: f32, y: f32) -> RowGeom {
        let b = |x: f32, y: f32, w: f32, h: f32| Bounds {
            origin: point(px(x), px(y)),
            size: size(px(w), px(h)),
        };
        RowGeom {
            pane,
            key: key.into(),
            row: b(x, y, 200.0, 30.0),
            body: b(x, y + 10.0, 200.0, 20.0),
            map: Rc::new(TextMap {
                text: "hello".into(),
                chars: 5,
                runs: vec![GlyphRun {
                    start: 0,
                    len: 5,
                    x: 0.0,
                    top: 0.0,
                    height: 20.0,
                    advance: 10.0,
                    offsets: None,
                    scroller: None,
                }],
            }),
            scrollers: Vec::new(),
            print: 0,
            clip: None,
        }
    }

    #[test]
    fn point_at_skips_what_a_scroll_box_hides() {
        let thread = Pane::Thread(MessageId([3; 16]));
        let clip = |top: f32, h: f32| Bounds {
            origin: point(Pixels::ZERO, Pixels::from(top)),
            size: size(Pixels::from(400.0_f32), Pixels::from(h)),
        };
        // The root in its own box at 0..40; the replies' box shows 60..200. "early" is scrolled up out of it, laid out
        // over the root; "half" is cut by the box's top edge; "shown" is in view.
        let mut root = geom(thread, "root", 0.0, 0.0);
        root.clip = Some(clip(0.0, 40.0));
        let mut early = geom(thread, "early", 0.0, 5.0);
        early.clip = Some(clip(60.0, 140.0));
        let mut half = geom(thread, "half", 0.0, 45.0);
        half.clip = Some(clip(60.0, 140.0));
        let mut shown = geom(thread, "shown", 0.0, 90.0);
        shown.clip = Some(clip(60.0, 140.0));
        let g = Geometry {
            rows: vec![early, root, half, shown],
            ..Geometry::default()
        };
        // On the root's text: the root, not the hidden reply laid out under it.
        assert_eq!(point_at(&g, thread, wp(20.0, 15.0)), Some(pt("root", 2)));
        // Over the hidden top of "half" (the rule): between rows, the end of the root above.
        assert_eq!(point_at(&g, thread, wp(20.0, 50.0)), Some(pt("root", 5)));
        // Its shown part, and a row in view, are hit as before.
        assert_eq!(point_at(&g, thread, wp(20.0, 65.0)), Some(pt("half", 2)));
        assert_eq!(point_at(&g, thread, wp(20.0, 105.0)), Some(pt("shown", 2)));
    }

    #[test]
    fn point_at_orders_rows_by_what_is_shown_of_them() {
        let thread = Pane::Thread(MessageId([3; 16]));
        let b = |top: f32, h: f32| Bounds {
            origin: point(Pixels::ZERO, Pixels::from(top)),
            size: size(Pixels::from(200.0_f32), Pixels::from(h)),
        };
        // The root's row at 30..60 (its body 40..60) in its box 0..80; a tall reply laid out at 10..200, shown only in the
        // replies' box from 120: its laid-out top is above the root's.
        let mut root = geom(thread, "root", 0.0, 30.0);
        root.clip = Some(b(0.0, 80.0));
        let mut tall = geom(thread, "tall", 0.0, 10.0);
        tall.row = b(10.0, 190.0);
        tall.clip = Some(b(120.0, 280.0));
        assert_eq!(tall.visible(), Some(b(120.0, 80.0)));
        let g = Geometry {
            rows: vec![tall, root],
            ..Geometry::default()
        };
        // Above the root (its author line, the pane's top edge): the root's start, not the reply's.
        assert_eq!(point_at(&g, thread, wp(20.0, 20.0)), Some(pt("root", 0)));
        // Between the root's bottom and the replies' box: the end of the root, the row above.
        assert_eq!(point_at(&g, thread, wp(20.0, 90.0)), Some(pt("root", 5)));
        // In the reply's shown part: the reply.
        assert_eq!(
            point_at(&g, thread, wp(20.0, 150.0)).map(|p| p.key),
            Some("tall".into())
        );
    }

    #[test]
    fn point_at_only_sees_the_drags_pane() {
        let thread = Pane::Thread(MessageId([3; 16]));
        let g = Geometry {
            panes: Vec::new(),
            rows: vec![
                geom(Pane::Log, "log-a", 0.0, 0.0),
                geom(Pane::Log, "log-b", 0.0, 30.0),
                geom(thread, "reply", 300.0, 30.0),
            ],
            covers: Vec::new(),
            ..Geometry::default()
        };
        // Inside the thread row: the log clamps to its own row at that height (the line's end), never the reply.
        let p = wp(320.0, 45.0);
        assert_eq!(point_at(&g, Pane::Log, p), Some(pt("log-b", 5)));
        assert_eq!(point_at(&g, thread, p), Some(pt("reply", 2)));
        // Above the thread pane's only row: its start; below it: its end; no row of a pane: nothing.
        assert_eq!(point_at(&g, thread, wp(320.0, 0.0)), Some(pt("reply", 0)));
        assert_eq!(point_at(&g, thread, wp(320.0, 99.0)), Some(pt("reply", 5)));
        assert_eq!(point_at(&g, Pane::Thread(MessageId([4; 16])), p), None);
        // The head above a body is its start; between and below the rows, the end of the row above.
        assert_eq!(
            point_at(&g, Pane::Log, wp(30.0, 33.0)),
            Some(pt("log-b", 0))
        );
        assert_eq!(
            point_at(&g, Pane::Log, wp(30.0, 70.0)),
            Some(pt("log-b", 5))
        );
        assert_eq!(
            point_at(&g, Pane::Log, wp(26.0, 15.0)),
            Some(pt("log-a", 3))
        );
    }

    #[test]
    fn begin_frame_forgets_a_closed_panes_rows() {
        let thread = Pane::Thread(MessageId([3; 16]));
        let mut g = Geometry::default();
        g.rows.push(geom(thread, "reply", 300.0, 0.0));
        g.panes.push(PaneGeom {
            pane: thread,
            bounds: Bounds::default(),
            scroll: ScrollHandle::new(),
            order: Rc::new(vec!["reply".into()]),
        });
        assert!(point_at(&g, thread, wp(310.0, 15.0)).is_some());
        g.covers.push(Bounds::default());
        g.begin_frame();
        // The pane closed: this frame records nothing of it.
        g.rows.push(geom(Pane::Log, "log-a", 0.0, 0.0));
        assert!(g.pane(thread).is_none());
        assert_eq!(point_at(&g, thread, wp(310.0, 15.0)), None);
        assert_eq!(format!("{g:?}"), "Geometry(0 panes, 1 rows, 0 covers)");
    }

    #[test]
    fn a_press_unit_follows_the_click_count_and_the_autoscroll_steps_are_bounded() {
        assert_eq!(unit_of(1), Unit::Char);
        assert_eq!(unit_of(2), Unit::Word);
        assert_eq!(unit_of(3), Unit::Line);
        assert_eq!(unit_of(5), Unit::Line);
        assert_eq!(autoscroll_step(40.0), 10.0);
        assert_eq!(autoscroll_step(1.0), 2.0);
        assert_eq!(autoscroll_step(400.0), 24.0);
        let b = Bounds {
            origin: wp(10.0, 20.0),
            size: size(Pixels::from(100.0_f32), Pixels::from(50.0_f32)),
        };
        assert_eq!(clamp_into(&b, wp(500.0, 90.0)), wp(109.0, 69.0));
        assert_eq!(clamp_into(&b, wp(0.0, 0.0)), wp(10.0, 20.0));
    }

    #[test]
    fn a_selections_debug_holds_no_key_or_offset() {
        let s = sel(pt("secretkey", 4242), pt("secretkey", 9731));
        let shown = format!("{s:?}");
        assert!(!shown.contains("secretkey") && !shown.contains("4242") && !shown.contains("9731"));
        assert_eq!(shown, "LogSelection { unit: Char, empty: false }");
        let thread = format!("{:?}", Pane::Thread(MessageId([7; 16])));
        assert_eq!(thread, "Thread(..)");
        assert_eq!(format!("{:?}", pt("secretkey", 5)), "TextPoint(5)");
    }

    #[test]
    fn the_paragraph_map_matches_wrap_mono_lines() {
        use dilla_desktop_ui::components::threads::thread_row::body_width;
        use dilla_desktop_ui::text::{columns, wrap_mono};
        for key in ["t1", "t2", "t3"] {
            let body = pane_body(key);
            let map = pane_map(&body);
            assert_eq!(map.text, body);
            assert_eq!(map.chars, body.chars().count());
            let chars: Vec<char> = body.chars().collect();
            let visible: Vec<String> = map
                .runs
                .iter()
                .filter(|r| r.advance > 0.0)
                .map(|r| chars[r.start..r.start + r.len].iter().collect())
                .collect();
            let lines: Vec<String> = wrap_mono(&body, columns(PANE_SIZE, body_width(340.0)))
                .into_iter()
                .filter(|l| !l.is_empty())
                .collect();
            assert_eq!(visible, lines, "{key}");
            // Every char but a hard break is in exactly one run, hung spaces included.
            let mut seen = vec![0; chars.len()];
            for r in &map.runs {
                for n in seen.iter_mut().skip(r.start).take(r.len) {
                    *n += 1;
                }
            }
            for (i, c) in chars.iter().enumerate() {
                assert_eq!(seen[i], usize::from(*c != '\n'), "{key} char {i}");
            }
        }
        // The viewer's reply wraps in the pane, so the test covers a wrap.
        assert!(pane_map(&pane_body("t2")).runs.len() > 4);
    }

    #[test]
    fn a_paragraph_hit_test_finds_the_second_line() {
        let text = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda";
        let lh = 18.0;
        let width = 12.0 * 7.5 + 0.5; // 12 columns at 12.5px
        let map = TextMap::paragraph(text, PANE_SIZE, lh, width);
        // Line 1 is "alpha beta " (11 chars, 1 hung): y inside the second line, x over its third cell.
        let adv = map.runs[0].advance;
        let second = map.runs.iter().find(|r| r.top == lh && r.advance > 0.0);
        let second = second.expect("a second line");
        assert_eq!(map.offset_at(2.5 * adv, lh + 2.0, &[]), second.start + 3);
        assert_eq!(map.offset_at(0.0, lh + 2.0, &[]), second.start);
        // The first line's end, hung space included, lands after "beta".
        assert_eq!(map.offset_at(500.0, 2.0, &[]), second.start - 1);
    }

    #[test]
    fn fill_rects_split_at_the_wrap() {
        let text = "alpha beta gamma delta";
        let lh = 18.0;
        let map = TextMap::paragraph(text, PANE_SIZE, lh, 12.0 * 7.5 + 0.5);
        // "alpha beta " | "gamma delta": from "beta" across the wrap into "gamma".
        let rects = map.fill_rects(6..13);
        assert_eq!(rects.len(), 2, "{rects:?}");
        assert_eq!(f32::from(rects[0].origin.y), 0.0);
        assert_eq!(f32::from(rects[1].origin.y), lh);
        let adv = map.runs[0].advance;
        assert_eq!(f32::from(rects[0].size.width), 4.0 * adv);
        assert_eq!(f32::from(rects[1].size.width), 2.0 * adv);
        assert!(map.fill_rects(3..3).is_empty());
    }

    #[test]
    fn a_hung_space_is_a_zero_width_run_in_the_paragraph_map() {
        let map = TextMap::paragraph("ab  cd", PANE_SIZE, 18.0, 3.0 * 7.5 + 0.1);
        let hung: Vec<_> = map.runs.iter().filter(|r| r.advance == 0.0).collect();
        assert_eq!(hung.len(), 1);
        assert_eq!((hung[0].start, hung[0].len), (2, 2));
        // A point past the first line's glyphs lands after "b", not after the hung spaces.
        assert_eq!(map.offset_at(100.0, 2.0, &[]), 2);
    }

    /// A run whose glyphs were shaped: four chars at boundaries 0, 7.5, 25, 32.5 and 40 from x 10.
    fn shaped_run() -> GlyphRun {
        GlyphRun {
            start: 0,
            len: 4,
            x: 10.0,
            top: 0.0,
            height: 10.0,
            advance: 7.5,
            offsets: Some([0.0, 7.5, 25.0, 32.5, 40.0].into()),
            scroller: None,
        }
    }

    #[test]
    fn a_shaped_run_fills_its_shaped_boxes() {
        let run = shaped_run();
        let rects = selection_rects(std::slice::from_ref(&run), &(1..3));
        assert_eq!(rects.len(), 1);
        assert_eq!(f32::from(rects[0].origin.x), 17.5);
        assert_eq!(f32::from(rects[0].size.width), 25.0);
        assert_eq!(run.x_at(4), 50.0);
        assert_eq!(run.x_at(9), 50.0, "clamped to the run's end");
    }

    #[test]
    fn a_point_lands_on_the_nearest_shaped_boundary() {
        let m = TextMap {
            text: "a😀bc".into(),
            chars: 4,
            runs: vec![shaped_run()],
        };
        // The emoji's box is 7.5..25 from the run's x (17.5 wide): its middle is 8.75 in.
        assert_eq!(m.offset_at(10.0 + 7.5 + 8.0, 5.0, &[]), 1);
        assert_eq!(m.offset_at(10.0 + 7.5 + 2.0, 5.0, &[]), 1);
        // The middle is a tie: it goes to the later boundary, as anything past the middle does.
        assert_eq!(m.offset_at(10.0 + 7.5 + 8.75, 5.0, &[]), 2);
        assert_eq!(m.offset_at(10.0 + 7.5 + 9.0, 5.0, &[]), 2);
        assert_eq!(m.offset_at(10.0 + 7.5 + 12.0, 5.0, &[]), 2);
        assert_eq!(m.offset_at(10.0 + 44.0, 5.0, &[]), 4);
    }

    #[test]
    fn a_mono_run_hits_exactly_as_before() {
        let (rx, adv, len) = (3.0_f32, 7.5_f32, 6_usize);
        let m = TextMap {
            text: "abcdef".into(),
            chars: len,
            runs: vec![GlyphRun {
                start: 0,
                len,
                x: rx,
                top: 0.0,
                height: 10.0,
                advance: adv,
                offsets: None,
                scroller: None,
            }],
        };
        let run = &m.runs[0];
        let mut x = 0.0_f32;
        while x < 60.0 {
            let old = if x < rx + adv * len as f32 {
                (((x - rx) / adv + 0.5).floor().max(0.0) as usize).min(len)
            } else {
                len
            };
            assert_eq!(m.offset_at(x, 5.0, &[]), old, "x {x}");
            assert_eq!(run.x_at(old), rx + old as f32 * adv);
            x += 0.25;
        }
        assert_eq!(run.width(), adv * len as f32);
        let hung = GlyphRun {
            advance: 0.0,
            ..run.clone()
        };
        assert!(run.takes_room() && !hung.takes_room());
    }

    /// Test advances: a char the mono face lacks takes two mono cells.
    struct Wide;

    impl dilla_desktop_ui::text::Advances for Wide {
        fn offsets(&self, line: &dilla_desktop_ui::text::Line) -> Option<std::sync::Arc<[f32]>> {
            use dilla_desktop_ui::text::{MONO_ADVANCE, mono_covers};
            let adv = line.size() * MONO_ADVANCE;
            let mut x = 0.0;
            let mut out = vec![0.0];
            for c in line.text().chars() {
                x += if mono_covers(c) { adv } else { 2.0 * adv };
                out.push(x);
            }
            Some(out.into())
        }
    }

    #[test]
    fn a_paragraph_map_follows_shaped_offsets() {
        use dilla_desktop_ui::text::{MONO_ADVANCE, with_advances};
        let adv = f32::from(PANE_SIZE) * MONO_ADVANCE;
        let map = with_advances(Rc::new(Wide), || {
            TextMap::paragraph("ab日本", PANE_SIZE, 18.0, 400.0)
        });
        assert_eq!(map.runs.len(), 1);
        assert_eq!(map.runs[0].x_at(4), 2.0 * adv + 2.0 * 2.0 * adv);
        // A pure-ASCII paragraph keeps the mono arithmetic.
        let ascii = with_advances(Rc::new(Wide), || {
            TextMap::paragraph("abcd", PANE_SIZE, 18.0, 400.0)
        });
        assert_eq!(ascii.runs[0].offsets, None);
        assert_eq!(ascii.runs[0].x_at(4), 4.0 * adv);
    }

    /// A one-run map over `text` at x 10 whose boundaries are `raw` (as a shaper reports them) given one start and one
    /// end per cluster.
    fn clustered(text: &str, raw: &[f32]) -> TextMap {
        let chars = text.chars().count();
        TextMap {
            text: text.into(),
            chars,
            runs: vec![GlyphRun {
                start: 0,
                len: chars,
                x: 10.0,
                top: 0.0,
                height: 10.0,
                advance: 7.5,
                offsets: Some(
                    cluster_offsets(text, raw).expect("one boundary a char, and one more"),
                ),
                scroller: None,
            }],
        }
    }

    /// GPUI's `x_for_index` puts a boundary inside a shaped cluster at the cluster's end: each case below is collapsed
    /// that way. A point in the cluster's right half lands after it, in its left half at its start.
    #[test]
    fn a_shaped_cluster_has_one_start_and_one_end() {
        // A skin tone: "a👍🏽b", the emoji is chars 1..3, drawn 7.5..25.
        let raw = [0.0, 7.5, 25.0, 25.0, 32.5];
        assert_eq!(
            &*cluster_offsets("a👍🏽b", &raw).unwrap(),
            &[0.0, 7.5, 7.5, 25.0, 32.5]
        );
        let m = clustered("a👍🏽b", &raw);
        assert_eq!(m.offset_at(10.0 + 7.5 + 2.0, 5.0, &[]), 1);
        assert_eq!(m.offset_at(10.0 + 7.5 + 8.0, 5.0, &[]), 1);
        assert_eq!(
            m.offset_at(10.0 + 7.5 + 8.75, 5.0, &[]),
            3,
            "the middle goes later"
        );
        assert_eq!(m.offset_at(10.0 + 7.5 + 12.0, 5.0, &[]), 3);
        assert_eq!(m.offset_at(10.0 + 7.5 + 17.0, 5.0, &[]), 3);
        let r = &m.runs[0];
        assert_eq!(
            f32::from(selection_rects(&m.runs, &(1..3))[0].size.width),
            17.5
        );
        assert_eq!((r.x_at(1), r.x_at(3)), (17.5, 35.0));
        // A ZWJ family: "x👨‍👩‍👧y", the family is chars 1..6 (three people, two joiners), drawn 7.5..30.
        let family = "x\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}y";
        let raw = [0.0, 7.5, 30.0, 30.0, 30.0, 30.0, 30.0, 37.5];
        assert_eq!(
            &*cluster_offsets(family, &raw).unwrap(),
            &[0.0, 7.5, 7.5, 7.5, 7.5, 7.5, 30.0, 37.5]
        );
        let m = clustered(family, &raw);
        assert_eq!(m.offset_at(10.0 + 7.5 + 5.0, 5.0, &[]), 1);
        assert_eq!(m.offset_at(10.0 + 7.5 + 15.0, 5.0, &[]), 6);
        assert_eq!(m.offset_at(10.0 + 7.5 + 21.0, 5.0, &[]), 6);
        // A combining mark: "ce\u{301}d", "é" is chars 1..3, drawn 7.5..15.
        let raw = [0.0, 7.5, 15.0, 15.0, 22.5];
        assert_eq!(
            &*cluster_offsets("ce\u{301}d", &raw).unwrap(),
            &[0.0, 7.5, 7.5, 15.0, 22.5]
        );
        let m = clustered("ce\u{301}d", &raw);
        assert_eq!(m.offset_at(10.0 + 7.5 + 2.0, 5.0, &[]), 1);
        assert_eq!(m.offset_at(10.0 + 7.5 + 5.0, 5.0, &[]), 3);
        // Boundaries that are not one a char and one more are left to the mono arithmetic.
        assert_eq!(cluster_offsets("ab", &[0.0, 1.0]), None);
    }

    /// Test advances shaped as GPUI reports them: each grapheme one glyph (two mono cells when the mono face lacks its
    /// first char), its inner boundaries at its end.
    struct Collapsing;

    impl dilla_desktop_ui::text::Advances for Collapsing {
        fn offsets(&self, line: &dilla_desktop_ui::text::Line) -> Option<std::sync::Arc<[f32]>> {
            use dilla_desktop_ui::text::{MONO_ADVANCE, mono_covers};
            let adv = line.size() * MONO_ADVANCE;
            let mut x = 0.0;
            let mut out = vec![0.0];
            for g in line.text().graphemes(true) {
                let first = g.chars().next().unwrap_or(' ');
                x += if mono_covers(first) { adv } else { 2.0 * adv };
                out.extend(std::iter::repeat_n(x, g.chars().count()));
            }
            Some(out.into())
        }
    }

    #[test]
    fn the_paragraph_map_puts_a_clusters_right_half_after_it() {
        use dilla_desktop_ui::text::{MONO_ADVANCE, with_advances};
        let adv = f32::from(PANE_SIZE) * MONO_ADVANCE;
        let map = with_advances(Rc::new(Collapsing), || {
            TextMap::paragraph("a👍🏽b", PANE_SIZE, 18.0, 400.0)
        });
        // The emoji is drawn adv..3 adv: chars 1 and 2.
        assert_eq!(map.offset_at(adv + 0.4 * 2.0 * adv, 5.0, &[]), 1);
        assert_eq!(map.offset_at(adv + 0.6 * 2.0 * adv, 5.0, &[]), 3);
        assert!((f32::from(map.fill_rects(1..3)[0].size.width) - 2.0 * adv).abs() < 1e-4);
    }
}
