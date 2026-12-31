//! The test-only automation interface (cargo feature `automation`, never in a release build).
//!
//! Playwright cannot drive GPUI, so `dilla-desktop --automation --instance <path>` runs the real main
//! window headless (GPUI's test platform with the real wgpu renderer) and serves a line protocol on
//! stdin/stdout. `dilla-parity`'s `Driver` is the client; each reply is exactly one line.
//!
//! ```text
//! element <id>            -> ok <x> <y> <w> <h> | none         (logical pixels, window coordinates)
//! click <id>              -> ok | err <why>                     (left click at the element's centre)
//! click-at <x> <y>        -> ok | err <why>                     (left click at a point, logical px: a control without an
//!                                                                id, placed by its accessibility bounds)
//! hover <id>              -> ok | err <why>                     (the pointer moves to the element's centre)
//! type <id> <hex>         -> ok | err <why>                     (click to focus, then the UTF-8 text typed; id `-`: no click)
//! key <chord>             -> ok | err <why>                     (one keystroke to the focused element: enter, tab, shift-tab,
//!                                                                escape, up, ctrl-k, ctrl-shift-m, ... see `spec::validate_chord`)
//! focused                 -> ok <id> | ok - | none              (the id of the focused element: see `focus_probe`; `-`: an
//!                                                                unregistered element holds the focus)
//! rest                    -> ok                                 (pointer to the window's corner, focus cleared: the web shooter's
//!                                                                last move before its frame)
//! pointer                 -> ok <x> <y>                         (the pointer's position, logical px)
//! advance <ms>            -> ok | err <why>                     (the session's clock moves on `ms` (at most a minute): its timers, a
//!                                                                tooltip's show delay say, run; the session has no real time)
//! scroll <id> <dy>        -> ok | err <why>                    (a wheel step of `dy` logical px over the element's centre)
//! wait-idle               -> ok <frames> | err not idle         (frames drawn until nothing on screen changed twice running;
//!                                                                60 frames without that is an error)
//! text-bounds             -> ok <json>                          (every painted text line as `[x, y, w, h, group, "text"]`,
//!                                                                logical pixels, the text as drawn after any ellipsis cut;
//!                                                                the wrapped lines of one paragraph share a group)
//! platform-labels         -> ok <json>                          (`[[linux form, this platform's form], ...]` of every label that
//!                                                                reads differently here, from `crate::key_labels`; `[]` on Linux)
//! elements                -> ok [<id> <x> <y> <w> <h>[;...]]     (every tracked element of the latest frame, sorted by id)
//! traffic-lights          -> ok <x> <y> <w> <h>                 (where macOS draws the workspace window's traffic lights,
//!                                                                logical px: `crate::MAC_TRAFFIC_LIGHTS`)
//! fixture                 -> ok <fixture line> | none           (what the screen was drawn from: `ScreenFixture::fixture_line`)
//! a11y                    -> ok <json> | none                   (the accessibility tree a screen reader gets: see `a11y_json`;
//!                                                                the first call switches accessibility on, as a reader does)
//! log                     -> ok [<entry>[;<entry>]...]          (the harness view's received events; see `--harness`)
//! screenshot <path>       -> ok <width> <height>                (PNG of the rendered frame, device pixels)
//! connection <status>     -> ok | err <why>                     (a fixture's shell takes the gateway status `reconnecting` (the
//!                                                                link dropped: the banner "Offline. Reconnecting…"),
//!                                                                `connecting` or `online`: the `offline` step's GPUI side)
//! overlay-support <which> -> ok | err <why>                     (Settings › Voice's view of the overlay's support: `available`,
//!                                                                `no-layer-shell` or `no-x11`)
//! overlay-sim <what>      -> ok | err <why>                     (the overlay's view, scripted, in a plain window the session
//!                                                                follows: `two`, `long`, `ten`, `fade` or `two-bottom-right`,
//!                                                                `screens::overlay::simulate`)
//! picture-sim <what> [arg] -> ok | err <why>                    (the picture rows: `source` gives the next Change a generated
//!                                                                landscape, `answer <ok|failed|forbidden|offline|limit|large>`
//!                                                                what a save or a removal answers, `crop` -> ok <x> <y> <side>
//!                                                                <zoom tenths> the open dialog's square:
//!                                                                `screens::picture_flow::simulate`)
//! share-sim <state>       -> ok | err <why>                     (the share dialog, or its system-picks form, in a fixed
//!                                                                state: `screens::share_picker::simulate`)
//! sound-sim <what>        -> ok | err <why>                     (the soundboard: `open` the picker, `hover-<n>` it with tile
//!                                                                n under the pointer, `add` a file in the add dialog, `trim`
//!                                                                its selection, `menu` or `edit`, `edit-<state>` for
//!                                                                the tile menu and the edit dialog:
//!                                                                `screens::soundboard::simulate`)
//! emoji-sim pick          -> ok | err <why>                     (the open server settings' Emoji section adds a generated
//!                                                                128 px PNG, `cheers.png`: its add dialog opens on it,
//!                                                                `screens::server_settings::simulate_emoji_pick`)
//! quit-dialog <state>    -> ok <dialog> | err <why>            (asks to quit with one guard in `active-call`,
//!                                                                `unsent-draft` or `not-responding`: the quit dialog
//!                                                                over the screen, `native::quit::show_state`)
//! quit                    -> ok, then the process exits
//! ```
//!
//! Element ids are GPUI element ids: [`crate::tracked`] gives an element its id and a probe that reports
//! its painted bounds. Every line of text the views set through [`crate::text`] reports its visible line box to
//! `text-bounds`, which the parity tests turn into the chrome gate's text mask (`parity::text_mask`). The scale
//! factor of the capture is fixed by GPUI's headless platform (2.0); a reference image at another scale does not
//! compare (`ParityFailure::Scale`).
//!
//! `--instance <path>`: a directory is the app's data root (the instance list and the stores), opened with an
//! in-memory keychain so a test never touches the OS keychain; a `.json` file is a screen fixture
//! ([`crate::fixture`], `dilla_client::testing::spec`), drawn without a network. `--shot <path>` is the reference's
//! sidecar (`<state>.shot.json`): the ids and the time shift the web shooter recorded.
//!
//! Test controls, read from the environment at launch: `DILLA_AUTOMATION_FALLBACK_FONT` (every line asks for a missing
//! family), `DILLA_AUTOMATION_HIDE_TEXT` (every line transparent), `DILLA_AUTOMATION_TEXT_SYSTEM=noop` (GPUI's
//! `NoopTextSystem` instead of the platform's: no glyph is drawn, the glyph test's negative control, which is what a macOS
//! build without gpui-pre-platform's `font-kit` got) and `DILLA_AUTOMATION_WINDOW_CONTROLS` (a shell fixture draws the
//! shipping window's title bar, as the real window does: the macOS traffic-light clearance test).
//!
//! `--harness`: no app at all, a small view of the harness's own (see [`HarnessView`]) that the harness tests drive to
//! prove the interface itself: two focusable fields that log the keys they receive, a hover box and a scroll box.

#[cfg(not(debug_assertions))]
compile_error!(
    "the `automation` feature is test-only and must not be built without debug assertions: it never goes into a release build"
);

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{BufRead, Write};

use dilla_client::testing::spec;
use gpui::{
    AnyWindowHandle, App, Bounds, Context, FocusHandle, HeadlessAppContext, IntoElement, Keystroke,
    Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels,
    PlatformInput, Point, Render, ScrollDelta, ScrollEvent, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, Window, WindowId, canvas, div, point, prelude::*, px,
};

use dilla_desktop_ui::tokens::color;

/// Set, every line of text asks for a family no embedded font answers to (the parity test's fallback-font control).
pub const FALLBACK_FONT_VAR: &str = "DILLA_AUTOMATION_FALLBACK_FONT";

/// Set, every line of text is painted transparent: the frame shows exactly the pixels the glyphs cover when it is
/// compared with the normal one (the text mask's control).
pub const HIDE_TEXT_VAR: &str = "DILLA_AUTOMATION_HIDE_TEXT";

/// Set to `noop`, the session draws with GPUI's `NoopTextSystem` (no glyph at all): the glyph test's negative control.
pub const TEXT_SYSTEM_VAR: &str = "DILLA_AUTOMATION_TEXT_SYSTEM";
/// A date (`2026-12-24`): the session draws the seasonal effects as on that day. This module exists only with the
/// `automation` feature, so no other build reads it.
pub const EFFECTS_VAR: &str = "DILLA_AUTOMATION_EFFECTS";
/// Set (with [`EFFECTS_VAR`]), the session draws the season although it holds motion reduced: only a test that needs the
/// layer opts in. A pinned date alone keeps the session's motion, so a seasonal golden gets no random snow.
pub const EFFECTS_MOTION_VAR: &str = "DILLA_AUTOMATION_EFFECTS_MOTION";

/// Set, a shell fixture draws the shipping window's title bar (`ShellView::with_controls`): on macOS the bar's inset for
/// the traffic lights, which a fixture otherwise leaves out to match the web's frame.
pub const WINDOW_CONTROLS_VAR: &str = "DILLA_AUTOMATION_WINDOW_CONTROLS";

/// Whether a shell fixture draws the shipping window's title bar ([`WINDOW_CONTROLS_VAR`]).
pub fn fixture_window_controls() -> bool {
    std::env::var_os(WINDOW_CONTROLS_VAR).is_some()
}

/// Marks a binary as an automation build. The release-build test greps for it.
pub const AUTOMATION_MARKER: &str = "dilla-automation-interface/1";

