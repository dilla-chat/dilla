//! Text set the way Chromium sets it, so a GPUI line lands on the pixels the web client's line lands on. Every view and
//! component draws its text through [`Line`] (one line, optionally cut with an ellipsis) or [`paragraph`] (wrapped).
//!
//! Three general rules, none of them per element:
//!
//! - **Where a line is.** A line in ordinary layout paints from its own laid-out box. GPUI rounds every length to device
//!   pixels before layout (`round_to_device_pixel` in its taffy layer), so a box can sit up to a device pixel (more where
//!   rounded lengths add up) off the web's 1/64 px position; no probe of the box can recover the web's value. Where that
//!   matters and the web's position is computable from the CSS (the message log: every height is CSS arithmetic in
//!   layout units), the view places the line with [`Line::exact`] at that position instead.
//! - **The baseline.** Chromium puts it `floor((line_height - round(ascent) - round(descent)) / 2) + round(ascent)` below
//!   the line box's top *rounded to a whole logical pixel* (the reference is shot with device-scale emulation, which lays
//!   out and snaps at scale 1); GPUI would put it `(line_height - ascent - descent) / 2 + ascent` below its snapped box.
//! - **The pen.** Skia quantises a glyph's pen to quarter device pixels a quarter pixel further right than GPUI does
//!   ([`SKIA_PEN_DX`], measured over the message bodies of the reference).
//!
//! A line lays out a box of the web line's size (an invisible copy of the text gives the width) and paints the glyphs itself
//! with `ShapedLine::paint`. Line heights are Chromium's layout units ([`line_height`]: the CSS ratio times the size, floored
//! to 1/64 px).

use std::sync::OnceLock;

use gpui::{
    AnyElement, Bounds, FontStyle, FontWeight, Hsla, InteractiveElement, IntoElement,
    ParentElement, Pixels, SharedString, Styled, TextAlign, TextRun, div, point, px,
    transparent_black,
};

use crate::tokens::font;

/// A font family the Signal design uses, with its vertical metrics (hhea/OS2 typo, per em).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Face {
    /// JetBrains Mono: ascent 1.02, descent 0.3, advance 0.6 em.
    Mono,
    /// DM Serif Display italic: ascent 1.036, descent 0.335.
    SerifItalic,
    /// A symbol the web's JetBrains Mono subset lacks (⇧), which Chromium draws from fontconfig's fallback face, DejaVu
    /// Sans on the reference machine, on the line's own (JetBrains Mono) baseline: the embedded JetBrains Mono has the
    /// glyph, so a fallback list would never reach it.
    Symbol,
}

/// JetBrains Mono's advance, per em.
pub const MONO_ADVANCE: f32 = 0.6;

/// Whether the embedded JetBrains Mono has a glyph for `c` (else the text system falls back to another face).
pub fn mono_covers(c: char) -> bool {
    static FACE: OnceLock<Option<ttf_parser::Face<'static>>> = OnceLock::new();
    FACE.get_or_init(|| ttf_parser::Face::parse(crate::theme::JETBRAINS_MONO_REGULAR, 0).ok())
        .as_ref()
        .is_some_and(|f| f.glyph_index(c).is_some())
}

/// Where a line's characters are drawn: the x of every char boundary of `line`'s text, from 0 to its width (one more
/// entry than its chars), as the line paints it. Text selection hit-tests and highlights on these where the text has a
/// glyph the mono face lacks (emoji, CJK): such a glyph comes from a fallback face with its own advance. Line breaking and
/// the place of the next run measure such a glyph the same way, one grapheme cluster at a time ([`char_advance`]).
pub trait Advances {
    fn offsets(&self, line: &Line) -> Option<std::sync::Arc<[f32]>>;
}

thread_local! {
    /// The UI thread's [`Advances`] ([`install_advances`]).
    static ADVANCES: std::cell::RefCell<Option<std::rc::Rc<dyn Advances>>> =
        const { std::cell::RefCell::new(None) };
}

/// Installs the UI thread's [`Advances`] (the app's [`ShapedAdvances`]), which [`run_offsets`] asks.
pub fn install_advances(a: std::rc::Rc<dyn Advances>) {
    ADVANCES.with(|s| *s.borrow_mut() = Some(a));
}

/// Runs `f` with `a` installed, then puts back what was installed before (a test's own advances).
#[cfg(any(test, feature = "probe", feature = "advances-seam"))]
pub fn with_advances<T>(a: std::rc::Rc<dyn Advances>, f: impl FnOnce() -> T) -> T {
    struct Restore(Option<std::rc::Rc<dyn Advances>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0.take();
            ADVANCES.with(|s| *s.borrow_mut() = before);
        }
    }
    let _restore = Restore(ADVANCES.with(|s| s.borrow_mut().replace(a)));
    f()
}

/// Whether `c` is in a block of right-to-left letters (bidi class R or AL: Hebrew, Arabic, Syriac, Thaana, NKo,
/// Samaritan, Mandaic, their presentation forms, and the historic RTL scripts of planes 1). A shaped RTL run is in visual
/// order, so its inner boundaries do not map onto its chars ([`run_offsets`] leaves it to the mono arithmetic).
pub fn strong_rtl(c: char) -> bool {
    matches!(
        u32::from(c),
        0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF
    )
}

/// The char boundaries of `line` as drawn ([`Advances`]): `None` where the mono arithmetic stands (every char is the
/// mono face's; a letter-spaced line, whose painter puts each char on its own mono cell; a line holding right-to-left
/// letters, [`strong_rtl`]) or when nothing is installed.
pub fn run_offsets(line: &Line) -> Option<std::sync::Arc<[f32]>> {
    if line.face != Face::Mono
        || line.spacing != 0.0
        || line.text.chars().all(mono_covers)
        || line.text.chars().any(strong_rtl)
    {
        return None;
    }
    let a = ADVANCES.with(|s| s.borrow().clone())?;
    a.offsets(line)
}

/// How wide `cluster` (a grapheme cluster: a char, or an emoji sequence, a flag, a letter and its marks) is drawn in the
/// mono line of `size` px: a mono cell a char where the mono face covers every char of it, else its width as the installed
/// [`Advances`] shape it (a fallback face's glyph, cached). With nothing installed (a unit test), a char the mono face
/// lacks takes two mono cells.
pub fn char_advance(cluster: &str, size: f32) -> f32 {
    let mono = size * MONO_ADVANCE;
    if cluster.chars().all(mono_covers) {
        return cluster.chars().count() as f32 * mono;
    }
    let shaped = ADVANCES.with(|s| s.borrow().clone()).and_then(|a| {
        a.offsets(&line(cluster.to_owned(), px(size), 0.0, gpui::black()))
            .and_then(|o| o.last().copied())
    });
    shaped.unwrap_or_else(|| {
        cluster
            .chars()
            .map(|c| if mono_covers(c) { mono } else { 2.0 * mono })
            .sum()
    })
}

/// How wide `text` (no line break) is drawn in a mono line of `size` px: its clusters' [`char_advance`]s. A text the mono
/// face covers is exactly its chars times the mono advance.
pub fn text_advance(text: &str, size: f32) -> f32 {
    use unicode_segmentation::UnicodeSegmentation;
    let mut cells = 0usize;
    let mut other = 0.0;
    for g in text.graphemes(true) {
        if g.chars().all(mono_covers) {
            cells += g.chars().count();
        } else {
            other += char_advance(g, size);
        }
    }
    cells as f32 * size * MONO_ADVANCE + other
}

