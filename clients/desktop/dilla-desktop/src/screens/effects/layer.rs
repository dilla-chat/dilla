//! The effects layer: one per main window, the last child of `AppView`'s root. It draws the scene's snow in one paint
//! pass (one `canvas`, `paint_quad` and `paint_path` inside it), takes no pointer event, no focus and no a11y node, and
//! asks for frames only while snow moves.

use std::time::Instant;

use dilla_desktop_ui::ledge::{self, LedgeRect, LedgeShape};
use gpui::{
    Bounds, Context, Hsla, IntoElement, Path, PathBuilder, Pixels, Render, Rgba, Styled, Window,
    WindowId, canvas, deferred, linear_color_stop, linear_gradient, point, px, quad, rgb, size,
    transparent_black,
};

use super::sim::rules::{FrameBudget, Mode, PauseInputs, PauseReason, pause_reason};
use super::sim::{EffectsRng, Field, LedgeGeom, MAX_PIECES, Outline, Piece, Piles, WINTER_FLAKES};

/// The layer is drawn over everything, dialogs and menus included.
pub const EFFECTS_PRIORITY: usize = usize::MAX;

/// Winter's flakes: white.
const FLAKE: u32 = 0xFFFFFF;
/// A pile's fill runs from white at 96 % (top) to `#C4D8EC` at 92 % (edge).
const PILE_TOP: (u32, f32) = (0xFFFFFF, 0.96);
const PILE_EDGE: (u32, f32) = (0xC4D8EC, 0.92);
/// The pile's glow, `#8CC4F0`: two outlines under the pile, offset outward by `.0` px, at alpha `.1`.
const GLOW: u32 = 0x8C_C4F0;
const GLOW_RINGS: [(f32, f32); 2] = [(3.0, 0.09), (1.5, 0.18)];
/// 180 degrees runs a gradient from its top to its bottom.
const TOP_TO_BOTTOM: f32 = 180.0;
/// Scratch capacities, allocated once.
const LEDGES_CAP: usize = 128;
const OUTLINE_CAP: usize = 1024;

fn color(hex: u32, alpha: f32) -> Hsla {
    let mut c: Rgba = rgb(hex);
    c.a = alpha;
    c.into()
}

pub struct EffectsLayer {
    window: WindowId,
    field: Field,
    piles: Piles,
    ledges: Vec<LedgeRect>,
    loose: Vec<Piece>,
    outline: Vec<(f32, f32)>,
    rng: EffectsRng,
    /// Since when the window has not been the active one.
    inactive_since: Option<Instant>,
    /// The last running frame; `None` after a start, a resume or a pause (the next interval is not measured).
    last_frame: Option<Instant>,
    budget: FrameBudget,
    /// Running frames: those that moved the snow and asked for the next.
    frames: u64,
    mode: Mode,
    paused: Option<PauseReason>,
    /// The last frame asked for no next one: only `wake` (or a draw for another reason) runs the layer again.
    idle: bool,
    /// Whether flakes are drawn this frame (moving, not paused).
    flakes: bool,
}

fn geom(l: &LedgeRect) -> LedgeGeom {
    LedgeGeom {
        x: f32::from(l.bounds.origin.x),
        top: f32::from(l.bounds.origin.y),
        w: f32::from(l.bounds.size.width),
        max: l.kind.max(),
        room: f32::from(l.room),
        outline: match l.shape {
            LedgeShape::Rounded(r) => Outline::Rounded(f32::from(r)),
            LedgeShape::Circle => Outline::Circle,
        },
    }
}

/// A closed polygon through `points`: the pile's outline pushed outward by `grow` (the top edge up, the lower edge
/// down, the ends sideways).
fn polygon(points: &[(f32, f32)], grow: f32) -> Option<Path<Pixels>> {
    let n = points.len();
    if n < 4 {
        return None;
    }
    let columns = (n - 2) / 2;
    let mut b = PathBuilder::fill();
    for (i, (x, y)) in points.iter().enumerate() {
        let (x, y) = if i == 0 {
            (x - grow, *y)
        } else if i == columns + 1 {
            (x + grow, *y)
        } else if i <= columns {
            (*x, y - grow)
        } else {
            (*x, y + grow)
        };
        let p = point(px(x), px(y));
        if i == 0 {
            b.move_to(p);
        } else {
            b.line_to(p);
        }
    }
    b.close();
    b.build().ok()
}

