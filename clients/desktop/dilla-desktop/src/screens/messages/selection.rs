//! Text selection in a message body: where a body's glyphs are, in the copy text's own char offsets.

use std::ops::Range;

use gpui::{Bounds, Pixels, point, px, size};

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
