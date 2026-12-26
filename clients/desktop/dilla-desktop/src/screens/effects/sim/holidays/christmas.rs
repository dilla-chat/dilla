//! Christmas (24-26 Dec, spec §7 christmas, `ref THEMES.christmas`): winter's snow with 140 flakes, a Santa hat on every
//! round avatar of 26 px and up (`ref SIT.santa`), and a string of lights under the top bar (`ref lights`). A knock sends
//! some hats flying and some bulbs out, each on its own ([`Decors`]), and swings the wire; the pointer takes the one hat or
//! bulb under it.

use super::{Parts, Recipe, World};
use crate::screens::effects::sim::bits::Source;
use crate::screens::effects::sim::decor::{Decors, Event, Phase, Rules, nearest};
use crate::screens::effects::sim::hats::{HAT_RULES, Hats, WornHat};
use crate::screens::effects::sim::rng::EffectsRng;
use crate::screens::effects::sim::spots::Spot;

/// Christmas's effect has shipped.
pub const READY: bool = true;

/// Snow as winter, 140 flakes (§7 christmas): it piles, and nothing else falls.
pub const RECIPE: Recipe = Recipe {
    snow: 140,
    piles: true,
    up: false,
    bits: &[],
    bit_count: 0,
};

/// The Santa hats' rules (`ref l.566-571`): `part * 0.45` each, after 60 to 620 ms, back after 2.6 to 6.2 s.
pub const SANTA_RULES: Rules = HAT_RULES;

/// The lights hang in spans of this many px from the rail's edge to the right edge (`ref l.441`).
pub const SPAN: f32 = 150.0;
/// A span sags this far at its control point (spec: 26 px over the channel header).
pub const SAG: f32 = 26.0;
/// Bulbs a span, at `u = j / (BULBS_PER_SPAN + 1)`.
pub const BULBS_PER_SPAN: usize = 5;
/// A bulb hangs `BULB_DROP * u * (1 - u)` below the wire's ends (on the curve: twice the sag).
pub const BULB_DROP: f32 = 52.0;
/// The bulbs' colours, in turn (`ref BULBS`): red, amber, green, blue, pink.
pub const BULBS: [u32; 5] = [0xFF5A5A, 0xFFC94D, 0x58D06E, 0x5AA8E6, 0xFF8FB0];
/// Where the pointer and the probe find a bulb: this far below its cap (`ref l.447`).
pub const BULB_HIT_DY: f32 = 6.0;
/// The pointer puts out a bulb within this many px of it (`ref l.564`).
pub const BULB_REACH: f32 = 9.0;
/// The bright bulbs move on one every this many ms (`ref l.447`): bulb `i` is bright when `(i + phase) % 3 == 0`.
pub const TWINKLE_MS: f64 = 900.0;
const TWINKLE_GROUPS: u64 = 3;
/// A bulb that is not bright glows `TW_BASE + TW_WAVE * sin(t * TW_RATE + i)`; a dark one `TW_DARK`.
pub const TW_BASE: f32 = 0.42;
pub const TW_WAVE: f32 = 0.12;
pub const TW_RATE: f64 = 0.004;
pub const TW_DARK: f32 = 0.06;
/// Bulbs knocked out (`ref l.565`): `part * 0.3` each, after up to 600 ms, back after 0.3 to 1.4 s.
pub const BULB_RULES: Rules = Rules {
    chance: 0.3,
    delay: (0.0, 600.0),
    back: (300.0, 1400.0),
    pop_in_ms: 0.0,
};
/// A bulb the pointer touched stays out 0.9 to 2.2 s (`ref l.564`).
pub const BULB_BRUSH_RULES: Rules = Rules {
    chance: 0.0,
    delay: (0.0, 0.0),
    back: (900.0, 2200.0),
    pop_in_ms: 0.0,
};
/// The wire's swing (`ref l.333`): a spring of `SWING_K` damped by `SWING_DAMP` a frame. A window move pushes it by
/// `-dx * SWING_MOVE`, a knock by `push * part * SWING_KNOCK`.
pub const SWING_K: f32 = 0.02;
pub const SWING_DAMP: f32 = 0.035;
pub const SWING_MOVE: f32 = 0.004;
pub const SWING_KNOCK: f32 = 0.05;
/// The wire's control point moves `swing * WIRE_SWING`, a bulb `swing * BULB_SWING * u * (1 - u)` and turns
/// `swing * BULB_TURN` (`ref l.441-447`, where `sw = swing * 10`).
pub const WIRE_SWING: f32 = 20.0;
pub const BULB_SWING: f32 = 80.0;
pub const BULB_TURN: f32 = 0.3;
/// Below this the wire counts as still.
const STILL: f32 = 1.0e-3;

