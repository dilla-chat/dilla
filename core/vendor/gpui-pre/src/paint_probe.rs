//! DILLA PATCH: probes a test build installs to read what a window paints (core/vendor/README.md, "gpui-pre 0.3.12").
//!
//! The automation interface of the desktop client (`text-bounds`) reports every string a frame draws and where. Text is
//! painted by many paths (the client's own text painter, GPUI's styled text, gpui-component's editors), all of which end
//! in [`ShapedLine::paint`](crate::ShapedLine::paint) or [`WrappedLine::paint`](crate::WrappedLine::paint), so those call
//! the text probe once per row of text they paint; every opaque quad reports its box too, so a line a later quad covers
//! (a dialog, a menu, a card) can be told from one that shows.
//!
//! This module and every call into it exist only under `cfg(any(test, feature = "test-support"))`: a shipping build
//! compiles none of it, so it pays nothing.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::{Bounds, Corners, Pixels, Window};

/// One glyph of a row: the bytes of the row's text it draws and the x its advance spans in the window.
#[derive(Clone, Copy, Debug)]
pub struct PaintedGlyph {
    /// The first byte of the glyph in the row's text.
    pub start: usize,
    /// One past its last byte.
    pub end: usize,
    /// Where its advance starts, in the window.
    pub x0: Pixels,
    /// Where its advance ends, in the window.
    pub x1: Pixels,
}

/// One row of text a line paints (a [`WrappedLine`](crate::WrappedLine) calls the probe once per wrapped row).
pub struct TextPaint<'a> {
    /// The row's text.
    pub text: &'a str,
    /// The row's glyphs, left to right.
    pub glyphs: &'a [PaintedGlyph],
    /// The row's top in the window.
    pub y: Pixels,
    /// The row's height.
    pub line_height: Pixels,
    /// True when no glyph of the row shows: the element's opacity or every run's colour is transparent.
    pub hidden: bool,
    /// Which paint call the row belongs to: every row of one (wrapped) line shares it, and no other call has it.
    pub element: u64,
}

/// A test build's probes, see the module documentation.
#[derive(Clone, Copy, Default)]
pub struct PaintProbe {
    /// Called as each row of text is painted, before its glyphs.
    pub text: Option<fn(&mut Window, &TextPaint<'_>)>,
    /// Called as each opaque quad is painted, with the quad's box in the window (before any clip) and its corner radii: a
    /// rounded corner leaves the text beside it showing.
    pub opaque_quad: Option<fn(&mut Window, Bounds<Pixels>, Corners<Pixels>)>,
}

static PROBE: OnceLock<PaintProbe> = OnceLock::new();
static ELEMENTS: AtomicU64 = AtomicU64::new(1);

/// Installs the probes, once per process (later calls are ignored).
pub fn set_paint_probe(probe: PaintProbe) {
    let _ = PROBE.set(probe);
}

pub(crate) fn paint_probe() -> Option<&'static PaintProbe> {
    PROBE.get()
}

/// A number no other paint call has had.
pub(crate) fn next_element() -> u64 {
    ELEMENTS.fetch_add(1, Ordering::Relaxed)
}
