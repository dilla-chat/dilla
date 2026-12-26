//! Hats on avatars (Christmas's Santa hats, the birthday's party hats, `ref SIT.santa`, `SIT.party`): one on every round
//! avatar of 26 px and up, on its upper left rim, each with its own tilt. A knock sends each one flying on its own
//! ([`Decors`]) as a [`Body`](super::bodies::Body), and it comes back on its own timer with a new look. A hat follows its
//! avatar when it scrolls (For Jonas 6, (b)), and is drawn at the design's size, `s = w / 36`, rising into the row above
//! (Jonas, 2026-12-22, after the first shot: "design size").

use super::bodies::Bodies;
use super::decor::{Decors, Event, Rules, nearest};
use super::rng::EffectsRng;
use super::spots::Spot;

/// Hats knocked off (spec §7 christmas): `part * 0.45` each, after 60 to 620 ms, back after 2.6 to 6.2 s, popping in over
/// 320 ms. The birthday's party hats behave the same.
pub const HAT_RULES: Rules = Rules {
    chance: 0.45,
    delay: (60.0, 620.0),
    back: (2600.0, 6200.0),
    pop_in_ms: 320.0,
};
/// Where a hat sits: at this angle on the rim (up and to the left), plus `tilt * ANCHOR_TILT`, this share of the radius
/// from the centre (`ref l.263`).
pub const ANCHOR_ANGLE: f32 = -1.92;
pub const ANCHOR_TILT: f32 = 0.6;
pub const ANCHOR_DEPTH: f32 = 0.86;
/// A hat's own tilt, picked each time it appears.
const TILT: (f32, f32) = (-0.2, 0.2);
/// A hat's look, picked each time it appears (the holiday's painter reads it, `ref l.212`).
pub const VARIANTS: u64 = 15;
/// The pointer takes the hat whose anchor is within this many px sideways, and from `REACH_ABOVE` above it to `REACH_BELOW`
/// below (`ref l.569`).
const REACH_X: f32 = 13.0;
const REACH_ABOVE: f32 = 24.0;
const REACH_BELOW: f32 = 8.0;
/// A hat whose avatar is drawn at least this strongly looks whole: it can be knocked off and falls as a body, which is drawn
/// at full strength. A fainter one is still fading in.
const WHOLE: f32 = 0.95;
/// A body's look packs the variant and the size in thousandths.
const SIZE_UNIT: f32 = 1000.0;

/// A hat as drawn: its avatar's key, its anchor, its size `s` (`w / 36`), its tilt, wobble and look, and its pop-in
/// `scale`. The painter draws it at `s * scale`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WornHat {
    pub key: u64,
    pub x: f32,
    pub y: f32,
    pub s: f32,
    pub tilt: f32,
    pub wobble: f32,
    pub variant: u8,
    pub scale: f32,
    /// How strongly its avatar is drawn, 0 to 1.
    pub opacity: f32,
}

/// The look of a flying hat, for its [`Body`](super::bodies::Body)'s `item`.
pub fn body_item(variant: u8, s: f32) -> u32 {
    u32::from(variant) | (((s * SIZE_UNIT).round().max(0.0) as u32) << 8)
}

/// The variant and size `body_item` packed.
pub fn body_look(item: u32) -> (u8, f32) {
    ((item & 0xFF) as u8, (item >> 8) as f32 / SIZE_UNIT)
}

struct Hat {
    spot: Spot,
    tilt: f32,
    variant: u8,
}

/// The hats of a window.
pub struct Hats {
    hats: Vec<Hat>,
    decors: Decors,
    events: Vec<Event>,
}

fn look(rng: &mut EffectsRng) -> (f32, u8) {
    (rng.range(TILT.0, TILT.1), (rng.next_u64() % VARIANTS) as u8)
}

impl Hats {
    /// No hats yet.
    pub fn new(rules: Rules) -> Self {
        Self {
            hats: Vec::new(),
            decors: Decors::new(0, rules),
            events: Vec::new(),
        }
    }

    /// One hat on every spot that wears one: a new avatar gets a hat with a fresh look, one that moved keeps its hat (it
    /// follows), one that went takes its hat with it.
    pub fn sync(&mut self, spots: &[Spot], rng: &mut EffectsRng) {
        self.follow(spots);
        for s in spots.iter().filter(|s| s.wears()) {
            if !self.hats.iter().any(|h| h.spot.key == s.key) {
                let (tilt, variant) = look(rng);
                self.hats.push(Hat {
                    spot: *s,
                    tilt,
                    variant,
                });
                self.decors.push();
            }
        }
    }