/// [`Advances`] from the app's text system: a line is shaped with the exact run its painter uses, and each boundary is
/// the shaped line's `x_for_index`. Cached by text, size, weight and family (at most [`ShapedAdvances::CAP`] entries,
/// all dropped when full).
pub struct ShapedAdvances {
    text_system: std::sync::Arc<gpui::TextSystem>,
    cache: std::cell::RefCell<std::collections::HashMap<AdvancesKey, std::sync::Arc<[f32]>>>,
}

type AdvancesKey = (SharedString, u32, u32, Face, Option<&'static str>);

impl ShapedAdvances {
    /// The most lines the cache holds.
    pub const CAP: usize = 2048;

    pub fn new(text_system: std::sync::Arc<gpui::TextSystem>) -> Self {
        Self {
            text_system,
            cache: std::cell::RefCell::default(),
        }
    }
}

impl Advances for ShapedAdvances {
    fn offsets(&self, line: &Line) -> Option<std::sync::Arc<[f32]>> {
        let key = (
            line.text.clone(),
            line.size.to_bits(),
            line.weight.0.to_bits(),
            line.face,
            line.fallback,
        );
        if let Some(hit) = self.cache.borrow().get(&key) {
            return Some(hit.clone());
        }
        // A fresh one per miss: a kept window text system grows its frame cache with every line it shapes.
        let shaped = gpui::WindowTextSystem::new(self.text_system.clone()).shape_line(
            line.text.clone(),
            px(line.size),
            &[line.run(line.text.len())],
            None,
        );
        let offsets: std::sync::Arc<[f32]> = line
            .text
            .char_indices()
            .map(|(i, _)| i)
            .chain(std::iter::once(line.text.len()))
            .map(|i| f32::from(shaped.x_for_index(i)))
            .collect();
        let mut cache = self.cache.borrow_mut();
        if cache.len() >= Self::CAP {
            cache.clear();
        }
        cache.insert(key, offsets.clone());
        Some(offsets)
    }
}

impl Face {
    fn metrics(self) -> (f32, f32) {
        match self {
            Self::Mono | Self::Symbol => (1.02, 0.3),
            Self::SerifItalic => (1.036, 0.335),
        }
    }

    fn family(self) -> &'static str {
        if let Some(family) = hooks().and_then(|h| h.family) {
            return family;
        }
        match self {
            Self::Mono => font::MONO,
            Self::SerifItalic => font::SERIF_ITALIC,
            Self::Symbol => font::SYMBOL,
        }
    }
}

/// What a [`Line`] reports as it paints (feature `probe`, the automation build): the box it lays out, the string it draws
/// after any ellipsis cut, the group of lines one wrapped text shares (0: a line of its own) and where its characters go
/// (the text may reach past the box, which a clip then cuts).
#[cfg(feature = "probe")]
pub struct LineReport<'a> {
    pub bounds: Bounds<Pixels>,
    pub text: &'a str,
    pub group: u64,
    /// Where each character's advance starts, in the window, and where the last one ends: one more than the characters.
    /// A mono text is evenly spaced; any other face's text is as shaped.
    pub edges: &'a [f32],
}

/// A line's report as it paints (feature `probe`).
#[cfg(feature = "probe")]
pub type Report = fn(&mut gpui::Window, &LineReport<'_>);

/// What a test build hooks into every line: a report of the line as it paints (the automation interface's
/// `text-bounds`; only with the `probe` feature, which the shipping build never enables), a family that replaces every face
/// (the parity test's fallback-font control) and `hidden`, which paints every glyph transparent so a frame shows exactly
/// the pixels the glyphs would cover (the text mask's control).
#[derive(Clone, Copy, Default)]
pub struct Hooks {
    #[cfg(feature = "probe")]
    pub report: Option<Report>,
    pub family: Option<&'static str>,
    pub hidden: bool,
}

static HOOKS: OnceLock<Hooks> = OnceLock::new();

/// Installs the hooks, once per process (later calls are ignored). Shipping builds never call it.
pub fn set_hooks(hooks: Hooks) {
    let _ = HOOKS.set(hooks);
}

fn hooks() -> Option<&'static Hooks> {
    HOOKS.get()
}

