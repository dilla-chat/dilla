//! New Year (31 Dec - 1 Jan, spec §7 new-year, `ref THEMES.newyear`): confetti and streamers instead of snow, and silent
//! fireworks. A rocket goes up every 0.9 to 2.4 s from the bottom edge and bursts into a flash and 64 sparks in two rings
//! (one burst in three is a willow). The confetti lies down on the ledges it crosses; the piles of 30 December are thrown at
//! midnight (the scene has none).

use super::{Parts, Recipe, World};
use crate::screens::effects::sim::bits::Source;
use crate::screens::effects::sim::fx::Spark;
use crate::screens::effects::sim::motion::{BitKind, Motion, shape};
use crate::screens::effects::sim::rng::EffectsRng;

/// New Year's effect has shipped: 31 Dec and 1 Jan no longer snow.
pub const READY: bool = true;

/// Confetti (`ref CONF`): a rectangle 2.6 to 4.2 long in one of `colors` pairs (two golds, a silver, a blue), tumbling
/// slowly; it settles on ledges and obeys the box rule. C10's balloons pop into the same pieces.
pub const fn confetti_kind(colors: u8) -> BitKind {
    BitKind {
        weight: 8,
        shape: shape::CONFETTI,
        dir: 1.0,
        size: (2.6, 4.2),
        colors,
        alpha: (0.9, 1.0),
        settles: true,
        motion: Motion::Tumble,
        slow: 0.75,
        sway: 1.0,
        boxed: true,
    }
}

/// The colours (pairs) of the confetti in the air and of a streamer.
pub const CONFETTI_COLORS: u8 = 4;
pub const STREAMER_COLORS: u8 = 3;

/// A streamer (`ref l.12`): a 42 px ribbon in one of three pairs, tumbling; it never lands and passes in front of boxes.
pub const STREAMER: BitKind = BitKind {
    weight: 1,
    shape: shape::STREAMER,
    dir: 1.0,
    size: (3.2, 4.4),
    colors: STREAMER_COLORS,
    alpha: (0.9, 1.0),
    settles: false,
    motion: Motion::Tumble,
    slow: 0.6,
    sway: 1.0,
    boxed: false,
};

const BITS: [BitKind; 2] = [confetti_kind(CONFETTI_COLORS), STREAMER];

/// 54 pieces in the air, 8 of 9 confetti and 1 of 9 a streamer; no snow (§7 new-year, `ref THEMES.newyear`).
pub const RECIPE: Recipe = Recipe {
    snow: 0,
    piles: false,
    up: false,
    bits: &BITS,
    bit_count: 54,
};

/// A confetti piece is `2r` by `1.1r`, scaled in y by `|cos spin| * 0.9 + 0.1`; its back shows while `cos spin < 0`.
pub const CONFETTI_HALF_H: f32 = 0.55;
const FLIP_DEPTH: f32 = 0.9;
const FLIP_MIN: f32 = 0.1;

/// How a tumbling confetti piece looks at `spin`: its height as a share of the full one, and whether its back shows.
pub fn confetti_look(spin: f32) -> (f32, bool) {
    let c = spin.cos();
    (c.abs() * FLIP_DEPTH + FLIP_MIN, c < 0.0)
}

/// A streamer is `STREAMER_POINTS` points, `x = sin(j * STREAMER_WAVE + t * STREAMER_RATE + phase) * r` and
/// `y = (j - STREAMER_MID) * STREAMER_STEP` (42 px); the highlight lies `STREAMER_SHINE_DX` to the left.
pub const STREAMER_POINTS: usize = 17;
const STREAMER_WAVE: f32 = 0.75;
const STREAMER_RATE: f64 = 0.004;
const STREAMER_MID: f32 = 8.0;
const STREAMER_STEP: f32 = 2.6;
pub const STREAMER_SHINE_DX: f32 = -0.4;

/// The points of a streamer of half-length `r` and `phase` at `t_ms`, around (0, 0).
pub fn streamer_points(r: f32, phase: f32, t_ms: f64) -> [(f32, f32); STREAMER_POINTS] {
    let mut out = [(0.0, 0.0); STREAMER_POINTS];
    let t = (t_ms * STREAMER_RATE) as f32;
    for (j, p) in out.iter_mut().enumerate() {
        let j = j as f32;
        *p = (
            (j * STREAMER_WAVE + t + phase).sin() * r,
            (j - STREAMER_MID) * STREAMER_STEP,
        );
    }
    out
}

