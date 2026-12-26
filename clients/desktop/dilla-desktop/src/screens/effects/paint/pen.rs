//! The drawing pen of the holidays: a canvas-like transform (`at`) and shapes in its local coordinates, gathered into one
//! GPUI path per colour, alpha step and fade, painted by `flush`. GPUI has no radial gradient, no blur on a path and no
//! additive blending (spec §4), so a glow is a round quad with a box shadow ([`glow`]): the drawing spike showed that
//! stacked discs ring (Phase A plan, "Drawing spike").
//!
//! Every shape is flattened to a polygon in the pen's scratch buffer and wound the same way, and a colour's path fills by
//! the non-zero rule, so two overlapping pieces of one colour are their union (never a hole).

use dilla_desktop_ui::{ledge::PictureBox, metrics};
use gpui::{
    Bounds, BoxShadow, Corners, FillOptions, Hsla, PathBuilder, PathStyle, Pixels, Rgba, Window,
    point, px, quad, rgb, size, transparent_black,
};

/// Alpha is quantised to this many steps: one path per colour and step.
const ALPHA_STEPS: f32 = 8.0;
/// A stroke's width is quantised to this, px.
const WIDTH_STEP: f32 = 0.1;
/// Segments of a full ellipse, and of each curve.
const ELLIPSE_SEGMENTS: usize = 20;
const CURVE_SEGMENTS: usize = 8;
/// A glow's core is this share of its radius; the shadow's CSS blur is the radius.
const GLOW_CORE: f32 = 0.4;
/// A glow's shadow is counted visible this many deviations out.
const GLOW_SIGMAS: f32 = 3.0;
/// A leaf dab is this flat (`ref l.143`).
const LEAF_FLAT: f32 = 0.42;
/// What the scratch buffers have room for from the start; one that needs more grows and keeps the room. A batch is one colour
/// at one opacity (and one style): while a view enters, every row has an opacity of its own, so each brings its own batches.
const POINTS_CAP: usize = 256;
const BATCHES_CAP: usize = 128;
/// The call's pictures the pen keeps for a frame, allocated once.
const PICTURES_CAP: usize = 32;

/// Whether a picture hides what is drawn in `bounds`: it is over one, and the part of the picture it covers is not wholly
/// inside one opaque occluder drawn over that picture (a higher layer: the full-screen view, a dialog's panel, a menu). A
/// see-through scrim covers nothing, and a shape that reaches past an occluder's edge shows the video there. Snow and
/// holidays alike stay behind a call's video.
pub fn hidden_by(
    pictures: &[PictureBox],
    over: &[(usize, bool, Bounds<Pixels>)],
    bounds: &Bounds<Pixels>,
) -> bool {
    pictures.iter().any(|pic| {
        if !pic.bounds.intersects(bounds) {
            return false;
        }
        let seen = pic.bounds.intersect(bounds);
        let (lo, hi) = (seen.origin, seen.bottom_right());
        !over.iter().any(|(layer, opaque, b)| {
            *layer > pic.layer
                && *opaque
                && b.origin.x <= lo.x
                && b.origin.y <= lo.y
                && b.bottom_right().x >= hi.x
                && b.bottom_right().y >= hi.y
        })
    })
}

/// One step of a shape's outline, in the pen's local coordinates (canvas-like: `Quad(cx, cy, x, y)`,
/// `Cubic(c1x, c1y, c2x, c2y, x, y)`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cmd {
    Move(f32, f32),
    Line(f32, f32),
    Quad(f32, f32, f32, f32),
    Cubic(f32, f32, f32, f32, f32, f32),
    Close,
}

/// `#RRGGBB` at `alpha`.
pub fn color(hex: u32, alpha: f32) -> Hsla {
    let mut c: Rgba = rgb(hex);
    c.a = alpha;
    c.into()
}

#[derive(Clone, Copy, PartialEq)]
enum Style {
    Fill,
    /// The width in `WIDTH_STEP`s.
    Stroke(u16),
}