#[cfg(feature = "probe")]
thread_local! {
    static PAINTING_A_LINE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Held while a [`Line`] paints its glyphs, so a probe of GPUI's own text painting ([`painting_a_line`]) skips them: the
/// line reports itself. Without the `probe` feature it is nothing at all.
#[cfg(feature = "probe")]
pub struct ProbeScope;

#[cfg(feature = "probe")]
impl ProbeScope {
    fn enter() -> Self {
        PAINTING_A_LINE.with(|p| p.set(true));
        Self
    }
}

#[cfg(feature = "probe")]
impl Drop for ProbeScope {
    fn drop(&mut self) {
        PAINTING_A_LINE.with(|p| p.set(false));
    }
}

/// The scope of the shipping build: no state, no work.
#[cfg(not(feature = "probe"))]
pub struct ProbeScope;

/// Whether a [`Line`] is painting its glyphs just now (see [`ProbeScope`]). Never, without the `probe` feature.
#[cfg(feature = "probe")]
pub fn painting_a_line() -> bool {
    PAINTING_A_LINE.with(|p| p.get())
}

/// Never, without the `probe` feature.
#[cfg(not(feature = "probe"))]
pub fn painting_a_line() -> bool {
    false
}

/// Where each character of `text` starts in the window, and where the last ends (`pen_x` is where the line's pen starts):
/// a text shaped as one run (a face of any widths) as the text system placed it, a letter-spaced text (shaped one character
/// at a time, `advance` each) evenly.
#[cfg(feature = "probe")]
fn char_edges(
    shaped: &[gpui::ShapedLine],
    text: &str,
    pen_x: f32,
    advance: f32,
    spacing: f32,
) -> Vec<f32> {
    let starts = text.char_indices().map(|(at, _)| at).chain([text.len()]);
    match shaped {
        [one] if spacing == 0.0 => starts
            .map(|at| pen_x + f32::from(one.x_for_index(at)))
            .collect(),
        _ => starts
            .enumerate()
            .map(|(i, _)| pen_x + i as f32 * advance)
            .collect(),
    }
}

/// A group id no other group has (never 0, which a line with no group reports): the lines of one wrapped paragraph share
/// one, so a test build's report can tell them from lines of boxes of their own.
pub fn next_group() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Chromium's layout unit: 1/64 px, values truncated onto it toward zero (`LayoutUnit(float)`), the vendored GPUI's
/// `layout_length` rule: a whole unit off only by f32 noise stays whole, a negative value is not pushed a unit further out.
pub fn layout_unit(v: f32) -> f32 {
    let units = gpui::whole_layout_units(v).unwrap_or_else(|| (f64::from(v) * 64.0).trunc());
    (units / 64.0) as f32
}

/// A CSS `line-height` ratio at a font size, in Chromium's layout units (13px at 1.55 is 20.140625).
pub fn line_height(size: Pixels, ratio: f32) -> f32 {
    layout_unit(f32::from(size) * ratio)
}

thread_local! {
    /// The root's `--line-height` of the window being drawn ([`set_root_leading`]).
    static ROOT_LEADING: std::cell::Cell<f32> = const { std::cell::Cell::new(1.5) };
}

/// Sets the root's `--line-height` (base.css:18 `.d-root { line-height: var(--line-height) }`) for the window about to be
/// drawn: every window's root view calls it first in its render (`metrics::Density::enter`), so the text drawn in that
/// window's frame takes its density. Regular's 1.5 until a window sets one.
pub fn set_root_leading(ratio: f32) {
    ROOT_LEADING.with(|l| l.set(ratio));
}

/// The root's `--line-height` of the window being drawn.
pub fn root_leading() -> f32 {
    ROOT_LEADING.with(std::cell::Cell::get)
}

/// The line height of text whose web rule sets none of its own: it inherits the root's `--line-height`, which steps with
/// the density (Task 19b). A rule that fixes its own (`line-height: 1.5` and the like) keeps [`line_height`].
pub fn root_line_height(size: Pixels) -> f32 {
    line_height(size, root_leading())
}

/// The font's ascent and descent at `size`, each rounded to a whole pixel as Chromium's `SimpleFontData` does: the box an
/// inline span's background and border cover (a code span, a mention pill), and what text decorations are measured from.
pub fn ascent_descent(face: Face, size: f32) -> (f32, f32) {
    let (a, d) = face.metrics();
    ((a * size).round(), (d * size).round())
}

/// Where Chromium puts the baseline below a line box's top: the half-leading floored, then the rounded ascent.
pub fn chromium_baseline(face: Face, size: f32, line_height: f32) -> f32 {
    let (ascent, descent) = ascent_descent(face, size);
    ((line_height - ascent - descent) / 2.0).floor() + ascent
}

/// GPUI quantises a glyph's pen to quarter device pixels a quarter device pixel further left than Skia (measured over
/// the reference's message bodies): pens move that much right (logical px at the reference's scale 2).
pub const SKIA_PEN_DX: f32 = 0.125;

/// One line of text: `size` and `line_height` in logical pixels, as the web CSS gives them.
#[derive(Clone)]
pub struct Line {
    text: SharedString,
    face: Face,
    size: f32,
    line_height: f32,
    weight: FontWeight,
    color: Hsla,
    spacing: f32,
    ellipsis: bool,
    clip: bool,
    fallback: Option<&'static str>,
    /// A test's handle on the box (`debug_bounds`).
    probe_id: Option<SharedString>,
    /// The group a test build's report files the line under (0: none).
    #[cfg_attr(not(feature = "probe"), allow(dead_code))]
    group: u64,
}

// What each probed line painted last (test only): by probe id, the text after the ellipsis cut.
#[cfg(test)]
thread_local! {
    pub(crate) static SHOWN: std::cell::RefCell<std::collections::HashMap<String, String>> =
        std::cell::RefCell::default();
}

/// A line of JetBrains Mono.
pub fn line(text: impl Into<SharedString>, size: Pixels, line_height: f32, color: Hsla) -> Line {
    Line {
        text: text.into(),
        face: Face::Mono,
        size: f32::from(size),
        line_height,
        weight: font::WEIGHT_BODY,
        color,
        spacing: 0.0,
        ellipsis: false,
        clip: false,
        fallback: None,
        probe_id: None,
        group: 0,
    }
}

impl Line {
    /// The line's text, before any ellipsis cut.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The font size, in logical px.
    pub fn size(&self) -> f32 {
        self.size
    }

    /// Files the line under `group` ([`next_group`]) in a test build's report: the wrapped lines of one paragraph.
    pub fn group(mut self, group: u64) -> Self {
        self.group = group;
        self
    }

    pub fn weight(mut self, weight: FontWeight) -> Self {
        self.weight = weight;
        self
    }

    pub fn face(mut self, face: Face) -> Self {
        self.face = face;
        self
    }

    /// CSS `letter-spacing` in em (`--label-tracking-wide` is 0.12): each character's pen moves on by its advance plus
    /// that much. GPUI has none of its own.
    pub fn tracking(mut self, em: f32) -> Self {
        self.spacing = em * self.size;
        self
    }

    /// The family a glyph the face lacks comes from, where the web's Chromium takes it from fontconfig's fallback (DejaVu
    /// Sans on the reference machine) and the text system would pick another face with another advance.
    pub fn fallback(mut self, family: &'static str) -> Self {
        self.fallback = Some(family);
        self
    }

    /// Names the line's box for a test's `debug_bounds`.
    pub fn probe(mut self, id: impl Into<SharedString>) -> Self {
        self.probe_id = Some(id.into());
        self
    }

    /// `text-overflow: ellipsis`: the box may shrink below the text, which is then cut with "…".
    pub fn ellipsis(mut self) -> Self {
        self.ellipsis = true;
        self
    }

    /// `overflow: hidden` without an ellipsis (a flex container's text, which `text-overflow` does not reach): the box
    /// may shrink below the text, which is clipped.
    pub fn clip(mut self) -> Self {
        self.clip = true;
        self
    }

    /// The width the web gives the text: the mono advance per character (plus the tracking), ceiled onto Chromium's
    /// layout unit as its text widths are (`LayoutUnit::FromFloatCeil`: one "3" at 11px is 6.609375), when the embedded
    /// face covers every character, else `None` (measured by the text system, which falls back for the rest).
    fn natural_width(&self) -> Option<f32> {
        (self.face == Face::Mono && self.text.chars().all(mono_covers)).then(|| {
            let w = self.text.chars().count() as f32 * (self.size * MONO_ADVANCE + self.spacing);
            // The epsilon keeps a whole width whole against f32 noise (0.6 is not exact).
            (w * 64.0 - 1e-3).ceil() / 64.0
        })
    }

    pub(crate) fn run(&self, len: usize) -> TextRun {
        let mut font = gpui::font(self.face.family());
        font.weight = self.weight;
        if let Some(family) = self.fallback {
            font.fallbacks = Some(gpui::FontFallbacks::from_fonts(vec![family.to_owned()]));
        }
        if self.face == Face::SerifItalic {
            font.style = FontStyle::Italic;
        }
        TextRun {
            len,
            font,
            color: if hooks().is_some_and(|h| h.hidden) {
                transparent_black()
            } else {
                self.color
            },
            background_color: None,
            underline: None,
            strikethrough: None,
        }
    }

    fn layout_text(&self) -> gpui::Div {
        let mut text = div()
            .whitespace_nowrap()
            .text_size(px(self.size))
            .line_height(px(self.line_height))
            .font_family(self.face.family())
            .font_weight(self.weight)
            .text_color(transparent_black());
        if self.face == Face::SerifItalic {
            text = text.italic();
        }
        if let Some(family) = self.fallback {
            text.text_style().font_fallbacks =
                Some(gpui::FontFallbacks::from_fonts(vec![family.to_owned()]));
        }
        match self.natural_width() {
            Some(width) => text.flex_none().w(px(width)).h(px(self.line_height)),
            None => text.flex_none().child(self.text.clone()),
        }
    }
}

/// Whether a text `natural` wide fits the box it was laid out in, `laid_out` wide (before its edges snap:
/// `Window::laid_out_size`). Chromium decides text overflow in layout units, before any edge is painted: at a whole scale
/// both widths lie on the 1/64 px layout unit (the text's ceiled onto it, the box's floored), so they are compared there
/// exactly, by whole units (f32 noise below a unit never decides). At a fractional scale GPUI lays lengths out in whole
/// device px, so the box may be up to one device px off the web's: that much slack.
pub fn fits_laid_out(natural: f32, laid_out: f32, scale: f32) -> bool {
    if scale.fract() == 0.0 {
        let text =
            gpui::whole_layout_units(natural).unwrap_or_else(|| (f64::from(natural) * 64.0).ceil());
        let room = gpui::whole_layout_units(laid_out)
            .unwrap_or_else(|| (f64::from(laid_out) * 64.0).floor());
        text <= room
    } else {
        natural <= laid_out + 1.0 / scale
    }
}

/// The text to paint in its box: all of it, or (with an ellipsis) as many characters as fit before "…". `laid_out` is
/// the box's laid-out width at `scale` (before its edges snap), which Chromium decides overflow against
/// ([`fits_laid_out`]).
fn fitted(line: &Line, laid_out: f32, scale: f32) -> SharedString {
    let Some(natural) = line.natural_width() else {
        return line.text.clone();
    };
    if !line.ellipsis || fits_laid_out(natural, laid_out, scale) {
        return line.text.clone();
    }
    let width = laid_out;
    let advance = line.size * MONO_ADVANCE + line.spacing;
    let keep = ((width - advance) / advance).floor().max(0.0) as usize;
    let mut cut: String = line.text.chars().take(keep).collect();
    cut.push('…');
    cut.into()
}

/// An ellipsis line whose width is the text system's (it has a glyph the mono face lacks): all of it when it fits
/// `laid_out`, else as many characters as fit before "…".
fn cut_measured(line: &Line, laid_out: f32, window: &mut gpui::Window) -> SharedString {
    let width_of = |text: &str, window: &mut gpui::Window| -> f32 {
        let run = line.run(text.len());
        f32::from(
            window
                .text_system()
                .shape_line(text.to_owned().into(), px(line.size), &[run], None)
                .width,
        )
    };
    if width_of(&line.text, window) <= laid_out + 0.01 {
        return line.text.clone();
    }
    let chars: Vec<char> = line.text.chars().collect();
    let (mut lo, mut hi) = (0, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let candidate: String = chars[..mid].iter().chain(['…'].iter()).collect();
        if width_of(&candidate, window) <= laid_out + 0.01 {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let mut cut: String = chars[..lo].iter().collect();
    cut.push('…');
    cut.into()
}

/// The glyph painter's element: a canvas over the line's box (absolute, its full size) whose prepaint also gets the box's
/// laid-out width, before the edges snap (`Window::laid_out_size`): the width Chromium decides an ellipsis against.
struct LinePaint<T> {
    prepaint: Option<LinePrepaint<T>>,
    paint: Option<LinePainting<T>>,
}

/// [`LinePaint`]'s prepaint: the laid-out width in, the shaped glyphs out.
type LinePrepaint<T> = Box<dyn FnOnce(f32, &mut gpui::Window) -> T>;
/// [`LinePaint`]'s paint over the snapped bounds.
type LinePainting<T> = Box<dyn FnOnce(Bounds<Pixels>, T, &mut gpui::Window, &mut gpui::App)>;

impl<T: 'static> LinePaint<T> {
    fn new(
        prepaint: impl FnOnce(f32, &mut gpui::Window) -> T + 'static,
        paint: impl FnOnce(Bounds<Pixels>, T, &mut gpui::Window, &mut gpui::App) + 'static,
    ) -> Self {
        Self {
            prepaint: Some(Box::new(prepaint)),
            paint: Some(Box::new(paint)),
        }
    }
}

impl<T: 'static> IntoElement for LinePaint<T> {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl<T: 'static> gpui::Element for LinePaint<T> {
    type RequestLayoutState = gpui::LayoutId;
    type PrepaintState = Option<T>;

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) -> (gpui::LayoutId, gpui::LayoutId) {
        let mut style = gpui::Style {
            position: gpui::Position::Absolute,
            ..gpui::Style::default()
        };
        style.inset.top = px(0.0).into();
        style.inset.left = px(0.0).into();
        style.size.width = gpui::relative(1.0).into();
        style.size.height = gpui::relative(1.0).into();
        let id = window.request_layout(style, [], cx);
        (id, id)
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: Bounds<Pixels>,
        layout: &mut gpui::LayoutId,
        window: &mut gpui::Window,
        _cx: &mut gpui::App,
    ) -> Option<T> {
        let laid_out = f32::from(window.laid_out_size(*layout).width);
        self.prepaint.take().map(|f| f(laid_out, window))
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _layout: &mut gpui::LayoutId,
        prepaint: &mut Option<T>,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) {
        if let (Some(state), Some(f)) = (prepaint.take(), self.paint.take()) {
            f(bounds, state, window, cx);
        }
    }
}

impl Line {
    /// The glyph painter of a box whose web position is its laid-out origin plus `delta` (logical px).
    fn painter(&self, delta: (f32, f32)) -> impl IntoElement {
        let (a, d) = self.face.metrics();
        let (size, spacing) = (self.size, self.spacing);
        let baseline_in_box = chromium_baseline(self.face, self.size, self.line_height);
        let ascent = a * size;
        let advance = size * MONO_ADVANCE + spacing;
        let this = self.clone();
        #[cfg(feature = "probe")]
        let group = self.group;
        LinePaint::new(
            {
                move |laid_out: f32, window: &mut gpui::Window| {
                    let text = match (this.ellipsis, this.natural_width()) {
                        // A text the mono face does not cover (a fallback face's glyphs) is measured as shaped.
                        (true, None) => cut_measured(&this, laid_out, window),
                        _ => fitted(&this, laid_out, window.scale_factor()),
                    };
                    #[cfg(test)]
                    if let Some(id) = &this.probe_id {
                        SHOWN.with(|s| s.borrow_mut().insert(id.to_string(), text.to_string()));
                    }
                    // Letter-spaced text is shaped one character at a time; anything else in one run.
                    let pieces: Vec<(SharedString, TextRun)> = if this.spacing == 0.0 {
                        vec![(text.clone(), this.run(text.len()))]
                    } else {
                        text.chars()
                            .map(|c| (SharedString::from(c.to_string()), this.run(c.len_utf8())))
                            .collect()
                    };
                    let shaped = pieces
                        .iter()
                        .map(|(t, run)| {
                            window.text_system().shape_line(
                                t.clone(),
                                px(size),
                                std::slice::from_ref(run),
                                None,
                            )
                        })
                        .collect::<Vec<_>>();
                    (shaped, text)
                }
            },
            move |bounds, (shaped, text), window, cx| {
                // Only the probe reads the text; the shipping build paints the shaped glyphs.
                let _ = &text;
                // A line that draws nothing (an element at opacity 0) reports nothing.
                #[cfg(feature = "probe")]
                let probing = hooks().and_then(|h| h.report);
                #[cfg(feature = "probe")]
                if let Some(report) = probing
                    && window.painting_opacity() > 0.0
                {
                    let pen_x = f32::from(bounds.origin.x) + delta.0 + SKIA_PEN_DX;
                    let edges = char_edges(&shaped, &text, pen_x, advance, spacing);
                    report(
                        window,
                        &LineReport {
                            bounds,
                            text: &text,
                            group,
                            edges: &edges,
                        },
                    );
                }
                #[cfg(feature = "probe")]
                let _scope = probing.map(|_| ProbeScope::enter());
                let x = f32::from(bounds.origin.x) + delta.0;
                let top = f32::from(bounds.origin.y) + delta.1;
                // Chromium paints a line from its box's top rounded to a whole logical pixel.
                let baseline = top.round() + baseline_in_box;
                for (i, line) in shaped.iter().enumerate() {
                    let pen = point(
                        px(x + SKIA_PEN_DX + i as f32 * advance),
                        px(baseline - ascent),
                    );
                    // With a line height of ascent + descent, GPUI's baseline is the origin plus the ascent.
                    let _ = line.paint(
                        pen,
                        px(ascent + d * size),
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    );
                }
            },
        )
    }

    fn boxed(self, delta: (f32, f32)) -> gpui::Div {
        let painter = self.painter(delta);
        let mut boxed = div()
            .relative()
            .h(px(self.line_height))
            .child(self.layout_text())
            .child(painter);
        boxed = if self.ellipsis || self.clip {
            boxed.flex().min_w_0().flex_shrink(1.0).overflow_hidden()
        } else {
            boxed.flex_none()
        };
        if let Some(id) = self.probe_id {
            boxed = boxed.debug_selector(move || id.to_string());
        }
        boxed
    }

    /// The line at the web's position (`x`, `top`) in its parent (logical px, fractions kept), for a view that computes
    /// its lines' positions from the CSS (the message log). The parent must sit on a whole logical pixel; the line's box
    /// takes the whole pixel at or before the position, and its glyphs are painted from the position itself.
    pub fn exact(self, x: f32, top: f32) -> AnyElement {
        let (bx, by) = (x.floor(), top.floor());
        div()
            .absolute()
            .left(px(bx))
            .top(px(by))
            .child(self.boxed((x - bx, top - by)))
            .into_any_element()
    }
}

impl IntoElement for Line {
    type Element = AnyElement;

    fn into_element(self) -> Self::Element {
        self.boxed((0.0, 0.0)).into_any_element()
    }
}

/// A key in groups of four characters (`ABCD EFGH IJ`): whitespace and dashes (hyphen, en and em) are dropped first. Each group is one unit, so
/// a view that wraps them breaks between groups, never inside one.
pub fn groups_of_four(key: &str) -> Vec<String> {
    let chars: Vec<char> = key
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '-' | '–' | '—'))
        .collect();
    chars.chunks(4).map(|c| c.iter().collect()).collect()
}

