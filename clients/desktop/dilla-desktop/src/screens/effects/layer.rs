//! The effects layer: one per main window, a child of `AppView`'s root between the call's pictures and the top part (the
//! toasts). It draws the scene's falling snow and the piles of the tree's ledges in one paint pass at tree level (one
//! `canvas`, `paint_quad` and `paint_path` inside it), so every deferred draw (a popover, a menu, a dialog, the palette)
//! and the toasts are over it. A dialog's or a popover's pile is painted by that overlay's own ledge, in its paint, from
//! the piles this layer moves ([`ledge::set_pile_painter`]). It takes no pointer event, no focus and no a11y node, and
//! asks for frames only while snow moves.

use std::time::Instant;

use dilla_desktop_ui::ledge::{self, LedgeRect, LedgeShape};
use gpui::{
    Bounds, ContentMask, Context, DispatchPhase, Hsla, IntoElement, MouseMoveEvent, Path,
    PathBuilder, Pixels, Render, Rgba, Styled, Window, WindowId, canvas, linear_color_stop,
    linear_gradient, point, px, quad, rgb, size, transparent_black,
};

use super::paint::{self, Pen};
use super::sim::holidays::{self, Recipe};
use super::sim::motion::frame_k;
use super::sim::rules::{FrameBudget, Mode, PauseInputs, PauseReason, pause_reason};
use super::sim::shake::{COMMAND, Knock, ShakeDetector};
use super::sim::{
    Bit, Bits, Bodies, EffectsRng, Extra, Field, Fx, LedgeGeom, Lying, MAX_PIECES, MIN_LEDGE_W,
    Outline, Parts, Piece, Pile, Piles, Role, Scene, Solid, Solids, Spark, Spot, World, budget,
};

/// Winter's flakes: white.
const FLAKE: u32 = 0xFFFFFF;
/// A pile's fill runs from white at 96 % (top) to `#C4D8EC` at 92 % (edge).
const PILE_TOP: (u32, f32) = (0xFFFFFF, 0.96);
const PILE_EDGE: (u32, f32) = (0xC4D8EC, 0.92);
/// The pile's glow, `#8CC4F0`: two outlines under the pile, offset outward by `.0` px, at alpha `.1`.
const GLOW: u32 = 0x8C_C4F0;
/// (This is the plan's step-4 exception to "one path per pile": the glow is two more outlines, three paths a pile.)
const GLOW_RINGS: [(f32, f32); 2] = [(3.0, 0.09), (1.5, 0.18)];
/// The reference's glow is a blur (deviation 2.5) of the pile's own shape, so it is there only where there is snow and is
/// the fainter the thinner the snow: a strip of thickness t keeps `erf(t / (2 * sqrt(2) * 2.5))` of the full strength,
/// about 0.24 at 1.5 px and 0.6 at 4 px. The offset outlines have no such fall-off, so each vertex's offset is scaled by
/// the snow's thickness at its column, full from `GLOW_FULL_H`, and nothing is offset where there is no snow.
const GLOW_FULL_H: f32 = 4.0;
/// A gap between two running frames longer than this (a sleep, a stall) is not a sample for the frame budget. The snow
/// still steps by it (the step caps it at 50 ms), so a slow machine sees the snow move.
const RESTART_MS: f32 = 1000.0;
/// 180 degrees runs a gradient from its top to its bottom.
const TOP_TO_BOTTOM: f32 = 180.0;
/// Scratch capacities, allocated once.
/// A brush pushes sideways this hard, the way the pointer goes.
const BRUSH_PUSH: f32 = 1.2;
const LEDGES_CAP: usize = 128;
const OUTLINE_CAP: usize = 1024;
const PICTURES_CAP: usize = 32;
const SOLIDS_CAP: usize = 256;
const OVERLAYS_CAP: usize = 16;
const ENDED_CAP: usize = 128;

fn color(hex: u32, alpha: f32) -> Hsla {
    let mut c: Rgba = rgb(hex);
    c.a = alpha;
    c.into()
}

/// What the last pass painted (tests): the flakes' boxes, and each pile's box with the lowest point of its straight run and
/// the opacity it was drawn with.
#[cfg(any(test, feature = "automation", feature = "test-hooks"))]
pub type Painted = (Vec<Bounds<Pixels>>, Vec<(Bounds<Pixels>, f32, f32)>);

pub struct EffectsLayer {
    window: WindowId,
    field: Field,
    piles: Piles,
    ledges: Vec<LedgeRect>,
    /// What the snow cannot enter this frame: the ledge hosts' boxes, the rail's wall, the top bar's ceiling.
    solids: Solids,
    solid_boxes: Vec<Bounds<Pixels>>,
    /// A viewer (the lightbox, a video full screen) is open in the window: nothing of the snow is drawn.
    blank: bool,
    /// The loose snow of piles that moved or went away, as much as the 900 budget has room for (Jonas, 2026-12-18): the rest
    /// stays piled on its box until the next reflow (only snow over its cap falls as room frees), and the snow of a gone
    /// view stays as orphan piles that shed it over the next frames.
    /// (A shake's loose snow comes in its own buffer, never this one.)
    reflow_loose: Vec<Piece>,
    /// Whether a box covers the window below the top bar (a full-screen card): nothing of the snow is seen.
    covered: bool,
    /// A midnight into a scene without snow came while a viewer or a covering card was over the piles: they are kept
    /// under it and thrown (knocked off) once nothing blocks.
    throw_piles: bool,
    outline: Vec<(f32, f32)>,
    /// The smoothed height of each column of the pile being drawn, and the outline grown by one glow ring.
    thick: Vec<f32>,
    glow: Vec<(f32, f32)>,
    /// This frame's picture boxes (the call's video): a flake over one is not drawn.
    pictures: Vec<ledge::PictureBox>,
    /// This frame's occluders (layer, box): what is drawn over a picture shows the snow over it again.
    over: Vec<(usize, bool, Bounds<Pixels>)>,
    /// The ledges of a layer above 0 this frame (a dialog's, a popover's): each paints its own pile. The key and the snow
    /// its pile holds; and the same of the last frame (a change asks the view that draws it to draw again).
    overlays: Vec<Overlay>,
    overlays_before: Vec<Overlay>,
    /// What the last pass painted: the flakes' boxes and the piles' (tests).
    #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
    painted: Painted,
    /// The fragments of broken flakes the last pass painted (tests).
    #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
    painted_frags: Vec<Bounds<Pixels>>,
    /// Flakes a picture hid, over the whole run (tests).
    #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
    hidden: usize,
    rng: EffectsRng,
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
    /// Paused (battery saver, own media full screen) with piled snow still falling off: only the thrown pieces and the
    /// fragments move and are drawn this frame.
    falling_only: bool,
    /// The window's visibility as the last pass and the window's observers saw it (`wake` reads it).
    pub(super) visible: bool,
    /// How many times `wake` ran the layer again, and how many times the layer asked for its next frame (tests).
    #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
    woken: u64,
    #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
    requests: u64,
    /// The window's horizontal origin over time (a shake is a fast back and forth), its last vertical origin and size
    /// (a move with a new size is a resize, not a shake) and the pointer's last place (a brush's direction).
    shake: ShakeDetector,
    last_y: Option<f32>,
    last_size: (f32, f32),
    pointer: Option<(f32, f32)>,
    /// What a shake or a brush knocked off, thrown at once (never `reflow_loose`: that one holds the layout's own snow).
    knocked: Vec<Piece>,
    /// The "Shake it off" knocks still to come, with the ms since the command that each is due at, in order.
    command: Vec<(f32, Knock)>,
    command_ms: f32,
    /// The window's root view: asked to draw again, with its cached parts, when the season goes (the top bar's button goes
    /// with it).
    root: gpui::EntityId,
    /// The view the last frame saw (`super::note_view`); a change of it sheds every pile.
    view: Option<u64>,
    /// How many of the command's knocks the layer has made (tests).
    #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
    command_knocks: u64,
    /// The scene the last running frame drew (`None` until the first): a change is a scene switch (midnight).
    scene: Option<Scene>,
    /// The holiday's own state, its pieces in the air, those lying on the ledges, its sparks and its falling decorations.
    extra: Extra,
    bits: Bits,
    lying: Lying,
    fx: Fx,
    bodies: Bodies,
    /// The scene just started: its pieces are spread over the height at the next running frame.
    fresh_bits: bool,
    /// This frame's ledges as the holidays see them.
    spots: Vec<Spot>,
    /// What fell off a ledge this frame (moved, knocked, brushed), before it goes into `bits`.
    loose_bits: Vec<Bit>,
    /// The sparks whose life ended this step.
    ended: Vec<Spark>,
    /// The pieces in the air that no picture hides, for this paint.
    shown_bits: Vec<Bit>,
    pen: Pen,
    /// How many pieces in the air the last paint drew (tests).
    #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
    painted_bits: usize,
    /// The clip the holiday was last painted under (tests).
    #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
    holiday_clip: Option<Bounds<Pixels>>,
    /// How many times an overlay's view was asked to draw again (tests).
    #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
    overlay_asks: u64,
}

/// A ledge of a layer above 0: its key, the snow drawn on it (px, 0 while nothing is drawn) and how many pieces lie on
/// it.
#[derive(Clone, Copy)]
struct Overlay {
    key: u64,
    snow: f32,
    lying: usize,
}