/// The first rocket goes up after this long, then one every `ROCKET_EVERY` ms (`ref l.337`).
pub const FIRST_ROCKET_MS: f32 = 500.0;
pub const ROCKET_EVERY: (f32, f32) = (900.0, 2400.0);
/// A rocket (`ref l.337`): from `ROCKET_X` of the width, `ROCKET_FROM` below the bottom edge, sideways `ROCKET_VX`, up at
/// `ROCKET_VY` px a frame, with gravity `ROCKET_G`, for `ROCKET_LIFE` ms; it leaves a trail.
pub const ROCKET_X: (f32, f32) = (0.14, 0.86);
pub const ROCKET_FROM: f32 = 4.0;
pub const ROCKET_VX: f32 = 0.5;
pub const ROCKET_VY: (f32, f32) = (7.5, 9.5);
pub const ROCKET_G: f32 = 0.11;
pub const ROCKET_LIFE: (f32, f32) = (620.0, 820.0);
const ROCKET_MAX: f32 = 800.0;
const ROCKET_R: f32 = 1.3;
/// A rocket's spark carries this tag, and its colour index (the pale gold of `ref l.337`).
pub const ROCKET_TAG: u8 = 1;
pub const ROCKET_COLOR: u8 = 10;

/// A burst (`ref l.316`): a flash of radius `FLASH_R` for `FLASH_MS`, then `SPARKS` sparks (a willow, with chance
/// `WILLOW_CHANCE`: `WILLOW_SPARKS`) at angle `i / n * tau +- ANGLE_JITTER`; odd ones at full speed, the others at
/// `INNER_SPEED` of it.
pub const FLASH_R: f32 = 46.0;
pub const FLASH_MS: f32 = 260.0;
pub const SPARKS: usize = 64;
pub const WILLOW_SPARKS: usize = 46;
pub const WILLOW_CHANCE: f32 = 1.0 / 3.0;
const ANGLE_JITTER: f32 = 0.05;
pub const SPARK_SPEED: (f32, f32) = (3.4, 4.2);
pub const INNER_SPEED: f32 = 0.62;
const WILLOW_SPEED: f32 = 0.8;
pub const SPARK_G: (f32, f32) = (0.03, 0.06);
pub const SPARK_DRAG: (f32, f32) = (0.955, 0.972);
pub const SPARK_LIFE: (f32, f32) = (900.0, 1300.0);
const WILLOW_LIFE: f32 = 1.4;
const SPARK_MAX: (f32, f32) = (1300.0, 1800.0);
pub const SPARK_R: (f32, f32) = (1.0, 1.7);
/// Every `LIGHT_EVERY`th spark is in the pair's light colour.
const LIGHT_EVERY: usize = 5;
/// The burst colours: five pairs (base, light), as spark colour indices `2 * pair` and `2 * pair + 1`.
pub const PAIRS: u8 = 5;

/// The holiday's own state: when the next rocket goes up.
pub struct State {
    next_rocket_ms: f32,
}

impl Default for State {
    fn default() -> Self {
        Self {
            next_rocket_ms: FIRST_ROCKET_MS,
        }
    }
}

impl State {
    pub fn new(_rng: &mut EffectsRng) -> Self {
        Self::default()
    }

    /// One step: the rocket timer runs, and every rocket whose life ended this step bursts where it was.
    pub fn step(
        &mut self,
        dt_ms: f32,
        _k: f32,
        world: &World,
        parts: &mut Parts,
        rng: &mut EffectsRng,
    ) {
        for s in world.ended.iter().filter(|s| s.tag == ROCKET_TAG) {
            burst(s.x, s.y, parts, rng);
        }
        self.next_rocket_ms -= dt_ms;
        if self.next_rocket_ms <= 0.0 {
            self.next_rocket_ms = rng.range(ROCKET_EVERY.0, ROCKET_EVERY.1);
            rocket(world, parts, rng);
        }
    }