/// A key as mono groups of four, one space apart, wrapping between groups (never inside one) at `line_height` apart.
pub fn grouped_key(key: &str, size: Pixels, line_height: f32, color: Hsla) -> gpui::Div {
    let gap = f32::from(size) * MONO_ADVANCE;
    div().flex().flex_wrap().gap_x(px(gap)).children(
        groups_of_four(key)
            .into_iter()
            .enumerate()
            .map(|(i, group)| {
                line(group, size, line_height, color).probe(format!("key-group-{i}"))
            }),
    )
}

/// Mono text broken into lines of at most `columns` characters the way Chromium breaks `white-space: pre-wrap;
/// overflow-wrap: anywhere`: at newlines, after spaces (a run of spaces hangs at the line's end), and inside a word that is
/// longer than a line, never inside a grapheme cluster. Each char counts one mono cell (ruling T1-a: the callers lay out
/// text the mono face covers); a text that may hold emoji or CJK wraps at its glyphs' widths ([`wrap`]).
pub fn wrap_mono(text: &str, columns: usize) -> Vec<String> {
    lines_of(text, wrap_mono_ranges(text, columns))
}

/// `wrap_mono`'s lines as char ranges of `text`: each the drawn chars (hanging spaces left out of the range, as
/// `wrap_mono` trims them), in order; a hard break ends a line and is not in any range.
pub fn wrap_mono_ranges(text: &str, columns: usize) -> Vec<std::ops::Range<usize>> {
    wrap_by(text, columns.max(1) as f32, |g| g.chars().count() as f32)
}

