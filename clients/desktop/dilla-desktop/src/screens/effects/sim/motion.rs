//! The four motions of falling and rising pieces (spec §6): drift, flutter, tumble and rise, with depth `z`. Snow keeps
//! its own simulation (`field.rs`); everything else that is in the air is a [`Bit`].

use super::field::MAX_DT_MS;
use super::rng::EffectsRng;

/// One frame of the prototype, in ms: `k = dt_ms / FRAME_MS`.
pub const FRAME_MS: f32 = 16.7;

/// The breeze every piece shares: `BREEZE_BASE + BREEZE_SWING * sin(t * BREEZE_RATE)`.
const BREEZE_BASE: f32 = 0.25;
const BREEZE_SWING: f32 = 0.2;
const BREEZE_RATE: f64 = 0.0004;
/// Drift: `breeze + DRIFT_SWAY * sin(t * DRIFT_RATE * s + phase)`.
const DRIFT_SWAY: f32 = 0.35;
const DRIFT_RATE: f64 = 0.0012;
/// Flutter: `a = t * FLUTTER_RATE * s + phase`; sideways `FLUTTER_BREEZE * breeze + cos(a) * FLUTTER_SWING * sway`,
/// fall speed times `0.5 + 0.5 * |cos a|`, rotation `rot0 + sin(a) * FLUTTER_TURN`.
const FLUTTER_RATE: f64 = 0.0021;
const FLUTTER_BREEZE: f32 = 0.6;
const FLUTTER_SWING: f32 = 1.25;
const FLUTTER_SLOW: f32 = 0.5;
const FLUTTER_TURN: f32 = 0.85;
/// Tumble: `breeze + sin(t * TUMBLE_RATE * s + phase) * TUMBLE_SWAY`; it turns `TUMBLE_TURN` a frame and flips by `vs`.
const TUMBLE_RATE: f64 = 0.003;
const TUMBLE_SWAY: f32 = 0.55;
const TUMBLE_TURN: f32 = 0.01;
/// Rise: `RISE_BREEZE * breeze + sin(t * RISE_RATE * s + phase) * RISE_SWAY`, rotation `sin(..) * RISE_TURN`.
const RISE_RATE: f64 = 0.0016;
const RISE_BREEZE: f32 = 0.5;
const RISE_SWAY: f32 = 0.5;
const RISE_TURN: f32 = 0.2;
/// The base fall speed: `(SPEED_BASE + min(r, SPEED_R_MAX) * SPEED_PER_R + u * SPEED_RANDOM) * slow * z`.
const SPEED_BASE: f32 = 0.35;
const SPEED_R_MAX: f32 = 2.5;
const SPEED_PER_R: f32 = 0.38;
const SPEED_RANDOM: f32 = 0.25;
/// Depth, sway speed, flip speed and resting turn at spawn (`ref l.270-273`).
pub const Z_RANGE: (f32, f32) = (0.72, 1.2);
const S_RANGE: (f32, f32) = (0.5, 1.1);
const VS_RANGE: (f32, f32) = (0.12, 0.3);
const ROT0_RANGE: (f32, f32) = (-0.5, 0.5);
/// A piece's alpha is its kind's times `ALPHA_NEAR + ALPHA_DEPTH * z`.
const ALPHA_NEAR: f32 = 0.75;
const ALPHA_DEPTH: f32 = 0.25;
/// Where new pieces start: x over the width and this much beyond each side; above the top (falling) or below the bottom
/// (rising) by `SPAWN_OUT`.
pub const SPAWN_X_MARGIN: f32 = 40.0;
pub const SPAWN_OUT: (f32, f32) = (12.0, 42.0);
/// Loose pieces: gravity a frame and what is left of the sideways speed after one.
pub const LOOSE_GRAVITY: f32 = 0.14;
pub const LOOSE_DRAG: f32 = 0.985;

/// How a piece moves through the air.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Drift,
    Flutter,
    Tumble,
    Rise,
}