/// One span of the wire: from `(x0, y)` to `(x1, y)`, its control at `(cx, y + SAG)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span {
    pub x0: f32,
    pub x1: f32,
    pub y: f32,
    pub cx: f32,
}

/// One bulb as drawn: its index, its cap's place, its turn, its colour and how bright it is (`tw`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bulb {
    pub i: usize,
    pub x: f32,
    pub y: f32,
    pub rot: f32,
    pub color: u32,
    pub tw: f32,
    pub lit: bool,
}

/// How many spans hang in a window `w` wide from `wall`.
pub fn spans(w: f32, wall: f32) -> usize {
    if w <= wall {
        return 0;
    }
    ((w - wall) / SPAN).ceil() as usize
}

/// Whether bulb `i` is one of the bright ones at `t_ms`.
pub fn bright(i: usize, t_ms: f64) -> bool {
    let phase = ((t_ms.max(0.0) / TWINKLE_MS).floor() as u64) % TWINKLE_GROUPS;
    (i as u64 + phase).is_multiple_of(TWINKLE_GROUPS)
}

/// How brightly bulb `i` glows at `t_ms` (`ref tw`).
pub fn twinkle(i: usize, t_ms: f64, lit: bool) -> f32 {
    if !lit {
        TW_DARK
    } else if bright(i, t_ms) {
        1.0
    } else {
        TW_BASE + TW_WAVE * ((t_ms * TW_RATE + i as f64).sin() as f32)
    }
}

/// The bulbs' timers: knocked out and brushed out, each on its own, and the scheduler's events (reused).
struct Lights {
    knocked: Decors,
    brushed: Decors,
    events: Vec<Event>,
}

/// Christmas's state: the hats, the bulbs (knocked and brushed out on their own timers) and the wire's swing. The groups
/// are boxed, so `Extra` stays small.
pub struct State {
    hats: Box<Hats>,
    lights: Box<Lights>,
    swing: f32,
    swing_v: f32,
}

impl Default for State {
    fn default() -> Self {
        Self {
            hats: Box::new(Hats::new(SANTA_RULES)),
            lights: Box::new(Lights {
                knocked: Decors::new(0, BULB_RULES),
                brushed: Decors::new(0, BULB_BRUSH_RULES),
                events: Vec::new(),
            }),
            swing: 0.0,
            swing_v: 0.0,
        }
    }
}

impl State {
    pub fn new(_rng: &mut EffectsRng) -> Self {
        Self::default()
    }

    /// One bulb group per bulb of this window.
    fn sync_bulbs(&mut self, world: &World) {
        let n = spans(world.w, world.wall) * BULBS_PER_SPAN;
        let l = &mut self.lights;
        if l.knocked.len() != n {
            l.knocked.resize(n);
            l.brushed.resize(n);
        }
    }

    pub fn step(
        &mut self,
        dt_ms: f32,
        k: f32,
        world: &World,
        parts: &mut Parts,
        rng: &mut EffectsRng,
    ) {
        self.hats.sync(world.spots, rng);
        self.hats.step(dt_ms, k, parts.bodies, rng);
        self.sync_bulbs(world);
        // (A bulb's events need nothing: it is lit while both of its timers show it.)
        let l = &mut *self.lights;
        l.events.clear();
        l.knocked.step(dt_ms, k, rng, &mut l.events);
        l.brushed.step(dt_ms, k, rng, &mut l.events);
        self.swing_v += (-self.swing * SWING_K - self.swing_v * SWING_DAMP) * k;
        self.swing += self.swing_v * k;
    }