/// Mono `text` of `size` px broken into lines at most `width` px wide, as [`wrap_mono`] breaks it, each grapheme cluster
/// as wide as it is drawn ([`char_advance`]): an emoji or a CJK char takes its fallback glyph's width.
pub fn wrap(text: &str, size: Pixels, width: f32) -> Vec<String> {
    lines_of(text, wrap_ranges(text, size, width))
}

/// [`wrap`] to at most `max` lines: a longer text's last line is what is left of it, whole, for [`line`]'s own cut.
pub(crate) fn wrap_clamped(text: &str, size: Pixels, width: f32, max: usize) -> Vec<String> {
    let mut ranges = wrap_ranges(text, size, width);
    let rest = (ranges.len() > max).then(|| {
        let from = ranges[max - 1].start;
        ranges.truncate(max - 1);
        text.chars()
            .skip(from)
            .map(|c| if c == '\n' { ' ' } else { c })
            .collect()
    });
    let mut lines = lines_of(text, ranges);
    lines.extend(rest);
    lines
}

/// [`wrap`]'s lines as char ranges of `text` (as [`wrap_mono_ranges`] gives them). The one break rule of a paragraph:
/// what draws it ([`paragraph`]) and what maps its glyphs for selection both take their lines from here.
pub fn wrap_ranges(text: &str, size: Pixels, width: f32) -> Vec<std::ops::Range<usize>> {
    let size = f32::from(size);
    // Chromium's 0.01 px of slack, as [`columns`] allows it.
    wrap_by(text, width + 0.01, |g| char_advance(g, size))
}

/// The strings of `ranges` (char ranges of `text`).
fn lines_of(text: &str, ranges: Vec<std::ops::Range<usize>>) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    ranges
        .into_iter()
        .map(|r| chars[r].iter().collect())
        .collect()
}

/// The pre-wrap break rule over grapheme clusters, each `measure`d: a line holds clusters while their widths sum to at most
/// `limit`; it breaks after the last space before the first cluster that does not fit (spaces there hang), else before
/// that cluster, and always holds at least one cluster.
fn wrap_by(
    text: &str,
    limit: f32,
    mut measure: impl FnMut(&str) -> f32,
) -> Vec<std::ops::Range<usize>> {
    use unicode_segmentation::UnicodeSegmentation;
    let mut out = Vec::new();
    // The char offset of the current hard line in `text`.
    let mut base = 0;
    for hard in text.split('\n') {
        // Each cluster's first char (in the hard line), its width and whether it is a space.
        let mut clusters: Vec<(usize, f32, bool)> = Vec::new();
        let mut len = 0;
        for g in hard.graphemes(true) {
            clusters.push((len, measure(g), g == " "));
            len += g.chars().count();
        }
        if clusters.is_empty() {
            out.push(base..base);
            base += 1;
            continue;
        }
        let at = |i: usize| clusters.get(i).map_or(len, |c| c.0);
        let mut start = 0;
        while start < clusters.len() {
            // The first cluster that does not fit.
            let mut w = 0.0;
            let over = (start..clusters.len()).find(|&i| {
                w += clusters[i].1;
                w > limit
            });
            let Some(over) = over else {
                out.push(base + at(start)..base + len);
                break;
            };
            // The last break opportunity (after a space) inside the line, else a break mid-word.
            let mut end = over;
            if !clusters[over].2
                && let Some(space) = (start..over).rev().find(|&i| clusters[i].2)
            {
                end = space + 1;
            }
            let end = end.max(start + 1);
            // Spaces at the break hang: they stay on this line and do not start the next.
            let mut next = end;
            while next < clusters.len() && clusters[next].2 {
                next += 1;
            }
            let mut shown = end;
            while shown > start && clusters[shown - 1].2 {
                shown -= 1;
            }
            out.push(base + at(start)..base + at(shown));
            start = next;
        }
        base += len + 1;
    }
    out
}

/// How many mono characters of `size` fit in `width` (Chromium's advances are the font's 0.6 em).
pub fn columns(size: Pixels, width: f32) -> usize {
    ((width + 0.01) / (f32::from(size) * MONO_ADVANCE))
        .floor()
        .max(1.0) as usize
}

/// Mono `text` wrapped to `width` at its glyphs' widths ([`wrap`]), one [`Line`] per line, `line_height` apart.
pub fn paragraph(text: &str, size: Pixels, line_height: f32, color: Hsla, width: f32) -> Vec<Line> {
    let group = next_group();
    wrap(text, size, width)
        .into_iter()
        .map(|l| line(l, size, line_height, color).group(group))
        .collect()
}