struct Batch {
    color: u32,
    alpha: u8,
    /// The pen's fade when it was drawn ([`Pen::fade`]).
    fade: f32,
    style: Style,
    path: PathBuilder,
}

impl Batch {
    /// The alpha it is painted at. The fade is not rounded to a step, so it is smooth and starts from nothing.
    fn ink(&self) -> f32 {
        f32::from(self.alpha) / ALPHA_STEPS * self.fade
    }
}

/// A canvas-like transform: translate, rotate, scale.
#[derive(Clone, Copy)]
struct Xf {
    x: f32,
    y: f32,
    cos: f32,
    sin: f32,
    sx: f32,
    sy: f32,
}

impl Xf {
    fn apply(&self, (px, py): (f32, f32)) -> (f32, f32) {
        let (lx, ly) = (px * self.sx, py * self.sy);
        (
            self.x + self.cos * lx - self.sin * ly,
            self.y + self.sin * lx + self.cos * ly,
        )
    }
}

/// The holidays' pen, reused frame to frame (its scratch keeps its room; a frame that draws allocates GPUI's own path for
/// each batch, one per colour and opacity, and more scratch only when it needs more than any frame before it).
pub struct Pen {
    xf: Xf,
    /// What the alpha of the shapes drawn now is multiplied by ([`Pen::fade`]).
    fade: f32,
    batches: Vec<Batch>,
    points: Vec<(f32, f32)>,
    /// This frame's pictures and what is drawn over them ([`Pen::hides`]).
    pictures: Vec<PictureBox>,
    over: Vec<(usize, bool, Bounds<Pixels>)>,
}

impl Default for Pen {
    fn default() -> Self {
        Self::new()
    }
}

fn alpha_step(alpha: f32) -> u8 {
    if alpha.is_nan() || alpha <= 0.0 {
        return 0;
    }
    ((alpha.min(1.0) * ALPHA_STEPS).round() as u8).max(1)
}

/// Twice the signed area of a polygon (positive: clockwise on screen, y down).
fn area(points: &[(f32, f32)]) -> f32 {
    let n = points.len();
    (0..n)
        .map(|i| {
            let (a, b) = (points[i], points[(i + 1) % n]);
            a.0 * b.1 - b.0 * a.1
        })
        .sum()
}

impl Pen {
    pub fn new() -> Self {
        Self {
            xf: Xf {
                x: 0.0,
                y: 0.0,
                cos: 1.0,
                sin: 0.0,
                sx: 1.0,
                sy: 1.0,
            },
            fade: 1.0,
            batches: Vec::with_capacity(BATCHES_CAP),
            points: Vec::with_capacity(POINTS_CAP),
            pictures: Vec::with_capacity(PICTURES_CAP),
            over: Vec::with_capacity(PICTURES_CAP),
        }
    }

    /// This frame's pictures of the call and the boxes drawn over them, for [`Pen::hides`].
    pub fn set_pictures(
        &mut self,
        pictures: &[PictureBox],
        over: &[(usize, bool, Bounds<Pixels>)],
    ) {
        self.pictures.clear();
        self.pictures.extend_from_slice(pictures);
        self.over.clear();
        self.over.extend_from_slice(over);
    }

    /// Whether a picture hides the box at `(x, y)` of `w` by `h`, in window coordinates ([`hidden_by`]): a holiday skips
    /// what it hides, as the snow does.
    pub fn hides(&self, x: f32, y: f32, w: f32, h: f32) -> bool {
        !self.pictures.is_empty()
            && hidden_by(
                &self.pictures,
                &self.over,
                &Bounds {
                    origin: point(px(x), px(y)),
                    size: size(px(w), px(h)),
                },
            )
    }