/// The spot of a ledge, as the holidays see it.
fn spot(l: &LedgeRect) -> Spot {
    let g = geom(l);
    Spot {
        key: l.key,
        x: g.x,
        top: g.top,
        w: g.w,
        room: g.room,
        outline: g.outline,
        role: match l.kind {
            ledge::LedgeKind::MessageAvatar | ledge::LedgeKind::MemberAvatar => Role::Avatar,
            ledge::LedgeKind::Composer => Role::Composer,
            ledge::LedgeKind::VoicePanel => Role::VoicePanel,
            _ => Role::Other,
        },
        layer: l.layer,
        opacity: if l.opacity.is_nan() {
            1.0
        } else {
            l.opacity.clamp(0.0, 1.0)
        },
    }
}

/// What a holiday sees of the window (`World`), from the layer's parts.
fn world<'a>(
    field: &Field,
    solids: &Solids,
    spots: &'a [Spot],
    ended: &'a [Spark],
    t_ms: f64,
) -> World<'a> {
    let (w, h) = field.size();
    let wall = solids.wall();
    World {
        w,
        h,
        ceiling: solids.ceiling(),
        wall: if wall.is_finite() { wall } else { 0.0 },
        spots,
        t_ms,
        ended,
    }
}

/// A clip that cuts a ledge's box by more than this many px leaves only the visible span (less is the host's own border or
/// a fractional scale's ulp).
const CUT_TOLERANCE: f32 = 1.5;
/// Extent of a mask that clips nothing on the right or below (logical px).
const UNBOUNDED: f32 = 1.0e5;

/// The pile geometry of a ledge: its box, or, when a clip (a scroller's edge) cuts it on a side, only the span that shows.
/// The visible span of a cut ledge has a square outline: its rounded corners may be out of view, and a round one drawn at
/// the cut would show snow curving away from where the tile goes on.
fn geom(l: &LedgeRect) -> LedgeGeom {
    let (left, right) = (f32::from(l.bounds.origin.x), f32::from(l.bounds.right()));
    let (clip_left, clip_right) = (f32::from(l.clip.origin.x), f32::from(l.clip.right()));
    let (x0, x1) = (left.max(clip_left), right.min(clip_right));
    let cut = x0 - left > CUT_TOLERANCE || right - x1 > CUT_TOLERANCE;
    let (x, w) = if cut && x1 > x0 {
        (x0, x1 - x0)
    } else {
        (left, right - left)
    };
    LedgeGeom {
        x,
        top: f32::from(l.bounds.origin.y),
        w,
        max: l.kind.max(),
        room: f32::from(l.room),
        outline: match l.shape {
            _ if cut => Outline::Rounded(0.0),
            LedgeShape::Rounded(r) => Outline::Rounded(f32::from(r)),
            LedgeShape::Circle => Outline::Circle,
        },
    }
}

/// `points` (a pile's outline, see `Pile::outline_thick`) pushed outward by `grow`, scaled at each vertex by the snow's
/// thickness `thick[column]`: the top edge up, the lower edge down, the ends sideways. Where there is no snow nothing moves.
/// Into `out` (cleared first).
fn glow_points(points: &[(f32, f32)], thick: &[f32], grow: f32, out: &mut Vec<(f32, f32)>) {
    out.clear();
    let n = thick.len();
    if points.len() != 2 * n + 2 {
        return;
    }
    let k = |col: usize| (thick[col] / GLOW_FULL_H).clamp(0.0, 1.0);
    for (i, (x, y)) in points.iter().enumerate() {
        let moved = if i == 0 {
            (x - grow * k(0), *y)
        } else if i <= n {
            (*x, y - grow * k(i - 1))
        } else if i == n + 1 {
            (x + grow * k(n - 1), *y)
        } else {
            (*x, y + grow * k(2 * n + 1 - i))
        };
        out.push(moved);
    }
}

/// A closed polygon through `points`.
fn polygon(points: &[(f32, f32)]) -> Option<Path<Pixels>> {
    if points.len() < 4 {
        return None;
    }
    let mut b = PathBuilder::fill();
    for (i, (x, y)) in points.iter().enumerate() {
        let p = point(px(*x), px(*y));
        if i == 0 {
            b.move_to(p);
        } else {
            b.line_to(p);
        }
    }
    b.close();
    b.build().ok()
}

/// The reference's pile gradient runs from the top of the ledge's maximum pile (white), `ledge_max` above the ledge's top
/// edge `edge_y`, to 2 px under it (edge colour). A path's gradient spans the path's bounds, which here are the
/// outline's `min_y..max_y` (empty columns of a rounded ledge hang below the edge by their dip), so the stops are the
/// reference's colours at those two heights.
fn fill_stops(min_y: f32, max_y: f32, edge_y: f32, ledge_max: f32) -> (Hsla, Hsla) {
    let at = |y: f32| {
        let t = ((y - (edge_y - ledge_max)) / (ledge_max + 2.0)).clamp(0.0, 1.0);
        let mix = |a: u32, b: u32, shift: u32| {
            let (a, b) = (((a >> shift) & 0xFF) as f32, ((b >> shift) & 0xFF) as f32);
            (a + (b - a) * t) / 255.0
        };
        Hsla::from(Rgba {
            r: mix(PILE_TOP.0, PILE_EDGE.0, 16),
            g: mix(PILE_TOP.0, PILE_EDGE.0, 8),
            b: mix(PILE_TOP.0, PILE_EDGE.0, 0),
            a: PILE_TOP.1 + (PILE_EDGE.1 - PILE_TOP.1) * t,
        })
    };
    (at(min_y), at(max_y))
}

/// A pile's colours: each glow ring's ([`GLOW_RINGS`]) and the fill's two stops ([`fill_stops`]).
struct PileInks {
    glow: [Hsla; 2],
    top: Hsla,
    edge: Hsla,
}

/// The colours of a pile whose outline spans `min_y..max_y`, on a ledge drawn at `opacity`.
fn pile_inks(min_y: f32, max_y: f32, edge_y: f32, ledge_max: f32, opacity: f32) -> PileInks {
    let (top, edge) = fill_stops(min_y, max_y, edge_y, ledge_max);
    PileInks {
        glow: GLOW_RINGS.map(|(_, alpha)| color(GLOW, alpha).opacity(opacity)),
        top: top.opacity(opacity),
        edge: edge.opacity(opacity),
    }
}

/// How strongly the host of the ledge `key` is drawn (as [`spot`] reads it); 1 when the ledge is not listed.
fn opacity_of(ledges: &[LedgeRect], key: u64) -> f32 {
    ledges
        .iter()
        .find(|l| l.key == key)
        .map_or(1.0, |l| spot(l).opacity)
}

/// Paints `pile`'s glow and fill at `opacity` (the scratch buffers are the layer's). Returns the pile's box, the lowest
/// point of its straight run and `opacity` (the `painted` probe), or `None` when it holds no snow.
fn paint_pile(
    pile: &Pile,
    outline: &mut Vec<(f32, f32)>,
    thick: &mut Vec<f32>,
    glow: &mut Vec<(f32, f32)>,
    window: &mut Window,
    opacity: f32,
) -> Option<(Bounds<Pixels>, f32, f32)> {
    if !pile.outline_thick(outline, thick) {
        return None;
    }
    let (lo, hi) = outline.iter().fold(
        (point(f32::MAX, f32::MAX), point(f32::MIN, f32::MIN)),
        |(lo, hi), (x, y)| {
            (
                point(lo.x.min(*x), lo.y.min(*y)),
                point(hi.x.max(*x), hi.y.max(*y)),
            )
        },
    );
    let inks = pile_inks(lo.y, hi.y, pile.geom.top, pile.geom.max, opacity);
    for ((grow, _), ink) in GLOW_RINGS.into_iter().zip(inks.glow) {
        glow_points(outline, thick, grow, glow);
        if let Some(path) = polygon(glow) {
            window.paint_path(path, ink);
        }
    }
    // The lowest point along the straight run of the edge (a rounded edge curves down at its corners).
    let radius = match pile.geom.outline {
        Outline::Rounded(r) => r,
        Outline::Circle => pile.geom.w,
    };
    let (from, to) = (pile.geom.x + radius, pile.geom.x + pile.geom.w - radius);
    let straight = outline
        .iter()
        .filter(|(x, _)| *x >= from && *x <= to)
        .fold(f32::MIN, |m, (_, y)| m.max(*y));
    if let Some(path) = polygon(outline) {
        window.paint_path(
            path,
            linear_gradient(
                TOP_TO_BOTTOM,
                linear_color_stop(inks.top, 0.0),
                linear_color_stop(inks.edge, 1.0),
            ),
        );
    }
    Some((
        Bounds {
            origin: point(px(lo.x), px(lo.y)),
            size: size(px(hi.x - lo.x), px(hi.y - lo.y)),
        },
        straight,
        opacity,
    ))
}