/// The painted bounds of every probed element in the latest frame, by window and probe id. A probe id such as
/// `topbar-search-field` is painted by every window that draws a title bar, so the registry is kept per window, and per
/// thread ([`BOUNDS`]): a [`WindowId`] only numbers the windows of one app, and parallel tests each own an app.
type BoundsMap = HashMap<(WindowId, &'static str), Bounds<Pixels>>;

thread_local! {
    /// The painted bounds of every probed element in the latest frame. GPUI paints on the thread that drives its app
    /// (a test's, or the session's), so each app's windows have this thread's registry to themselves: tests running
    /// in parallel threads never read each other's paints (a process-global map keyed by id alone let one test's
    /// title bar overwrite the bounds another was about to assert on).
    static BOUNDS: RefCell<BoundsMap> = RefCell::new(HashMap::new());
    /// The visible line boxes of every text line painted in the latest frame, by window: kept per thread and window
    /// for the same reason as [`BOUNDS`].
    static TEXT: RefCell<Vec<(WindowId, Recorded)>> = const { RefCell::new(Vec::new()) };
    /// The boxes of the opaque quads painted in the latest frame, by window, each with the paint-order number it was
    /// painted at ([`SEQ`]): a text line painted earlier that they cover does not show.
    static OCCLUDERS: RefCell<Vec<(WindowId, Cover, u64)>> = const { RefCell::new(Vec::new()) };
    /// The paint-order counter of text lines and opaque quads in the latest frame.
    static SEQ: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// The focus handles of the elements that registered one through [`focus_probe`], by element id, in the latest
    /// frame. GPUI draws on the thread that drives the session, so the registry is that thread's.
    static FOCUS: RefCell<Vec<(&'static str, FocusHandle)>> = const { RefCell::new(Vec::new()) };
    /// Every hand-over of the app's client from one window to another ([`handed_over`]), oldest first.
    static HANDOVERS: RefCell<Vec<(AnyWindowHandle, AnyWindowHandle)>> = const { RefCell::new(Vec::new()) };
}

/// Records that the window `from` handed its client to the window `to` and closes (the compact start or authentication
/// window opening the workspace window, Task 8's window shapes): a session driving `from` follows to `to`.
pub fn handed_over(from: AnyWindowHandle, to: AnyWindowHandle) {
    HANDOVERS.with(|h| h.borrow_mut().push((from, to)));
}

/// The window the client of `window` ended up in, through every hand-over since: `window` itself when it handed
/// nothing over.
pub fn followed(window: AnyWindowHandle) -> AnyWindowHandle {
    HANDOVERS.with(|h| {
        h.borrow().iter().fold(
            window,
            |now, (from, to)| if *from == now { *to } else { now },
        )
    })
}

fn with_bounds<R>(f: impl FnOnce(&mut BoundsMap) -> R) -> R {
    BOUNDS.with(|map| f(&mut map.borrow_mut()))
}

/// The bounds the probe `id` recorded in `window` when it last painted: what the driver's `element` answers, for an
/// in-process test. Only that window's own paints are read, so tests running in parallel never see each other's.
pub fn probed(window: WindowId, id: &str) -> Option<Bounds<Pixels>> {
    with_bounds(|map| {
        map.iter()
            .find(|((w, probe), _)| *w == window && *probe == id)
            .map(|(_, b)| *b)
    })
}

/// In-process tests: forgets what `window`'s probes recorded, so a probe that is not painted again reads `None` (an
/// element that went away, such as the season button on 7 January, Jonas 2026-12-23).
pub fn forget_probes(window: WindowId) {
    with_bounds(|map| map.retain(|(w, _), _| *w != window));
}

/// An invisible overlay that records the bounds of its parent under `id` each time it paints.
pub fn bounds_probe(id: &'static str) -> impl gpui::IntoElement {
    canvas(
        move |bounds, window, _cx| {
            let window_id = window.window_handle().window_id();
            with_bounds(|map| {
                map.insert((window_id, id), bounds);
            })
        },
        |_, (), _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// An invisible overlay that records `handle` under `id` each time it paints, so `focused` can answer with `id` while
/// `handle` holds the focus. Use it through [`crate::tracked_focus`] on the element that owns the handle.
pub fn focus_probe(id: &'static str, handle: &FocusHandle) -> impl gpui::IntoElement {
    let handle = handle.clone();
    canvas(
        move |_, _window, _cx| {
            FOCUS.with(|f| f.borrow_mut().push((id, handle.clone())));
        },
        |_, (), _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// One line of text a frame painted: the part of its box inside the clip, the string as drawn and its group.
#[derive(Clone, Debug, PartialEq)]
pub struct TextLine {
    pub bounds: Bounds<Pixels>,
    pub text: String,
    /// The lines one wrapped text drew share a group; a line of its own has one no other line has.
    pub group: u64,
}

/// One glyph of a recorded row: its bytes in the row's text and the x its advance spans in the window.
#[derive(Clone, Copy, Debug)]
struct GlyphBox {
    start: usize,
    end: usize,
    x0: f32,
    x1: f32,
}

/// A row of text (or, with no glyphs, a box only the text mask wants) as a frame painted it.
#[derive(Clone)]
struct Recorded {
    text: String,
    glyphs: Vec<GlyphBox>,
    /// The row's whole box, before any clip.
    bounds: Bounds<Pixels>,
    /// The clip the row was painted under.
    clip: Bounds<Pixels>,
    group: u64,
    /// Where in the frame's paint order the row was painted.
    seq: u64,
}

fn next_seq() -> u64 {
    SEQ.with(|s| {
        s.set(s.get() + 1);
        s.get()
    })
}

/// Records a row of `text` painted in the box (`x`..`x_end`, `y`, `height`) with `glyphs`, under the current clip.
fn record_row(
    window: &Window,
    text: &str,
    glyphs: Vec<GlyphBox>,
    bounds: Bounds<Pixels>,
    group: u64,
) {
    let id = window.window_handle().window_id();
    let group = if group == 0 {
        dilla_desktop_ui::text::next_group()
    } else {
        group
    };
    let row = Recorded {
        text: text.to_owned(),
        glyphs,
        bounds,
        clip: window.content_mask().bounds,
        group,
        seq: next_seq(),
    };
    TEXT.with(|t| t.borrow_mut().push((id, row)));
}

/// Records a box with no string: the text mask's model of where typed glyphs go (the field's string is the editor's, which
/// GPUI's text probe reports).
fn record_box(window: &Window, bounds: Bounds<Pixels>) {
    record_row(window, "", Vec::new(), bounds, 0);
}

/// An opaque quad that hides text painted before it: its box inside the clip, and its corner radii (top left, top right,
/// bottom right, bottom left), which leave the text beside a rounded corner showing.
#[derive(Clone, Copy, Debug)]
struct Cover {
    bounds: Bounds<Pixels>,
    radii: [f32; 4],
}

impl Cover {
    /// How far the corner arc of radius `r` (its centre `r` in from the box's edges) has moved the edge in at `d` from the
    /// box's corner along the other axis: 0 beyond the radius.
    fn inset(r: f32, d: f32) -> f32 {
        if r <= 0.0 || d >= r {
            0.0
        } else {
            r - (r * r - (r - d) * (r - d)).max(0.0).sqrt()
        }
    }

    /// The x span the quad covers along the horizontal line at `y` (`None`: the line misses it).
    fn x_span_at(&self, y: f32) -> Option<(f32, f32)> {
        let b = self.bounds;
        let (l, t, r, bt) = (
            f32::from(b.left()),
            f32::from(b.top()),
            f32::from(b.right()),
            f32::from(b.bottom()),
        );
        if y < t || y >= bt {
            return None;
        }
        let [tl, tr, br, bl] = self.radii;
        let left = l + Self::inset(tl, y - t).max(Self::inset(bl, bt - y));
        let right = r - Self::inset(tr, y - t).max(Self::inset(br, bt - y));
        (left < right).then_some((left, right))
    }

    /// The y span the quad covers down the vertical line at `x` (`None`: the line misses it).
    fn y_span_at(&self, x: f32) -> Option<(f32, f32)> {
        let b = self.bounds;
        let (l, t, r, bt) = (
            f32::from(b.left()),
            f32::from(b.top()),
            f32::from(b.right()),
            f32::from(b.bottom()),
        );
        if x < l || x >= r {
            return None;
        }
        let [tl, tr, br, bl] = self.radii;
        let top = t + Self::inset(tl, x - l).max(Self::inset(tr, r - x));
        let bottom = bt - Self::inset(bl, x - l).max(Self::inset(br, r - x));
        (top < bottom).then_some((top, bottom))
    }
}

/// The length of `[lo, hi]` that no interval of `cuts` covers.
fn uncut(lo: f32, hi: f32, mut cuts: Vec<(f32, f32)>) -> f32 {
    if hi <= lo {
        return 0.0;
    }
    cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut left, mut at) = (0.0, lo);
    for (c0, c1) in cuts {
        let (c0, c1) = (c0.max(lo), c1.min(hi));
        if c1 <= at {
            continue;
        }
        if c0 > at {
            left += c0 - at;
        }
        at = c1;
    }
    left + (hi - at).max(0.0)
}

/// Whether a glyph shows (the visibility rule, controller ruling R6): at least half its advance is visible horizontally
/// (along the row's middle line) and at least half the row's height is visible vertically (down the glyph's middle), the
/// visible part being inside `clip` and outside every cover (the opaque quads painted after the row).
fn glyph_shown(x0: f32, x1: f32, y0: f32, y1: f32, clip: Bounds<Pixels>, covers: &[Cover]) -> bool {
    let (w, h) = (x1 - x0, y1 - y0);
    if w <= 0.0 || h <= 0.0 {
        return false;
    }
    let (cl, cr, ct, cb) = (
        f32::from(clip.left()),
        f32::from(clip.right()),
        f32::from(clip.top()),
        f32::from(clip.bottom()),
    );
    let (xc, ym) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    if xc < cl || xc > cr || ym < ct || ym > cb {
        return false;
    }
    let vertical = uncut(
        y0.max(ct),
        y1.min(cb),
        covers.iter().filter_map(|c| c.y_span_at(xc)).collect(),
    );
    let horizontal = uncut(
        x0.max(cl),
        x1.min(cr),
        covers.iter().filter_map(|c| c.x_span_at(ym)).collect(),
    );
    const HALF: f32 = 0.5 - 1e-4;
    vertical / h >= HALF && horizontal / w >= HALF
}

/// Each glyph's `shown` with a zero-advance glyph taking its next glyph's answer: it is part of the cluster that glyph ends
/// (CoreText shapes an emoji ZWJ sequence such as a couple with a heart into zero-advance glyphs before the one that draws
/// it). A zero-advance glyph at the row's end keeps its own answer.
fn cluster_shown(glyphs: &[GlyphBox], mut shown: Vec<bool>) -> Vec<bool> {
    for i in (0..shown.len().saturating_sub(1)).rev() {
        if glyphs[i].x1 <= glyphs[i].x0 {
            shown[i] = shown[i + 1];
        }
    }
    shown
}

/// The text lines `window` painted in its latest frame that show: reported by [`text_probe`], [`gpui_text_probe`] and the
/// typed-text probes.
///
/// **What shows** (controller ruling R6, one rule for clips and for later opaque layers): a glyph counts as shown when at
/// least half its advance is visible horizontally and at least half its row's height is visible vertically, the visible
/// part being inside every clip the row was painted under and not covered by an opaque quad painted after the row (a dialog,
/// a menu, a card, a header bar; translucent layers hide nothing). The listed text is the run of shown glyphs in order. A
/// cover that splits a row so that it shows on both sides lists the visible pieces as separate entries, left to right,
/// each in a group of its own. A row with no shown glyph is not listed. Each row's clip-visible box also goes out with no
/// string, for the text mask.
pub fn text_lines(window: WindowId) -> Vec<TextLine> {
    let covers: Vec<(Cover, u64)> = OCCLUDERS.with(|o| {
        o.borrow()
            .iter()
            .filter(|(w, _, _)| *w == window)
            .map(|(_, b, seq)| (*b, *seq))
            .collect()
    });
    let rows: Vec<Recorded> = TEXT.with(|t| {
        t.borrow()
            .iter()
            .filter(|(w, _)| *w == window)
            .map(|(_, r)| r.clone())
            .collect()
    });
    let mut out = Vec::new();
    for r in rows {
        let mask = r.clip.intersect(&r.bounds);
        if mask.size.width > px(0.) && mask.size.height > px(0.) {
            out.push(TextLine {
                bounds: mask,
                text: String::new(),
                group: dilla_desktop_ui::text::next_group(),
            });
        }
        let later: Vec<Cover> = covers
            .iter()
            .filter(|(c, seq)| *seq > r.seq && c.bounds.intersects(&r.bounds))
            .map(|(c, _)| *c)
            .collect();
        let (y0, y1) = (f32::from(r.bounds.top()), f32::from(r.bounds.bottom()));
        let shown = cluster_shown(
            &r.glyphs,
            r.glyphs
                .iter()
                .map(|g| glyph_shown(g.x0, g.x1, y0, y1, r.clip, &later))
                .collect(),
        );
        // The runs of shown glyphs.
        let mut pieces: Vec<(usize, usize)> = Vec::new();
        for (i, on) in shown.iter().enumerate() {
            match pieces.last_mut() {
                Some(last) if *on && last.1 == i => last.1 = i + 1,
                _ if *on => pieces.push((i, i + 1)),
                _ => {}
            }
        }
        let split = pieces.len() > 1;
        for (from, to) in pieces {
            let (first, last) = (&r.glyphs[from], &r.glyphs[to - 1]);
            let Some(text) = r.text.get(first.start..last.end) else {
                continue;
            };
            // A cut edge that falls on a space leaves no ink: the piece starts and ends at its first and last letter.
            let text = match (from > 0, to < r.glyphs.len()) {
                (true, true) => text.trim(),
                (true, false) => text.trim_start(),
                (false, true) => text.trim_end(),
                (false, false) => text,
            };
            if text.is_empty() {
                continue;
            }
            out.push(TextLine {
                bounds: Bounds::from_corners(
                    gpui::point(px(first.x0), r.bounds.top()),
                    gpui::point(px(last.x1), r.bounds.bottom()),
                ),
                text: text.to_owned(),
                group: if split {
                    dilla_desktop_ui::text::next_group()
                } else {
                    r.group
                },
            });
        }
    }
    out
}

/// The report every [`dilla_desktop_ui::text::Line`] makes as it paints (`Hooks::report`): its box, the string as drawn
/// (after the ellipsis cut), its group and where each character goes (`edges`).
pub fn text_probe(window: &mut Window, line: &dilla_desktop_ui::text::LineReport<'_>) {
    let mut glyphs = Vec::new();
    for (i, (at, c)) in line.text.char_indices().enumerate() {
        glyphs.push(GlyphBox {
            start: at,
            end: at + c.len_utf8(),
            x0: line.edges[i],
            x1: line.edges[i + 1],
        });
    }
    record_row(window, line.text, glyphs, line.bounds, line.group);
}

/// The wrapped lines GPUI paints get a group of their own, above the client's ([`dilla_desktop_ui::text::next_group`]).
const GPUI_GROUP: u64 = 1 << 62;

/// GPUI's own text painting (`gpui::PaintProbe::text`): every row of text a [`dilla_desktop_ui::text::Line`] did not
/// paint (plain styled text, the editors of gpui-component) is recorded. The rows of one wrapped line share the group of
/// its paint call. Text no glyph of which shows (an element at opacity 0, a transparent colour) is none.
pub fn gpui_text_probe(window: &mut Window, paint: &gpui::TextPaint<'_>) {
    if paint.hidden || dilla_desktop_ui::text::painting_a_line() || paint.glyphs.is_empty() {
        return;
    }
    let glyphs: Vec<GlyphBox> = paint
        .glyphs
        .iter()
        .map(|g| GlyphBox {
            start: g.start,
            end: g.end,
            x0: f32::from(g.x0),
            x1: f32::from(g.x1),
        })
        .collect();
    let (left, right) = (
        glyphs.first().map_or(0.0, |g| g.x0),
        glyphs.last().map_or(0.0, |g| g.x1),
    );
    let bounds = Bounds::from_corners(
        gpui::point(px(left), paint.y),
        gpui::point(px(right), paint.y + paint.line_height),
    );
    record_row(
        window,
        paint.text,
        glyphs,
        bounds,
        GPUI_GROUP | paint.element,
    );
}

/// GPUI's opaque quads (`gpui::PaintProbe::opaque_quad`): what they cover, inside the clip, hides the text painted
/// before them.
pub fn gpui_quad_probe(window: &mut Window, bounds: Bounds<Pixels>, radii: gpui::Corners<Pixels>) {
    let visible = window.content_mask().bounds.intersect(&bounds);
    if visible.size.width > px(0.) && visible.size.height > px(0.) {
        let id = window.window_handle().window_id();
        let seq = next_seq();
        // A radius larger than half a side is drawn as half the side.
        let cap = f32::from(bounds.size.width.min(bounds.size.height)) / 2.0;
        let r = |v: Pixels| f32::from(v).min(cap);
        let radii = [
            r(radii.top_left),
            r(radii.top_right),
            r(radii.bottom_right),
            r(radii.bottom_left),
        ];
        OCCLUDERS.with(|o| {
            o.borrow_mut().push((
                id,
                Cover {
                    bounds: visible,
                    radii,
                },
                seq,
            ))
        });
    }
}

/// An invisible overlay over the box a textarea or input draws its typed `text` in (`size` px mono on `line` px lines,
/// wrapped at the box's width as the pre-wrap breaks it at the glyphs' widths): each line's own box (as wide as its glyphs,
/// a line tall) is recorded as a text line with no string, as [`text_probe`] records a [`dilla_desktop_ui::text::Line`]'s. The component
/// draws that text itself and [`gpui_text_probe`] reports its string; these boxes are the text mask's model of where the
/// glyphs go (the R13 mask counted typed text as chrome without them). Nothing wider than the glyphs' line boxes is
/// recorded, and only the part inside the current clip.
pub fn typed_text_probe(text: String, size: Pixels, line: f32) -> impl gpui::IntoElement {
    canvas(
        move |bounds, window, _cx| {
            for (rect, _) in
                typed_line_boxes(&text, size, line, f32::from(bounds.size.width)).into_iter()
            {
                record_box(window, Bounds::new(bounds.origin + rect.origin, rect.size));
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// [`typed_text_probe`] for a one-line input: its `text` is one line box whatever its length (the editor scrolls it, it
/// never wraps), as wide as its glyphs ([`typed_width`]) and clipped to the box. It too records a box and no string.
pub fn typed_line_probe(text: String, size: Pixels, line: f32) -> impl gpui::IntoElement {
    canvas(
        move |bounds, window, _cx| {
            let shown = text.trim_end();
            if shown.is_empty() {
                return;
            }
            let w = typed_width(shown, size);
            let b = Bounds::new(
                bounds.origin,
                gpui::size(px(w.min(f32::from(bounds.size.width))), px(line)),
            );
            record_box(window, b);
        },
        |_, (), _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// How wide typed `text` (one line) is drawn at `size`, its glyphs' widths ([`dilla_desktop_ui::text::text_advance`])
/// ceiled onto Chromium's layout unit, as a `Line`'s natural width is.
fn typed_width(text: &str, size: Pixels) -> f32 {
    let w = dilla_desktop_ui::text::text_advance(text, f32::from(size));
    (w * 64.0 - 1e-3).ceil() / 64.0
}

/// The line boxes of typed `text` in a box `width` wide (relative to the box), each with its string: one per wrapped line
/// (broken at the glyphs' widths, `text::wrap`) that has glyphs, as wide as they are drawn ([`typed_width`]) and `line`
/// tall.
pub fn typed_line_boxes(
    text: &str,
    size: Pixels,
    line: f32,
    width: f32,
) -> Vec<(Bounds<Pixels>, String)> {
    dilla_desktop_ui::text::wrap(text, size, width)
        .iter()
        .enumerate()
        .filter_map(|(i, l)| {
            let shown = l.trim_end();
            (!shown.is_empty()).then(|| {
                let w = typed_width(shown, size);
                (
                    Bounds::new(
                        gpui::point(px(0.), px(i as f32 * line)),
                        gpui::size(px(w.min(width)), px(line)),
                    ),
                    shown.to_owned(),
                )
            })
        })
        .collect()
}

/// What `--harness` shows: the harness's own view, to prove the interface without any screen of the app.
///
/// - `field-a` and `field-b` are focusable, tab stops in that order, and append `<id>:<keystroke>` to the log for every
///   key they receive;
/// - `hover-box` logs `hover-box:enter` and `hover-box:leave`, and fills with the hover colour while the pointer is in it;
/// - `scroll-box` is a scrolling list: the log gets `scroll-box:<offset>` (logical px, rounded) after each wheel step.
pub struct HarnessView {
    focus: [FocusHandle; 2],
    scroll: ScrollHandle,
    hovered: bool,
    log: Vec<String>,
}

thread_local! {
    /// The harness view's log, readable by the `log` command.
    static HARNESS_LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

impl HarnessView {
    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: [
                cx.focus_handle().tab_stop(true),
                cx.focus_handle().tab_stop(true),
            ],
            scroll: ScrollHandle::new(),
            hovered: false,
            log: Vec::new(),
        }
    }

    fn note(&mut self, entry: String) {
        self.log.push(entry);
        let log = self.log.clone();
        HARNESS_LOG.with(|l| *l.borrow_mut() = log);
    }
}

impl Render for HarnessView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let field = |index: usize, id: &'static str, view: &mut Self, cx: &mut Context<Self>| {
            let handle = view.focus[index].clone();
            crate::tracked_focus(
                id,
                &handle,
                div()
                    .id(SharedString::from(format!("{id}-field")))
                    .track_focus(&handle)
                    .w(px(240.))
                    .h(px(32.))
                    .bg(color::SURFACE)
                    .border_1()
                    .border_color(color::HAIRLINE)
                    .focus(|s| s.border_color(color::ACCENT))
                    .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, _, cx| {
                        let k = &event.keystroke;
                        let mut chord = String::new();
                        for (on, name) in [
                            (k.modifiers.control, "ctrl-"),
                            (k.modifiers.alt, "alt-"),
                            (k.modifiers.shift, "shift-"),
                        ] {
                            if on {
                                chord.push_str(name);
                            }
                        }
                        chord.push_str(&k.key);
                        this.note(format!("{id}:{chord}"));
                        cx.notify();
                    })),
            )
        };
        let a = field(0, "field-a", self, cx);
        let b = field(1, "field-b", self, cx);
        let scroll = self.scroll.clone();
        let hovered = self.hovered;
        div()
            .size_full()
            .bg(color::BG)
            .flex()
            .flex_col()
            .items_start()
            .on_action(|_: &crate::screens::FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &crate::screens::FocusPrevious, window, cx| window.focus_prev(cx))
            .gap(px(16.))
            .p(px(16.))
            .child(a)
            .child(b)
            .child(crate::tracked_box(
                "hover-box",
                div()
                    .id("hover-box-inner")
                    .w(px(240.))
                    .h(px(48.))
                    .bg(if hovered {
                        color::HOVER_HI
                    } else {
                        color::SURFACE
                    })
                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        this.hovered = *hovered;
                        this.note(format!(
                            "hover-box:{}",
                            if *hovered { "enter" } else { "leave" }
                        ));
                        cx.notify();
                    })),
            ))
            .child(crate::tracked_box(
                "scroll-box",
                div()
                    .id("scroll-box-inner")
                    .w(px(240.))
                    .h(px(96.))
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .on_scroll(cx.listener(|this, _: &ScrollEvent, _, cx| {
                        let offset = f32::from(this.scroll.offset().y).round();
                        this.note(format!("scroll-box:{offset}"));
                        cx.notify();
                    }))
                    .children((0..40).map(|n| div().h(px(24.)).child(format!("row {n}")))),
            ))
    }
}

/// What a session draws.
pub enum Mode {
    /// The app, on a data root or a fixture.
    App(Box<crate::app::Launch>),
    /// The harness's own view ([`HarnessView`]).
    Harness,
}

struct Session {
    cx: HeadlessAppContext,
    window: AnyWindowHandle,
    /// The fixture line the screen was drawn from, when it is a fixture.
    fixture: Option<String>,
    // The platform owns the headless dispatcher threads; keep it alive.
    _platform: std::rc::Rc<dyn gpui::Platform>,
}

impl Session {
    fn open(mode: Mode) -> Self {
        let platform = gpui_platform::current_platform(true);
        let text_system: std::sync::Arc<dyn gpui::PlatformTextSystem> =
            if std::env::var(TEXT_SYSTEM_VAR).is_ok_and(|v| v == "noop") {
                std::sync::Arc::new(gpui::NoopTextSystem::new())
            } else {
                platform.text_system()
            };
        let mut cx = HeadlessAppContext::with_platform(
            text_system,
            std::sync::Arc::new(dilla_desktop_ui::theme::Assets),
            gpui_platform::current_headless_renderer,
        );
        let (window, fixture) = match mode {
            Mode::App(launch) => {
                // Still for the whole session, before the first frame: the account's saved motion never turns it on
                // between two of the driver's frames (`motion::HeldStill`).
                cx.update(crate::motion::hold_still);
                let launch = *launch;
                // A drawn fixture never reads this machine's application audio (see `apps::set_fixture_system`).
                if launch.fixture.is_some() {
                    cx.update(crate::screens::share_picker::apps::set_fixture_system);
                }
                let line = launch.fixture.as_ref().map(crate::fixture::Fixture::line);
                let window = cx
                    .update(|cx| crate::open_main_window_with(cx, launch))
                    .expect("the main window opens");
                (window.into(), line)
            }
            Mode::Harness => {
                let window = cx
                    .update(|cx| {
                        crate::install(cx);
                        let bounds = Bounds::centered(None, gpui::size(px(1280.), px(800.)), cx);
                        cx.open_window(crate::main_window_options(bounds), |window, cx| {
                            window.set_window_title(crate::PRODUCT_NAME);
                            cx.new(HarnessView::new)
                        })
                    })
                    .expect("the harness window opens");
                (window.into(), None)
            }
        };
        let effects = std::env::var(EFFECTS_VAR)
            .ok()
            .and_then(|v| v.parse::<jiff::civil::Date>().ok());
        let mut session = Self {
            cx,
            window,
            fixture,
            _platform: platform,
        };
        if let Some(date) = effects {
            session
                .cx
                .update(|cx| crate::screens::effects::set_date(Some(date), cx));
            // (The session is held with motion reduced, which hides the season: only an explicit opt-in sees it.)
            if std::env::var_os(EFFECTS_MOTION_VAR).is_some() {
                session.cx.update(crate::screens::effects::force_motion);
            }
        }
        let window = session.window;
        session.activate(window);
        session.frame();
        session
    }

    /// The window the session drives: the one it opened, or the window that took over its client since. A window that
    /// took over is activated, as a desktop activates a window it opens.
    fn window(&mut self) -> AnyWindowHandle {
        let now = followed(self.window);
        if now != self.window {
            self.window = now;
            self.activate(now);
        }
        self.window
    }

    /// Makes `window` the active one. A shown window is the active one: GPUI's focus-in listeners (the message ring's
    /// keyboard latch) run only for an active window, and what follows the active window (Ctrl+K's palette,
    /// `search::request_open`) must find this one. The test platform opens windows inactive and keeps a closed window
    /// as the active one, so a window that took over the client would otherwise leave Ctrl+K opening nothing.
    fn activate(&mut self, window: AnyWindowHandle) {
        let _ = self
            .cx
            .update_window(window, |_, window, _| window.activate_window());
    }

    /// Lets pending work run, then repaints so the registries describe the current frame.
    fn frame(&mut self) {
        // Every window the driver draws is still, not only at a shot: a click made while an entrance runs would hit a row that
        // is still moving. The app is held still for the whole session (`motion::HeldStill`, set in `open`): GPUI's test
        // mode also draws a dirty window at the end of every effect flush, outside these frames, so reducing motion here
        // alone let a state move draw a frame with motion on between a press and its release (bot flakes, 2026-11-30).
        self.cx.run_until_parked();
        // The harness view is not held still: it has no account to follow.
        self.cx.update(|cx| cx.set_reduce_motion(true));
        let window = self.window();
        with_bounds(|map| map.retain(|(w, _), _| *w != window.window_id()));
        TEXT.with(|t| t.borrow_mut().retain(|(w, _)| *w != window.window_id()));
        OCCLUDERS.with(|o| o.borrow_mut().retain(|(w, _, _)| *w != window.window_id()));
        FOCUS.with(|f| f.borrow_mut().clear());
        let _ = self
            .cx
            .update_window(window, |_, window: &mut Window, cx: &mut App| {
                sync_viewport(window, cx);
                window.refresh();
                window.draw(cx).clear(cx);
            });
        self.cx.run_until_parked();
    }

    /// Draws until two frames in a row describe the same screen (bounds and text lines), at most 60 frames.
    fn wait_idle(&mut self) -> Option<usize> {
        let window = self.window().window_id();
        let snapshot = || {
            let mut bounds: Vec<(String, [f32; 4])> = with_bounds(|m| {
                m.iter()
                    .filter(|((w, _), _)| *w == window)
                    .map(|((_, k), b)| {
                        (
                            (*k).to_owned(),
                            [
                                f32::from(b.origin.x),
                                f32::from(b.origin.y),
                                f32::from(b.size.width),
                                f32::from(b.size.height),
                            ],
                        )
                    })
                    .collect()
            });
            bounds.sort_by(|a, b| a.0.cmp(&b.0));
            let text: Vec<String> = text_lines(window).iter().map(|l| rect(&l.bounds)).collect();
            (bounds, text)
        };
        let mut previous = None;
        for frames in 1..=60 {
            self.frame();
            let now = snapshot();
            if previous.as_ref() == Some(&now) {
                return Some(frames);
            }
            previous = Some(now);
            std::thread::sleep(std::time::Duration::from_millis(16));
        }
        None
    }

    fn element(&mut self, id: &str) -> Option<Bounds<Pixels>> {
        self.frame();
        let window = self.window().window_id();
        probed(window, id)
    }

    fn event(&mut self, event: PlatformInput) {
        let window = self.window();
        let _ = self.cx.update_window(window, |_, window, cx| {
            window.dispatch_event(event, cx);
        });
        self.frame();
    }

    fn centre(&mut self, id: &str) -> Result<Point<Pixels>, String> {
        let bounds = self.element(id).ok_or_else(|| format!("no element {id}"))?;
        Ok(point(
            bounds.origin.x + bounds.size.width / 2.0,
            bounds.origin.y + bounds.size.height / 2.0,
        ))
    }

    fn click_at(&mut self, position: Point<Pixels>) {
        let modifiers = Modifiers::default();
        // The pointer arrives before it presses, as it does for a person: hover and focus-on-click follow it.
        self.event(PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: None,
            modifiers,
        }));
        self.event(PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers,
            click_count: 1,
            first_mouse: false,
        }));
        self.event(PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers,
            click_count: 1,
        }));
    }

    /// The window point of char `offset` of the log's message `key`, from the last frame.
    fn text_point(&mut self, key: &str, offset: usize) -> Result<Point<Pixels>, String> {
        self.frame();
        let window = self.window();
        self.cx
            .update_window(window, |_, window, cx| {
                crate::screens::messages::selection::window_point_of(window, cx, key, offset)
            })
            .ok()
            .flatten()
            .ok_or_else(|| format!("no text in row {key}"))
    }

    /// A drag with the left button from char `from.1` of row `from.0` to char `to.1` of row `to.0`: a selection.
    fn select_text(&mut self, from: (&str, usize), to: (&str, usize)) -> Result<(), String> {
        let a = self.text_point(from.0, from.1)?;
        let b = self.text_point(to.0, to.1)?;
        let modifiers = Modifiers::default();
        self.event(PlatformInput::MouseMove(MouseMoveEvent {
            position: a,
            pressed_button: None,
            modifiers,
        }));
        self.event(PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: a,
            modifiers,
            click_count: 1,
            first_mouse: false,
        }));
        self.event(PlatformInput::MouseMove(MouseMoveEvent {
            position: b,
            pressed_button: Some(MouseButton::Left),
            modifiers,
        }));
        self.event(PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position: b,
            modifiers,
            click_count: 1,
        }));
        Ok(())
    }

    /// A right-click on char `offset` of row `key`.
    fn right_click_text(&mut self, key: &str, offset: usize) -> Result<(), String> {
        let position = self.text_point(key, offset)?;
        let modifiers = Modifiers::default();
        self.event(PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: None,
            modifiers,
        }));
        self.event(PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Right,
            position,
            modifiers,
            click_count: 1,
            first_mouse: false,
        }));
        self.event(PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Right,
            position,
            modifiers,
            click_count: 1,
        }));
        Ok(())
    }

    fn click(&mut self, id: &str) -> Result<(), String> {
        let position = self.centre(id)?;
        self.click_at(position);
        Ok(())
    }

    fn hover(&mut self, id: &str) -> Result<(), String> {
        let position = self.centre(id)?;
        self.event(PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: None,
            modifiers: Modifiers::default(),
        }));
        Ok(())
    }

    fn scroll(&mut self, id: &str, dy: f32) -> Result<(), String> {
        let position = self.centre(id)?;
        self.event(PlatformInput::Scroll(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
            ..ScrollEvent::default()
        }));
        Ok(())
    }

    fn type_text(&mut self, id: &str, text: &str) -> Result<(), String> {
        // `-` types into whatever holds the focus (after a Tab), without a click.
        if id != "-" {
            self.click(id)?;
        }
        let window = self.window();
        for ch in text.chars() {
            let keystroke = Keystroke {
                modifiers: Modifiers::default(),
                key: ch.to_string(),
                key_char: Some(ch.to_string()),
            };
            let _ = self.cx.update_window(window, |_, window, cx| {
                window.dispatch_keystroke(keystroke, cx);
            });
        }
        self.frame();
        Ok(())
    }

    fn key(&mut self, chord: &str) -> Result<(), String> {
        let keystroke = parse_chord(chord)?;
        let up = keystroke.clone();
        // A key-down event, as the platform sends it (`dispatch_event` sets the window's keyboard modality, which the
        // message ring's keyboard latch reads). Then, as every platform does when nothing stopped the key (X11 and
        // Wayland `handle_input`, macOS `insertText:`, Windows `WM_CHAR`), its text goes to the window's input handler:
        // a field that takes text there (the access picker's search) gets a typed `b` only this way.
        // `dispatch_keystroke` is that pair. A key with no text (`enter`, `tab`) never reaches it: its
        // `with_simulated_ime` would type them as `\n` and `\t`, which no platform does.
        if keystroke.key_char.is_some() {
            let window = self.window();
            let _ = self.cx.update_window(window, |_, window, cx| {
                window.dispatch_keystroke(keystroke, cx);
            });
            self.frame();
        } else {
            self.event(PlatformInput::KeyDown(gpui::KeyDownEvent {
                keystroke,
                is_held: false,
                prefer_character_input: false,
            }));
        }
        // A press is a key down and its key up (as Playwright's `press`): GPUI clicks a focused element on the key up of
        // Enter or Space, so a menu item chosen from the keyboard needs both.
        self.event(PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke: up }));
        Ok(())
    }

    /// The id of the element whose registered focus handle holds the focus; `-` when something unregistered holds it;
    /// `None` when nothing does.
    fn focused(&mut self) -> Option<&'static str> {
        self.frame();
        let window = self.window();
        self.cx
            .update_window(window, |_, window, cx| {
                FOCUS
                    .with(|f| {
                        f.borrow()
                            .iter()
                            .find(|(_, handle)| handle.is_focused(window))
                            .map(|(id, _)| *id)
                    })
                    .or_else(|| window.focused(cx).map(|_| "-"))
            })
            .ok()
            .flatten()
    }

    /// What a person's hands off the screen look like, and what the web shooter does before its frame: the pointer
    /// goes to the window's corner (2 px in, off any content) and the focus leaves its control: the app's root takes it
    /// back on the next frame, as it does whenever nothing holds the focus, so Tab still moves (`focused` answers
    /// `app-root`, and the root draws no focus ring).
    fn rest(&mut self) {
        let window = self.window();
        let size = self
            .cx
            .update_window(window, |_, window, _| window.viewport_size())
            .expect("the window exists");
        let corner = point(size.width - px(2.), size.height - px(2.));
        self.event(PlatformInput::MouseMove(MouseMoveEvent {
            position: corner,
            pressed_button: None,
            modifiers: Modifiers::default(),
        }));
        let _ = self
            .cx
            .update_window(window, |_, window, cx| window.blur(cx));
        self.frame();
    }

    fn pointer(&mut self) -> Point<Pixels> {
        let window = self.window();
        self.cx
            .update_window(window, |_, window, _| window.mouse_position())
            .expect("the window exists")
    }

    /// Whether the window has a seasonal effects layer.
    fn effects_layer(&mut self) -> bool {
        self.frame();
        let window = self.window().window_id();
        self.cx
            .update(|cx| crate::screens::effects::layer::pieces(window, cx).is_some())
    }

    /// The window's accessibility tree, as a screen reader would get it (Package 11): accessibility is switched on the
    /// first time (as an assistive technology connecting does), then a frame is drawn and its tree serialized by
    /// [`a11y_json`].
    fn a11y(&mut self) -> String {
        let window = self.window();
        let _ = self
            .cx
            .update_window(window, |_, window, _| window.activate_a11y_for_test());
        self.frame();
        self.cx
            .update_window(window, |_, window, _| {
                let scale = window.scale_factor();
                window
                    .a11y_tree_update()
                    .map(|update| a11y_json(&update, scale))
            })
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    fn text_bounds(&mut self) -> Vec<TextLine> {
        self.frame();
        text_lines(self.window().window_id())
    }

    fn screenshot(&mut self, path: &str) -> Result<(u32, u32), String> {
        // A shot is the end state, as the web's are shot with reduced motion (Task 36): every capture through the driver
        // freezes the animations, whatever launched the app (a live account's own motion setting included).
        self.cx.update(|cx| cx.set_reduce_motion(true));
        self.frame();
        let window = self.window();
        let image = self
            .cx
            .capture_screenshot(window)
            .map_err(|error| format!("capture failed: {error}"))?;
        image
            .save_with_format(path, image::ImageFormat::Png)
            .map_err(|error| format!("write failed: {error}"))?;
        Ok(image.dimensions())
    }
}