    /// Shapes from now on are drawn around `(x, y)`, turned `rot` and scaled `(sx, sy)` (in that order, as a canvas's
    /// `translate`, `rotate`, `scale`). `at(0, 0, 0, 1, 1)` draws in window coordinates.
    pub fn at(&mut self, x: f32, y: f32, rot: f32, sx: f32, sy: f32) {
        self.xf = Xf {
            x,
            y,
            cos: rot.cos(),
            sin: rot.sin(),
            sx,
            sy,
        };
    }

    /// Shapes from now on are drawn at `opacity` (0 to 1) times their own alpha, until the next `fade` or `flush`.
    pub fn fade(&mut self, opacity: f32) {
        self.fade = opacity;
    }

    fn batch(&mut self, color: u32, alpha: u8, style: Style) -> &mut PathBuilder {
        let fade = self.fade;
        let i = match self.batches.iter().position(|b| {
            b.color == color && b.alpha == alpha && b.fade == fade && b.style == style
        }) {
            Some(i) => i,
            None => {
                let path = match style {
                    Style::Fill => {
                        PathBuilder::fill().with_style(PathStyle::Fill(FillOptions::non_zero()))
                    }
                    Style::Stroke(w) => PathBuilder::stroke(px(f32::from(w) * WIDTH_STEP)),
                };
                self.batches.push(Batch {
                    color,
                    alpha,
                    fade,
                    style,
                    path,
                });
                self.batches.len() - 1
            }
        };
        &mut self.batches[i].path
    }

    /// The polygon in `points` (window coordinates) into the colour's fill, wound the one way.
    fn fill_points(&mut self, color: u32, alpha: f32) {
        let a = alpha_step(alpha);
        if a == 0 || self.fade <= 0.0 || self.points.len() < 3 {
            self.points.clear();
            return;
        }
        if area(&self.points) < 0.0 {
            self.points.reverse();
        }
        let points = std::mem::take(&mut self.points);
        let path = self.batch(color, a, Style::Fill);
        for (i, (x, y)) in points.iter().enumerate() {
            let p = point(px(*x), px(*y));
            if i == 0 {
                path.move_to(p);
            } else {
                path.line_to(p);
            }
        }
        path.close();
        self.points = points;
        self.points.clear();
    }

    fn push_local(&mut self, p: (f32, f32)) {
        let q = self.xf.apply(p);
        self.points.push(q);
    }

    /// An ellipse centred at `(cx, cy)` with radii `rx`, `ry`, turned `rot`.
    #[allow(clippy::too_many_arguments)] // A canvas's `ellipse` and the colour.
    pub fn ellipse(
        &mut self,
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        rot: f32,
        color: u32,
        alpha: f32,
    ) {
        self.points.clear();
        let (c, s) = (rot.cos(), rot.sin());
        for i in 0..ELLIPSE_SEGMENTS {
            let a = i as f32 / ELLIPSE_SEGMENTS as f32 * std::f32::consts::TAU;
            let (ex, ey) = (a.cos() * rx, a.sin() * ry);
            self.push_local((cx + c * ex - s * ey, cy + s * ex + c * ey));
        }
        self.fill_points(color, alpha);
    }