impl EffectsLayer {
    pub fn new(window_id: WindowId, window: &Window, cx: &mut Context<Self>) -> Self {
        let mut rng = EffectsRng::new(getrandom::u64().unwrap_or(0x5EED_5EED_5EED_5EED));
        let view = window.viewport_size();
        // The season's own snow (a holiday with none starts with none); the scene's bits start at its first frame.
        let snow = super::scene(cx).map_or(holidays::WINTER.snow, |s| holidays::recipe(s).snow);
        let target = if super::halved(cx) { snow / 2 } else { snow };
        // The window goes with its layer: the store is closed and the entry forgotten.
        cx.on_release(move |_, cx| super::forget(window_id, cx))
            .detach();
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
            reflow_loose: Vec::with_capacity(MAX_PIECES),
            covered: false,
            throw_piles: false,
            outline: Vec::with_capacity(OUTLINE_CAP),
            solids: Solids::with_capacity(SOLIDS_CAP),
            solid_boxes: Vec::with_capacity(SOLIDS_CAP),
            blank: false,
            pictures: Vec::with_capacity(PICTURES_CAP),
            over: Vec::with_capacity(PICTURES_CAP),
            overlays: Vec::with_capacity(OVERLAYS_CAP),
            overlays_before: Vec::with_capacity(OVERLAYS_CAP),
            #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
            painted: (Vec::new(), Vec::new()),
            #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
            painted_frags: Vec::new(),
            #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
            hidden: 0,
            thick: Vec::with_capacity(OUTLINE_CAP),
            glow: Vec::with_capacity(OUTLINE_CAP),
            rng,
            last_frame: None,
            budget: FrameBudget::default(),
            frames: 0,
            mode: Mode::Off,
            paused: None,
            idle: false,
            flakes: false,
            falling_only: false,
            visible: true,
            #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
            woken: 0,
            #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
            requests: 0,
            shake: ShakeDetector::default(),
            last_y: None,
            last_size: (0.0, 0.0),
            pointer: None,
            knocked: Vec::with_capacity(MAX_PIECES),
            command: Vec::new(),
            command_ms: 0.0,
            view: None,
            root: window.current_view(),
            #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
            command_knocks: 0,
            scene: None,
            extra: Extra::None,
            bits: Bits::new(f32::from(view.width), f32::from(view.height)),
            lying: Lying::new(),
            fx: Fx::new(),
            bodies: Bodies::new(),
            fresh_bits: false,
            spots: Vec::with_capacity(LEDGES_CAP),
            loose_bits: Vec::with_capacity(MAX_PIECES),
            ended: Vec::with_capacity(ENDED_CAP),
            shown_bits: Vec::with_capacity(MAX_PIECES),
            pen: Pen::new(),
            #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
            painted_bits: 0,
            #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
            holiday_clip: None,
            #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
            overlay_asks: 0,
        }
    }

    /// What the scene drawn now puts in the air.
    fn recipe(&self) -> &'static Recipe {
        self.scene.map_or(&holidays::WINTER, holidays::recipe)
    }

    /// The budget's room, given to every kind of piece (`sim::budget`): the field sees the others, and bits, sparks and
    /// bodies are given what is left.
    fn share_room(&mut self) {
        let others = self.bits.len() + self.fx.len() + self.bodies.len();
        self.field.set_others(others);
        let room = budget::room(&[self.field.pieces().len() + self.field.frags().len(), others]);
        self.bits.set_room(room);
        self.fx.set_room(room);
        self.bodies.set_room(room);
        self.lying.set_limit(room);
    }

    /// What fell off the ledges this frame goes into the air (within the room).
    fn throw_loose_bits(&mut self) {
        for b in self.loose_bits.drain(..) {
            if !self.bits.push(b) {
                break;
            }
        }
        self.loose_bits.clear();
    }

    /// Clears every piece of the holiday and its state, quietly.
    fn clear_holiday(&mut self) {
        self.bits.clear();
        self.lying.clear();
        self.fx.clear();
        self.bodies.clear();
        self.loose_bits.clear();
        self.extra = Extra::None;
        self.fresh_bits = false;
    }

    /// Midnight (or the first frame): the scene is now `scene`. The falling snow's target follows its recipe; piles stay only
    /// if both scenes pile (else every one is knocked off, as a view change does; kept and knocked off later while a viewer
    /// or a covering card is over them, and cleared only while nothing runs at all); the
    /// old holiday's pieces and state go quietly, and the new one's state is made.
    fn switch_scene(
        &mut self,
        scene: Scene,
        sheds: bool,
        hold: bool,
        halved: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let recipe = holidays::recipe(scene);
        let half = |n: usize| if halved { n / 2 } else { n };
        self.field.set_target(half(recipe.snow));
        if recipe.snow == 0 {
            // A scene with no snow: the flakes in the air go with the old scene, or they would land and pile it up again.
            self.field.clear_falling();
        }
        if let Some(old) = self.scene
            && !holidays::keeps_piles(old, scene)
        {
            if sheds && recipe.piles {
                self.piles.set_limit(self.field.room());
                self.piles
                    .knock_all(1.0, 0.0, &mut self.rng, &mut self.reflow_loose);
            } else if sheds || hold {
                // Thrown in the frame's own pass, as many a frame as the room allows; under a viewer or a covering card the
                // piles stay under it first.
                self.throw_piles = true;
            } else {
                self.piles.clear();
            }
        }
        self.clear_holiday();
        self.extra = Extra::new(scene, &mut self.rng);
        self.bits.set_target(half(recipe.bit_count));
        self.fresh_bits = true;
        // A new glyph (the tree at Christmas, the snowflake after): the top bar is cached, so its root draws again.
        if self
            .scene
            .is_some_and(|old| super::icon_of(old) != super::icon_of(scene))
        {
            let root = self.root;
            window.defer(cx, move |window, cx| {
                cx.notify(root);
                window.refresh();
            });
        }
        self.scene = Some(scene);
    }

    /// A knock of `share`, pushed `push`, of what lies on the ledges and of the holiday's decorations (the piles' own
    /// knock is the caller's).
    fn knock_holiday(&mut self, share: f32, push: f32) {
        self.share_room();
        self.lying
            .knock(share, push, &mut self.rng, &mut self.loose_bits);
        self.throw_loose_bits();
        self.share_room();
        let world = world(
            &self.field,
            &self.solids,
            &self.spots,
            &[],
            self.bits.t_ms(),
        );
        let room = self.bits_room();
        let mut parts = Parts {
            bits: &mut self.bits,
            fx: &mut self.fx,
            bodies: &mut self.bodies,
            room,
        };
        self.extra
            .knock(share, push, &world, &mut parts, &mut self.rng);
    }

    fn bits_room(&self) -> usize {
        budget::room(&[
            self.field.pieces().len() + self.field.frags().len(),
            self.bits.len() + self.fx.len() + self.bodies.len(),
        ])
    }

    /// Whether the snow reacts to the person now: moving, and not paused for any reason (a viewer, a covering card, battery
    /// saver, own media full screen, a hidden window all leave the piles as they are).
    pub(super) fn reacts(&self) -> bool {
        self.mode == Mode::Moving && self.paused.is_none()
    }

    /// Throws what `knocked` holds, as loose snow, and makes sure the layer runs.
    fn throw_knocked(&mut self, cx: &mut Context<Self>) {
        // (`knock_limit` made it so: `throw` would otherwise cut off snow already taken off its pile.)
        debug_assert!(self.knocked.len() <= self.field.room());
        self.field.throw(&self.knocked);
        self.knocked.clear();
        self.wake(cx);
        cx.notify();
    }

    /// Never more than the field has room for once the layout's own loose snow is counted: the rest stays piled.
    ///
    /// (`reflow_loose` is drained in the very frame `sync` fills it, and the layer reacts only while running, so no shake or
    /// brush finds it holding anything and no test can fail this subtraction: it keeps the two from ever adding up past the
    /// room if a later change lets one wait.)
    fn knock_limit(&mut self) {
        // The room as it is now, not as the last frame left it: hats thrown since take their share first.
        self.share_room();
        self.knocked.clear();
        self.piles
            .set_limit(self.field.room().saturating_sub(self.reflow_loose.len()));
    }

    /// The window's origin and size at `t_ms`. The falling snow keeps its place on the screen; a fast reversal knocks the
    /// piles. A new size is a resize, not a shake.
    pub(super) fn window_moved(
        &mut self,
        origin: (f32, f32),
        size: (f32, f32),
        t_ms: f64,
        cx: &mut Context<Self>,
    ) {
        if !self.reacts() || size != self.last_size {
            self.shake.reset();
            self.last_y = None;
            self.last_size = size;
            return;
        }
        let (dx, knock) = self.shake.moved(origin.0, t_ms);
        let dy = self.last_y.map_or(0.0, |y| origin.1 - y);
        self.last_y = Some(origin.1);
        self.field.shift(-dx, -dy);
        self.bits.shift(-dx, -dy);
        self.extra.moved(dx, dy);
        if let Some(k) = knock {
            self.knock_limit();
            self.piles
                .knock_all(k.share, k.push, &mut self.rng, &mut self.knocked);
            self.throw_knocked(cx);
            self.knock_holiday(k.share, k.push);
        }
    }

    /// "Shake it off": queues the command's knocks and runs the layer. A layer that does not react (paused) ignores it.
    pub(super) fn command(&mut self, cx: &mut Context<Self>) {
        if !self.reacts() {
            return;
        }
        self.command.clear();
        self.command.extend(COMMAND.iter().rev().copied());
        self.command_ms = 0.0;
        self.wake(cx);
    }

    /// Makes the command's knocks that are due after `dt` ms, thrown at once (inside a frame, which goes on to move them).
    fn run_command(&mut self, dt: f32) {
        if self.command.is_empty() {
            return;
        }
        self.command_ms += dt;
        while let Some(&(due, k)) = self.command.last() {
            if due > self.command_ms {
                break;
            }
            self.command.pop();
            self.knock_limit();
            self.piles
                .knock_all(k.share, k.push, &mut self.rng, &mut self.knocked);
            self.field.throw(&self.knocked);
            self.knocked.clear();
            self.knock_holiday(k.share, k.push);
            #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
            {
                self.command_knocks += 1;
            }
        }
    }

    /// The pointer moved to `at`: it brushes the snow it moves through (the way it was going pushes it).
    fn brush(&mut self, at: (f32, f32), cx: &mut Context<Self>) {
        let dx = self.pointer.map_or(0.0, |p| at.0 - p.0);
        self.pointer = Some(at);
        if !self.reacts() {
            return;
        }
        self.knock_limit();
        let push = if dx < 0.0 { -BRUSH_PUSH } else { BRUSH_PUSH };
        self.piles
            .brush(at.0, at.1, push, &mut self.rng, &mut self.knocked);
        if !self.knocked.is_empty() {
            self.throw_knocked(cx);
        }
        if matches!(self.extra, Extra::None) && self.lying.is_empty() {
            return;
        }
        self.share_room();
        self.lying
            .brush(at.0, at.1, push, &mut self.rng, &mut self.loose_bits);
        self.throw_loose_bits();
        self.share_room();
        let world = world(
            &self.field,
            &self.solids,
            &self.spots,
            &[],
            self.bits.t_ms(),
        );
        let room = self.bits_room();
        let mut parts = Parts {
            bits: &mut self.bits,
            fx: &mut self.fx,
            bodies: &mut self.bodies,
            room,
        };
        self.extra
            .brush(at, push, &world, &mut parts, &mut self.rng);
    }

    /// Runs the layer again if it had stopped (a pause that may be over, or snow that may fall again).
    pub fn wake(&mut self, cx: &mut Context<Self>) {
        if !(self.idle && self.mode == Mode::Moving) {
            return;
        }
        // A pause that still holds is not worth a draw of the whole window (this is called on every pointer move).
        match self.paused {
            Some(PauseReason::Hidden) if !self.visible => return,
            Some(PauseReason::BatterySaver) if Self::low_power(cx) => return,
            Some(PauseReason::OwnMediaFull)
                if crate::screens::voice::own_media_shown_full(self.window, cx) =>
            {
                return;
            }
            Some(PauseReason::ViewerOpen)
                if crate::screens::attachments::viewer_open(self.window, cx) =>
            {
                return;
            }
            // (A repaint of the window, as the full-screen card goes, runs the layer again.)
            Some(PauseReason::Covered) if self.covered => return,
            _ => {}
        }
        #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
        {
            self.woken += 1;
        }
        self.last_frame = None;
        cx.notify();
    }

    /// Whether a picture hides the flake in `bounds`: it is over one, and nothing drawn over that picture (an occluder of a
    /// higher layer: the full-screen view, a dialog, a menu) covers the flake's centre.
    fn hides(&self, bounds: &Bounds<Pixels>) -> bool {
        paint::hidden_by(&self.pictures, &self.over, bounds)
    }

    /// This frame's solids, from the ledge hosts' boxes, the rail and the top bar (nothing allocates: the buffers stay).
    fn fill_solids(&mut self, cx: &gpui::App) {
        ledge::solids(self.window, cx, &mut self.solid_boxes);
        let (ceiling, wall) = ledge::exclusions(self.window, cx);
        self.solids.clear();
        self.solids.set_ceiling(ceiling);
        if let Some(wall) = wall {
            self.solids.set_wall(wall);
        }
        for b in &self.solid_boxes {
            self.solids.push(Solid {
                x0: f32::from(b.origin.x),
                y0: f32::from(b.origin.y),
                x1: f32::from(b.right()),
                y1: f32::from(b.bottom()),
            });
        }
    }

    /// Whether one box covers the whole window below the top bar (a full-screen card): the snow is nowhere to be seen.
    fn solids_cover(&self, bounds: Bounds<Pixels>) -> bool {
        let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        let ceiling = self.solids.ceiling();
        self.solids
            .boxes()
            .iter()
            .any(|b| b.x0 <= 0.0 && b.x1 >= w && b.y0 <= ceiling && b.y1 >= h)
    }

    fn window_visible(window: &Window, cx: &gpui::App) -> bool {
        #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
        if let Some(hidden) = super::hooks::hidden(cx) {
            return !hidden && window.is_visible();
        }
        let _ = cx;
        window.is_visible()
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
        self.bits
            .resize(f32::from(bounds.size.width), f32::from(bounds.size.height));
        if mode != self.mode {
            self.mode = mode;
            self.piles.clear();
            self.reflow_loose.clear();
            self.command.clear();
            // Reduce motion, the switch, the season's end: every piece of the holiday goes at once, nothing thrown.
            self.clear_holiday();
            self.scene = None;
            if mode == Mode::Off {
                // The season ended (midnight into 7 January, the switch, Reduce motion): the root and its cached parts draw
                // again, so the top bar's button goes with the snow, and the window drops this layer.
                let root = self.root;
                window.defer(cx, move |window, cx| {
                    cx.notify(root);
                    window.refresh();
                });
            }
            self.last_frame = None;
        }
        self.flakes = false;
        self.falling_only = false;
        if mode == Mode::Off {
            self.paused = None;
            self.idle = true;
            return;
        }
        // Read in the paint (this runs in it): the full-screen view's nested pass has left its boxes by now.
        ledge::pictures(self.window, cx, &mut self.pictures, &mut self.over);
        self.visible = Self::window_visible(window, cx);
        self.blank = crate::screens::attachments::viewer_open(self.window, cx);
        ledge::visible(self.window, cx, &mut self.ledges);
        self.fill_solids(cx);
        self.covered = self.solids_cover(bounds);
        self.paused = pause_reason(&PauseInputs {
            visible: self.visible,
            low_power: Self::low_power(cx),
            own_media_full: crate::screens::voice::own_media_shown_full(self.window, cx),
            viewer_open: self.blank,
            covered: self.covered,
        });
        // Whether snow may fall this frame: running, falling (battery saver, own media) or hidden (held for the resume).
        // Under a viewer or a covering card nothing is shed at all: the piles follow their boxes with all their snow.
        // (A viewer or a covering card blocks it whatever else pauses the layer: `paused` holds only one reason.)
        let blocked = self.blank || self.covered;
        // The room as the last frame left it (what was thrown since counts), before any limit is read from it.
        self.share_room();
        let sheds = mode == Mode::Moving
            && !blocked
            && matches!(
                self.paused,
                None | Some(
                    PauseReason::Hidden | PauseReason::BatterySaver | PauseReason::OwnMediaFull
                )
            );
        self.piles
            .set_limit(if sheds { self.field.room() } else { 0 });
        if let Some(scene) = super::scene(cx)
            && self.scene != Some(scene)
        {
            let hold = mode == Mode::Moving && !sheds;
            self.switch_scene(scene, sheds, hold, super::halved(cx), window, cx);
            self.piles
                .set_limit(if sheds { self.field.room() } else { 0 });
        }
        // Piles a midnight left to throw (a scene without piles, or a viewer was open): thrown as soon as nothing blocks, as
        // many a frame as the room allows. In a scene without piles only the film under `KNOCK_MIN_H` is dropped, and the
        // throw goes on until nothing is left.
        if self.throw_piles && sheds {
            self.piles.set_limit(self.field.room());
            self.piles
                .knock_all(1.0, 0.0, &mut self.rng, &mut self.reflow_loose);
            if self.recipe().piles {
                self.throw_piles = false;
            } else {
                self.piles.trim_film();
                self.throw_piles = self.piles.total_snow() > 0.0;
            }
        }
        // A new view (another channel, DM or server, the DM list, Activity) sheds every pile, even if its layout is the same
        // as the last one's and so no ledge moved. The change waits while nothing may shed.
        let view = super::view_of(self.window, cx);
        if view != self.view {
            if self.view.is_some() && sheds {
                self.piles.set_limit(self.field.room());
                self.piles
                    .knock_all(1.0, 0.0, &mut self.rng, &mut self.reflow_loose);
                self.view = view;
            } else if self.view.is_none() || sheds {
                self.view = view;
            }
        }
        self.piles.sync(
            self.ledges.iter().map(|l| (l.key, geom(l))),
            &mut self.rng,
            &mut self.reflow_loose,
        );
        // What lies on a ledge that moved or went falls, within the room, while snow may fall. While nothing may shed
        // (a viewer, a covering card) it is kept as the piles are: it follows a moved ledge, a gone one's is held. Worn and
        // rooted decorations follow their ledges in the holiday's own step.
        self.spots.clear();
        self.spots
            .extend(self.ledges.iter().map(spot).filter(|s| s.w >= MIN_LEDGE_W));
        self.share_room();
        let room = if sheds { self.bits_room() } else { 0 };
        let hold = mode == Mode::Moving && !sheds;
        self.lying
            .sync(&self.spots, room, hold, &mut self.loose_bits, &mut self.rng);
        self.throw_loose_bits();
        // Worn decorations follow their avatars, paused or not (a paused layer's step does not run).
        self.extra.follow(&self.spots);
        let running = mode == Mode::Moving && self.paused.is_none();
        if !running {
            // Paused: what settled stays, and an empty pile stays empty (snow does not appear from nothing).
            let falls = mode == Mode::Moving
                && !blocked
                && matches!(
                    self.paused,
                    Some(PauseReason::BatterySaver | PauseReason::OwnMediaFull)
                );
            if falls
                && (!self.reflow_loose.is_empty()
                    || self.field.loose_count() > 0
                    || self.piles.orphans() > 0
                    || !self.field.frags().is_empty()
                    || self.bits.loose() > 0)
            {
                // The layout changed under a window that is visible but paused: the piled snow falls right away
                // (only it moves), and the layer is idle again when it is gone.
                if !self.reflow_loose.is_empty() {
                    self.field.throw(&self.reflow_loose);
                    self.reflow_loose.clear();
                }
                let dt = self.last_frame.map_or(0.0, |t| {
                    now.saturating_duration_since(t).as_secs_f32() * 1000.0
                });
                // (A window throttled to under 1 fps still moves its snow: the step clamps its dt.)
                self.field
                    .step_loose(dt, &mut self.piles, &self.solids, &mut self.rng);
                // What fell off a moved ledge falls too; the rest of the holiday holds still.
                self.bits.step_loose(dt, self.recipe().bits, &self.solids);
                self.last_frame = Some(now);
                self.falling_only = true;
                self.idle = false;
                let id = cx.entity_id();
                window.on_next_frame(move |_, cx| cx.notify(id));
                #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
                {
                    self.requests += 1;
                }
                return;
            }
            // Paused: what was thrown waits for the resume (Hidden), or nothing was shed (limit 0).
            self.last_frame = None;
            self.idle = true;
            return;
        }
        self.frames += 1;
        let dt = self.last_frame.map_or(0.0, |t| {
            now.saturating_duration_since(t).as_secs_f32() * 1000.0
        });
        // The first frame after a start or a resume is not measured, nor one after a real stall.
        let measured = self.last_frame.is_some() && dt <= RESTART_MS;
        if !self.reflow_loose.is_empty() {
            self.field.throw(&self.reflow_loose);
            self.reflow_loose.clear();
        }
        self.run_command(dt);
        self.share_room();
        self.field
            .step_in(dt, &mut self.piles, &self.solids, &mut self.rng);
        self.step_holiday(dt);
        if !measured {
            self.budget.reset();
        }
        if measured && self.budget.frame(dt) {
            let recipe = self.recipe();
            self.field.set_target(recipe.snow / 2);
            self.bits.set_target(recipe.bit_count / 2);
            super::set_halved(cx);
        }
        self.last_frame = Some(now);
        self.flakes = true;
        self.idle = false;
        let id = cx.entity_id();
        window.on_next_frame(move |_, cx| cx.notify(id));
        #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
        {
            self.requests += 1;
        }
    }

    /// One running step of the holiday: its pieces in the air (they lie down on the ledges they cross), its sparks, its
    /// falling decorations and its own state, all within the shared budget.
    fn step_holiday(&mut self, dt_ms: f32) {
        let (dt, k) = frame_k(dt_ms);
        let kinds = self.recipe().bits;
        self.share_room();
        let source = {
            let w = world(
                &self.field,
                &self.solids,
                &self.spots,
                &[],
                self.bits.t_ms(),
            );
            self.extra.source(&w)
        };
        if self.fresh_bits {
            self.bits.fill(kinds, &self.solids, source, &mut self.rng);
            self.fresh_bits = false;
        }
        let (lying, extra, spots) = (&mut self.lying, &self.extra, &self.spots);
        self.bits.step(
            dt,
            kinds,
            &self.solids,
            source,
            |b, prev_y, rng| lying.land(b, prev_y, spots, |key| extra.refuses(key), rng),
            &mut self.rng,
        );
        self.ended.clear();
        self.fx.step(dt, k, &mut self.ended);
        let (_, h) = self.field.size();
        self.bodies.step(k, h);
        self.share_room();
        let world = world(
            &self.field,
            &self.solids,
            &self.spots,
            &self.ended,
            self.bits.t_ms(),
        );
        let room = budget::room(&[
            self.field.pieces().len() + self.field.frags().len(),
            self.bits.len() + self.fx.len() + self.bodies.len(),
        ]);
        let mut parts = Parts {
            bits: &mut self.bits,
            fx: &mut self.fx,
            bodies: &mut self.bodies,
            room,
        };
        self.extra.step(dt, k, &world, &mut parts, &mut self.rng);
    }

    /// After the frame: notes the ledges of a layer above 0 (a dialog's, a popover's), which paint their own piles, and
    /// asks each view whose pile changed to draw again (a cached view would otherwise show its pile as it last drew it).
    /// The window's ledges call back through the store's painter, set here once per layer.
    fn note_overlays(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity_id();
        if ledge::pile_painter_of(self.window, cx) != Some(me) {
            let layer = cx.weak_entity();
            ledge::set_pile_painter(
                self.window,
                me,
                move |key, window, cx| {
                    layer
                        .update(cx, |l, _| l.paint_overlay_ledge(key, window))
                        .unwrap_or(false)
                },
                cx,
            );
        }
        std::mem::swap(&mut self.overlays, &mut self.overlays_before);
        self.overlays.clear();
        // A holiday whose decorations move (a flicker, a wobble) redraws every overlay that may hold one, but only on a frame
        // that moved them: a paused layer steps nothing, so asking for frames then would only redraw the same picture.
        let busy = self.flakes && self.extra.moving();
        for l in self.ledges.iter().filter(|l| l.layer > 0) {
            let (snow, lying) = if self.blank || self.mode == Mode::Off {
                (0.0, 0)
            } else {
                (
                    self.piles
                        .get(l.key)
                        .map_or(0.0, |p| p.heights().iter().sum::<f32>()),
                    self.lying.on(l.key).len(),
                )
            };
            let before = self
                .overlays_before
                .iter()
                .find(|o| o.key == l.key)
                .map(|o| (o.snow, o.lying));
            if (busy || before.map_or(snow > 0.0 || lying > 0, |b| b != (snow, lying)))
                && let Some(owner) = ledge::owner_of(self.window, l.key, cx)
            {
                window.on_next_frame(move |_, cx| cx.notify(owner));
                #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
                {
                    self.overlay_asks += 1;
                }
            }
            self.overlays.push(Overlay {
                key: l.key,
                snow,
                lying,
            });
        }
    }

    /// Everything on the overlay's ledge `key`, painted in that ledge's paint (inside the overlay's deferred draw, so over its
    /// box and under what is drawn after it): its pile, what lies on it, then the holiday's decorations on it. Whether
    /// anything was painted.
    fn paint_overlay_ledge(&mut self, key: u64, window: &mut Window) -> bool {
        if self.blank || self.mode == Mode::Off || !self.overlays.iter().any(|o| o.key == key) {
            return false;
        }
        let mut any = false;
        if let Some(pile) = self.piles.get(key) {
            // (GPUI fades what is painted here with the overlay itself.)
            let painted = paint_pile(
                pile,
                &mut self.outline,
                &mut self.thick,
                &mut self.glow,
                window,
                1.0,
            );
            #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
            self.painted.1.extend(painted);
            any |= painted.is_some();
        }
        let t = self.bits.t_ms();
        let world = world(&self.field, &self.solids, &self.spots, &[], t);
        let kinds = self.recipe().bits;
        if !self.lying.on(key).is_empty() {
            paint::paint_lying(
                &self.extra,
                self.lying.iter().filter(|(s, _)| s.key == key),
                kinds,
                &world,
                &mut self.pen,
                window,
                t,
            );
            any = true;
        }
        any |= paint::paint_on(&self.extra, key, &world, &mut self.pen, window, t);
        any
    }

    /// The holiday at tree level, under the snow and clipped below the top bar: what lies on the tree's ledges (an
    /// overlay's paints its own), the holiday's decorations, then (while it moves) the pieces in the air that no picture
    /// hides, the falling decorations and the sparks.
    fn paint_holiday(&mut self, window: &mut Window) {
        #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
        {
            self.painted_bits = 0;
        }
        if matches!(self.extra, Extra::None) && self.bits.is_empty() && self.lying.is_empty() {
            return;
        }
        let ceiling = self.solids.ceiling();
        // Right of the server rail and under the top bar, as the snow: a hat knocked leftwards goes under the rail.
        let wall = self.solids.wall();
        let left = if wall.is_finite() { wall.max(0.0) } else { 0.0 };
        let mask = ContentMask {
            bounds: Bounds {
                origin: point(px(left), px(ceiling)),
                size: size(px(UNBOUNDED), px(UNBOUNDED)),
            },
        };
        #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
        {
            self.holiday_clip = Some(mask.bounds);
        }
        let t = self.bits.t_ms();
        let kinds = self.recipe().bits;
        self.shown_bits.clear();
        // Moving: every piece in the air. Falling only (battery saver, own media): the loose ones alone, as with the snow.
        if self.flakes || self.falling_only {
            for b in self.bits.all().iter().filter(|b| self.flakes || b.loose) {
                let bounds = Bounds {
                    origin: point(px(b.x - b.r), px(b.y - b.r)),
                    size: size(px(b.r * 2.0), px(b.r * 2.0)),
                };
                if b.y + b.r > ceiling && !self.hides(&bounds) {
                    self.shown_bits.push(*b);
                }
            }
        }
        let overlays = &self.overlays;
        let world = world(&self.field, &self.solids, &self.spots, &[], t);
        // The lights and the falling hats stay behind a call's video, as the snow does.
        self.pen.set_pictures(&self.pictures, &self.over);
        let (extra, lying, pen) = (&self.extra, &self.lying, &mut self.pen);
        #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
        {
            self.painted_bits = self.shown_bits.len();
        }
        let (shown, bodies, fx, flakes) = (&self.shown_bits, &self.bodies, &self.fx, self.flakes);
        let spots = &self.spots;
        window.with_content_mask(Some(mask), |window| {
            paint::paint_lying(
                extra,
                // (A ledge held while gone is not drawn: it has no place this frame.)
                lying.iter().filter(|(s, _)| {
                    !overlays.iter().any(|o| o.key == s.key) && spots.iter().any(|p| p.key == s.key)
                }),
                kinds,
                &world,
                pen,
                window,
                t,
            );
            paint::paint_extra(extra, &world, pen, window, t);
            if !shown.is_empty() {
                paint::paint_bits(extra, shown, kinds, &world, pen, window, t);
            }
            if flakes {
                paint::paint_bodies(extra, bodies, &world, pen, window, t);
                paint::paint_fx(extra, fx, pen, window);
            }
        });
    }

    /// Everything is drawn in window coordinates: the layer's canvas fills the window's root, which sits at (0, 0), as the
    /// ledges' boxes and the flakes' positions are.
    fn paint(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The pointer brushes the snow it moves through. It is only watched, never stopped: what is under the pointer
        // gets the move too. Nothing is watched unless the snow is moving.
        if self.reacts() {
            let layer = cx.weak_entity();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                let at = (f32::from(e.position.x), f32::from(e.position.y));
                layer.update(cx, |l, cx| l.brush(at, cx)).ok();
            });
        } else {
            self.pointer = None;
        }
        if self.blank {
            #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
            {
                self.painted.0.clear();
                self.painted.1.clear();
                self.painted_frags.clear();
            }
            return;
        }
        #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
        {
            self.painted.0.clear();
            self.painted.1.clear();
        }
        // The tree's piles; an overlay's ledge paints its own (`paint_overlay_pile`), over that overlay.
        for (key, pile) in self.piles.iter_keyed() {
            if self.overlays.iter().any(|o| o.key == key) {
                continue;
            }
            let _painted = paint_pile(
                pile,
                &mut self.outline,
                &mut self.thick,
                &mut self.glow,
                window,
                opacity_of(&self.ledges, key),
            );
            #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
            self.painted.1.extend(_painted);
        }
        self.paint_holiday(window);
        if self.flakes || self.falling_only {
            // Nothing is drawn in the top bar: the flakes are clipped at its bottom edge (they come out of it, not pop in).
            let ceiling = self.solids.ceiling();
            let mask = ContentMask {
                bounds: Bounds {
                    origin: point(Pixels::ZERO, px(ceiling)),
                    size: size(px(UNBOUNDED), px(UNBOUNDED)),
                },
            };
            #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
            let mut painted = std::mem::take(&mut self.painted.0);
            #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
            let mut painted_frags = std::mem::take(&mut self.painted_frags);
            #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
            painted_frags.clear();
            #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
            let mut hidden = 0;
            let this = &*self;
            window.with_content_mask(Some(mask), |window| {
                for p in this.field.pieces() {
                    if this.falling_only && !p.loose {
                        continue;
                    }
                    let bounds = Bounds {
                        origin: point(px(p.x - p.r), px(p.y - p.r)),
                        size: size(px(p.r * 2.0), px(p.r * 2.0)),
                    };
                    if p.y + p.r <= ceiling {
                        continue; // wholly in the bar: nothing to clip
                    }
                    // The call's pictures are over the snow: a flake behind one is not drawn.
                    if this.hides(&bounds) {
                        #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
                        {
                            hidden += 1;
                        }
                        continue;
                    }
                    #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
                    if p.y >= ceiling {
                        painted.push(bounds);
                    }
                    window.paint_quad(quad(
                        bounds,
                        px(p.r),
                        color(FLAKE, p.alpha),
                        0.0,
                        transparent_black(),
                        gpui::BorderStyle::default(),
                    ));
                }
                // What a flake that hit a wall broke into: small, white, fading (snow, not sparks).
                for f in this.field.frags() {
                    let bounds = Bounds {
                        origin: point(px(f.x - f.r), px(f.y - f.r)),
                        size: size(px(f.r * 2.0), px(f.r * 2.0)),
                    };
                    if f.y + f.r <= ceiling || this.hides(&bounds) {
                        continue;
                    }
                    #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
                    if f.y >= ceiling {
                        painted_frags.push(bounds);
                    }
                    window.paint_quad(quad(
                        bounds,
                        px(f.r),
                        color(FLAKE, f.alpha()),
                        0.0,
                        transparent_black(),
                        gpui::BorderStyle::default(),
                    ));
                }
            });
            #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
            {
                self.painted.0 = painted;
                self.painted_frags = painted_frags;
                self.hidden += hidden;
            }
        }
    }
}