/// A mono paragraph that wraps at the width its parent lays it out at, as a CSS block of text with no `max-width` does
/// (a settings row's hint in a `data-measure="full"` section): [`paragraph`] needs the width before layout, this one asks
/// the layout for it. Each line sits at its own fractional top (`k * line_height`), as [`Line::exact`] places it.
pub struct FlowParagraph {
    text: SharedString,
    size: Pixels,
    line_height: f32,
    color: Hsla,
    weight: FontWeight,
}

/// [`FlowParagraph`] of `text`.
pub fn flow_paragraph(
    text: impl Into<SharedString>,
    size: Pixels,
    line_height: f32,
    color: Hsla,
) -> FlowParagraph {
    FlowParagraph {
        text: text.into(),
        size,
        line_height,
        color,
        weight: font::WEIGHT_BODY,
    }
}

impl FlowParagraph {
    pub fn weight(mut self, weight: FontWeight) -> Self {
        self.weight = weight;
        self
    }
}

/// The lines [`FlowParagraph`] breaks `text` into at `width` (`None`: the max-content width, one line per hard line).
fn flow_lines(text: &str, size: Pixels, width: Option<f32>) -> Vec<String> {
    match width {
        Some(w) => wrap(text, size, w),
        None => text.split('\n').map(str::to_owned).collect(),
    }
}

/// A mono width of `chars` characters on Chromium's layout unit (as [`Line`]'s natural width).
pub fn mono_width(chars: usize, size: Pixels) -> f32 {
    let w = chars as f32 * f32::from(size) * MONO_ADVANCE;
    (w * 64.0 - 1e-3).ceil() / 64.0
}

/// The min-content (longest word) and max-content (longest hard line) widths of mono `text`, each cluster as wide as it is
/// drawn ([`text_advance`]), on Chromium's layout unit (as [`mono_width`]).
fn flow_extent(text: &str, size: Pixels) -> (f32, f32) {
    let widest = |parts: &mut dyn Iterator<Item = &str>| {
        let w = parts
            .map(|p| text_advance(p, f32::from(size)))
            .fold(0.0, f32::max);
        (w * 64.0 - 1e-3).ceil() / 64.0
    };
    (
        widest(&mut text.split([' ', '\n'])),
        widest(&mut text.split('\n')),
    )
}