impl EffectsLayer {
    pub fn new(window_id: WindowId, window: &Window, cx: &mut Context<Self>) -> Self {
        let mut rng = EffectsRng::new(getrandom::u64().unwrap_or(0x5EED_5EED_5EED_5EED));
        let view = window.viewport_size();
        let target = if super::halved(cx) {
            WINTER_FLAKES / 2
        } else {
            WINTER_FLAKES
        };
        Self {
            window: window_id,
            field: Field::new(
                target,
                f32::from(view.width),
                f32::from(view.height),
                &mut rng,
            ),
            piles: Piles::new(),
            ledges: Vec::with_capacity(LEDGES_CAP),
            loose: Vec::with_capacity(MAX_PIECES),
            outline: Vec::with_capacity(OUTLINE_CAP),
            rng,
            inactive_since: None,
            last_frame: None,
            budget: FrameBudget::default(),
            frames: 0,
            mode: Mode::Off,
            paused: None,
            idle: false,
            flakes: false,
        }
    }

    /// Runs the layer again if it had stopped (a pause that may be over, or snow that may fall again).
    pub fn wake(&mut self, cx: &mut Context<Self>) {
        if self.idle && self.mode == Mode::Moving {
            self.last_frame = None;
            cx.notify();
        }
    }

    fn low_power(cx: &gpui::App) -> bool {
        #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
        if let Some(on) = super::hooks::low_power(cx) {
            return on;
        }
        cx.power_mode() == gpui::PowerMode::LowPower
    }

    /// One frame of the layer: reads the scene and the pauses, brings the piles in line with the ledges, moves the snow.
    fn frame(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let mode = super::mode(cx);
        self.field
            .resize(f32::from(bounds.size.width), f32::from(bounds.size.height));
        if mode != self.mode {
            self.mode = mode;
            self.piles.clear();
            self.loose.clear();
            self.last_frame = None;
            if mode == Mode::Still {
                self.field.clear_falling();
            }
        }
        self.flakes = false;
        if mode == Mode::Off {
            self.paused = None;
            self.idle = true;
            return;
        }
        if window.is_window_active() {
            self.inactive_since = None;
        } else if self.inactive_since.is_none() {
            self.inactive_since = Some(now);
        }
        self.paused = pause_reason(&PauseInputs {
            visible: window.is_visible(),
            inactive_for_ms: self
                .inactive_since
                .map(|t| now.saturating_duration_since(t).as_millis() as u64),
            low_power: Self::low_power(cx),
            own_media_full: crate::screens::voice::own_media_shown_full(self.window, cx),
        });
        ledge::visible(self.window, cx, &mut self.ledges);
        self.piles.sync(
            self.ledges.iter().map(|l| (l.key, geom(l))),
            &mut self.rng,
            &mut self.loose,
        );
        let running = mode == Mode::Moving && self.paused.is_none();
        if !running {
            // Still, or paused: what settled stays, still; a pile with nothing yet is drawn at its still height.
            self.loose.clear();
            self.last_frame = None;
            for pile in self.piles.iter_mut() {
                if pile.heights().iter().all(|h| *h == 0.0) {
                    pile.fill_still();
                }
            }
            self.idle = true;
            return;
        }
        self.frames += 1;
        let dt = self.last_frame.map_or(0.0, |t| {
            now.saturating_duration_since(t).as_secs_f32() * 1000.0
        });
        if !self.loose.is_empty() {
            self.field.throw(&self.loose);
            self.loose.clear();
        }
        self.field.step(dt, &mut self.piles, &mut self.rng);
        if self.last_frame.is_some() && self.budget.frame(dt) {
            self.field.set_target(WINTER_FLAKES / 2);
            super::set_halved(cx);
        }
        self.last_frame = Some(now);
        self.flakes = true;
        self.idle = false;
        let id = cx.entity_id();
        window.on_next_frame(move |_, cx| cx.notify(id));
    }