impl Render for EffectsLayer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity();
        // At tree level, not deferred: gpui paints the whole tree before any deferred draw, so every popover, menu, dialog
        // and the palette is over the snow, and so is the top part (the toasts) drawn after this child.
        canvas(
            |_, _, _| (),
            move |bounds, (), window, cx| {
                #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
                ledge::note_painted(window.window_handle().window_id(), ledge::Painted::Snow, cx);
                this.update(cx, |layer, cx| {
                    layer.frame(bounds, window, cx);
                    layer.note_overlays(window, cx);
                    layer.paint(window, cx);
                });
            },
        )
        .absolute()
        .inset_0()
    }
}

#[cfg(any(test, feature = "automation", feature = "test-hooks"))]
mod probes {
    use super::*;
    use gpui::App;

    /// Side of the one-pixel box `hides_at` probes a flake position with (logical px).
    const PROBE_SIDE: f32 = 1.0;

    fn layer(window: WindowId, cx: &App) -> Option<gpui::Entity<EffectsLayer>> {
        super::super::layer_of(window, cx)
    }

    /// How many running frames the window's layer has had, or `None` without a layer.
    pub fn frames(window: WindowId, cx: &App) -> Option<u64> {
        Some(layer(window, cx)?.read(cx).frames)
    }