/// Lays the window out at the size its platform window has. A real platform answers `Window::resize` (the compact
/// windows take their shape in place: `AppView::fit_window`) with a resize event, which runs `bounds_changed`; GPUI's
/// headless test window only records the new size and sends no event, so the view would go on laying out at the old
/// size (the start window's 280px tall) inside a frame the capture takes at the new one. This is that event.
fn sync_viewport(window: &mut Window, cx: &mut App) {
    if window.bounds().size != window.viewport_size() {
        window.bounds_changed(cx);
    }
}

/// One keystroke from a chord of `spec::validate_chord`'s grammar.
fn parse_chord(chord: &str) -> Result<Keystroke, String> {
    spec::validate_chord(chord).map_err(|e| e.to_string())?;
    let mut modifiers = Modifiers::default();
    let mut parts: Vec<&str> = chord.split('-').collect();
    let name = parts.pop().expect("validate_chord keeps one key");
    for m in parts {
        match m {
            "ctrl" => modifiers.control = true,
            "alt" => modifiers.alt = true,
            "shift" => modifiers.shift = true,
            "fn" => modifiers.function = true,
            // `secondary-` is the platform's shortcut modifier: Cmd on macOS, Ctrl elsewhere.
            "secondary" => {
                if cfg!(target_os = "macos") {
                    modifiers.platform = true;
                } else {
                    modifiers.control = true;
                }
            }
            other => return Err(format!("`{other}` is not a modifier")),
        }
    }
    let (key, printable) = match name {
        "space" => ("space", Some(" ")),
        "minus" => ("-", Some("-")),
        "comma" => (",", Some(",")),
        "period" => (".", Some(".")),
        "slash" => ("/", Some("/")),
        "semicolon" => (";", Some(";")),
        "quote" => ("'", Some("'")),
        "backslash" => ("\\", Some("\\")),
        "equals" => ("=", Some("=")),
        "backtick" => ("`", Some("`")),
        other => (other, None),
    };
    let single = name.chars().count() == 1;
    // Text reaches an input only from keys without Ctrl, Alt, Cmd or Fn (the platforms' rule); a plain `a` or `shift-a`
    // types.
    let types = !(modifiers.control || modifiers.alt || modifiers.platform || modifiers.function);
    let key_char = if types {
        match printable {
            Some(s) => Some(s.to_owned()),
            None if single => Some(if modifiers.shift {
                name.to_uppercase()
            } else {
                name.to_owned()
            }),
            None => None,
        }
    } else {
        None
    };
    Ok(Keystroke {
        modifiers,
        key: key.to_owned(),
        key_char,
    })
}