/// The shapes a holiday's pieces have (`ref SHAPES`). Data only: the holiday's painter draws them.
pub mod shape {
    pub const DOT: u8 = 0;
    pub const CONFETTI: u8 = 1;
    pub const STREAMER: u8 = 2;
    pub const HEART: u8 = 3;
    pub const ROSE: u8 = 4;
    pub const PETAL: u8 = 5;
    pub const BIRCH: u8 = 6;
    pub const MAPLE: u8 = 7;
    pub const FEATHER: u8 = 8;
    pub const EMBER: u8 = 9;

    /// A leaf shape lies a quarter turn further, along the edge (`ref l.293`: maple, birch and rose).
    pub const fn lies_across(shape: u8) -> bool {
        matches!(shape, MAPLE | BIRCH | ROSE)
    }
}

/// One kind of piece of a holiday (`ref THEMES[..].types`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BitKind {
    /// Its share among the holiday's kinds.
    pub weight: u8,
    pub shape: u8,
    /// +1 falls, -1 rises.
    pub dir: f32,
    /// The half-length range before depth, px.
    pub size: (f32, f32),
    /// How many colours (pairs, base and highlight) the holiday's painter has for it.
    pub colors: u8,
    pub alpha: (f32, f32),
    /// It lies down on a ledge it crosses.
    pub settles: bool,
    pub motion: Motion,
    /// Its speed factor.
    pub slow: f32,
    /// The flutter's swing.
    pub sway: f32,
    /// It obeys the box rule (For Jonas 4): a falling piece that meets a box fades out there.
    pub boxed: bool,
}

/// A piece in the air (not snow).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bit {
    pub x: f32,
    pub y: f32,
    /// Its half-length after depth, px.
    pub r: f32,
    /// Depth: 0.72 (far) to 1.2 (near).
    pub z: f32,
    pub vx: f32,
    pub vy: f32,
    /// Its last sideways step per frame (an ember's tail).
    pub dx: f32,
    pub phase: f32,
    /// Its own sway speed, 0.5 to 1.1.
    pub s: f32,
    pub rot: f32,
    /// The rotation a flutter swings around.
    pub rot0: f32,
    /// The flip around its long axis (a tumble shows its back while `cos(spin) < 0`).
    pub spin: f32,
    pub vs: f32,
    /// A loose piece's turn per frame.
    pub vr: f32,
    /// Its kind: an index into the holiday's `Recipe::bits`.
    pub kind: u8,
    /// Its colour: an index into that kind's colours.
    pub color: u8,
    pub alpha: f32,
    /// Knocked off (or shed): gravity and drag; it never lands.
    pub loose: bool,
    /// A loose piece: how long it has flown, ms. A falling one: how long it has faded since it met a box (0 while it
    /// does not fade).
    pub age: f32,
}

impl Bit {
    /// Whether its lighter back shows (a tumbling piece).
    pub fn back_shows(&self) -> bool {
        self.spin.cos() < 0.0
    }

    /// What is left of it while it fades on a box (the box rule): 1, falling to 0 over `bits::FADE_MS`.
    pub fn fade(&self) -> f32 {
        if self.loose || self.age <= 0.0 {
            1.0
        } else {
            (1.0 - self.age / super::bits::FADE_MS).clamp(0.0, 1.0)
        }
    }
}

/// The step's `dt` (capped at `MAX_DT_MS`, 0 when it is not a number) and `k = dt / FRAME_MS`.
pub fn frame_k(dt_ms: f32) -> (f32, f32) {
    let dt = if dt_ms.is_finite() {
        dt_ms.clamp(0.0, MAX_DT_MS)
    } else {
        0.0
    };
    (dt, dt / FRAME_MS)
}

/// The breeze every piece shares at `t_ms`: `0.25 + 0.2 * sin(t * 0.0004)`.
pub fn breeze(t_ms: f64) -> f32 {
    BREEZE_BASE + BREEZE_SWING * (t_ms * BREEZE_RATE).sin() as f32
}

/// The fall speed of a piece of half-length `r` at depth `z`: `(0.35 + min(r, 2.5) * 0.38 + u * 0.25) * slow * z`.
pub fn fall_speed(r: f32, slow: f32, z: f32, rng: &mut EffectsRng) -> f32 {
    (SPEED_BASE + r.min(SPEED_R_MAX) * SPEED_PER_R + rng.unit() * SPEED_RANDOM) * slow * z
}

