//! New Year's drawing: confetti (`ref SHAPES.confetti`), streamers (`ref SHAPES.streamer`) and the fireworks' sparks'
//! colours. The fireworks themselves are sparks, which the shared painter draws.

use gpui::Window;

use super::pen::{Cmd, Pen};
use crate::screens::effects::sim::holidays::World;
use crate::screens::effects::sim::holidays::new_year::{
    CONFETTI_HALF_H, PAIRS, ROCKET_COLOR, STREAMER_POINTS, STREAMER_SHINE_DX, State, confetti_look,
    streamer_points,
};
use crate::screens::effects::sim::motion::shape;
use crate::screens::effects::sim::{Bit, BitKind, Body};

/// The confetti's colours (`ref THEMES.newyear`): base and lighter back, two golds, a silver and a blue.
pub const CONFETTI: [(u32, u32); 4] = [
    (0xF2C14E, 0xFFE9A8),
    (0xC9CED6, 0xFFFFFF),
    (0x5AA8E6, 0xB8DCF7),
    (0xE8B93A, 0xFFF1C2),
];
/// The streamers' colours: a gold, a blue and a silver.
pub const STREAMERS: [(u32, u32); 3] = [
    (0xF2C14E, 0xFFE9A8),
    (0x8CC4F0, 0xD6ECFB),
    (0xE4E8EE, 0xFFFFFF),
];
/// A streamer is 1.7 px of its colour with a 0.7 px highlight of the lighter one.
const STREAMER_W: f32 = 1.7;
const SHINE_W: f32 = 0.7;
/// The fireworks' burst colours (`ref l.338`): base and light of each of five pairs; a rocket is pale gold.
const BURSTS: [(u32, u32); PAIRS as usize] = [
    (0xFFD16A, 0xFFF3C4),
    (0x8CC4F0, 0xE6F3FD),
    (0xFF8FA8, 0xFFE1E8),
    (0x9BF0A8, 0xEAFBEC),
    (0xE0D0FF, 0xFFFFFF),
];
const ROCKET: u32 = 0xFFE9A8;

/// New Year has no decorations of its own at tree level.
pub fn paint(_state: &State, _world: &World, _pen: &mut Pen, _window: &mut Window, _t_ms: f64) {}

/// Nor on an overlay's ledge.
pub fn paint_on(
    _state: &State,
    _key: u64,
    _world: &World,
    _pen: &mut Pen,
    _window: &mut Window,
    _t_ms: f64,
) -> bool {
    false
}

/// One confetti rectangle of `bit` (`2r` by `1.1r`) around (0, 0), in `palette` (base, back). The pen is at its place and
/// turn. In the air it is scaled in y by how far it has flipped; `flat` (a piece lying on a ledge, already flattened by the
/// pen) skips that and shows the side it lies on. The back shows while `cos spin < 0`.
pub fn confetti(pen: &mut Pen, bit: &Bit, palette: &[(u32, u32)], flat: bool) {
    let Some(&(front, back)) = palette.get(usize::from(bit.color)) else {
        return;
    };
    let (height, shows_back) = confetti_look(bit.spin);
    let h = if flat { 1.0 } else { height };
    let r = bit.r;
    pen.rect(
        -r,
        -r * CONFETTI_HALF_H * h,
        2.0 * r,
        2.0 * r * CONFETTI_HALF_H * h,
        if shows_back { back } else { front },
        bit.alpha,
    );
}

/// A streamer of `bit`: its ribbon in the base colour and a thin highlight beside it.
fn streamer(pen: &mut Pen, bit: &Bit, t_ms: f64) {
    let Some(&(base, light)) = STREAMERS.get(usize::from(bit.color)) else {
        return;
    };
    let pts = streamer_points(bit.r, bit.phase, t_ms);
    let mut line = [Cmd::Move(0.0, 0.0); STREAMER_POINTS];
    for (i, p) in pts.iter().enumerate() {
        line[i] = if i == 0 {
            Cmd::Move(p.0, p.1)
        } else {
            Cmd::Line(p.0, p.1)
        };
    }
    pen.stroke(&line, STREAMER_W, base, bit.alpha);
    for (i, p) in pts.iter().enumerate() {
        line[i] = if i == 0 {
            Cmd::Move(p.0 + STREAMER_SHINE_DX, p.1)
        } else {
            Cmd::Line(p.0 + STREAMER_SHINE_DX, p.1)
        };
    }
    pen.stroke(&line, SHINE_W, light, bit.alpha);
}

/// One piece of `kind`, around (0, 0) with half-length `b.r`: the pen is already at its place, turned and (lying)
/// flattened. `alpha` is its own, with any fade. A piece over a call's picture is not drawn.
pub fn bit(pen: &mut Pen, b: &Bit, kind: &BitKind, alpha: f32, _world: &World, t_ms: f64) {
    let reach = if kind.shape == shape::STREAMER {
        b.r + STREAMER_POINTS as f32 * 2.6
    } else {
        b.r * 2.0
    };
    if pen.hides(b.x - reach, b.y - reach, 2.0 * reach, 2.0 * reach) {
        return;
    }
    let drawn = Bit { alpha, ..*b };
    match kind.shape {
        // (A lying piece comes with its flip at 0 or half a turn: full height, the pen has flattened it.)
        shape::CONFETTI => confetti(pen, &drawn, &CONFETTI, false),
        shape::STREAMER => streamer(pen, &drawn, t_ms),
        _ => {}
    }
}

/// New Year has no decorations that fall.
pub fn body(_state: &State, _pen: &mut Pen, _b: &Body, _world: &World, _t_ms: f64) {}

/// The colour of a spark of palette index `color`: a burst's base (even) or light (odd) colour, or a rocket's pale gold.
pub fn spark_color(color: u8) -> u32 {
    if color == ROCKET_COLOR {
        return ROCKET;
    }
    BURSTS
        .get(usize::from(color / 2))
        .map_or(super::SPARK_DEFAULT, |p| {
            if color.is_multiple_of(2) { p.0 } else { p.1 }
        })
}