    /// A knock sends the lying confetti up again (the layer does it); nothing else here is knocked.
    pub fn knock(
        &mut self,
        _part: f32,
        _push: f32,
        _world: &World,
        _parts: &mut Parts,
        _rng: &mut EffectsRng,
    ) {
    }

    pub fn brush(
        &mut self,
        _at: (f32, f32),
        _push: f32,
        _world: &World,
        _parts: &mut Parts,
        _rng: &mut EffectsRng,
    ) {
    }

    /// Worn and rooted decorations follow their ledges: none here.
    pub fn follow(&mut self, _spots: &[crate::screens::effects::sim::spots::Spot]) {}

    pub fn moved(&mut self, _dx: f32, _dy: f32) {}

    pub fn refuses(&self, _key: u64) -> bool {
        false
    }

    /// The pieces in the air keep the layer running; no decoration needs a frame of its own.
    pub fn moving(&self) -> bool {
        false
    }

    pub fn source(&self, _world: &World) -> Option<Source> {
        None
    }

    #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
    pub fn probe(&self, _world: &World, _out: &mut Vec<super::DecorProbe>) {}
}

/// A rocket from the bottom edge (nothing if the budget has no room).
fn rocket(world: &World, parts: &mut Parts, rng: &mut EffectsRng) {
    let x = rng.range(world.w * ROCKET_X.0, world.w * ROCKET_X.1);
    let y = world.h + ROCKET_FROM;
    parts.spark(Spark {
        x,
        y,
        px: x,
        py: y,
        vx: rng.range(-ROCKET_VX, ROCKET_VX),
        vy: -rng.range(ROCKET_VY.0, ROCKET_VY.1),
        g: ROCKET_G,
        drag: 0.0,
        life: rng.range(ROCKET_LIFE.0, ROCKET_LIFE.1),
        max: ROCKET_MAX,
        r: ROCKET_R,
        color: ROCKET_COLOR,
        trail: true,
        flash: false,
        tag: ROCKET_TAG,
    });
}

/// A burst at `(x, y)`: the flash first, then as many sparks as the room allows.
fn burst(x: f32, y: f32, parts: &mut Parts, rng: &mut EffectsRng) {
    let pair = (rng.next_u64() % u64::from(PAIRS)) as u8;
    let (base, light) = (pair * 2, pair * 2 + 1);
    let willow = rng.chance(WILLOW_CHANCE);
    let n = if willow { WILLOW_SPARKS } else { SPARKS };
    if !parts.spark(Spark {
        x,
        y,
        px: x,
        py: y,
        vx: 0.0,
        vy: 0.0,
        g: 0.0,
        drag: 0.0,
        life: FLASH_MS,
        max: FLASH_MS,
        r: FLASH_R,
        color: light,
        trail: false,
        flash: true,
        tag: 0,
    }) {
        return;
    }
    let tau = std::f32::consts::TAU;
    let (g, drag, max) = if willow {
        (SPARK_G.1, SPARK_DRAG.1, SPARK_MAX.1)
    } else {
        (SPARK_G.0, SPARK_DRAG.0, SPARK_MAX.0)
    };
    for i in 0..n {
        let a = i as f32 / n as f32 * tau + rng.range(-ANGLE_JITTER, ANGLE_JITTER);
        let ring = if i % 2 == 1 { 1.0 } else { INNER_SPEED };
        let v = ring
            * rng.range(SPARK_SPEED.0, SPARK_SPEED.1)
            * if willow { WILLOW_SPEED } else { 1.0 };
        let life = rng.range(SPARK_LIFE.0, SPARK_LIFE.1) * if willow { WILLOW_LIFE } else { 1.0 };
        let spark = Spark {
            x,
            y,
            px: x,
            py: y,
            vx: a.cos() * v,
            vy: a.sin() * v,
            g,
            drag,
            life,
            max,
            r: rng.range(SPARK_R.0, SPARK_R.1),
            color: if i % LIGHT_EVERY == 0 { light } else { base },
            trail: true,
            flash: false,
            tag: 0,
        };
        if !parts.spark(spark) {
            return;
        }
    }
}

#[cfg(test)]
mod tests;