impl IntoElement for FlowParagraph {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

/// The width a flow paragraph breaks its lines at: of the widths the layout measured it at, the one nearest the painted
/// (snapped) box, if the snap moved it by under a pixel; else the snapped box itself. Taffy measures a leaf more than once
/// (a basis, a min-content probe, the flexed size) and in no promised order, so the choice goes by the box that is
/// painted and not by which call came last.
pub fn wrap_width(measured: &[f32], snapped: f32) -> f32 {
    measured
        .iter()
        .copied()
        .filter(|w| (w - snapped).abs() < 1.0)
        .min_by(|a, b| (a - snapped).abs().total_cmp(&(b - snapped).abs()))
        .unwrap_or(snapped)
}

impl gpui::Element for FlowParagraph {
    /// Every width the layout was given to measure the paragraph at (the flexed sizes, before the layout snap), in the
    /// order of the calls: [`wrap_width`] picks the one that belongs to the painted box.
    type RequestLayoutState = std::rc::Rc<std::cell::RefCell<Vec<f32>>>;
    type PrepaintState = Option<AnyElement>;

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut gpui::Window,
        _cx: &mut gpui::App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        let (text, size, lh) = (self.text.clone(), self.size, self.line_height);
        let sized = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let sized_by_layout = sized.clone();
        let layout_id = window.request_measured_layout(
            gpui::Style::default(),
            move |known, available, _window, _cx| {
                if let Some(w) = known.width {
                    let mut seen = sized_by_layout.borrow_mut();
                    if !seen.contains(&f32::from(w)) {
                        seen.push(f32::from(w));
                    }
                }
                // CSS sizing of a block of text: its min-content width is its longest word, its max-content width its
                // longest hard line, and in a definite space it fits: min(max-content, max(min-content, available)).
                let (min, max) = flow_extent(&text, size);
                let width = known.width.map(f32::from).unwrap_or(match available.width {
                    gpui::AvailableSpace::Definite(w) => max.min(min.max(f32::from(w))),
                    gpui::AvailableSpace::MinContent => min,
                    gpui::AvailableSpace::MaxContent => max,
                });
                let lines = flow_lines(&text, size, Some(width));
                gpui::Size {
                    width: px(width),
                    height: px(lines.len() as f32 * lh),
                }
            },
        );
        (layout_id, sized)
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        sized: &mut Self::RequestLayoutState,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) -> Self::PrepaintState {
        let lh = self.line_height;
        // The lines break at the width the layout gave the paragraph, not at its snapped box: snapping the box between whole
        // pixels can take most of a pixel off a width that was a column's worth exactly (a hint of 337.5px that is 45
        // columns wide, snapped to 337), and the paragraph would break one word early where the height it was measured at
        // (and the web, which keeps layout units) did not.
        let wrap_at = wrap_width(&sized.borrow(), f32::from(bounds.size.width));
        let lines = flow_lines(&self.text, self.size, Some(wrap_at));
        let group = next_group();
        let mut block = div()
            .relative()
            .w(bounds.size.width)
            .h(bounds.size.height)
            .children(lines.into_iter().enumerate().map(|(k, l)| {
                line(l, self.size, lh, self.color)
                    .weight(self.weight)
                    .group(group)
                    .exact(0.0, k as f32 * lh)
            }))
            .into_any_element();
        block.prepaint_as_root(
            bounds.origin,
            bounds.size.map(gpui::AvailableSpace::Definite),
            window,
            cx,
        );
        Some(block)
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) {
        if let Some(block) = prepaint {
            block.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokens::color::FG;

    /// The last line of a cut text is the rest as written: the spaces its breaks hung are not lost.
    #[test]
    fn a_clamped_texts_last_line_keeps_its_spaces() {
        let lines = super::wrap_clamped("one two three\nfour", crate::tokens::text::SM, 30.0, 2);
        assert_eq!(lines, ["one", "two three four"]);
    }

    /// Test advances: a char the mono face lacks takes two mono cells, any other one.
    struct Wide;

    impl Advances for Wide {
        fn offsets(&self, line: &Line) -> Option<std::sync::Arc<[f32]>> {
            let adv = line.size * MONO_ADVANCE;
            let mut x = 0.0;
            let mut out = vec![0.0];
            for c in line.text.chars() {
                x += if mono_covers(c) { adv } else { 2.0 * adv };
                out.push(x);
            }
            Some(out.into())
        }
    }

    #[test]
    fn all_mono_text_needs_no_shaping() {
        with_advances(std::rc::Rc::new(Wide), || {
            assert_eq!(run_offsets(&line("hello", px(14.0), 20.0, FG)), None);
        });
    }

    #[test]
    fn right_to_left_text_keeps_the_mono_arithmetic() {
        with_advances(std::rc::Rc::new(Wide), || {
            for text in ["say שלום now", "say مرحبا now", "שלום", "مرحبا"] {
                assert_eq!(run_offsets(&line(text, px(14.0), 20.0, FG)), None, "{text}");
            }
            // An emoji beside them still is shaped when no RTL letter is in the line.
            assert!(run_offsets(&line("say 👍 now", px(14.0), 20.0, FG)).is_some());
        });
    }

    #[test]
    fn a_line_with_a_fallback_glyph_is_shaped() {
        let offsets = with_advances(std::rc::Rc::new(Wide), || {
            run_offsets(&line("a👍b", px(10.0), 20.0, FG))
        })
        .expect("shaped");
        assert_eq!(&*offsets, &[0.0, 6.0, 18.0, 24.0]);
        // Nothing installed: the arithmetic path.
        assert_eq!(run_offsets(&line("a👍b", px(10.0), 20.0, FG)), None);
    }

    /// The app's advances follow the shaped line: an emoji (twice a mono cell in GPUI's test text system) moves every
    /// boundary after it, and the cache answers a second ask with the same offsets.
    #[gpui::test]
    fn shaped_advances_follow_the_shaped_line(cx: &mut gpui::TestAppContext) {
        let ts = cx.update(|cx| cx.text_system().clone());
        let shaped = ShapedAdvances::new(ts);
        let l = line("a😀b", px(10.0), 20.0, FG);
        let offsets = shaped.offsets(&l).expect("shaped");
        assert_eq!(offsets.len(), 4);
        assert_eq!(offsets[0], 0.0);
        assert!(
            offsets[2] - offsets[1] > offsets[1] - offsets[0],
            "{offsets:?}"
        );
        assert!(std::sync::Arc::ptr_eq(
            &offsets,
            &shaped.offsets(&l).unwrap()
        ));
    }

    /// The shipping build (no `probe` feature) does no probe work in a line's painter: its scope is no state at all, no line
    /// ever paints "under" one, and the hooks have no room for a report (a function pointer would make them bigger).
    #[cfg(not(feature = "probe"))]
    #[test]
    fn the_shipping_painter_does_no_probe_work() {
        assert_eq!(std::mem::size_of::<ProbeScope>(), 0);
        assert!(!painting_a_line());
        assert_eq!(
            std::mem::size_of::<Hooks>(),
            std::mem::size_of::<(Option<&'static str>, bool)>()
        );
    }

    /// The corpus' lines are the ranges' substrings: the drawn lines and a map built from the ranges share one break rule.
    #[test]
    fn wrap_mono_ranges_rebuild_wrap_mono() {
        let long = "x".repeat(23);
        let corpus = [
            "one two three four five\nsecond  hard line",
            "a  b  c  d  e  f  g  h",
            "double  space  at  a  break  here",
            long.as_str(),
            "a\n\nb\n",
            "",
            "   ",
            "ab   \ncd",
            "emoji \u{1F469}\u{200D}\u{1F4BB} and \u{1F1F8}\u{1F1EA} flag here",
        ];
        for text in corpus {
            let chars: Vec<char> = text.chars().collect();
            for columns in [1, 2, 3, 5, 8, 13, 80] {
                let ranges = wrap_mono_ranges(text, columns);
                let lines = wrap_mono(text, columns);
                assert_eq!(ranges.len(), lines.len(), "{text:?} at {columns}");
                for (r, l) in ranges.iter().zip(&lines) {
                    assert_eq!(&chars[r.clone()].iter().collect::<String>(), l);
                    assert!(!chars[r.clone()].contains(&'\n'));
                }
                assert!(ranges.windows(2).all(|w| w[0].end <= w[1].start));
            }
        }
        // Hanging spaces are outside the range, and a hard break is between two ranges.
        assert_eq!(wrap_mono_ranges("ab  cd", 3), [0..2, 4..6]);
        assert_eq!(wrap_mono_ranges("a\nb", 9), [0..1, 2..3]);
    }

    /// A hint of 45 columns at 12.5px is 337.5px wide: laid out at that width it is one line, and the box the layout snap paints
    /// (337px) must not break it, whichever order the measure calls came in.
    #[test]
    fn a_snapped_box_wraps_at_the_width_it_was_measured_at() {
        let text = "The Bot joins this channel and can post here.";
        assert_eq!(text.chars().count(), 45);
        let lines = |w: f32| flow_lines(text, px(12.5), Some(w)).len();
        assert_eq!(lines(337.0), 2);
        assert_eq!(lines(wrap_width(&[337.5], 337.0)), 1);
        // The final width first or last, with a min-content probe and the basis among them.
        assert_eq!(wrap_width(&[337.5, 52.5, 340.0], 337.0), 337.5);
        assert_eq!(wrap_width(&[52.5, 340.0, 337.5], 337.0), 337.5);
        // Two widths within a pixel: the nearer to the painted box.
        assert_eq!(wrap_width(&[337.9, 337.5], 338.0), 337.9);
        // Nothing measured near the box, or nothing measured: the box.
        assert_eq!(wrap_width(&[52.5], 337.0), 337.0);
        assert_eq!(wrap_width(&[], 337.0), 337.0);
    }

    /// A flow paragraph breaks where a fixed-width one would at the same width, and lays out on one line per hard line when
    /// it is not constrained.
    #[test]
    fn a_flow_paragraph_breaks_at_its_laid_out_width() {
        let text = "Connect the music provider so the Bot can play from it in voice channels";
        let at = |w: f32| flow_lines(text, px(11.0), Some(w));
        assert_eq!(at(396.0), wrap_mono(text, columns(px(11.0), 396.0)));
        assert_eq!(at(800.0).len(), 1);
        assert!(at(200.0).len() > 2);
        assert_eq!(flow_lines("a\nb c", px(11.0), None), ["a", "b c"]);
    }

    /// Shrunk in a flex row, a flow paragraph stops at its longest word (CSS min-content): the channel editor's "private
    /// channel" label is 52.5px ("private") at 12.5px, its max-content one line of 15 characters.
    #[test]
    fn a_flow_paragraph_shrinks_to_its_longest_word() {
        assert_eq!(flow_extent("private channel", px(12.5)), (52.5, 112.5));
        assert_eq!(
            flow_lines("private channel", px(12.5), Some(52.5)),
            ["private", "channel"]
        );
    }

    #[test]
    fn baselines_match_the_measured_web_lines() {
        assert_eq!(chromium_baseline(Face::Mono, 13.0, 20.15), 14.0);
        assert_eq!(chromium_baseline(Face::Mono, 10.5, 15.75), 11.0);
        assert_eq!(chromium_baseline(Face::Mono, 12.0, 15.6), 11.0);
    }

    #[test]
    fn coverage_is_the_embedded_face() {
        assert!(mono_covers('a') && mono_covers('…') && mono_covers('›') && mono_covers('ö'));
        assert!(!mono_covers('↵'));
    }

    /// Review I2: "general" at 13px is 54.609375 wide. Laid out at x 100.5 in a box of exactly that width, its edges snap
    /// to 101 and 155 (54 painted): it still fits its laid-out box, so no "…". A box really narrower than the text cuts it.
    #[test]
    fn a_line_within_the_snap_slack_keeps_its_text() {
        let general = line("general", px(13.0), 20.0, gpui::black()).ellipsis();
        // The decision is on the laid-out width (54.609375), whatever the box paints (54).
        assert_eq!(fitted(&general, 54.609375, 2.0).as_ref(), "general");
        let cut = fitted(&general, 50.0, 2.0);
        assert!(cut.ends_with('…'), "{cut}");
        // A fractional scale keeps device-pixel lengths: one device pixel of slack.
        assert_eq!(fitted(&general, 54.0, 1.5).as_ref(), "general");
        assert!(fitted(&general, 53.5, 1.5).ends_with('…'));
    }

    /// Task 28 (T6c re-review, I2's tolerance): a text that overflows its laid-out box by less than a pixel shows "…", as
    /// the web's does; the fit is decided in layout units, exactly. f32 noise under a layout unit does not decide.
    #[test]
    fn a_line_overflowing_by_under_a_pixel_is_cut_as_chromium_cuts_it() {
        let general = line("general", px(13.0), 20.0, gpui::black()).ellipsis();
        for laid_out in [54.0, 54.09375, 54.59375] {
            let cut = fitted(&general, laid_out, 2.0);
            assert!(cut.ends_with('…'), "{laid_out}: {cut}");
        }
        assert!(fits_laid_out(54.609375, 54.609375, 2.0));
        assert!(
            fits_laid_out(54.609375 + 1e-5, 54.609375 - 1e-5, 2.0),
            "f32 noise"
        );
        assert!(
            !fits_laid_out(54.625, 54.609375, 2.0),
            "one layout unit over"
        );
        assert!(fits_laid_out(54.609375, 54.609375, 1.0));
        assert!(!fits_laid_out(54.609375, 54.59375, 1.0));
        // Review L m5: a flex-distributed box off the unit (54.608 px, 3494.9 units) is floored onto it (3494), as
        // Chromium's LayoutUnit is, so "general" (3495 units) does not fit; a text off the unit is ceiled.
        assert!(!fits_laid_out(54.609375, 54.608, 2.0));
        assert!(!fits_laid_out(54.5940, 54.59375, 2.0));
    }

    #[test]
    fn line_heights_are_layout_units() {
        assert_eq!(line_height(px(13.0), 1.55), 20.140625);
        assert_eq!(line_height(px(12.5), 1.5), 18.75);
    }

    /// Review minor 5: every kind of whitespace and the dashes people paste a key with are dropped.
    #[test]
    fn groups_of_four_drops_all_whitespace_and_dashes() {
        assert_eq!(
            groups_of_four("AB\tCD\u{a0}EF\nGH–IJ—KL-MN"),
            ["ABCD", "EFGH", "IJKL", "MN"]
        );
    }

    /// A text the mono face lacks glyphs for (the shrug) is cut with a real "…" when its box is too narrow, as mono text
    /// is: it was clipped mid-glyph.
    #[gpui::test]
    fn a_non_mono_line_is_cut_with_an_ellipsis(cx: &mut gpui::TestAppContext) {
        use gpui::{Context, Render, Window};

        struct Host(f32);
        impl Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().w(px(self.0)).flex().child(
                    line(
                        "Appends ¯\\_(ツ)_/¯ to your message",
                        px(11.0),
                        15.0,
                        gpui::black(),
                    )
                    .ellipsis()
                    .probe("shrug-line"),
                )
            }
        }
        cx.update(|cx| cx.set_reduce_motion(true));
        for (width, cut) in [(120.0, true), (600.0, false)] {
            let (_, vcx) = cx.add_window_view(|_, _| Host(width));
            vcx.run_until_parked();
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            let shown = SHOWN.with(|s| s.borrow().get("shrug-line").cloned().unwrap());
            assert_eq!(shown.ends_with('…'), cut, "{width}px: {shown}");
            if !cut {
                assert!(shown.ends_with("message"), "{shown}");
            }
        }
    }

    #[test]
    fn groups_of_four_splits_and_ignores_separators() {
        assert_eq!(groups_of_four("ABCD-EFGH IJ"), ["ABCD", "EFGH", "IJ"]);
        assert_eq!(groups_of_four("abcdefgh"), ["abcd", "efgh"]);
        assert!(groups_of_four(" - ").is_empty());
    }

    /// A key wraps between its groups: at a width for two groups, 12 characters make three lines of one or two whole
    /// groups, never a group split.
    #[gpui::test]
    fn a_grouped_key_wraps_at_group_boundaries(cx: &mut gpui::TestAppContext) {
        use gpui::{Context, Render, Window};

        struct Host;
        impl Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                // Two groups and a gap are 9 characters of 13px mono: 70.2px; give it 80.
                div().w(px(80.0)).child(grouped_key(
                    "ABCD-EFGH-IJKL-MN",
                    px(13.0),
                    20.0,
                    gpui::black(),
                ))
            }
        }
        cx.update(|cx| cx.set_reduce_motion(true));
        let (_, vcx) = cx.add_window_view(|_, _| Host);
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        const IDS: [&str; 4] = ["key-group-0", "key-group-1", "key-group-2", "key-group-3"];
        let mut at = |i: usize| vcx.debug_bounds(IDS[i]).expect("group");
        let ys: Vec<f32> = (0..4).map(|i| f32::from(at(i).origin.y)).collect();
        assert_eq!(ys[0], ys[1], "two groups share the first line");
        assert!(ys[2] > ys[1], "the third group wraps whole");
        assert_eq!(ys[2], ys[3]);
        assert!((f32::from(at(0).size.width) - 4.0 * 13.0 * MONO_ADVANCE).abs() < 1.0);
        assert!((f32::from(at(3).size.width) - 2.0 * 13.0 * MONO_ADVANCE).abs() < 1.0);
    }

    /// A cluster the mono face covers is a mono cell a char; any other is as the installed advances shape it, two mono cells
    /// a char with nothing installed.
    #[test]
    fn char_advance_measures_a_cluster_as_drawn() {
        assert_eq!(char_advance("a", 10.0), 6.0);
        assert_eq!(char_advance("\u{65E5}", 10.0), 12.0);
        assert_eq!(char_advance("\u{1F44D}\u{1F3FD}", 10.0), 24.0);
        with_advances(std::rc::Rc::new(Wide), || {
            assert_eq!(char_advance("a", 10.0), 6.0);
            assert_eq!(char_advance("\u{1F44D}", 10.0), 12.0);
        });
        assert_eq!(text_advance("ab\u{65E5}", 10.0), 24.0);
    }

    /// A paragraph breaks at its glyphs' widths, never inside a cluster: three CJK chars (12px each at 10px) and "ab" do
    /// not fit 50px, where the mono count (6 cells of 8) would put them on one line.
    #[test]
    fn wrap_breaks_at_glyph_widths_and_keeps_clusters_whole() {
        let text = "\u{65E5}\u{65E5}\u{65E5} ab";
        assert_eq!(wrap_mono(text, columns(px(10.0), 50.0)).len(), 1);
        with_advances(std::rc::Rc::new(Wide), || {
            assert_eq!(
                wrap(text, px(10.0), 50.0),
                ["\u{65E5}\u{65E5}\u{65E5}", "ab"]
            );
            assert_eq!(wrap_ranges(text, px(10.0), 50.0), [0..3, 4..6]);
            // Narrower than one emoji: each cluster whole on a line of its own.
            assert_eq!(
                wrap_ranges("\u{1F44D}\u{1F3FD}\u{1F44D}\u{1F3FD}", px(10.0), 1.0),
                [0..2, 2..4]
            );
        });
        // Text the mono face covers breaks as the mono count does.
        for w in [30.0, 47.9, 48.0, 78.0, 200.0] {
            let s = "one two three four";
            assert_eq!(
                wrap(s, px(10.0), w),
                wrap_mono(s, columns(px(10.0), w)),
                "{w}"
            );
        }
    }

    #[test]
    fn wrapping_follows_pre_wrap() {
        assert_eq!(wrap_mono("one two three", 6), ["one", "two", "three"]);
        assert_eq!(wrap_mono("one two three", 7), ["one two", "three"]);
        assert_eq!(wrap_mono("abcdefghij", 4), ["abcd", "efgh", "ij"]);
        assert_eq!(wrap_mono("a\n\nb", 4), ["a", "", "b"]);
        assert_eq!(wrap_mono("fits exactly", 12), ["fits exactly"]);
    }
}