/// The UTF-8 text of an even number of hex digits. Only digits: `u8::from_str_radix` alone also takes a leading `+`.
fn unhex(hex: &str) -> Option<String> {
    if !hex.len().is_multiple_of(2) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let bytes: Option<Vec<u8>> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
        .collect();
    String::from_utf8(bytes?).ok()
}

/// One frame's accessibility tree as one line of JSON (`a11y`): `{"root", "focus", "nodes": [...]}`, each node with its
/// AccessKit id, role, name (`label`), `value`, `description`, `placeholder`, `children`, `bounds` (logical px, window
/// coordinates), the actions it takes (`click`, `focus`) and its states (`modal`, `live`, `toggled`, `selected`,
/// `expanded`, `disabled`). The tree lint (`tests/a11y.rs`) reads it.
fn a11y_json(update: &gpui::accesskit::TreeUpdate, scale: f32) -> String {
    use gpui::accesskit::{Action, Live};
    let scale = f64::from(scale);
    let nodes: Vec<serde_json::Value> = update
        .nodes
        .iter()
        .map(|(id, node)| {
            let bounds = node.bounds().map(|r| {
                [
                    r.x0 / scale,
                    r.y0 / scale,
                    (r.x1 - r.x0) / scale,
                    (r.y1 - r.y0) / scale,
                ]
            });
            serde_json::json!({
                "id": id.0,
                "role": format!("{:?}", node.role()),
                "label": node.label(),
                "value": node.value(),
                "description": node.description(),
                "placeholder": node.placeholder(),
                "children": node.children().iter().map(|c| c.0).collect::<Vec<_>>(),
                "bounds": bounds,
                "click": node.supports_action(Action::Click),
                "focus": node.supports_action(Action::Focus),
                "modal": node.is_modal(),
                "live": match node.live() {
                    None | Some(Live::Off) => None,
                    Some(Live::Polite) => Some("polite"),
                    Some(Live::Assertive) => Some("assertive"),
                },
                "toggled": node.toggled().map(|t| format!("{t:?}")),
                "selected": node.is_selected(),
                "expanded": node.is_expanded(),
                "disabled": node.is_disabled(),
            })
        })
        .collect();
    serde_json::json!({
        "root": update.tree.as_ref().map(|t| t.root.0),
        "focus": update.focus.0,
        "nodes": nodes,
    })
    .to_string()
}

