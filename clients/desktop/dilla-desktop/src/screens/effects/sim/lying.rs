//! Pieces that lie on ledges (spec §6, "Landing"): a settling piece that crosses a ledge's top lies down there 70 % of the
//! time, flattened and turned along the edge. Keyed by the ledge's key, like the piles. What a ledge holds falls when the
//! ledge moves or goes, and the ledge starts empty.

use super::field::MAX_PIECES;
use super::motion::{Bit, shape};
use super::pile::Outline;
use super::rng::EffectsRng;
use super::spots::Spot;

/// The chance that a crossing piece lies down.
pub const LIE_CHANCE: f32 = 0.7;
/// A piece lies only this far in from a ledge's ends, or this share of its width on a circle.
pub const INSET: f32 = 6.0;
pub const INSET_CIRCLE: f32 = 0.22;
/// It crosses the top in one step of at most this many px.
const MAX_STEP: f32 = 12.0;
/// A ledge holds `max(1, floor(w / (2 r * SPACING)))` pieces.
const SPACING: f32 = 1.1;
/// Drawn at this share of its height, its centre this share of its half-length below the top's line (`ref l.410`).
pub const FLAT: f32 = 0.58;
const SINK: f32 = 0.3;
/// The turn along the edge: random within this, plus a half turn half the time.
const TURN: f32 = 0.45;
/// Two geometries within this are the same ledge (`pile.rs`'s `same_place`).
const SAME_PX: f32 = 0.05;
/// What falls off: sideways `push * PUSH + SCATTER`, up `LIFT` (`ref l.551`).
const PUSH: (f32, f32) = (0.4, 1.4);
const SCATTER: f32 = 0.8;
const LIFT: (f32, f32) = (0.8, 2.6);
const FALL_FROM: f32 = 2.0;
const LOOSE_TURN: f32 = 0.22;
const LOOSE_FLIP: f32 = 0.35;
/// A brush reaches this far sideways of a piece, from `BRUSH_ABOVE` above the top to `BRUSH_BELOW` below, and takes each
/// piece it reaches with `BRUSH_SHARE` (§8.2).
pub const BRUSH_REACH: f32 = 16.0;
const BRUSH_ABOVE: f32 = 26.0;
const BRUSH_BELOW: f32 = 22.0;
pub const BRUSH_SHARE: f32 = 0.8;

/// One piece lying on a ledge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lie {
    /// From the ledge's left end, px.
    pub x: f32,
    pub r: f32,
    pub kind: u8,
    pub color: u8,
    /// Along the edge: within ±0.45, plus π half the time (a leaf's quarter turn is [`Lie::angle`]'s).
    pub rot: f32,
    /// Which side shows (a confetti's back).
    pub flip: bool,
}

impl Lie {
    /// The angle it is drawn at: `rot`, plus a quarter turn for a leaf shape (`ref l.293`).
    pub fn angle(&self, of_shape: u8) -> f32 {
        if shape::lies_across(of_shape) {
            self.rot + std::f32::consts::FRAC_PI_2
        } else {
            self.rot
        }
    }

    /// Where it is drawn on `spot`: its centre, a little below the top's line, flattened to [`FLAT`].
    pub fn at(&self, spot: &Spot) -> (f32, f32) {
        (
            spot.x + self.x,
            spot.top + spot.dip_at(self.x) - self.r * SINK,
        )
    }
}

struct Entry {
    spot: Spot,
    lies: Vec<Lie>,
}

/// The pieces lying on every ledge, kept sorted by key.
pub struct Lying {
    entries: Vec<Entry>,
    /// The most a knock or a brush may add to its `out` (the budget's room, set by the layer); the rest stays lying.
    limit: usize,
}

impl Default for Lying {
    fn default() -> Self {
        Self::new()
    }
}

/// (How faint the ledge is drawn is not part of its place: a ledge that fades in keeps what lies on it.)
fn same_place(a: &Spot, b: &Spot) -> bool {
    (a.x - b.x).abs() <= SAME_PX
        && (a.top - b.top).abs() <= SAME_PX
        && (a.w - b.w).abs() <= SAME_PX
        && a.outline == b.outline
}

fn capacity(w: f32, r: f32) -> usize {
    ((w / (2.0 * r.max(0.1) * SPACING)).floor() as usize).max(1)
}

/// The loose piece `lie` becomes when it falls off `spot`, pushed `push`.
fn fall(spot: &Spot, lie: &Lie, push: f32, rng: &mut EffectsRng) -> Bit {
    let tau = std::f32::consts::TAU;
    Bit {
        x: spot.x + lie.x,
        y: spot.top - FALL_FROM,
        r: lie.r,
        z: 1.0,
        vx: push * rng.range(PUSH.0, PUSH.1) + rng.range(-SCATTER, SCATTER),
        vy: -rng.range(LIFT.0, LIFT.1),
        dx: 0.0,
        phase: 0.0,
        s: 1.0,
        rot: rng.range(0.0, tau),
        rot0: 0.0,
        spin: rng.range(0.0, tau),
        vs: rng.range(-LOOSE_FLIP, LOOSE_FLIP),
        vr: rng.range(-LOOSE_TURN, LOOSE_TURN),
        kind: lie.kind,
        color: lie.color,
        alpha: 1.0,
        loose: true,
        age: 0.0,
    }
}