/// One step of `b`, `k` frames long, at `t_ms`. A loose piece falls with gravity and drag and tumbles; any other moves by
/// its kind's motion.
pub fn step_bit(b: &mut Bit, kind: &BitKind, t_ms: f64, k: f32) {
    if b.loose {
        b.vy += LOOSE_GRAVITY * k;
        b.vx *= LOOSE_DRAG.powf(k);
        b.x += b.vx * k;
        b.y += b.vy * k;
        b.rot += b.vr * k;
        b.spin += b.vs * k;
        return;
    }
    let wind = breeze(t_ms);
    let at = |rate: f64| (t_ms * rate * f64::from(b.s) + f64::from(b.phase)) as f32;
    match kind.motion {
        Motion::Drift => {
            b.dx = wind + DRIFT_SWAY * at(DRIFT_RATE).sin();
            b.y += b.vy * k;
        }
        Motion::Flutter => {
            let a = at(FLUTTER_RATE);
            let cs = a.cos();
            b.dx = FLUTTER_BREEZE * wind + cs * FLUTTER_SWING * kind.sway;
            b.y += b.vy * (FLUTTER_SLOW + FLUTTER_SLOW * cs.abs()) * k;
            b.rot = b.rot0 + a.sin() * FLUTTER_TURN;
        }
        Motion::Tumble => {
            b.dx = wind + at(TUMBLE_RATE).sin() * TUMBLE_SWAY;
            b.y += b.vy * k;
            b.spin += b.vs * k;
            b.rot += TUMBLE_TURN * k;
        }
        Motion::Rise => {
            let a = at(RISE_RATE);
            b.dx = RISE_BREEZE * wind + a.sin() * RISE_SWAY;
            b.y += b.vy * k;
            b.rot = a.sin() * RISE_TURN;
        }
    }
    b.x += b.dx * k;
}

/// A new piece of one of `kinds` (picked by weight) in a `w` x `h` window: over the whole height with `anywhere`, else
/// just above the top (falling) or below the bottom (rising), at a random x from 40 px left of it to 40 px right of it.
pub fn spawn_bit(kinds: &[BitKind], w: f32, h: f32, anywhere: bool, rng: &mut EffectsRng) -> Bit {
    let total: u32 = kinds.iter().map(|k| u32::from(k.weight)).sum();
    let mut pick = rng.unit() * total as f32;
    let mut index = 0;
    for (i, k) in kinds.iter().enumerate() {
        index = i;
        pick -= f32::from(k.weight);
        if pick < 0.0 {
            break;
        }
    }
    let Some(kind) = kinds.get(index) else {
        return Bit::default();
    };
    let z = rng.range(Z_RANGE.0, Z_RANGE.1);
    let r = rng.range(kind.size.0, kind.size.1) * z;
    let speed = fall_speed(r, kind.slow, z, rng);
    let x = rng.range(-SPAWN_X_MARGIN, w + SPAWN_X_MARGIN);
    let y = if anywhere {
        rng.unit() * h
    } else if kind.dir > 0.0 {
        -rng.range(SPAWN_OUT.0, SPAWN_OUT.1)
    } else {
        h + rng.range(SPAWN_OUT.0, SPAWN_OUT.1)
    };
    let tau = std::f32::consts::TAU;
    let alpha = rng.range(kind.alpha.0, kind.alpha.1) * (ALPHA_NEAR + ALPHA_DEPTH * z);
    let color = (rng.next_u64() % u64::from(kind.colors.max(1))) as u8;
    let flip = if rng.chance(0.5) { -1.0 } else { 1.0 };
    Bit {
        x,
        y,
        r,
        z,
        vx: 0.0,
        vy: speed * kind.dir,
        dx: 0.0,
        phase: rng.range(0.0, tau),
        s: rng.range(S_RANGE.0, S_RANGE.1),
        rot: rng.range(0.0, tau),
        rot0: rng.range(ROT0_RANGE.0, ROT0_RANGE.1),
        spin: rng.range(0.0, tau),
        vs: rng.range(VS_RANGE.0, VS_RANGE.1) * flip,
        vr: 0.0,
        kind: index as u8,
        color,
        alpha,
        loose: false,
        age: 0.0,
    }
}

#[cfg(test)]
mod tests;