/// The `text-bounds` reply's JSON: `[[x, y, w, h, group, "drawn text"], ...]`, logical pixels.
fn text_bounds_json(lines: &[TextLine]) -> String {
    let rows: Vec<serde_json::Value> = lines
        .iter()
        .map(|l| {
            serde_json::json!([
                f32::from(l.bounds.origin.x),
                f32::from(l.bounds.origin.y),
                f32::from(l.bounds.size.width),
                f32::from(l.bounds.size.height),
                l.group,
                l.text,
            ])
        })
        .collect();
    serde_json::Value::Array(rows).to_string()
}

fn rect(b: &Bounds<Pixels>) -> String {
    format!(
        "{} {} {} {}",
        f32::from(b.origin.x),
        f32::from(b.origin.y),
        f32::from(b.size.width),
        f32::from(b.size.height)
    )
}

fn done(result: Result<(), String>) -> String {
    match result {
        Ok(()) => "ok".to_owned(),
        Err(why) => format!("err {why}"),
    }
}

/// The fictional channel message `notify-demo` raises (a docs screenshot): built as the notify engine builds a
/// channel message's, title `#channel · Server`, the plain body, a fixed tag.
fn demo_notification() -> dilla_client::features::notify::Notification {
    use dilla_client::features::notify::{Notification, NotificationKind};
    let mut n = Notification::new(
        NotificationKind::Mention,
        "#general · Midgard",
        "Raid at nine?",
    );
    n.tag = "demo".to_owned();
    n
}