    /// The hats follow their avatars, and an avatar that went takes its hat with it; no hat is added and no timer runs
    /// (the layer calls it while paused but visible, so a scroll under battery saver moves the hats too).
    pub fn follow(&mut self, spots: &[Spot]) {
        let mut i = 0;
        while i < self.hats.len() {
            let key = self.hats[i].spot.key;
            match spots.iter().find(|s| s.key == key && s.wears()) {
                Some(s) => {
                    self.hats[i].spot = *s;
                    i += 1;
                }
                None => {
                    self.hats.remove(i);
                    self.decors.remove(i);
                }
            }
        }
    }

    fn anchor(h: &Hat) -> (f32, f32) {
        let r = h.spot.w / 2.0;
        h.spot
            .rim_point(ANCHOR_ANGLE + h.tilt * ANCHOR_TILT, r * ANCHOR_DEPTH - r)
    }

    /// A knock: every hat wobbles; each flies off on its own (see [`HAT_RULES`]). How many go.
    pub fn knock(&mut self, part: f32, push: f32, rng: &mut EffectsRng) -> usize {
        self.decors.knock(part, push, rng)
    }

    /// The pointer at `at` knocks off the one hat under it, at once. A hat still fading in with its avatar stays on.
    pub fn brush(&mut self, at: (f32, f32), push: f32, bodies: &mut Bodies, rng: &mut EffectsRng) {
        let decors = &self.decors;
        let points = self
            .hats
            .iter()
            .enumerate()
            .filter(|(i, h)| decors.shown(*i) && h.spot.opacity >= WHOLE)
            .map(|(i, h)| {
                let (x, y) = Self::anchor(h);
                (i, x, y)
            });
        let Some(i) = nearest(points, at, |dx, dy| {
            dx.abs() < REACH_X && dy < REACH_ABOVE && dy > -REACH_BELOW
        }) else {
            return;
        };
        if self.decors.touch(i, push, rng) {
            self.throw(i, push, bodies, rng);
        }
    }

    /// Hat `i` goes into the air. One whose avatar is still fading in goes without a body: a falling hat is drawn at full
    /// strength.
    fn throw(&self, i: usize, push: f32, bodies: &mut Bodies, rng: &mut EffectsRng) {
        let h = &self.hats[i];
        if h.spot.opacity < WHOLE {
            return;
        }
        let (x, y) = Self::anchor(h);
        let s = h.spot.scale();
        bodies.throw(x, y, h.tilt, push, body_item(h.variant, s), rng);
    }

    /// One step: knocked hats fly off as bodies when their delay is up, and gone ones come back with a new look and tilt.
    pub fn step(&mut self, dt_ms: f32, k: f32, bodies: &mut Bodies, rng: &mut EffectsRng) {
        let mut events = std::mem::take(&mut self.events);
        events.clear();
        self.decors.step(dt_ms, k, rng, &mut events);
        for e in &events {
            match *e {
                Event::Gone { i, push } => self.throw(i, push, bodies, rng),
                Event::Back { i } => {
                    let (tilt, variant) = look(rng);
                    self.hats[i].tilt = tilt;
                    self.hats[i].variant = variant;
                }
            }
        }
        self.events = events;
    }

    /// The hats shown now, where their avatars are.
    pub fn worn(&self) -> impl Iterator<Item = WornHat> + '_ {
        self.hats
            .iter()
            .enumerate()
            .filter(|(i, _)| self.decors.shown(*i))
            .map(|(i, h)| {
                let (x, y) = Self::anchor(h);
                WornHat {
                    key: h.spot.key,
                    x,
                    y,
                    s: h.spot.scale(),
                    tilt: h.tilt,
                    wobble: self.decors.wobble(i),
                    variant: h.variant,
                    scale: self.decors.pop_scale(i),
                    opacity: h.spot.opacity,
                }
            })
    }

    /// Whether the avatar with this key wears its hat now (it then takes no lying piece).
    pub fn wears(&self, key: u64) -> bool {
        self.hats
            .iter()
            .position(|h| h.spot.key == key)
            .is_some_and(|i| self.decors.shown(i))
    }

    /// Whether a hat is on its way back or wobbling (the layer keeps its frames coming).
    pub fn moving(&self) -> bool {
        (0..self.decors.len()).any(|i| {
            !matches!(self.decors.phase(i), super::decor::Phase::On) || self.decors.wobble(i) > 0.01
        })
    }

    pub fn len(&self) -> usize {
        self.hats.len()
    }

    pub fn is_empty(&self) -> bool {
        self.hats.is_empty()
    }

    /// The hats for the `decor` probe, as `what`.
    #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
    pub fn probe(&self, what: &'static str, out: &mut Vec<super::holidays::DecorProbe>) {
        for (i, h) in self.hats.iter().enumerate() {
            out.push(super::holidays::DecorProbe {
                what,
                i,
                key: h.spot.key,
                at: Self::anchor(h),
                on: self.decors.shown(i),
                opacity: h.spot.opacity,
            });
        }
    }
}

#[cfg(test)]
mod tests;