    pub fn circle(&mut self, cx: f32, cy: f32, r: f32, color: u32, alpha: f32) {
        self.ellipse(cx, cy, r, r, 0.0, color, alpha);
    }

    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: u32, alpha: f32) {
        self.points.clear();
        for p in [(x, y), (x + w, y), (x + w, y + h), (x, y + h)] {
            self.push_local(p);
        }
        self.fill_points(color, alpha);
    }

    pub fn poly(&mut self, pts: &[(f32, f32)], color: u32, alpha: f32) {
        self.points.clear();
        for p in pts {
            self.push_local(*p);
        }
        self.fill_points(color, alpha);
    }

    /// Flattens `cmds` in local coordinates; `each` gets every finished subpath (in `points`, window coordinates).
    fn flatten(&mut self, cmds: &[Cmd], mut each: impl FnMut(&mut Self)) {
        self.points.clear();
        let mut at = (0.0, 0.0);
        let mut start = (0.0, 0.0);
        for cmd in cmds {
            match *cmd {
                Cmd::Move(x, y) => {
                    if self.points.len() > 1 {
                        each(self);
                    }
                    self.points.clear();
                    at = (x, y);
                    start = at;
                    self.push_local(at);
                }
                Cmd::Line(x, y) => {
                    at = (x, y);
                    self.push_local(at);
                }
                Cmd::Quad(cx, cy, x, y) => {
                    for i in 1..=CURVE_SEGMENTS {
                        let t = i as f32 / CURVE_SEGMENTS as f32;
                        let u = 1.0 - t;
                        self.push_local((
                            u * u * at.0 + 2.0 * u * t * cx + t * t * x,
                            u * u * at.1 + 2.0 * u * t * cy + t * t * y,
                        ));
                    }
                    at = (x, y);
                }
                Cmd::Cubic(c1x, c1y, c2x, c2y, x, y) => {
                    for i in 1..=CURVE_SEGMENTS {
                        let t = i as f32 / CURVE_SEGMENTS as f32;
                        let u = 1.0 - t;
                        let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                        self.push_local((
                            a * at.0 + b * c1x + c * c2x + d * x,
                            a * at.1 + b * c1y + c * c2y + d * y,
                        ));
                    }
                    at = (x, y);
                }
                Cmd::Close => {
                    if self.points.len() > 1 {
                        each(self);
                    }
                    self.points.clear();
                    at = start;
                }
            }
        }
        if self.points.len() > 1 {
            each(self);
        }
        self.points.clear();
    }

    /// A filled shape of lines and curves (each subpath closed).
    pub fn bezier_shape(&mut self, cmds: &[Cmd], color: u32, alpha: f32) {
        self.flatten(cmds, |pen| pen.fill_points(color, alpha));
    }

    /// A stroked line of `cmds`, `width` px wide (scaled with the transform).
    pub fn stroke(&mut self, cmds: &[Cmd], width: f32, color: u32, alpha: f32) {
        let a = alpha_step(alpha);
        let scale = (self.xf.sx * self.xf.sy).abs().sqrt();
        let w = ((width * scale / WIDTH_STEP).round() as u16).max(1);
        if a == 0 || self.fade <= 0.0 {
            return;
        }
        self.flatten(cmds, |pen| {
            let points = std::mem::take(&mut pen.points);
            let path = pen.batch(color, a, Style::Stroke(w));
            for (i, (x, y)) in points.iter().enumerate() {
                let p = point(px(*x), px(*y));
                if i == 0 {
                    path.move_to(p);
                } else {
                    path.line_to(p);
                }
            }
            pen.points = points;
        });
    }

    /// Paints every batch, in the order each colour was first used, and starts over.
    pub fn flush(&mut self, window: &mut Window) {
        for b in self.batches.drain(..) {
            let ink = b.ink();
            if let Ok(path) = b.path.build() {
                window.paint_path(path, color(b.color, ink));
            }
        }
        self.fade = 1.0;
    }

    /// Each batch's colour and the alpha `flush` paints it at, in order (tests).
    #[cfg(test)]
    pub fn inks(&self) -> Vec<(u32, f32)> {
        self.batches.iter().map(|b| (b.color, b.ink())).collect()
    }

    /// How many colour batches wait for `flush` (tests).
    #[cfg(test)]
    pub fn batches(&self) -> usize {
        self.batches.len()
    }
}

/// How far [`glow`] of radius `r` paints from its centre: its core (`GLOW_CORE` of `r`) and the blurred shadow round it, whose
/// Gaussian (a deviation of `r / 2`, see `metrics::css_blur`) is visible to about three deviations.
pub fn glow_reach(r: f32) -> f32 {
    r * GLOW_CORE + GLOW_SIGMAS * r / 2.0
}