    pub fn knock(
        &mut self,
        part: f32,
        push: f32,
        world: &World,
        _parts: &mut Parts,
        rng: &mut EffectsRng,
    ) {
        // (The hats follow the spots in `step`: a knock may come before this frame's spots are known.)
        self.hats.knock(part, push, rng);
        self.sync_bulbs(world);
        self.lights.knocked.knock(part, push, rng);
        self.swing_v += push * SWING_KNOCK * part;
    }

    pub fn brush(
        &mut self,
        at: (f32, f32),
        push: f32,
        world: &World,
        parts: &mut Parts,
        rng: &mut EffectsRng,
    ) {
        self.hats.brush(at, push, parts.bodies, rng);
        self.sync_bulbs(world);
        let points = self.bulbs(world).map(|b| (b.i, b.x, b.y + BULB_HIT_DY));
        if let Some(i) = nearest(points, at, |dx, dy| dx.hypot(dy) < BULB_REACH) {
            self.lights.brushed.touch(i, push, rng);
        }
    }

    /// The hats follow their avatars while the layer is paused (no timer runs, nothing is added).
    pub fn follow(&mut self, spots: &[Spot]) {
        self.hats.follow(spots);
    }

    pub fn moved(&mut self, dx: f32, _dy: f32) {
        self.swing_v -= dx * SWING_MOVE;
    }

    /// An avatar wearing its hat takes no lying piece.
    pub fn refuses(&self, key: u64) -> bool {
        self.hats.wears(key)
    }

    /// A hat away or wobbling, a bulb out, or the wire swinging.
    pub fn moving(&self) -> bool {
        self.hats.moving()
            || self.swing.abs() > STILL
            || self.swing_v.abs() > STILL
            || (0..self.lights.knocked.len()).any(|i| {
                !matches!(self.lights.knocked.phase(i), Phase::On)
                    || !matches!(self.lights.brushed.phase(i), Phase::On)
            })
    }

    pub fn source(&self, _world: &World) -> Option<Source> {
        None
    }

    /// How far the wire swings now.
    pub fn swing(&self) -> f32 {
        self.swing
    }

    /// The hats shown now.
    pub fn hats(&self) -> impl Iterator<Item = WornHat> + '_ {
        self.hats.worn()
    }

    /// The wire's spans in `world`.
    pub fn spans<'a>(&self, world: &'a World) -> impl Iterator<Item = Span> + 'a {
        let (w, wall, y, sw) = (world.w, world.wall, world.ceiling, self.swing);
        (0..spans(w, wall)).map(move |n| {
            let x0 = wall + n as f32 * SPAN;
            let x1 = (x0 + SPAN).min(w);
            Span {
                x0,
                x1,
                y,
                cx: (x0 + x1) / 2.0 + sw * WIRE_SWING,
            }
        })
    }

    /// Every bulb in `world`, as drawn now.
    pub fn bulbs<'a>(&'a self, world: &'a World) -> impl Iterator<Item = Bulb> + 'a {
        let (sw, t) = (self.swing, world.t_ms);
        self.spans(world).enumerate().flat_map(move |(n, s)| {
            (1..=BULBS_PER_SPAN).map(move |j| {
                let i = n * BULBS_PER_SPAN + j - 1;
                let u = j as f32 / (BULBS_PER_SPAN + 1) as f32;
                let lit = self.lights.knocked.shown(i) && self.lights.brushed.shown(i);
                Bulb {
                    i,
                    x: s.x0 + (s.x1 - s.x0) * u + sw * BULB_SWING * u * (1.0 - u),
                    y: s.y + BULB_DROP * u * (1.0 - u),
                    rot: sw * BULB_TURN,
                    color: BULBS[i % BULBS.len()],
                    tw: twinkle(i, t, lit),
                    lit,
                }
            })
        })
    }

    /// The hats (`"hat"`) and the bulbs (`"bulb"`, key 0, where the pointer finds them).
    #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
    pub fn probe(&self, world: &World, out: &mut Vec<super::DecorProbe>) {
        self.hats.probe("hat", out);
        for b in self.bulbs(world) {
            out.push(super::DecorProbe {
                what: "bulb",
                i: b.i,
                key: 0,
                at: (b.x, b.y + BULB_HIT_DY),
                on: b.lit,
                opacity: 1.0,
            });
        }
    }
}

#[cfg(test)]
mod tests;