fn handle(session: &mut Session, line: &str) -> Option<String> {
    let mut parts = line.split_whitespace();
    let reply = match (parts.next(), parts.next(), parts.next()) {
        // `select-text <key> <offset> <key> <offset>`
        (Some("select-text"), Some(from), Some(from_offset)) => {
            match (from_offset.parse::<usize>(), parts.next(), parts.next()) {
                (Ok(a), Some(to), Some(b)) => match b.parse::<usize>() {
                    Ok(b) => done(session.select_text((from, a), (to, b))),
                    Err(_) => "err bad offset".to_owned(),
                },
                _ => "err bad select-text".to_owned(),
            }
        }
        (Some("right-click-text"), Some(key), Some(offset)) => match offset.parse::<usize>() {
            Ok(offset) => done(session.right_click_text(key, offset)),
            Err(_) => "err bad offset".to_owned(),
        },
        (Some("element"), Some(id), None) => match session.element(id) {
            Some(b) => format!("ok {}", rect(&b)),
            None => "none".to_owned(),
        },
        (Some("click"), Some(id), None) => done(session.click(id)),
        (Some("click-at"), Some(x), Some(y)) => match (x.parse::<f32>(), y.parse::<f32>()) {
            (Ok(x), Ok(y)) if x.is_finite() && y.is_finite() => {
                session.click_at(point(px(x), px(y)));
                "ok".to_owned()
            }
            _ => "err bad point".to_owned(),
        },
        (Some("hover"), Some(id), None) => done(session.hover(id)),
        (Some("advance"), Some(ms), None) => match ms.parse::<u64>() {
            Ok(ms) if ms <= 60_000 => {
                session
                    .cx
                    .advance_clock(std::time::Duration::from_millis(ms));
                session.frame();
                "ok".to_owned()
            }
            _ => "err bad duration".to_owned(),
        },
        (Some("scroll"), Some(id), Some(dy)) => match dy.parse::<f32>() {
            Ok(dy) if dy.is_finite() => done(session.scroll(id, dy)),
            _ => "err bad scroll distance".to_owned(),
        },
        (Some("type"), Some(id), Some(hex)) => match unhex(hex) {
            Some(text) => done(session.type_text(id, &text)),
            None => "err bad hex text".to_owned(),
        },
        (Some("key"), Some(chord), None) => done(session.key(chord)),
        (Some("focused"), None, None) => match session.focused() {
            Some(id) => format!("ok {id}"),
            None => "none".to_owned(),
        },
        (Some("wait-idle"), None, None) => match session.wait_idle() {
            Some(frames) => format!("ok {frames}"),
            None => "err not idle".to_owned(),
        },
        (Some("notify-demo"), None, None) => {
            let window = session.window();
            let shown = session
                .cx
                .update_window(window, |_, w: &mut Window, cx: &mut App| {
                    let owner = crate::native::notifier::Owner::of_window(
                        w.window_handle().window_id(),
                        cx,
                    );
                    crate::native::notifier::show(owner, &demo_notification(), cx);
                });
            match shown {
                Ok(()) => "ok".to_owned(),
                Err(e) => format!("err {e}"),
            }
        }
        // `toast ok|error`: shows a success or an error toast in the window (the native toast goldens).
        (Some("toast"), Some(kind), None) if kind == "ok" || kind == "error" => {
            let window = session.window();
            let done = session
                .cx
                .update_window(window, |_, w: &mut Window, cx: &mut App| {
                    let id = Some(w.window_handle().window_id());
                    if kind == "ok" {
                        dilla_desktop_ui::components::toast::show_toast_in(
                            id,
                            crate::strings::t("serverSettings.invites.copied"),
                            cx,
                        );
                    } else {
                        dilla_desktop_ui::components::toast::show_error_toast_in(
                            id,
                            crate::strings::t("music.error.unconfirmed"),
                            cx,
                        );
                    }
                });
            session.frame();
            match done {
                Ok(()) => "ok".to_owned(),
                Err(e) => format!("err {e}"),
            }
        }
        (Some("quit-dialog"), Some(state), None) => {
            let shown = session
                .cx
                .update(|cx| crate::native::quit::show_state(state, cx));
            session.frame();
            match shown {
                Ok(dialog) => format!("ok {dialog:?}"),
                Err(why) => format!("err {why}"),
            }
        }
        (Some("voice-sim"), Some(what), Some(person)) => {
            let pattern = parts.next();
            let window = session.window();
            let done = session
                .cx
                .update_window(window, |_, window: &mut Window, cx: &mut App| {
                    crate::screens::voice::simulate(
                        crate::screens::voice::wid(window),
                        what,
                        person,
                        pattern,
                        cx,
                    )
                });
            session.frame();
            match done {
                Ok(Ok(())) => "ok".to_owned(),
                Ok(Err(why)) => format!("err {why}"),
                Err(e) => format!("err {e}"),
            }
        }
        (Some("sound-sim"), Some(what), None) => {
            let window = session.window();
            let done = session
                .cx
                .update_window(window, |_, window: &mut Window, cx: &mut App| {
                    let w = window.window_handle().window_id();
                    crate::screens::soundboard::simulate(w, window, what, cx)
                });
            session.frame();
            match done {
                Ok(Ok(())) => "ok".to_owned(),
                Ok(Err(why)) => format!("err {why}"),
                Err(e) => format!("err {e}"),
            }
        }
        (Some("emoji-sim"), Some("pick"), None) => {
            let window = session.window();
            let done = session
                .cx
                .update_window(window, |_, window: &mut Window, cx: &mut App| {
                    crate::screens::server_settings::simulate_emoji_pick(
                        "cheers.png".to_owned(),
                        emoji_sim_png(),
                        window,
                        cx,
                    )
                });
            session.frame();
            match done {
                Ok(Ok(())) => "ok".to_owned(),
                Ok(Err(why)) => format!("err {why}"),
                Err(e) => format!("err {e}"),
            }
        }
        (Some("picture-sim"), Some(what), arg) => {
            let window = session.window();
            let done = session
                .cx
                .update_window(window, |_, window: &mut Window, cx: &mut App| {
                    crate::screens::picture_flow::simulate(
                        window.window_handle().window_id(),
                        what,
                        arg,
                        cx,
                    )
                });
            session.frame();
            match done {
                Ok(Ok(said)) if said.is_empty() => "ok".to_owned(),
                Ok(Ok(said)) => format!("ok {said}"),
                Ok(Err(why)) => format!("err {why}"),
                Err(e) => format!("err {e}"),
            }
        }
        (Some("share-sim"), Some(what), None) => {
            let window = session.window();
            let done = session
                .cx
                .update_window(window, |_, window: &mut Window, cx: &mut App| {
                    crate::screens::share_picker::simulate(
                        window.window_handle().window_id(),
                        what,
                        cx,
                    )
                });
            session.frame();
            match done {
                Ok(Ok(())) => "ok".to_owned(),
                Ok(Err(why)) => format!("err {why}"),
                Err(e) => format!("err {e}"),
            }
        }
        (Some("attach"), Some(name), Some(bytes)) => {
            let window = session.window();
            let done = session
                .cx
                .update_window(window, |root, w: &mut Window, cx: &mut App| {
                    let app = root
                        .downcast::<crate::app::AppView>()
                        .map_err(|_| "the window is not the app's".to_owned())?;
                    let shell = app
                        .read(cx)
                        .shell()
                        .ok_or_else(|| "the window shows no shell".to_owned())?;
                    let bytes: u64 = bytes.parse().map_err(|_| "bytes is a number".to_owned())?;
                    let window_id = w.window_handle().window_id();
                    shell.update(cx, |shell, cx| {
                        shell.simulate_attach(window_id, name, bytes, cx)
                    })
                });
            session.frame();
            match done {
                Ok(Ok(())) => "ok".to_owned(),
                Ok(Err(why)) => format!("err {why}"),
                Err(e) => format!("err {e}"),
            }
        }
        (Some("connection"), Some(status), None) => {
            let window = session.window();
            let done = session
                .cx
                .update_window(window, |root, _: &mut Window, cx: &mut App| {
                    let app = root
                        .downcast::<crate::app::AppView>()
                        .map_err(|_| "the window is not the app's".to_owned())?;
                    let shell = app
                        .read(cx)
                        .shell()
                        .ok_or_else(|| "the window shows no shell".to_owned())?;
                    shell.update(cx, |shell, cx| shell.simulate_connection(status, cx))
                });
            session.frame();
            match done {
                Ok(Ok(())) => "ok".to_owned(),
                Ok(Err(why)) => format!("err {why}"),
                Err(e) => format!("err {e}"),
            }
        }
        (Some("own-speaking"), Some(on @ ("on" | "off")), None) => {
            let on = on == "on";
            let window = session.window();
            let done = session
                .cx
                .update_window(window, |root, _: &mut Window, cx: &mut App| {
                    let app = root
                        .downcast::<crate::app::AppView>()
                        .map_err(|_| "the window is not the app's".to_owned())?;
                    let shell = app
                        .read(cx)
                        .shell()
                        .ok_or_else(|| "the window shows no shell".to_owned())?;
                    shell.update(cx, |shell, cx| shell.simulate_own_speaking(on, cx))
                });
            session.frame();
            match done {
                Ok(Ok(())) => "ok".to_owned(),
                Ok(Err(why)) => format!("err {why}"),
                Err(e) => format!("err {e}"),
            }
        }
        // Tests: what the overlay's support is, as Settings › Voice reads it (`available`, `no-layer-shell`, `no-x11`).
        (Some("overlay-support"), Some(which), None) => {
            use crate::screens::overlay::OverlaySupport;
            use crate::screens::overlay::controller::{NO_LAYER_SHELL, NO_X11};
            let support = match which {
                "available" => OverlaySupport::Available,
                "no-layer-shell" => OverlaySupport::Unavailable(NO_LAYER_SHELL),
                "no-x11" => OverlaySupport::Unavailable(NO_X11),
                other => return Some(format!("err unknown overlay support `{other}`")),
            };
            let window = session.window();
            let done = session
                .cx
                .update_window(window, |_, _: &mut Window, cx: &mut App| {
                    cx.set_global(support);
                    cx.refresh_windows();
                });
            session.frame();
            match done {
                Ok(()) => "ok".to_owned(),
                Err(e) => format!("err {e}"),
            }
        }
        // Tests: the overlay's view, scripted, in a plain window of its own that the session follows.
        (Some("overlay-sim"), Some(what), None) => {
            let from = session.window();
            let opened = session
                .cx
                .update(|cx| crate::screens::overlay::simulate(what, cx));
            match opened {
                Ok(to) => {
                    handed_over(from, to);
                    session.frame();
                    "ok".to_owned()
                }
                Err(why) => format!("err {why}"),
            }
        }
        (Some("rest"), None, None) => {
            session.rest();
            "ok".to_owned()
        }
        (Some("pointer"), None, None) => {
            let p = session.pointer();
            format!("ok {} {}", f32::from(p.x), f32::from(p.y))
        }
        (Some("elements"), None, None) => {
            session.frame();
            let window = session.window().window_id();
            let mut all: Vec<String> = with_bounds(|map| {
                map.iter()
                    .filter(|((w, _), _)| *w == window)
                    .map(|((_, id), b)| format!("{id} {}", rect(b)))
                    .collect()
            });
            all.sort();
            format!("ok {}", all.join(";")).trim_end().to_owned()
        }
        (Some("traffic-lights"), None, None) => {
            let (x, y, w, h) = crate::MAC_TRAFFIC_LIGHTS;
            format!("ok {x} {y} {w} {h}")
        }
        (Some("text-bounds"), None, None) => {
            format!("ok {}", text_bounds_json(&session.text_bounds()))
        }
        (Some("platform-labels"), None, None) => {
            let pairs: Vec<[String; 2]> = crate::key_labels::platform_label_pairs()
                .into_iter()
                .map(|(l, p)| [l, p])
                .collect();
            format!(
                "ok {}",
                serde_json::to_string(&pairs).expect("string pairs are JSON")
            )
        }
        (Some("a11y"), None, None) => match session.a11y() {
            json if json.is_empty() => "none".to_owned(),
            json => format!("ok {json}"),
        },
        (Some("effects"), None, None) => {
            if session.effects_layer() {
                "ok on".to_owned()
            } else {
                "ok off".to_owned()
            }
        }
        (Some("fixture"), None, None) => match &session.fixture {
            Some(line) => format!("ok {line}"),
            None => "none".to_owned(),
        },
        (Some("log"), None, None) => {
            session.frame();
            let log = HARNESS_LOG.with(|l| l.borrow().join(";"));
            format!("ok {log}").trim_end().to_owned()
        }
        (Some("screenshot"), Some(_), _) => {
            let path = line.trim_start().strip_prefix("screenshot")?.trim();
            match session.screenshot(path) {
                Ok((w, h)) => format!("ok {w} {h}"),
                Err(why) => format!("err {why}"),
            }
        }
        (Some("quit"), None, None) => return None,
        _ => format!("err unknown command ({AUTOMATION_MARKER})"),
    };
    Some(reply)
}

/// Runs the automation server until `quit` or end of input. `args` is the process argv
/// (`--automation`, `--instance <path>`, `--shot <path>`, `--harness`; see the module doc).
pub fn run(args: Vec<String>) {
    let value = |flag: &str| {
        args.iter()
            .position(|arg| arg == flag)
            .and_then(|i| args.get(i + 1))
            .map(std::path::PathBuf::from)
    };
    let mode = if args.iter().any(|a| a == "--harness") {
        Mode::Harness
    } else {
        let launch = match value("--instance") {
            Some(path) if path.extension().is_some_and(|e| e == "json") => {
                let fixture = match crate::fixture::Fixture::load(&path, value("--shot").as_deref())
                {
                    Ok(fixture) => fixture,
                    // The launch fails, loudly and before `ready`: the driver reports this line.
                    Err(e) => {
                        println!("error the fixture {} does not load: {e}", path.display());
                        std::process::exit(2);
                    }
                };
                crate::app::Launch::fixture(fixture)
            }
            Some(root) => crate::app::Launch::live(
                Some(root),
                std::sync::Arc::new(dilla_client::keychain::MemoryKeychain::new()),
            ),
            None => crate::app::Launch::empty(),
        };
        Mode::App(Box::new(launch))
    };
    // Every line of text reports its box; the parity test's negative control asks every line for a missing family.
    gpui::set_paint_probe(gpui::PaintProbe {
        text: Some(gpui_text_probe),
        opaque_quad: Some(gpui_quad_probe),
    });
    dilla_desktop_ui::text::set_hooks(dilla_desktop_ui::text::Hooks {
        report: Some(text_probe),
        family: std::env::var_os(FALLBACK_FONT_VAR).map(|_| "Dilla Parity Missing Font"),
        hidden: std::env::var_os(HIDE_TEXT_VAR).is_some(),
    });
    let drawn_fixture = matches!(&mode, Mode::App(launch) if launch.fixture.is_some());
    // A drawn fixture runs under the web shooter's locale (en-US), pinned in the app, not through the environment: the
    // environment is bypassed by `LANGUAGE` on Unix and not read at all on macOS.
    if drawn_fixture {
        crate::format::pin_locale("en-US");
        // And in the web shooter's zone, UTC: the process's `TZ` and the machine's zone decide nothing a frame draws.
        crate::format::pin_utc();
    }
    let mut session = Session::open(mode);
    // A drawn fixture's clock is frozen (the web shooter's is): a toast stays on screen for the frame.
    if drawn_fixture {
        session
            .cx
            .update(dilla_desktop_ui::components::toast::freeze);
    }
    let mut out = std::io::stdout().lock();
    writeln!(out, "ready {AUTOMATION_MARKER}")
        .and_then(|()| out.flush())
        .ok();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let reply = handle(&mut session, &line);
        let quitting = reply.is_none();
        writeln!(out, "{}", reply.as_deref().unwrap_or("ok"))
            .and_then(|()| out.flush())
            .ok();
        if quitting {
            break;
        }
    }
}