impl Lying {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            limit: MAX_PIECES,
        }
    }

    /// The most a knock or a brush may put into its `out` in all.
    pub fn set_limit(&mut self, n: usize) {
        self.limit = n;
    }

    /// A settling piece `b` that moved down from `prev_y`: lies down on the spot whose top (its outline) it crossed in
    /// one step of at most 12 px, at least 6 px in from its ends (22 % of the width on a circle), with chance 0.7, while
    /// the spot has room for it and `refuse` does not turn the spot down. Whether it lies there now.
    pub fn land(
        &mut self,
        b: &Bit,
        prev_y: f32,
        spots: &[Spot],
        refuse: impl Fn(u64) -> bool,
        rng: &mut EffectsRng,
    ) -> bool {
        if b.loose || b.y - prev_y > MAX_STEP {
            return false;
        }
        for spot in spots {
            if b.x < spot.x || b.x >= spot.x + spot.w {
                continue;
            }
            let top = spot.top + spot.dip_at(b.x - spot.x);
            if !(prev_y <= top && b.y >= top) {
                continue;
            }
            let inset = match spot.outline {
                Outline::Circle => spot.w * INSET_CIRCLE,
                Outline::Rounded(_) => INSET,
            };
            if b.x < spot.x + inset || b.x > spot.x + spot.w - inset || refuse(spot.key) {
                return false;
            }
            let i = match self.entries.binary_search_by_key(&spot.key, |e| e.spot.key) {
                Ok(i) => i,
                Err(i) => {
                    self.entries.insert(
                        i,
                        Entry {
                            spot: *spot,
                            lies: Vec::with_capacity(capacity(spot.w, b.r)),
                        },
                    );
                    i
                }
            };
            let e = &mut self.entries[i];
            if !same_place(&e.spot, spot) {
                // (`sync` follows the ledges first; a spot that moved within this frame takes nothing.)
                return false;
            }
            if e.lies.len() >= capacity(spot.w, b.r) || !rng.chance(LIE_CHANCE) {
                return false;
            }
            let half = if rng.chance(0.5) {
                std::f32::consts::PI
            } else {
                0.0
            };
            e.lies.push(Lie {
                x: b.x - spot.x,
                r: b.r,
                kind: b.kind,
                color: b.color,
                rot: rng.range(-TURN, TURN) + half,
                flip: rng.chance(0.5),
            });
            return true;
        }
        false
    }

    /// Brings the ledges in line with `spots`: a spot that moved (by more than 0.05 px) or went away drops what it holds
    /// as loose pieces into `out`, as long as `out` holds fewer than `room`; past it they are dropped quietly (they are
    /// not snow). The spot starts empty. Allocates nothing.
    ///
    /// With `hold` (nothing may shed: a viewer or a covering card), nothing falls, as with the piles: a moved spot keeps
    /// what lies on it (it follows, less what no longer fits its width) and a gone one is held until the next sync
    /// without `hold`, which drops it.
    pub fn sync(
        &mut self,
        spots: &[Spot],
        room: usize,
        hold: bool,
        out: &mut Vec<Bit>,
        rng: &mut EffectsRng,
    ) {
        for e in &mut self.entries {
            let now = spots.iter().find(|s| s.key == e.spot.key);
            if let Some(s) = now
                && same_place(&e.spot, s)
            {
                e.spot.opacity = s.opacity;
                continue;
            }
            if hold {
                if let Some(s) = now {
                    e.lies.retain(|l| l.x <= s.w);
                    e.spot = *s;
                }
                continue;
            }
            for lie in e.lies.drain(..) {
                if out.len() < room {
                    out.push(fall(&e.spot, &lie, 0.0, rng));
                }
            }
            if let Some(s) = now {
                e.spot = *s;
            }
        }
        if !hold {
            self.entries
                .retain(|e| spots.iter().any(|s| s.key == e.spot.key));
        }
    }

    /// A knock: each piece falls with chance `part`, pushed `push`, within the limit.
    pub fn knock(&mut self, part: f32, push: f32, rng: &mut EffectsRng, out: &mut Vec<Bit>) {
        let limit = self.limit;
        for e in &mut self.entries {
            let spot = e.spot;
            e.lies.retain(|lie| {
                if out.len() >= limit || !rng.chance(part) {
                    return true;
                }
                out.push(fall(&spot, lie, push, rng));
                false
            });
        }
    }

    /// The pointer at `(x, y)`: within 26 px above to 22 px below a ledge's top, each piece within 16 px of `x` falls with
    /// chance 0.8, pushed `push`, within the limit.
    pub fn brush(&mut self, x: f32, y: f32, push: f32, rng: &mut EffectsRng, out: &mut Vec<Bit>) {
        let limit = self.limit;
        for e in &mut self.entries {
            let spot = e.spot;
            if y < spot.top - BRUSH_ABOVE || y > spot.top + BRUSH_BELOW {
                continue;
            }
            e.lies.retain(|lie| {
                if out.len() >= limit
                    || (spot.x + lie.x - x).abs() > BRUSH_REACH
                    || !rng.chance(BRUSH_SHARE)
                {
                    return true;
                }
                out.push(fall(&spot, lie, push, rng));
                false
            });
        }
    }

    /// What lies on the spot with this key.
    pub fn on(&self, key: u64) -> &[Lie] {
        self.entries
            .binary_search_by_key(&key, |e| e.spot.key)
            .map_or(&[], |i| &self.entries[i].lies)
    }

    /// Every spot that holds something, with what lies on it.
    pub fn iter(&self) -> impl Iterator<Item = (&Spot, &[Lie])> {
        self.entries
            .iter()
            .filter(|e| !e.lies.is_empty())
            .map(|e| (&e.spot, e.lies.as_slice()))
    }

    /// How many pieces lie anywhere.
    pub fn len(&self) -> usize {
        self.entries.iter().map(|e| e.lies.len()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

#[cfg(test)]
mod tests;
