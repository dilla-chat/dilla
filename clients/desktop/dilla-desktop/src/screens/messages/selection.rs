//! Text selection in a message body: where a body's glyphs are, in the copy text's own char offsets.

use std::borrow::Cow;
use std::ops::Range;

use dilla_client::state::{ChannelId, MessageId};
use gpui::{Bounds, Pixels, point, px, size};
use unicode_segmentation::UnicodeSegmentation;

/// A run of glyphs that are text: chars `start..start + len` of the copy text, one `advance` apart from `x`, on a line
/// box `top..top + height` (body-local px). `scroller`: the index of the scroll box it sits in (T8), `None` in the body.
/// A run of spaces hung at a soft wrap has `advance` 0: it is text, but takes no room.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphRun {
    pub start: usize,
    pub len: usize,
    pub x: f32,
    pub top: f32,
    pub height: f32,
    pub advance: f32,
    pub scroller: Option<usize>,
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
            let w = r.advance * b.saturating_sub(a) as f32;
            (a < b && w > 0.0).then(|| Bounds {
                origin: point(px(r.x + (a - r.start) as f32 * r.advance), px(r.top)),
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
            let visible: Vec<_> = line.iter().filter(|p| p.0.advance > 0.0).collect();
            match visible
                .iter()
                .find(|p| x < p.1 + p.0.advance * p.0.len as f32)
            {
                Some(&&&(r, rx, _)) => {
                    let cells = ((x - rx) / r.advance + 0.5).floor().max(0.0) as usize;
                    r.start + cells.min(r.len)
                }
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
}