    fn paint(&mut self, window: &mut Window) {
        for pile in self.piles.iter() {
            if !pile.outline(&mut self.outline) {
                continue;
            }
            for (grow, alpha) in GLOW_RINGS {
                if let Some(path) = polygon(&self.outline, grow) {
                    window.paint_path(path, color(GLOW, alpha));
                }
            }
            if let Some(path) = polygon(&self.outline, 0.0) {
                let fill = linear_gradient(
                    TOP_TO_BOTTOM,
                    linear_color_stop(color(PILE_TOP.0, PILE_TOP.1), 0.0),
                    linear_color_stop(color(PILE_EDGE.0, PILE_EDGE.1), 1.0),
                );
                window.paint_path(path, fill);
            }
        }
        if self.flakes {
            for p in self.field.pieces() {
                let bounds = Bounds {
                    origin: point(px(p.x - p.r), px(p.y - p.r)),
                    size: size(px(p.r * 2.0), px(p.r * 2.0)),
                };
                window.paint_quad(quad(
                    bounds,
                    px(p.r),
                    color(FLAKE, p.alpha),
                    0.0,
                    transparent_black(),
                    gpui::BorderStyle::default(),
                ));
            }
        }
    }
}

impl Render for EffectsLayer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity();
        deferred(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, cx| {
                    this.update(cx, |layer, cx| {
                        layer.frame(bounds, window, cx);
                        layer.paint(window);
                    });
                },
            )
            .absolute()
            .inset_0(),
        )
        .with_priority(EFFECTS_PRIORITY)
    }
}

#[cfg(any(test, feature = "automation", feature = "test-hooks"))]
mod probes {
    use super::*;
    use gpui::App;

    fn layer(window: WindowId, cx: &App) -> Option<gpui::Entity<EffectsLayer>> {
        super::super::layer_of(window, cx)
    }

    /// How many running frames the window's layer has had, or `None` without a layer.
    pub fn frames(window: WindowId, cx: &App) -> Option<u64> {
        Some(layer(window, cx)?.read(cx).frames)
    }

    /// The columns of every pile, with the kind of the ledge it sits on.
    pub fn heights(window: WindowId, cx: &App) -> Vec<(ledge::LedgeKind, Vec<f32>)> {
        let Some(l) = layer(window, cx) else {
            return Vec::new();
        };
        let l = l.read(cx);
        let mut out: Vec<(u64, ledge::LedgeKind, Vec<f32>)> = Vec::new();
        for (key, pile) in l.piles.iter_keyed() {
            if let Some(r) = l.ledges.iter().find(|r| r.key == key) {
                out.push((key, r.kind, pile.heights().to_vec()));
            }
        }
        out.sort_by_key(|(k, ..)| *k);
        out.into_iter().map(|(_, k, h)| (k, h)).collect()
    }

    /// The layer's randomness and flakes start over from `seed`.
    pub fn seed(window: WindowId, seed: u64, cx: &mut App) {
        if let Some(l) = layer(window, cx) {
            l.update(cx, |l, _| {
                l.rng = EffectsRng::new(seed);
                let target = l.field.target();
                let (w, h) = l.field.size();
                l.field = Field::new(target, w, h, &mut l.rng);
                if l.mode == Mode::Still {
                    l.field.clear_falling();
                }
            });
        }
    }

    /// How many flakes the layer keeps falling.
    pub fn flake_target(window: WindowId, cx: &App) -> Option<usize> {
        Some(layer(window, cx)?.read(cx).field.target())
    }

    /// How many pieces exist now.
    pub fn pieces(window: WindowId, cx: &App) -> Option<usize> {
        Some(layer(window, cx)?.read(cx).field.pieces().len())
    }

    /// The capacities of the piece buffer, the ledge scratch, the outline scratch and the loose scratch.
    pub fn capacities(window: WindowId, cx: &App) -> Option<[usize; 4]> {
        let l = layer(window, cx)?;
        let l = l.read(cx);
        Some([
            l.field.capacity(),
            l.ledges.capacity(),
            l.outline.capacity(),
            l.loose.capacity(),
        ])
    }

    /// The pause the last pass found.
    pub fn paused(window: WindowId, cx: &App) -> Option<Option<PauseReason>> {
        Some(layer(window, cx)?.read(cx).paused)
    }
}

#[cfg(any(test, feature = "automation", feature = "test-hooks"))]
pub use probes::{capacities, flake_target, frames, heights, paused, pieces, seed};
