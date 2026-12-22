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

pub use pen::{Cmd, Pen, glow, hidden_by, leaf_dab};

use super::sim::holidays::{Extra, World, by_holiday};
use super::sim::lying::FLAT;
use super::sim::{Bit, BitKind, Bodies, Fx, Lie, Spot};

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

/// The pieces lying on `spots` (each with what lies on it): flattened to 58 %, turned along the edge.
pub fn paint_lying<'a>(
    extra: &Extra,
    lying: impl Iterator<Item = (&'a Spot, &'a [Lie])>,
    kinds: &[BitKind],
    world: &World,
    pen: &mut Pen,
    window: &mut Window,
    t_ms: f64,
) {
    for (spot, lies) in lying {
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
    pen.flush(window);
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

/// The sparks (`ref l.431-437`): a flash is a white glow; a trailing spark a short line back along its speed and a dot
/// that glows; any other a dot. Glows first, then the pen.
pub fn paint_fx(extra: &Extra, fx: &Fx, pen: &mut Pen, window: &mut Window) {
    pen.at(0.0, 0.0, 0.0, 1.0, 1.0);
    for p in fx.iter() {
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