/// `emoji-sim pick`'s file: a 128 px PNG, a warm diagonal gradient under a light disc, so the add dialog's preview shows a
/// picture rather than a flat square.
fn emoji_sim_png() -> Vec<u8> {
    let side = 128u32;
    let img = image::RgbaImage::from_fn(side, side, |x, y| {
        let (dx, dy) = (x as f32 - 64.0, y as f32 - 64.0);
        if dx * dx + dy * dy < 30.0 * 30.0 {
            return image::Rgba([250, 214, 110, 255]);
        }
        let t = (x + y) as f32 / (2 * side) as f32;
        image::Rgba([
            (230.0 - 80.0 * t) as u8,
            (90.0 + 40.0 * t) as u8,
            (70.0 + 120.0 * t) as u8,
            255,
        ])
    });
    let mut out = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .expect("a PNG encodes into memory");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_zero_advance_glyph_shows_with_the_glyph_its_cluster_ends() {
        let g = |x0: f32, x1: f32| GlyphBox {
            start: 0,
            end: 0,
            x0,
            x1,
        };
        // CoreText's couple-with-a-heart: three zero-advance glyphs, then the one that draws it, then a letter.
        let glyphs = [
            g(10.0, 10.0),
            g(10.0, 10.0),
            g(10.0, 10.0),
            g(10.0, 30.0),
            g(30.0, 38.0),
        ];
        assert_eq!(
            cluster_shown(&glyphs, vec![false, false, false, true, true]),
            vec![true, true, true, true, true]
        );
        // A cluster cut off with its drawing glyph stays hidden.
        assert_eq!(
            cluster_shown(&glyphs, vec![false, false, false, false, true]),
            vec![false, false, false, false, true]
        );
        // A zero-advance glyph at the row's end keeps its own answer.
        let end = [g(0.0, 8.0), g(8.0, 8.0)];
        assert_eq!(cluster_shown(&end, vec![true, false]), vec![true, false]);
    }

    #[test]
    fn notify_demo_builds_a_channel_message_notification() {
        use dilla_client::features::notify::NotificationKind;
        let n = demo_notification();
        assert_eq!(n.kind, NotificationKind::Mention);
        assert_eq!(
            (n.title.as_str(), n.body.as_str(), n.tag.as_str()),
            ("#general · Midgard", "Raid at nine?", "demo")
        );
        assert!(n.channel.is_none());
    }

    #[test]
    fn chords_become_keystrokes() {
        let k = parse_chord("ctrl-shift-m").unwrap();
        assert!(k.modifiers.control && k.modifiers.shift && !k.modifiers.alt);
        assert_eq!((k.key.as_str(), k.key_char), ("m", None));
        let enter = parse_chord("enter").unwrap();
        assert_eq!((enter.key.as_str(), enter.key_char), ("enter", None));
        let a = parse_chord("shift-a").unwrap();
        assert_eq!(a.key_char.as_deref(), Some("A"));
        assert_eq!(parse_chord("space").unwrap().key_char.as_deref(), Some(" "));
        // Fn, like Ctrl, Alt and Cmd, keeps a key from typing: no platform sends its text to the input handler.
        assert_eq!(parse_chord("fn-a").unwrap().key_char, None);
        assert!(parse_chord("hyper-k").is_err());
        assert!(parse_chord("").is_err());
    }

    struct Blank;
    impl Render for Blank {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    /// The start window hands its client to the workspace window and closes (`AppView::open_workspace`): the session
    /// draws, clicks and types into the window the client ends up in, through any number of hand-overs.
    #[gpui::test]
    fn the_session_follows_the_window_the_client_is_handed_to(cx: &mut gpui::TestAppContext) {
        let open = |cx: &mut gpui::TestAppContext| -> AnyWindowHandle {
            cx.add_window(|_, _| Blank).into()
        };
        let (start, workspace, again, other) = (open(cx), open(cx), open(cx), open(cx));
        assert_eq!(followed(start), start, "no hand-over yet");
        handed_over(start, workspace);
        handed_over(workspace, again);
        assert_eq!(followed(start), again);
        assert_eq!(followed(workspace), again);
        assert_eq!(followed(other), other, "another window is not moved");
    }

    /// Two windows paint a probe of the same id at different sizes: each is read back with its own bounds, whichever
    /// painted last (the registry once kept one entry per id, so parallel tests read each other's paints).
    #[gpui::test]
    fn a_probe_is_read_back_per_window(cx: &mut gpui::TestAppContext) {
        struct Probed(f32);
        impl Render for Probed {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
                    .w(px(self.0))
                    .h(px(10.))
                    .child(bounds_probe("per-window-probe"))
            }
        }
        let a: AnyWindowHandle = cx.add_window(|_, _| Probed(100.)).into();
        let b: AnyWindowHandle = cx.add_window(|_, _| Probed(200.)).into();
        let (wa, wb) = (a.window_id(), b.window_id());
        for window in [a, b, a] {
            cx.update_window(window, |_, w: &mut Window, cx: &mut App| {
                w.refresh();
                w.draw(cx).clear(cx);
            })
            .expect("draw");
        }
        let width = |w| probed(w, "per-window-probe").map(|r| f32::from(r.size.width));
        assert_eq!(width(wa), Some(100.));
        assert_eq!(width(wb), Some(200.));
    }

    /// The same for text lines: two windows each paint one line of a different width, and each reports only its own (the
    /// registry is cleared by the driver's frame, so each window paints once here).
    #[gpui::test]
    fn a_text_line_is_read_back_per_window(cx: &mut gpui::TestAppContext) {
        struct Lined(f32);
        impl Render for Lined {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().w(px(self.0)).h(px(10.)).child(
                    canvas(
                        |bounds, window, _| record_box(window, bounds),
                        |_, (), _, _| {},
                    )
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
                )
            }
        }
        let a: AnyWindowHandle = cx.add_window(|_, _| Lined(100.)).into();
        let b: AnyWindowHandle = cx.add_window(|_, _| Lined(200.)).into();
        let (wa, wb) = (a.window_id(), b.window_id());
        for window in [a, b] {
            cx.update_window(window, |_, w: &mut Window, cx: &mut App| {
                w.refresh();
                w.draw(cx).clear(cx);
            })
            .expect("draw");
        }
        let widths = |w| -> Vec<f32> {
            text_lines(w)
                .iter()
                .map(|r| f32::from(r.bounds.size.width))
                .collect()
        };
        // A window's frames each add their line (the driver clears them per frame), so judge by what is there: only
        // its own width, and some.
        for (window, want) in [(wa, 100.), (wb, 200.)] {
            let got = widths(window);
            assert!(!got.is_empty(), "the window painted a line");
            assert!(got.iter().all(|w| *w == want), "{got:?} is not all {want}");
        }
    }

    /// What a test window paints, as the driver's frame reads it: the lines `text_lines` reports after one paint.
    fn painted<V: Render + 'static>(
        cx: &mut gpui::TestAppContext,
        view: impl FnOnce() -> V,
    ) -> Vec<TextLine> {
        dilla_desktop_ui::text::set_hooks(dilla_desktop_ui::text::Hooks {
            report: Some(text_probe),
            ..Default::default()
        });
        gpui::set_paint_probe(gpui::PaintProbe {
            text: Some(gpui_text_probe),
            opaque_quad: Some(gpui_quad_probe),
        });
        let window: AnyWindowHandle = cx.add_window(|_, _| view()).into();
        // Opening the window painted it once: judge one paint.
        TEXT.with(|t| t.borrow_mut().clear());
        OCCLUDERS.with(|o| o.borrow_mut().clear());
        cx.update_window(window, |_, w: &mut Window, cx: &mut App| {
            w.refresh();
            w.draw(cx).clear(cx);
        })
        .expect("draw");
        text_lines(window.window_id())
    }

    struct Scene(Box<dyn Fn() -> gpui::AnyElement>);
    impl Render for Scene {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            (self.0)()
        }
    }

    /// The strings of `lines` (the text mask's boxes with no string left out).
    fn texts(lines: &[TextLine]) -> Vec<&str> {
        lines
            .iter()
            .map(|l| l.text.as_str())
            .filter(|t| !t.is_empty())
            .collect()
    }

    /// The listed lines with a string.
    fn listed(lines: Vec<TextLine>) -> Vec<TextLine> {
        lines.into_iter().filter(|l| !l.text.is_empty()).collect()
    }

    /// Mono 10px lines are 6px per character (`MONO_ADVANCE` 0.6), the glyphs 0.125px right of the box (`SKIA_PEN_DX`):
    /// glyph i spans [0.125 + 6i, 0.125 + 6(i + 1)]. This is a 16px line of `name` at the origin with opaque black quads at
    /// `covers` (x, y, w, h) painted after it.
    fn covered_line(name: &'static str, covers: Vec<(f32, f32, f32, f32)>) -> Scene {
        Scene(Box::new(move || {
            let mut root = div().relative().size_full().child(
                div()
                    .absolute()
                    .left(px(0.))
                    .top(px(0.))
                    .child(dilla_desktop_ui::text::line(
                        name,
                        px(10.),
                        16.,
                        gpui::white(),
                    )),
            );
            for (x, y, w, h) in covers.clone() {
                root = root.child(
                    div()
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .w(px(w))
                        .h(px(h))
                        .bg(gpui::black()),
                );
            }
            root.into_any_element()
        }))
    }

    /// Text GPUI paints itself (a plain `.child("..")`, an editor's value) reports its string: no `Line` paints it.
    #[gpui::test]
    fn plain_styled_text_is_reported(cx: &mut gpui::TestAppContext) {
        let lines = painted(cx, || {
            Scene(Box::new(|| {
                div()
                    .w(px(300.))
                    .text_size(px(13.))
                    .child("Password and second factors")
                    .into_any_element()
            }))
        });
        assert_eq!(texts(&lines), ["Password and second factors"], "{lines:?}");
    }

    /// A wrapped plain text is one group, its rows in order.
    #[gpui::test]
    fn a_wrapped_plain_text_is_one_group(cx: &mut gpui::TestAppContext) {
        let lines = painted(cx, || {
            Scene(Box::new(|| {
                div()
                    .w(px(60.))
                    .text_size(px(13.))
                    .child("aaaa bbbb cccc dddd eeee ffff")
                    .into_any_element()
            }))
        });
        let lines = listed(lines);
        assert!(lines.len() >= 3, "{lines:?}");
        assert!(lines.iter().all(|l| l.group == lines[0].group), "{lines:?}");
        assert_eq!(
            texts(&lines).concat().replace(' ', ""),
            "aaaabbbbccccddddeeeeffff"
        );
    }

    /// Text at opacity 0 (the "Read aloud" button until it has the focus) is not drawn, so it is not reported.
    #[gpui::test]
    fn invisible_text_is_not_reported(cx: &mut gpui::TestAppContext) {
        let lines = painted(cx, || {
            Scene(Box::new(|| {
                div()
                    .child(div().opacity(0.0).child("Read aloud"))
                    .child(div().child("shown"))
                    .into_any_element()
            }))
        });
        assert_eq!(texts(&lines), ["shown"], "{lines:?}");
    }

    /// The glyph rule (R6), horizontally: a glyph is shown when at least half its advance is visible. Glyph 1 of "abcdef"
    /// spans [6.125, 12.125]; a cover to x 9 leaves 52 % of it, a cover to x 10 leaves 35 %.
    #[gpui::test]
    fn a_glyph_shows_when_half_its_advance_does(cx: &mut gpui::TestAppContext) {
        let lines = painted(cx, || covered_line("abcdef", vec![(0., 0., 9., 16.)]));
        assert_eq!(
            texts(&lines),
            ["bcdef"],
            "over half visible is shown: {lines:?}"
        );
        let lines = painted(cx, || covered_line("abcdef", vec![(0., 0., 10., 16.)]));
        assert_eq!(texts(&lines), ["cdef"], "under half is not: {lines:?}");
    }

    /// The first glyph right of a cover that hides the left part of a row is listed: a cover ending at the glyph's left
    /// edge (x 6, the glyph spans [6.125, 12.125]) and one overlapping it by a third (x 8).
    #[gpui::test]
    fn the_first_glyph_right_of_a_cover_is_listed(cx: &mut gpui::TestAppContext) {
        let lines = painted(cx, || covered_line("abcdef", vec![(0., 0., 6., 16.)]));
        assert_eq!(
            texts(&lines),
            ["bcdef"],
            "cover ends at the glyph: {lines:?}"
        );
        let lines = painted(cx, || covered_line("abcdef", vec![(0., 0., 8., 16.)]));
        assert_eq!(
            texts(&lines),
            ["bcdef"],
            "cover overlaps a third: {lines:?}"
        );
        // The same with the cover on a row of a text box in a list of rows (an earlier row hidden by it, not this one).
        let lines = painted(cx, || covered_line("abcdef", vec![(0., 20., 8., 16.)]));
        assert_eq!(
            texts(&lines),
            ["abcdef"],
            "a cover below the row hides nothing: {lines:?}"
        );
    }

    /// A rounded corner leaves the text beside it showing: the popup's corner (radius 8) starts 4px below the line's top, so
    /// at the line's middle its edge is 1.07px in from the box edge and glyph 2 of "abcdef" ([12.125, 18.125]) keeps over
    /// half of its advance beside a cover whose box ends at x 16 (35 % with a square corner).
    #[gpui::test]
    fn a_rounded_corner_leaves_the_text_beside_it_showing(cx: &mut gpui::TestAppContext) {
        let popup = |radius: f32| {
            Scene(Box::new(move || {
                div()
                    .relative()
                    .size_full()
                    .child(div().absolute().left(px(0.)).top(px(0.)).child(
                        dilla_desktop_ui::text::line("abcdef", px(10.), 16., gpui::white()),
                    ))
                    .child(
                        div()
                            .absolute()
                            .left(px(0.))
                            .top(px(4.))
                            .w(px(16.))
                            .h(px(60.))
                            .rounded(px(radius))
                            .bg(gpui::black()),
                    )
                    .into_any_element()
            }))
        };
        let lines = painted(cx, || popup(8.));
        assert_eq!(texts(&lines), ["cdef"], "rounded: {lines:?}");
        let lines = painted(cx, || popup(0.));
        assert_eq!(texts(&lines), ["def"], "square: {lines:?}");
    }

    /// The rule at exactly half, on bare numbers (layout snaps boxes, so a painted test cannot sit on the line).
    #[test]
    fn a_glyph_at_exactly_half_shows() {
        let clip = Bounds::new(gpui::point(px(0.), px(0.)), gpui::size(px(100.), px(100.)));
        let cover = |x: f32, w: f32| Cover {
            bounds: Bounds::new(gpui::point(px(x), px(0.)), gpui::size(px(w), px(100.))),
            radii: [0.0; 4],
        };
        // A glyph 10..20, 10px tall at 0..10: covered 10..15 leaves exactly half, 10..15.5 less.
        assert!(glyph_shown(10., 20., 0., 10., clip, &[cover(10., 5.)]));
        assert!(!glyph_shown(10., 20., 0., 10., clip, &[cover(10., 5.5)]));
        // The same for a clip that leaves half (clip 15..), and for the vertical half.
        let right = Bounds::new(gpui::point(px(15.), px(0.)), gpui::size(px(85.), px(100.)));
        assert!(glyph_shown(10., 20., 0., 10., right, &[]));
        let low = Bounds::new(gpui::point(px(0.), px(5.)), gpui::size(px(100.), px(95.)));
        assert!(glyph_shown(10., 20., 0., 10., low, &[]), "half the height");
        let lower = Bounds::new(gpui::point(px(0.), px(5.5)), gpui::size(px(100.), px(95.)));
        assert!(
            !glyph_shown(10., 20., 0., 10., lower, &[]),
            "under half the height"
        );
    }

    /// The row rule (R6), vertically: a row is listed when at least half its height is visible. The line is 16px tall.
    #[gpui::test]
    fn a_row_is_listed_when_half_its_height_is(cx: &mut gpui::TestAppContext) {
        let lines = painted(cx, || covered_line("abcdef", vec![(0., 0., 100., 8.)]));
        assert_eq!(
            texts(&lines),
            ["abcdef"],
            "half visible is listed: {lines:?}"
        );
        let lines = painted(cx, || covered_line("abcdef", vec![(0., 0., 100., 9.)]));
        assert!(texts(&lines).is_empty(), "less is not: {lines:?}");
    }

    /// A cover in the middle of a row that leaves it showing on both sides lists the two pieces separately, left to right.
    #[gpui::test]
    fn a_cover_in_the_middle_splits_a_row_into_pieces(cx: &mut gpui::TestAppContext) {
        let lines = painted(cx, || covered_line("abcdef", vec![(12., 0., 12., 16.)]));
        let pieces = listed(lines);
        assert_eq!(texts(&pieces), ["ab", "ef"], "{pieces:?}");
        assert_ne!(pieces[0].group, pieces[1].group, "separate entries");
        assert!(pieces[0].bounds.origin.x < pieces[1].bounds.origin.x);
    }

    /// A piece cut at a space does not begin with it: "abc def" with "abc" covered lists "def".
    #[gpui::test]
    fn a_piece_does_not_begin_at_the_space_it_was_cut_at(cx: &mut gpui::TestAppContext) {
        let lines = painted(cx, || covered_line("abc def", vec![(0., 0., 18., 16.)]));
        assert_eq!(texts(&lines), ["def"], "{lines:?}");
    }

    /// A translucent layer hides nothing.
    #[gpui::test]
    fn a_translucent_layer_hides_nothing(cx: &mut gpui::TestAppContext) {
        let lines = painted(cx, || {
            Scene(Box::new(|| {
                div()
                    .relative()
                    .size_full()
                    .child(
                        div()
                            .absolute()
                            .top(px(0.))
                            .child(dilla_desktop_ui::text::line(
                                "abcdef",
                                px(12.),
                                16.,
                                gpui::white(),
                            )),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(px(0.))
                            .top(px(0.))
                            .w(px(100.))
                            .h(px(16.))
                            .bg(gpui::black().opacity(0.5)),
                    )
                    .into_any_element()
            }))
        });
        assert_eq!(texts(&lines), ["abcdef"], "{lines:?}");
    }

    /// Two lines flush under each other with no group (a name over its status) stay two lines, however they sit.
    #[gpui::test]
    fn a_name_over_its_status_stays_two_lines(cx: &mut gpui::TestAppContext) {
        let lines = painted(cx, || {
            Scene(Box::new(|| {
                let l =
                    |t: &'static str| dilla_desktop_ui::text::line(t, px(12.), 16., gpui::white());
                div()
                    .flex()
                    .flex_col()
                    .child(l("Lin"))
                    .child(l("Not compared yet"))
                    .into_any_element()
            }))
        });
        let lines = listed(lines);
        assert_eq!(texts(&lines), ["Lin", "Not compared yet"], "{lines:?}");
        assert_ne!(lines[0].group, lines[1].group, "no flush join: {lines:?}");
    }

    /// Rows of GPUI's wrapped text share the group of their own paint call, even when the first row is clipped away: the
    /// later rows never take the group of another paragraph.
    #[gpui::test]
    fn a_clipped_first_row_does_not_lend_its_group(cx: &mut gpui::TestAppContext) {
        let lines = painted(cx, || {
            Scene(Box::new(|| {
                let wrapped = |text: &'static str| {
                    div()
                        .w(px(60.))
                        .text_size(px(13.))
                        .line_height(px(16.))
                        .child(text)
                };
                div()
                    .flex()
                    .flex_col()
                    .child(wrapped("aaaa bbbb cccc dddd"))
                    // A second paragraph whose first row lies above the clip.
                    .child(
                        div().h(px(20.)).overflow_hidden().child(
                            div()
                                .relative()
                                .top(px(-17.))
                                .child(wrapped("eeee ffff gggg hhhh")),
                        ),
                    )
                    .into_any_element()
            }))
        });
        let lines = listed(lines);
        let group_of = |t: &str| lines.iter().find(|l| l.text.contains(t)).map(|l| l.group);
        assert!(
            group_of("aaaa").is_some() && group_of("ffff").is_some(),
            "{lines:?}"
        );
        assert_ne!(group_of("aaaa"), group_of("ffff"), "{lines:?}");
        assert!(
            group_of("eeee").is_none(),
            "the first row is clipped away: {lines:?}"
        );
    }

    /// A message body's inline run is one wrapped text (`layout_inline`): its lines share one group.
    #[gpui::test]
    fn a_message_bodys_inline_run_is_one_group(cx: &mut gpui::TestAppContext) {
        let lines = painted(cx, || {
            Scene(Box::new(|| {
                let parts = crate::screens::messages::markdown::parse_markdown(
                    "aaaa bbbb cccc dddd eeee ffff gggg hhhh",
                    &|t| crate::screens::messages::markdown::Pill {
                        label: t.to_owned(),
                        me: false,
                        broadcast: false,
                        user: None,
                        channel: None,
                    },
                    &crate::screens::messages::markdown::no_emoji,
                );
                let laid = crate::screens::messages::body::layout(&parts, 80., gpui::white());
                div()
                    .relative()
                    .w(px(80.))
                    .h(px(laid.height))
                    .children(laid.elements)
                    .into_any_element()
            }))
        });
        let lines = listed(lines);
        assert!(lines.len() >= 3, "{lines:?}");
        assert!(lines.iter().all(|l| l.group == lines[0].group), "{lines:?}");
    }

    /// The wrapped lines of an onboarding body paragraph (which lays its lines out one `Line` each) are one group.
    #[gpui::test]
    fn an_onboarding_paragraph_is_one_group(cx: &mut gpui::TestAppContext) {
        let lines = painted(cx, || {
            Scene(Box::new(|| {
                dilla_desktop_ui::components::onboarding::frame::body_paragraph(
                    "In the app, add an account and scan this code. If you cannot scan it, type the setup key instead.",
                    gpui::white(),
                )
                .into_any_element()
            }))
        });
        let lines = listed(lines);
        assert!(lines.len() >= 3, "{lines:?}");
        assert!(lines.iter().all(|l| l.group == lines[0].group), "{lines:?}");
    }

    /// A text a clip cuts lists the glyphs that show (the same rule as for a cover): in a 39px box the 7th glyph of 6px
    /// ([36.125, 42.125]) has 48 % of its advance inside and is not listed, in a 40px box 65 % and it is.
    #[gpui::test]
    fn clipped_text_reports_what_it_shows(cx: &mut gpui::TestAppContext) {
        let clipped = |width: f32| {
            Scene(Box::new(move || {
                div()
                    .w(px(width))
                    .overflow_hidden()
                    .child(dilla_desktop_ui::text::line(
                        "abcdefghijklmnop",
                        px(10.),
                        16.,
                        gpui::white(),
                    ))
                    .into_any_element()
            }))
        };
        let lines = painted(cx, || clipped(39.));
        assert_eq!(texts(&lines), ["abcdef"], "{lines:?}");
        let lines = painted(cx, || clipped(40.));
        assert_eq!(texts(&lines), ["abcdefg"], "{lines:?}");
    }

    /// The `text-bounds` reply carries each line's drawn string: an ellipsised line reports the text after the cut, with
    /// its "…", and the lines of a 3-line paragraph share one group (a line of its own has one of its own).
    #[gpui::test]
    fn text_bounds_reply_carries_the_drawn_string(cx: &mut gpui::TestAppContext) {
        use dilla_desktop_ui::text::{self, Hooks};
        struct Texts;
        impl Render for Texts {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let size = px(12.);
                let paragraph = text::paragraph("aaaa bbbb cccc", size, 18., gpui::black(), 40.);
                div()
                    .flex()
                    .flex_col()
                    .w(px(120.))
                    .child(
                        div().w(px(60.)).child(
                            text::line("a long name that does not fit", size, 18., gpui::black())
                                .ellipsis(),
                        ),
                    )
                    .child(text::line("short", size, 18., gpui::black()))
                    .children(paragraph)
            }
        }
        text::set_hooks(Hooks {
            report: Some(text_probe),
            ..Default::default()
        });
        let window: AnyWindowHandle = cx.add_window(|_, _| Texts).into();
        // Opening the window painted it once: judge one paint, the one the driver's frame clears the rest for.
        TEXT.with(|t| t.borrow_mut().clear());
        cx.update_window(window, |_, w: &mut Window, cx: &mut App| {
            w.refresh();
            w.draw(cx).clear(cx);
        })
        .expect("draw");
        let lines = text_lines(window.window_id());
        let reply: serde_json::Value =
            serde_json::from_str(&text_bounds_json(&lines)).expect("the reply is JSON");
        let rows = reply.as_array().expect("an array");
        assert!(
            rows.iter()
                .all(|r| r.as_array().is_some_and(|r| r.len() == 6))
        );
        let text_of = |r: &serde_json::Value| r[5].as_str().unwrap().to_owned();
        let cut = rows
            .iter()
            .find(|r| text_of(r).starts_with("a long"))
            .expect("the ellipsised line");
        assert!(text_of(cut).ends_with('…'), "{}", text_of(cut));
        assert!(text_of(cut).chars().count() < "a long name that does not fit".chars().count());
        let group_of = |t: &str| {
            rows.iter()
                .filter(|r| text_of(r) == t)
                .map(|r| r[4].as_u64().unwrap())
                .collect::<Vec<_>>()
        };
        let wrapped: Vec<u64> = ["aaaa", "bbbb", "cccc"]
            .iter()
            .flat_map(|t| group_of(t))
            .collect();
        assert_eq!(wrapped.len(), 3, "the paragraph's three lines: {rows:?}");
        assert!(
            wrapped.iter().all(|g| *g == wrapped[0] && *g != 0),
            "one group: {wrapped:?}"
        );
        let own = group_of("short");
        assert_eq!(own.len(), 1);
        assert_ne!(
            own[0], wrapped[0],
            "a line of its own is no part of the paragraph"
        );
    }

    #[test]
    fn hex_is_strict() {
        assert_eq!(unhex("68c3a9").as_deref(), Some("h\u{e9}"));
        assert_eq!(unhex("").as_deref(), Some(""));
        // `from_str_radix` takes "+a" as 10: a signed pair must not pass for a byte.
        assert_eq!(unhex("+a"), None);
        assert_eq!(unhex("-a"), None);
        assert_eq!(unhex("6"), None);
        assert_eq!(unhex("zz"), None);
        assert_eq!(unhex("c3"), None, "a lone UTF-8 lead byte is not text");
    }
}
