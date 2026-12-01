//! DILLA PATCH: probes a test build installs to read what a window paints (core/vendor/README.md, "gpui-pre 0.3.12").
//!
//! The automation interface of the desktop client (`text-bounds`) reports every string a frame draws and where. Text is
//! painted by many paths (the client's own text painter, GPUI's styled text, gpui-component's editors), all of which end
//! in [`ShapedLine::paint`](crate::ShapedLine::paint) or [`WrappedLine::paint`](crate::WrappedLine::paint), so those call
//! the text probe once per row of text they paint; every opaque quad reports its box too, so a line a later quad covers
//! (a dialog, a menu, a card) can be told from one that shows. Shipping builds install nothing and pay one atomic load.

use std::sync::OnceLock;

use crate::{Bounds, Pixels, Window};

/// One row of text a line paints (a [`WrappedLine`](crate::WrappedLine) calls the probe once per wrapped row).
pub struct TextPaint<'a> {
    /// The row's text.
    pub text: &'a str,
    /// The row's box in the window, before any clip: its glyphs' advance wide and a line tall.
    pub bounds: Bounds<Pixels>,
    /// True when no glyph of the row shows: the element's opacity or every run's colour is transparent.
    pub hidden: bool,
    /// The row's index in the line it belongs to (0 for a line that is not wrapped).
    pub row: usize,
}

/// A test build's probes, see the module documentation.
#[derive(Clone, Copy, Default)]
pub struct PaintProbe {
    /// Called as each row of text is painted, before its glyphs.
    pub text: Option<fn(&mut Window, &TextPaint<'_>)>,
    /// Called as each opaque quad is painted, with the quad's box in the window (before any clip).
    pub opaque_quad: Option<fn(&mut Window, Bounds<Pixels>)>,
}

static PROBE: OnceLock<PaintProbe> = OnceLock::new();

/// Installs the probes, once per process (later calls are ignored).
pub fn set_paint_probe(probe: PaintProbe) {
    let _ = PROBE.set(probe);
}

pub(crate) fn paint_probe() -> Option<&'static PaintProbe> {
    PROBE.get()
}
