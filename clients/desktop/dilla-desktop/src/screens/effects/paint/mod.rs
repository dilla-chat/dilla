//! Drawing the holidays: the pen ([`pen`]) and one painter per holiday (`<holiday>.rs`, filled by its slice). This module
//! dispatches to them in the layer's paint order (spec §4, plan C0): lying pieces, the holiday's decorations, the pieces
//! in the air, the falling decorations, then the sparks. Each pass flushes the pen, so the order holds.

pub mod pen;

pub mod april_fools;
pub mod birthday;
pub mod christmas;
pub mod easter;
pub mod halloween;
pub mod lucia;
pub mod midsummer;
pub mod new_year;
pub mod valentines;
pub mod walpurgis;

use gpui::Window;

pub use pen::{Cmd, Pen, glow, glow_reach, hidden_by, leaf_dab};

use super::sim::holidays::{Extra, World, by_holiday};
use super::sim::lying::FLAT;
use super::sim::{Bit, BitKind, Bodies, Fx, Lie, Spark, Spot};

/// A spark's colour when the holiday names none.
pub const SPARK_DEFAULT: u32 = 0xFFFFFF;
/// A trail is drawn back along the spark's speed this many frames (`ref l.435`).
const TRAIL_FRAMES: f32 = 3.0;
/// A trailing spark's dot is this share of its radius, and it glows with a CSS blur of `SPARK_GLOW`.
const TRAIL_DOT: f32 = 0.8;
const SPARK_GLOW: f32 = 7.0;
/// A flash is this bright at its start (`ref l.433`).
const FLASH_ALPHA: f32 = 0.35;
/// A flash is white.
const FLASH: u32 = 0xFFFFFF;

/// The holiday's decorations at tree level.
pub fn paint_extra(extra: &Extra, world: &World, pen: &mut Pen, window: &mut Window, t_ms: f64) {
    by_holiday!(extra, (), |s, m| self => m::paint(s, world, pen, window, t_ms));
    pen.flush(window);
}

/// What the holiday has on the overlay ledge `key`, painted with that overlay. Whether anything was.
pub fn paint_on(
    extra: &Extra,
    key: u64,
    world: &World,
    pen: &mut Pen,
    window: &mut Window,
    t_ms: f64,
) -> bool {
    let painted =
        by_holiday!(extra, false, |s, m| self => m::paint_on(s, key, world, pen, window, t_ms));
    pen.flush(window);
    painted
}

/// The pieces in the air.
pub fn paint_bits(
    extra: &Extra,
    bits: &[Bit],
    kinds: &[BitKind],
    world: &World,
    pen: &mut Pen,
    window: &mut Window,
    t_ms: f64,
) {
    for b in bits {
        let Some(kind) = kinds.get(usize::from(b.kind)) else {
            continue;
        };
        pen.at(b.x, b.y, b.rot, 1.0, 1.0);
        by_holiday!(extra, (), |_s, m| self => m::bit(pen, b, kind, b.alpha * b.fade(), world, t_ms));
    }
    pen.flush(window);
}

/// The pieces lying on `spots` (each with what lies on it): flattened to 58 %, turned along the edge, as faint as their
/// spot.
pub fn paint_lying<'a>(
    extra: &Extra,
    lying: impl Iterator<Item = (&'a Spot, &'a [Lie])>,
    kinds: &[BitKind],
    world: &World,
    pen: &mut Pen,
    window: &mut Window,
    t_ms: f64,
) {
    lay(extra, lying, kinds, world, pen, t_ms);
    pen.flush(window);
}

/// [`paint_lying`] without its flush. The pen is back at full strength after it.
fn lay<'a>(
    extra: &Extra,
    lying: impl Iterator<Item = (&'a Spot, &'a [Lie])>,
    kinds: &[BitKind],
    world: &World,
    pen: &mut Pen,
    t_ms: f64,
) {
    for (spot, lies) in lying {
        pen.fade(spot.opacity);
        for lie in lies {
            let Some(kind) = kinds.get(usize::from(lie.kind)) else {
                continue;
            };
            let (x, y) = lie.at(spot);
            let rot = lie.angle(kind.shape);
            let b = Bit {
                x,
                y,
                r: lie.r,
                z: 1.0,
                rot,
                spin: if lie.flip { std::f32::consts::PI } else { 0.0 },
                kind: lie.kind,
                color: lie.color,
                alpha: 1.0,
                s: 1.0,
                ..Bit::default()
            };
            pen.at(x, y, rot, 1.0, FLAT);
            by_holiday!(extra, (), |_s, m| self => m::bit(pen, &b, kind, 1.0, world, t_ms));
        }
    }
    pen.fade(1.0);
}