/// A soft glow of radius about `r` at `(x, y)`: a round quad (its core) with a box shadow blurred by CSS `r`, painted now
/// (under whatever the pen paints at its next flush).
pub fn glow(window: &mut Window, x: f32, y: f32, r: f32, hex: u32, alpha: f32) {
    if r.is_nan() || alpha.is_nan() || r <= 0.0 || alpha <= 0.0 {
        return;
    }
    let core = r * GLOW_CORE;
    let bounds = Bounds {
        origin: point(px(x - core), px(y - core)),
        size: size(px(core * 2.0), px(core * 2.0)),
    };
    let corners = Corners::all(px(core));
    window.paint_drop_shadows(
        bounds,
        corners,
        &[BoxShadow {
            color: color(hex, alpha),
            offset: point(Pixels::ZERO, Pixels::ZERO),
            blur_radius: metrics::css_blur(r),
            spread_radius: Pixels::ZERO,
            inset: false,
        }],
    );
    window.paint_quad(quad(
        bounds,
        corners,
        color(hex, alpha),
        0.0,
        transparent_black(),
        gpui::BorderStyle::default(),
    ));
}

/// A leaf dab (a crown's wreath, `ref l.143`): an ellipse `r` long and 0.42 of that wide, turned `angle`.
pub fn leaf_dab(pen: &mut Pen, x: f32, y: f32, r: f32, angle: f32, hex: u32) {
    pen.ellipse(x, y, r, r * LEAF_FLAT, angle, hex, 1.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds {
            origin: point(px(x), px(y)),
            size: size(px(w), px(h)),
        }
    }

    /// A call's picture hides what touches it, unless something drawn over the picture covers its centre (a dialog over
    /// the call): the holidays skip what it hides, as the snow does.
    #[test]
    fn a_picture_hides_what_touches_it_unless_covered() {
        let tile = rect(100.0, 100.0, 200.0, 120.0);
        let mut pen = Pen::new();
        assert!(
            !pen.hides(150.0, 150.0, 10.0, 10.0),
            "no picture, nothing hidden"
        );
        pen.set_pictures(
            &[PictureBox {
                layer: 0,
                bounds: tile,
            }],
            &[],
        );
        assert!(pen.hides(150.0, 150.0, 10.0, 10.0), "on the picture");
        assert!(pen.hides(95.0, 95.0, 10.0, 10.0), "touching its corner");
        assert!(!pen.hides(20.0, 20.0, 10.0, 10.0), "away from it");
        let dialog = rect(120.0, 120.0, 80.0, 80.0);
        pen.set_pictures(
            &[PictureBox {
                layer: 0,
                bounds: tile,
            }],
            &[(5, true, dialog)],
        );
        assert!(
            !pen.hides(150.0, 150.0, 10.0, 10.0),
            "a dialog over the picture shows it"
        );
        assert!(
            pen.hides(250.0, 150.0, 10.0, 10.0),
            "beside the dialog, still hidden"
        );
    }

    /// Review (Copilot, PR #298): only an opaque occluder of a higher layer that holds the whole overlap with the picture
    /// shows the shape; one that crosses its edge, or a see-through scrim, does not.
    #[test]
    fn a_picture_hides_what_an_edge_or_a_scrim_leaves_uncovered() {
        let tile = rect(100.0, 100.0, 200.0, 120.0);
        let popover = rect(120.0, 120.0, 80.0, 80.0);
        let window = rect(0.0, 0.0, 800.0, 600.0);
        let mut pen = Pen::new();
        let picture = [PictureBox {
            layer: 0,
            bounds: tile,
        }];
        // A glow centred inside the popover, reaching past its right edge over the video: hidden.
        pen.set_pictures(&picture, &[(5, true, popover)]);
        assert!(
            pen.hides(195.0 - 87.0, 150.0 - 87.0, 174.0, 174.0),
            "a box crossing the popover's edge"
        );
        assert!(
            !pen.hides(150.0, 150.0, 10.0, 10.0),
            "a box wholly inside the popover"
        );
        // A see-through scrim over the whole window covers nothing of the video.
        pen.set_pictures(&picture, &[(10, false, window)]);
        assert!(pen.hides(150.0, 150.0, 10.0, 10.0), "under only a scrim");
        // A dialog: its scrim and its opaque panel. The panel over the picture shows what is wholly inside it.
        let panel = rect(110.0, 110.0, 150.0, 100.0);
        pen.set_pictures(&picture, &[(10, false, window), (10, true, panel)]);
        assert!(
            !pen.hides(150.0, 150.0, 10.0, 10.0),
            "wholly inside the dialog panel"
        );
        assert!(
            pen.hides(250.0, 150.0, 40.0, 10.0),
            "reaching out of the panel over the dimmed video"
        );
    }

    #[test]
    fn shapes_of_one_colour_share_a_batch() {
        let mut pen = Pen::new();
        pen.at(10.0, 10.0, 0.5, 1.0, 0.58);
        pen.circle(0.0, 0.0, 3.0, 0xFF0000, 1.0);
        pen.rect(-1.0, -1.0, 2.0, 2.0, 0xFF0000, 0.98);
        pen.ellipse(0.0, 0.0, 3.0, 1.0, 0.2, 0x00FF00, 1.0);
        pen.bezier_shape(
            &[
                Cmd::Move(0.0, 3.0),
                Cmd::Cubic(-5.0, 0.0, -2.0, -4.0, 0.0, -1.0),
                Cmd::Cubic(2.0, -4.0, 5.0, 0.0, 0.0, 3.0),
                Cmd::Close,
            ],
            0xFF0000,
            0.5,
        );
        pen.stroke(
            &[Cmd::Move(0.0, 0.0), Cmd::Quad(2.0, 2.0, 4.0, 0.0)],
            1.0,
            0xFF0000,
            0.5,
        );
        // Red at full, green, red at half, red's stroke: four.
        assert_eq!(pen.batches(), 4);
        // Nothing invisible makes a batch.
        pen.circle(0.0, 0.0, 3.0, 0x0000FF, 0.0);
        assert_eq!(pen.batches(), 4);
    }

    #[test]
    fn every_polygon_winds_the_same_way() {
        let mut pen = Pen::new();
        // A mirrored transform turns the winding over; the pen turns it back.
        pen.at(0.0, 0.0, 0.0, -1.0, 1.0);
        pen.points.clear();
        for p in [(0.0, 0.0), (4.0, 0.0), (4.0, 4.0)] {
            pen.push_local(p);
        }
        assert!(area(&pen.points) < 0.0);
        pen.fill_points(0xFFFFFF, 1.0);
        assert_eq!(pen.batches(), 1);
        assert_eq!(alpha_step(0.06), 1, "a faint glow is not lost");
        assert_eq!(alpha_step(1.0), 8);
    }

    #[test]
    fn a_faded_pen_draws_as_faint_as_asked() {
        let mut pen = Pen::new();
        pen.fade(0.02);
        pen.circle(0.0, 0.0, 3.0, 0xFF0000, 1.0);
        assert_eq!(
            pen.inks(),
            vec![(0xFF0000, 0.02)],
            "not raised to a whole alpha step"
        );
        pen.fade(0.0);
        pen.circle(0.0, 0.0, 3.0, 0x00FF00, 1.0);
        pen.stroke(
            &[Cmd::Move(0.0, 0.0), Cmd::Line(4.0, 0.0)],
            1.0,
            0x00FF00,
            1.0,
        );
        assert_eq!(pen.batches(), 1, "nothing invisible makes a batch");
        pen.fade(1.0);
        pen.circle(0.0, 0.0, 3.0, 0xFF0000, 1.0);
        assert_eq!(pen.inks()[1], (0xFF0000, 1.0), "a batch of its own");
    }
}