    /// How many knocks "Shake it off" has made in the window's layer, or `None` without a layer.
    pub fn knocks(window: WindowId, cx: &App) -> Option<u64> {
        Some(layer(window, cx)?.read(cx).command_knocks)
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
            });
        }
    }

    /// Tests: no new flakes come from the sky (the ones falling finish).
    pub fn stop_new_flakes(window: WindowId, cx: &mut App) {
        if let Some(l) = layer(window, cx) {
            l.update(cx, |l, _| l.field.set_target(0));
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

    /// The capacities of the piece buffer, the ledge, outline, loose, thickness, glow, picture and occluder scratch, and
    /// the overlay lists.
    pub fn capacities(window: WindowId, cx: &App) -> Option<[usize; 13]> {
        let l = layer(window, cx)?;
        let l = l.read(cx);
        Some([
            l.field.capacity(),
            l.ledges.capacity(),
            l.outline.capacity(),
            l.reflow_loose.capacity(),
            l.thick.capacity(),
            l.glow.capacity(),
            l.pictures.capacity(),
            l.over.capacity(),
            l.solids.capacity(),
            l.solid_boxes.capacity(),
            l.field.frag_capacity(),
            l.overlays.capacity(),
            l.overlays_before.capacity(),
        ])
    }

    /// Every pile with the ledge it sits on (the ledge's box and kind), ordered by key.
    pub fn piles(window: WindowId, cx: &App) -> Vec<(LedgeRect, Vec<f32>)> {
        let Some(l) = layer(window, cx) else {
            return Vec::new();
        };
        let l = l.read(cx);
        let mut out: Vec<(u64, LedgeRect, Vec<f32>)> = Vec::new();
        for (key, pile) in l.piles.iter_keyed() {
            if let Some(r) = l.ledges.iter().find(|r| r.key == key) {
                out.push((key, *r, pile.heights().to_vec()));
            }
        }
        out.sort_by_key(|(k, ..)| *k);
        out.into_iter().map(|(_, r, h)| (r, h)).collect()
    }

    /// The boxes of the flakes and of the piles the last pass painted.
    pub fn painted(window: WindowId, cx: &App) -> Option<Painted> {
        Some(layer(window, cx)?.read(cx).painted.clone())
    }

    /// Whether a picture hides a flake at `at` (the last frame's pictures, and what is drawn over them).
    pub fn hides_at(window: WindowId, at: gpui::Point<Pixels>, cx: &App) -> bool {
        layer(window, cx).is_some_and(|l| {
            let bounds = Bounds {
                origin: point(at.x - px(PROBE_SIDE / 2.0), at.y - px(PROBE_SIDE / 2.0)),
                size: size(px(PROBE_SIDE), px(PROBE_SIDE)),
            };
            l.read(cx).hides(&bounds)
        })
    }

    /// How many loose (thrown) pieces the layer's field holds now.
    pub fn loose(window: WindowId, cx: &App) -> usize {
        layer(window, cx).map_or(0, |l| l.read(cx).field.loose_count())
    }

    /// Fills the field with loose pieces held in the air at `at` until it holds `total` (pieces and fragments).
    pub fn fill_to(window: WindowId, total: usize, at: (f32, f32), cx: &mut App) {
        if let Some(l) = layer(window, cx) {
            l.update(cx, |l, _| {
                let n = total.saturating_sub(l.field.pieces().len() + l.field.frags().len());
                let piece = Piece {
                    x: at.0,
                    y: at.1,
                    r: 1.0,
                    alpha: 0.5,
                    vx: 0.0,
                    vy: 0.0,
                    phase: 0.0,
                    s: 1.0,
                    loose: true,
                    age: 0.0,
                    gx0: 0.0,
                    gx1: 0.0,
                    gy0: 0.0,
                };
                l.field.throw(&vec![piece; n]);
            });
        }
    }

    /// Where the falling flakes are (not the loose ones).
    pub fn falling(window: WindowId, cx: &App) -> Vec<(f32, f32)> {
        layer(window, cx).map_or_else(Vec::new, |l| {
            l.read(cx)
                .field
                .pieces()
                .iter()
                .filter(|p| !p.loose)
                .map(|p| (p.x, p.y))
                .collect()
        })
    }

    /// All the piled snow in px, the gone piles' included.
    pub fn snow_total(window: WindowId, cx: &App) -> f32 {
        layer(window, cx).map_or(0.0, |l| l.read(cx).piles.total_snow())
    }

    /// Every piece the field holds (flakes and loose snow), and where the fragments are.
    pub fn all_pieces(window: WindowId, cx: &App) -> (Vec<Piece>, Vec<(f32, f32)>) {
        layer(window, cx).map_or_else(Default::default, |l| {
            let f = &l.read(cx).field;
            (
                f.pieces().to_vec(),
                f.frags().iter().map(|g| (g.x, g.y)).collect(),
            )
        })
    }

    /// How many gone piles still shed their snow.
    pub fn orphans(window: WindowId, cx: &App) -> usize {
        layer(window, cx).map_or(0, |l| l.read(cx).piles.orphans())
    }

    /// How many loose pieces have flown for `lo..hi` ms.
    pub fn loose_aged(window: WindowId, lo: f32, hi: f32, cx: &App) -> usize {
        layer(window, cx).map_or(0, |l| {
            l.read(cx)
                .field
                .pieces()
                .iter()
                .filter(|p| p.loose && p.age >= lo && p.age < hi)
                .count()
        })
    }

    /// The x positions of the loose pieces thrown in the last frame or two.
    pub fn loose_xs(window: WindowId, cx: &App) -> Vec<f32> {
        layer(window, cx).map_or_else(Vec::new, |l| {
            l.read(cx)
                .field
                .pieces()
                .iter()
                .filter(|p| p.loose && p.age < 40.0)
                .map(|p| p.x)
                .collect()
        })
    }

    /// The boxes of the fragments the last pass painted.
    pub fn fragments(window: WindowId, cx: &App) -> Vec<Bounds<Pixels>> {
        layer(window, cx).map_or_else(Vec::new, |l| l.read(cx).painted_frags.clone())
    }

    /// How many flakes a picture hid so far.
    pub fn hidden(window: WindowId, cx: &App) -> usize {
        layer(window, cx).map_or(0, |l| l.read(cx).hidden)
    }

    /// How many times the layer asked for its own next frame.
    pub fn requests(window: WindowId, cx: &App) -> Option<u64> {
        Some(layer(window, cx)?.read(cx).requests)
    }

    /// The sum of the falling pieces' y: it changes while the snow moves.
    pub fn motion(window: WindowId, cx: &App) -> Option<f32> {
        Some(
            layer(window, cx)?
                .read(cx)
                .field
                .pieces()
                .iter()
                .map(|p| p.y)
                .sum(),
        )
    }

    /// How many times `wake` ran the layer again.
    pub fn woken(window: WindowId, cx: &App) -> Option<u64> {
        Some(layer(window, cx)?.read(cx).woken)
    }

    /// The pause the last pass found.
    pub fn paused(window: WindowId, cx: &App) -> Option<Option<PauseReason>> {
        Some(layer(window, cx)?.read(cx).paused)
    }

    /// The scene the layer draws.
    pub fn scene(window: WindowId, cx: &App) -> Option<Scene> {
        layer(window, cx)?.read(cx).scene
    }

    /// Where the holiday's pieces in the air are, with their kind.
    pub fn bits(window: WindowId, cx: &App) -> Vec<(f32, f32, u8)> {
        layer(window, cx).map_or_else(Vec::new, |l| {
            l.read(cx)
                .bits
                .all()
                .iter()
                .map(|b| (b.x, b.y, b.kind))
                .collect()
        })
    }

    /// How many pieces lie on each ledge that holds some, with the ledge's kind, ordered by key.
    pub fn lying(window: WindowId, cx: &App) -> Vec<(ledge::LedgeKind, usize)> {
        let Some(l) = layer(window, cx) else {
            return Vec::new();
        };
        let l = l.read(cx);
        l.lying
            .iter()
            .filter_map(|(s, lies)| {
                let kind = l.ledges.iter().find(|r| r.key == s.key)?.kind;
                Some((kind, lies.len()))
            })
            .collect()
    }

    /// The holiday's decorations.
    pub fn decor(window: WindowId, cx: &App) -> Vec<holidays::DecorProbe> {
        let Some(l) = layer(window, cx) else {
            return Vec::new();
        };
        let l = l.read(cx);
        let mut out = Vec::new();
        let w = world(&l.field, &l.solids, &l.spots, &[], l.bits.t_ms());
        l.extra.probe(&w, &mut out);
        out
    }

    /// How many times the layer asked an overlay's view (a dialog, a card) to draw again.
    pub fn overlay_asks(window: WindowId, cx: &App) -> Option<u64> {
        Some(layer(window, cx)?.read(cx).overlay_asks)
    }

    /// The clip the holiday was last painted under.
    pub fn holiday_clip(window: WindowId, cx: &App) -> Option<Bounds<Pixels>> {
        layer(window, cx)?.read(cx).holiday_clip
    }

    /// The pointer moves to `at` (window coordinates) and brushes what it moves through, as a mouse move would, with no
    /// event dispatched and so nothing redrawn in between.
    pub fn brush_at(window: WindowId, at: (f32, f32), cx: &mut App) {
        if let Some(l) = layer(window, cx) {
            l.update(cx, |l, cx| l.brush(at, cx));
        }
    }

    /// How many pieces in the air the last paint drew.
    pub fn painted_bits(window: WindowId, cx: &App) -> usize {
        layer(window, cx).map_or(0, |l| l.read(cx).painted_bits)
    }

    /// The pieces of each kind: snow and its fragments, bits in the air (falling or rising), sparks, bodies, and loose
    /// bits (lying pieces in flight).
    pub fn parts(window: WindowId, cx: &App) -> [usize; 5] {
        layer(window, cx).map_or([0; 5], |l| {
            let l = l.read(cx);
            [
                l.field.pieces().len() + l.field.frags().len(),
                l.bits.falling(),
                l.fx.len(),
                l.bodies.len(),
                l.bits.loose(),
            ]
        })
    }
}

#[cfg(any(test, feature = "automation", feature = "test-hooks"))]
pub use probes::{
    all_pieces, bits, brush_at, capacities, decor, falling, fill_to, flake_target, fragments,
    frames, heights, hidden, hides_at, holiday_clip, knocks, loose, loose_aged, loose_xs, lying,
    motion, orphans, overlay_asks, painted, painted_bits, parts, paused, pieces, piles, requests,
    scene, seed, snow_total, stop_new_flakes, woken,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screens::effects::sim::{LedgeGeom, Outline, Pile};

    /// Fixture geometry (logical px): tile top and height, clip height, headroom above, corner radius.
    const TILE_Y: f32 = 100.0;
    const TILE_H: f32 = 80.0;
    const CLIP_H: f32 = 400.0;
    const ROOM: f32 = 50.0;
    const RADIUS: f32 = 12.0;

    fn rect(x: f32, w: f32, clip_x: f32, clip_w: f32, shape: LedgeShape) -> LedgeRect {
        use gpui::{Bounds, point, size};
        LedgeRect {
            key: 1,
            kind: dilla_desktop_ui::ledge::LedgeKind::VoiceTile,
            shape,
            bounds: Bounds::new(point(px(x), px(TILE_Y)), size(px(w), px(TILE_H))),
            clip: Bounds::new(
                point(px(clip_x), Pixels::ZERO),
                size(px(clip_w), px(CLIP_H)),
            ),
            room: px(ROOM),
            layer: 0,
            opacity: 1.0,
        }
    }

    /// What sits on a ledge is drawn as faint as its host. A value no host can have never reaches the pen: out of 0 to 1 it
    /// is the nearer end, not a number is the host at rest.
    #[test]
    fn a_spot_is_as_faint_as_its_ledge() {
        for (recorded, drawn) in [
            (0.0, 0.0),
            (0.4, 0.4),
            (1.0, 1.0),
            (-0.5, 0.0),
            (1.5, 1.0),
            (f32::NAN, 1.0),
        ] {
            let ledge = LedgeRect {
                opacity: recorded,
                ..rect(0.0, 30.0, 0.0, 500.0, LedgeShape::Circle)
            };
            assert_eq!(spot(&ledge).opacity, drawn, "{recorded}");
        }
    }

    /// A tile half scrolled out of the filmstrip takes snow only over the part that shows (Copilot, PR #280).
    #[test]
    fn a_clipped_ledge_is_only_its_visible_span() {
        // 0..200 under a clip that starts at 120: the visible span is 120..200.
        let g = geom(&rect(
            0.0,
            200.0,
            120.0,
            500.0,
            LedgeShape::Rounded(px(RADIUS)),
        ));
        assert_eq!((g.x, g.w), (120.0, 80.0));
        assert!(
            matches!(g.outline, Outline::Rounded(r) if r == 0.0),
            "{:?}",
            g.outline
        );
        // Out on the right: 400..600 under a clip that ends at 500.
        let g = geom(&rect(400.0, 200.0, 0.0, 500.0, LedgeShape::Circle));
        assert_eq!((g.x, g.w), (400.0, 100.0));
        // A ledge in its clip keeps its box and its rounded shape.
        let g = geom(&rect(
            100.0,
            200.0,
            0.0,
            500.0,
            LedgeShape::Rounded(px(RADIUS)),
        ));
        assert_eq!((g.x, g.w), (100.0, 200.0));
        assert!(matches!(g.outline, Outline::Rounded(r) if r == 12.0));
        let g = geom(&rect(100.0, 200.0, 0.0, 500.0, LedgeShape::Circle));
        assert!(matches!(g.outline, Outline::Circle));
        // The host's own clip (an ulp or a border off) is not a cut.
        let g = geom(&rect(
            100.0,
            200.0,
            99.8,
            200.4,
            LedgeShape::Rounded(px(RADIUS)),
        ));
        assert_eq!((g.x, g.w), (100.0, 200.0));
    }

    fn one_flake_in_the_middle() -> (Pile, f32) {
        let g = LedgeGeom {
            x: 50.0,
            top: 100.0,
            w: 100.0,
            max: 8.0,
            room: 100.0,
            outline: Outline::Rounded(8.0),
        };
        let mut pile = Pile::new(g);
        let mut rng = EffectsRng::new(3);
        let x = 100.0;
        let mut landed = false;
        for _ in 0..8 {
            landed |= pile.land(x, 99.0, 101.0, 1.2, &mut rng)
                == crate::screens::effects::sim::Landing::Settled;
        }
        assert!(landed, "a flake landed");
        (pile, x)
    }

    /// From the x-extent where the polygon has area (its top above its lower edge).
    fn painted_span(points: &[(f32, f32)], n: usize) -> Option<(f32, f32)> {
        let cols = (0..n).filter(|c| points[c + 1].1 < points[2 * n + 1 - c].1 - 1e-3);
        let (lo, hi) = cols.fold((f32::MAX, f32::MIN), |(lo, hi), c| {
            (lo.min(points[c + 1].0), hi.max(points[c + 1].0))
        });
        (lo <= hi).then_some((lo, hi))
    }

    /// One landed flake paints, fill and glow, around its own columns and nowhere near the ledge's ends or the rest of it.
    #[test]
    fn nothing_is_painted_over_columns_with_no_snow() {
        let (pile, x) = one_flake_in_the_middle();
        let (mut out, mut thick, mut glow) = (Vec::new(), Vec::new(), Vec::new());
        assert!(pile.outline_thick(&mut out, &mut thick));
        let n = thick.len();
        // The fill.
        let (lo, hi) = painted_span(&out, n).expect("the snow is drawn");
        // Four columns each side (landing spreads over 2, smoothing over 2 more), 2 px each.
        assert!(lo >= x - 10.0 && hi <= x + 10.0, "fill {lo}..{hi}");
        // The glow of each ring: the same span plus its own offset.
        for (grow, _) in GLOW_RINGS {
            glow_points(&out, &thick, grow, &mut glow);
            let (lo, hi) = painted_span(&glow, n).expect("the glow is drawn");
            assert!(
                lo >= x - 10.0 - grow && hi <= x + 10.0 + grow,
                "glow {lo}..{hi}"
            );
            assert!(lo > 50.0 + 20.0 && hi < 150.0 - 20.0, "far from the ends");
        }
        // The ends hang below the ledge only against snow, and the empty stretch is a closed line: no vertex moved.
        assert_eq!(out[0].1, 100.0 + pile.dip(0));
        for c in 0..n {
            if thick[c] == 0.0 {
                assert_eq!(
                    out[c + 1].1,
                    out[2 * n + 1 - c].1,
                    "column {c} closes on itself"
                );
            }
        }
    }

    fn still_pile(max: f32) -> Pile {
        let mut pile = Pile::new(LedgeGeom {
            x: 0.0,
            top: 10.0,
            w: 40.0,
            max,
            room: 100.0,
            outline: Outline::Rounded(0.0),
        });
        pile.fill_still();
        pile
    }

    /// The glow follows the thickness: a full pile gets most of its offset, a thin even one next to none.
    #[test]
    fn the_glow_follows_the_thickness() {
        let most = |pile: &Pile, grow: f32| {
            let (mut out, mut thick, mut glow) = (Vec::new(), Vec::new(), Vec::new());
            pile.outline_thick(&mut out, &mut thick);
            glow_points(&out, &thick, grow, &mut glow);
            (0..thick.len())
                .map(|c| (glow[c + 1].1 - out[c + 1].1).abs())
                .fold(0.0, f32::max)
        };
        // still piles are 40 % of 8: 3.2 px at the middle, so the glow is 0.8 of its offset there
        let full = most(&still_pile(8.0), 3.0);
        assert!((full - 3.0 * (3.2 / GLOW_FULL_H)).abs() < 0.2, "{full}");
        // 0.875 * 0.4: a uniform thin pile of 0.35
        let thin = most(&still_pile(0.875), 3.0);
        assert!(thin <= 3.0 * 0.35 / GLOW_FULL_H + 1e-3, "{thin}");
    }

    /// Single landing and two separate lumps both make valid polygons, fill and glow.
    #[test]
    fn the_polygons_are_valid() {
        let (pile, _) = one_flake_in_the_middle();
        let (mut out, mut thick, mut glow) = (Vec::new(), Vec::new(), Vec::new());
        assert!(pile.outline_thick(&mut out, &mut thick));
        assert!(polygon(&out).is_some());
        glow_points(&out, &thick, 3.0, &mut glow);
        assert!(polygon(&glow).is_some());
        let mut two = Pile::new(LedgeGeom {
            x: 50.0,
            top: 100.0,
            w: 100.0,
            max: 8.0,
            room: 100.0,
            outline: Outline::Rounded(8.0),
        });
        let mut rng = EffectsRng::new(5);
        for x in [70.0, 130.0] {
            for _ in 0..8 {
                two.land(x, 99.0, 101.0, 1.2, &mut rng);
            }
        }
        assert!(two.outline_thick(&mut out, &mut thick));
        assert!(polygon(&out).is_some());
        glow_points(&out, &thick, 3.0, &mut glow);
        assert!(polygon(&glow).is_some());
    }

    /// A thin pile is the reference's lower part of the gradient (the edge colour), a full one starts white; the stops
    /// are those of the path's own bounds.
    #[test]
    fn the_fill_follows_the_reference_gradient() {
        // A full pile of an 8 px ledge reaches 8 px above the edge: white at its top.
        let (top, edge) = fill_stops(92.0, 101.0, 100.0, 8.0);
        assert!(
            (Rgba::from(top).r - 1.0).abs() < 1e-3,
            "a full pile starts white"
        );
        let (thin, e2) = fill_stops(99.0, 101.0, 100.0, 8.0);
        assert_eq!(edge, e2);
        assert!(
            Rgba::from(thin).r < 0.9,
            "a thin pile is mostly the edge colour"
        );
        // Empty columns that hang below the edge (a rounded corner) extend the bounds downward: the lower stop moves on
        // towards the edge colour (its end is 2 px under the edge).
        let (_, low) = fill_stops(99.0, 101.5, 100.0, 8.0);
        assert_ne!(low, e2);
        assert!(Rgba::from(low).r < Rgba::from(e2).r);
    }

    #[test]
    fn a_pile_is_as_faint_as_what_it_lies_on() {
        let whole = pile_inks(92.0, 101.0, 100.0, 8.0, 1.0);
        let faint = pile_inks(92.0, 101.0, 100.0, 8.0, 0.25);
        assert!(
            (whole.top.a - 0.96).abs() < 1e-3,
            "the reference's own strength at rest"
        );
        for (w, f) in [
            (whole.top, faint.top),
            (whole.edge, faint.edge),
            (whole.glow[0], faint.glow[0]),
            (whole.glow[1], faint.glow[1]),
        ] {
            assert!((f.a - w.a * 0.25).abs() < 1e-4, "{} of {}", f.a, w.a);
            assert_eq!((f.h, f.s, f.l), (w.h, w.s, w.l), "the same colour");
        }
        let mut ledge = rect(0.0, 200.0, 0.0, 500.0, LedgeShape::Circle);
        ledge.opacity = 0.25;
        assert_eq!(opacity_of(&[ledge], 1), 0.25);
        assert_eq!(
            opacity_of(&[ledge], 2),
            1.0,
            "a pile whose ledge is not listed"
        );
    }
}