/// The decorations falling off.
pub fn paint_bodies(
    extra: &Extra,
    bodies: &Bodies,
    world: &World,
    pen: &mut Pen,
    window: &mut Window,
    t_ms: f64,
) {
    for b in bodies.iter() {
        pen.at(b.x, b.y, b.rot, 1.0, 1.0);
        by_holiday!(extra, (), |s, m| self => m::body(s, pen, b, world, t_ms));
    }
    pen.flush(window);
}

/// Whether a call's picture hides spark `p`: its box reaches as far as its glow, its trail back along its speed, or its
/// flash radius.
fn spark_hidden(pen: &Pen, p: &Spark) -> bool {
    let reach = if p.flash {
        glow_reach(p.r)
    } else if p.trail {
        // (The trail's far end is `TRAIL_FRAMES` of speed back; the glow is `SPARK_GLOW` round the head.)
        p.r.max(glow_reach(SPARK_GLOW)) + TRAIL_FRAMES * p.vx.abs().max(p.vy.abs())
    } else {
        p.r
    };
    pen.hides(p.x - reach, p.y - reach, 2.0 * reach, 2.0 * reach)
}

/// The sparks (`ref l.431-437`): a flash is a white glow; a trailing spark a short line back along its speed and a dot
/// that glows; any other a dot. Glows first, then the pen.
pub fn paint_fx(extra: &Extra, fx: &Fx, pen: &mut Pen, window: &mut Window) {
    pen.at(0.0, 0.0, 0.0, 1.0, 1.0);
    for p in fx.iter() {
        if spark_hidden(pen, p) {
            continue;
        }
        let a = p.alpha();
        let hex = by_holiday!(extra, SPARK_DEFAULT, |_s, m| self => m::spark_color(p.color));
        if p.flash {
            glow(window, p.x, p.y, p.r, FLASH, FLASH_ALPHA * a);
            continue;
        }
        if p.trail {
            glow(window, p.x, p.y, SPARK_GLOW, hex, a * 0.5);
            pen.stroke(
                &[
                    Cmd::Move(p.x - p.vx * TRAIL_FRAMES, p.y - p.vy * TRAIL_FRAMES),
                    Cmd::Line(p.x, p.y),
                ],
                p.r,
                hex,
                a,
            );
            pen.circle(p.x, p.y, p.r * TRAIL_DOT, hex, a);
        } else {
            pen.circle(p.x, p.y, p.r, hex, a);
        }
    }
    pen.flush(window);
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Bounds, point, px, size};

    /// The call picture's box: left, top, width, height.
    const TILE: (f32, f32, f32, f32) = (100.0, 100.0, 200.0, 120.0);

    fn tile() -> dilla_desktop_ui::ledge::PictureBox {
        let (x, y, w, h) = TILE;
        dilla_desktop_ui::ledge::PictureBox {
            layer: 0,
            bounds: Bounds {
                origin: point(px(x), px(y)),
                size: size(px(w), px(h)),
            },
        }
    }

    fn spark(x: f32, y: f32, vx: f32, vy: f32, r: f32, flash: bool, trail: bool) -> Spark {
        Spark {
            x,
            y,
            vx,
            vy,
            r,
            flash,
            trail,
            ..Spark::default()
        }
    }

    /// Review C1 (Copilot, PR #298): a spark, a trail or a flash that touches a call's picture is not drawn, whatever its
    /// glow, trail length or flash radius reaches; one away from the picture is.
    #[test]
    fn fireworks_are_not_drawn_over_a_call_picture() {
        let mut pen = Pen::new();
        let far = spark(600.0, 500.0, 0.0, 0.0, 1.5, false, true);
        assert!(!spark_hidden(&pen, &far), "no picture, nothing hidden");
        pen.set_pictures(&[tile()], &[]);
        assert!(spark_hidden(
            &pen,
            &spark(150.0, 150.0, 0.0, 0.0, 1.5, false, false)
        ));
        assert!(!spark_hidden(&pen, &far), "away from the picture");
        // A glowing trailing spark whose glow (7 px) reaches the picture's edge.
        assert!(spark_hidden(
            &pen,
            &spark(94.0, 150.0, 0.0, 0.0, 1.5, false, true)
        ));
        // A trail back along its speed (3 frames) reaches in.
        assert!(spark_hidden(
            &pen,
            &spark(80.0, 150.0, -5.0, 0.0, 1.5, false, true)
        ));
        assert!(!spark_hidden(
            &pen,
            &spark(80.0, 150.0, 0.0, 0.0, 1.5, false, false)
        ));
        // A flash of radius 46 beside the picture covers it.
        assert!(spark_hidden(
            &pen,
            &spark(60.0, 150.0, 0.0, 0.0, 46.0, true, false)
        ));
        assert!(!spark_hidden(
            &pen,
            &spark(0.0, 0.0, 0.0, 0.0, 46.0, true, false)
        ));
        // The glow's blur reaches further than its core and radius: a flash whose radius stops short of the tile is hidden
        // when its blur reaches it, and one past the full reach is drawn.
        let flash = |x: f32| spark(x, 150.0, 0.0, 0.0, 46.0, true, false);
        assert!(
            spark_hidden(&pen, &flash(TILE.0 - 46.0 - 12.0)),
            "the blur reaches the tile"
        );
        assert!(spark_hidden(
            &pen,
            &flash(100.0 - pen::glow_reach(46.0) + 2.0)
        ));
        assert!(!spark_hidden(
            &pen,
            &flash(100.0 - pen::glow_reach(46.0) - 2.0)
        ));
        let dot = |x: f32| spark(x, 150.0, 0.0, 0.0, 1.5, false, true);
        assert!(spark_hidden(&pen, &dot(100.0 - pen::glow_reach(7.0) + 1.0)));
        assert!(!spark_hidden(
            &pen,
            &dot(100.0 - pen::glow_reach(7.0) - 1.0)
        ));
        // A flash centred inside a popover over the tile, its glow reaching past the popover's edge over the video.
        let (tx, ty, tw, th) = TILE;
        let popover = Bounds {
            origin: point(px(tx + 20.0), px(ty + 20.0)),
            size: size(px(tw * 0.4), px(th - 40.0)),
        };
        pen.set_pictures(&[tile()], &[(5, true, popover)]);
        assert!(
            spark_hidden(
                &pen,
                &spark(tx + tw - 105.0, 150.0, 0.0, 0.0, 46.0, true, false)
            ),
            "a flash at the popover's edge shows the video it overlaps"
        );
        assert!(
            !spark_hidden(&pen, &spark(tx + 60.0, 150.0, 0.0, 0.0, 1.5, false, false)),
            "a dot wholly inside the popover is drawn"
        );
    }

    /// Review (Copilot, PR #298): a bulb's glow is checked by what it paints (`glow_reach`), not its radius.
    #[test]
    fn a_bulb_glow_near_a_call_picture_is_hidden() {
        let mut pen = Pen::new();
        pen.set_pictures(&[tile()], &[]);
        let (tx, ty, _, _) = TILE;
        assert!(
            christmas::glow_hidden(&pen, tx - 30.0, ty + 50.0),
            "30 px away"
        );
        assert!(
            !christmas::glow_hidden(&pen, tx - 60.0, ty + 50.0),
            "beyond the reach"
        );
    }

    #[test]
    fn confetti_is_as_faint_as_the_card_it_lies_on() {
        use super::super::sim::holidays::{new_year, recipe};
        use super::super::sim::{EffectsRng, Outline, Role, Scene};
        let extra = Extra::NewYear(new_year::State::new(&mut EffectsRng::new(1)));
        let spot = |key, opacity| Spot {
            key,
            x: 0.0,
            top: 100.0 * key as f32,
            w: 200.0,
            room: 40.0,
            outline: Outline::Rounded(8.0),
            role: Role::Other,
            layer: 0,
            opacity,
        };
        let spots = [spot(1, 0.25), spot(2, 1.0)];
        let lie = [Lie {
            x: 50.0,
            r: 3.0,
            kind: 0,
            color: 0,
            rot: 0.0,
            flip: false,
        }];
        let world = World {
            w: 1200.0,
            h: 800.0,
            ceiling: 0.0,
            wall: 0.0,
            spots: &spots,
            t_ms: 0.0,
            ended: &[],
        };
        let mut pen = Pen::new();
        lay(
            &extra,
            spots.iter().map(|s| (s, &lie[..])),
            recipe(Scene::NewYear).bits,
            &world,
            &mut pen,
            0.0,
        );
        let alphas: Vec<f32> = pen.inks().iter().map(|(_, a)| *a).collect();
        assert_eq!(alphas, vec![0.25, 1.0]);
    }
}
