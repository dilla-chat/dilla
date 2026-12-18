//! Snow piles on ledges: columns, the tapered maximum, landing, knocking, the outline.

use super::field::Piece;
use super::rng::EffectsRng;

pub const COLUMN_PX: f32 = 2.0;
pub const STILL_SHARE: f32 = 0.4;
pub const MIN_LEDGE_W: f32 = 20.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outline {
    Rounded(f32),
    Circle,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LedgeGeom {
    pub x: f32,
    pub top: f32,
    pub w: f32,
    pub max: f32,
    pub room: f32,
    pub outline: Outline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Landing {
    Settled,
    PassThrough,
    Absorbed,
    Missed,
}

pub struct Pile {
    pub geom: LedgeGeom,
    h: Vec<f32>,
}

/// The columns that take a share of a landing, as (offset, weight).
const SPREAD: [(isize, f32); 5] = [(0, 0.34), (-1, 0.2), (1, 0.2), (-2, 0.1), (2, 0.1)];
/// A landing adds `r * LAND_GAIN * weight`.
const LAND_GAIN: f32 = 0.9;
/// A full column lets a piece through with this chance, and otherwise absorbs it.
const PASS_CHANCE: f32 = 0.5;
/// A piece lands only if one step moved it no further than this.
const MAX_LAND_STEP: f32 = 12.0;
/// Rounded ledges reach the full maximum this far from the ends; circles 0.42 of their width.
const TAPER_EDGE_PX: f32 = 10.0;
const TAPER_CIRCLE: f32 = 0.42;
/// Columns lower than this are not knocked or drawn.
const KNOCK_MIN_H: f32 = 0.4;
const DRAW_MIN_H: f32 = 0.3;
/// A knock emits one loose flake per this much snow taken.
const SNOW_PER_FLAKE: f32 = 1.6;
const LOOSE_R: (f32, f32) = (0.9, 2.3);
const LOOSE_ALPHA: f32 = 0.85;
const LOOSE_PUSH: (f32, f32) = (0.4, 1.4);
const LOOSE_SCATTER: f32 = 0.6;
const LOOSE_LIFT: f32 = 1.4;
/// A brush reaches this far sideways of a ledge and of a column, from `BRUSH_ABOVE` above its top to `BRUSH_BELOW`
/// below, and takes `BRUSH_SHARE` of the columns it touches.
pub const BRUSH_REACH: f32 = 16.0;
const BRUSH_ABOVE: f32 = 26.0;
const BRUSH_BELOW: f32 = 22.0;
pub const BRUSH_SHARE: f32 = 0.8;
/// The pile outline hangs this far below the ledge at its ends, and at most this far under it elsewhere.
const OUTLINE_END_DROP: f32 = 0.6;
const OUTLINE_UNDER_MAX: f32 = 1.2;
/// A column smoothed lower than this has no outline.
const OUTLINE_MIN_SM: f32 = 0.12;
/// Two geometries within this are the same ledge (layout is not bit-exact).
const SAME_PX: f32 = 0.05;

fn columns(w: f32) -> usize {
    ((w / COLUMN_PX).round() as usize).max(2)
}

impl Pile {
    /// An empty pile: `max(2, round(w / 2))` columns, limited to `min(max, room)`.
    pub fn new(geom: LedgeGeom) -> Self {
        Self {
            h: vec![0.0; columns(geom.w)],
            geom,
        }
    }

    fn limit(&self) -> f32 {
        self.geom.max.min(self.geom.room).max(0.0)
    }

    fn col_w(&self) -> f32 {
        self.geom.w / self.h.len() as f32
    }

    /// The tapered maximum of column `c`: the limit near the middle, less toward the ends.
    pub fn cap(&self, c: usize) -> f32 {
        let n = self.h.len() as f32;
        let t = (c as f32 + 0.5) / n;
        let edge = t.min(1.0 - t) * self.geom.w;
        let full = match self.geom.outline {
            Outline::Circle => TAPER_CIRCLE * self.geom.w,
            Outline::Rounded(_) => TAPER_EDGE_PX,
        };
        self.limit() * (edge / full).min(1.0)
    }

    /// How far column `c`'s base sits below the ledge top, inside a corner radius (`w / 2` for a circle).
    pub fn dip(&self, c: usize) -> f32 {
        let r = match self.geom.outline {
            Outline::Circle => self.geom.w / 2.0,
            Outline::Rounded(r) => r,
        };
        let px = (c as f32 + 0.5) * self.col_w();
        let d = if px < r {
            r - px
        } else if px > self.geom.w - r {
            px - (self.geom.w - r)
        } else {
            0.0
        };
        if d > 0.0 {
            r - (r * r - d * d).max(0.0).sqrt()
        } else {
            0.0
        }
    }

    fn surface(&self, c: usize) -> f32 {
        self.geom.top + self.dip(c) - self.h[c]
    }

    /// A falling piece of radius `r` moved from `prev_y` to `y` at `x`.
    pub fn land(&mut self, x: f32, prev_y: f32, y: f32, r: f32, rng: &mut EffectsRng) -> Landing {
        let g = &self.geom;
        if x < g.x || x >= g.x + g.w {
            return Landing::Missed;
        }
        let c = (((x - g.x) / self.col_w()) as usize).min(self.h.len() - 1);
        let s = self.surface(c);
        if !(prev_y <= s && y >= s) || (y - prev_y).abs() > MAX_LAND_STEP {
            return Landing::Missed;
        }
        self.add(c, r, rng)
    }

    /// A flake that reached this ledge's top at its end (a corner hit, not a crossing of the surface) lands at `x`
    /// (clamped into the ledge); `Missed` if the ledge does not span it.
    pub fn deposit(&mut self, x: f32, r: f32, rng: &mut EffectsRng) -> Landing {
        let g = &self.geom;
        let x = x.clamp(g.x, g.x + g.w - 0.01);
        let c = (((x - g.x) / self.col_w()) as usize).min(self.h.len() - 1);
        self.add(c, r, rng)
    }

    fn add(&mut self, c: usize, r: f32, rng: &mut EffectsRng) -> Landing {
        if self.h[c] >= self.cap(c) {
            return if rng.chance(PASS_CHANCE) {
                Landing::PassThrough
            } else {
                Landing::Absorbed
            };
        }
        for (d, w) in SPREAD {
            let Some(j) = c.checked_add_signed(d).filter(|j| *j < self.h.len()) else {
                continue;
            };
            self.h[j] = self.cap(j).min(self.h[j] + r * LAND_GAIN * w);
        }
        Landing::Settled
    }

    /// Takes `share` of every column (or, with `near`, of the columns within `BRUSH_REACH` of it, if the pointer is in
    /// the brush zone of this ledge) and appends loose flakes to `out`, pushed sideways by `push`.
    pub fn knock(
        &mut self,
        share: f32,
        push: f32,
        near: Option<(f32, f32)>,
        rng: &mut EffectsRng,
        out: &mut Vec<Piece>,
    ) {
        let share = share.clamp(0.0, 1.0);
        let g = self.geom;
        if let Some((nx, ny)) = near
            && (nx < g.x - BRUSH_REACH
                || nx > g.x + g.w + BRUSH_REACH
                || ny < g.top - BRUSH_ABOVE
                || ny > g.top + BRUSH_BELOW)
        {
            return;
        }
        let cw = self.col_w();
        for i in 0..self.h.len() {
            if self.h[i] < KNOCK_MIN_H {
                continue;
            }
            let x = g.x + (i as f32 + 0.5) * cw;
            if near.is_some_and(|(nx, _)| (x - nx).abs() > BRUSH_REACH) {
                continue;
            }
            let take = self.h[i] * share;
            self.shed(i, take, push, rng, out);
        }
    }

    /// Takes `take` off column `i` and sends it falling as loose pieces (at most `SHED_CAP` in `out`: the field thins what is over its budget evenly, so no pile is cut off).
    fn shed(&mut self, i: usize, take: f32, push: f32, rng: &mut EffectsRng, out: &mut Vec<Piece>) {
        if take <= 0.0 {
            return;
        }
        let cw = self.col_w();
        let x = self.geom.x + (i as f32 + 0.5) * cw;
        let y0 = self.surface(i);
        self.h[i] -= take;
        let flakes = (take / SNOW_PER_FLAKE).ceil() as usize;
        for _ in 0..flakes {
            if out.len() >= SHED_CAP {
                break;
            }
            out.push(Piece {
                x: x + (rng.unit() - 0.5) * cw,
                y: y0 + rng.unit() * take,
                r: rng.range(LOOSE_R.0, LOOSE_R.1),
                alpha: LOOSE_ALPHA,
                vx: push * rng.range(LOOSE_PUSH.0, LOOSE_PUSH.1)
                    + rng.range(-LOOSE_SCATTER, LOOSE_SCATTER),
                vy: -rng.unit() * LOOSE_LIFT,
                phase: 0.0,
                s: 1.0,
                loose: true,
                age: 0.0,
                gx0: 0.0,
                gx1: 0.0,
            });
        }
    }

    /// Everything falls off, with no push (the ledge moved or went away).
    pub fn drop_all(&mut self, rng: &mut EffectsRng, out: &mut Vec<Piece>) {
        self.knock(1.0, 0.0, None, rng, out);
        self.h.fill(0.0);
    }

    /// Reduced motion and pauses: a still pile at `STILL_SHARE` of each tapered maximum.
    pub fn fill_still(&mut self) {
        for c in 0..self.h.len() {
            self.h[c] = STILL_SHARE * self.cap(c);
        }
    }

    /// The pile's closed outline into `out` (cleared first): the smoothed (1-2-3-2-1) top edge left to right, then
    /// back along a lower edge at most `OUTLINE_UNDER_MAX` under the base. False if every column is nearly empty.
    pub fn outline(&self, out: &mut Vec<(f32, f32)>) -> bool {
        self.build_outline(out, None)
    }

    /// [`Pile::outline`], and in `thick` (cleared first) the smoothed height of each column, which is the thickness the
    /// outline has there: the glow follows it.
    pub fn outline_thick(&self, out: &mut Vec<(f32, f32)>, thick: &mut Vec<f32>) -> bool {
        thick.clear();
        self.build_outline(out, Some(thick))
    }

    fn build_outline(&self, out: &mut Vec<(f32, f32)>, thick: Option<&mut Vec<f32>>) -> bool {
        out.clear();
        if self.h.iter().all(|h| *h <= DRAW_MIN_H) {
            return false;
        }
        let n = self.h.len();
        let cw = self.col_w();
        let g = &self.geom;
        let at = |i: isize| self.h[i.clamp(0, n as isize - 1) as usize];
        // A column whose smoothed height is a hair is not drawn: along an empty stretch the outline closes on itself
        // (its top and lower edge are the base), and paints nothing.
        let sm = |i: usize| {
            let i = i as isize;
            let v = (at(i - 2) + 2.0 * at(i - 1) + 3.0 * at(i) + 2.0 * at(i + 1) + at(i + 2)) / 9.0;
            if v < OUTLINE_MIN_SM { 0.0 } else { v }
        };
        let base = |i: usize| g.top + self.dip(i);
        let cx = |i: usize| g.x + (i as f32 + 0.5) * cw;
        // The ends hang below the ledge only where there is snow against them.
        let drop = |i: usize| if sm(i) > 0.0 { OUTLINE_END_DROP } else { 0.0 };
        out.push((g.x, base(0) + drop(0)));
        for i in 0..n {
            out.push((cx(i), base(i) - sm(i)));
        }
        out.push((g.x + g.w, base(n - 1) + drop(n - 1)));
        for i in (0..n).rev() {
            out.push((cx(i), base(i) + sm(i).min(OUTLINE_UNDER_MAX)));
        }
        if let Some(thick) = thick {
            thick.extend((0..n).map(sm));
        }
        true
    }

    pub fn heights(&self) -> &[f32] {
        &self.h
    }

    /// Keeps every column within the (possibly smaller) cap after `max` or `room` changed.
    /// What no longer fits falls off as loose pieces (spec: what leaves a ledge falls).
    fn clamp_to_cap(&mut self, rng: &mut EffectsRng, out: &mut Vec<Piece>) {
        for c in 0..self.h.len() {
            let excess = self.h[c] - self.cap(c);
            if excess > 0.0 {
                self.shed(c, excess, 0.0, rng, out);
                self.h[c] = self.h[c].min(self.cap(c));
            }
        }
    }
}

fn same_place(a: &LedgeGeom, b: &LedgeGeom) -> bool {
    (a.x - b.x).abs() <= SAME_PX
        && (a.top - b.top).abs() <= SAME_PX
        && (a.w - b.w).abs() <= SAME_PX
        && a.outline == b.outline
}

/// All piles of one window, keyed by the ledge's id and kept sorted by key (so that iteration, and with it which pile
/// a piece lands on and what the rng draws, is the same on every run).
/// The most pieces one pass of piles puts in `out`: only a safety stop, well over the field's budget.
const SHED_CAP: usize = 4 * super::field::MAX_PIECES;

pub struct Piles {
    entries: Vec<Entry>,
}

struct Entry {
    key: u64,
    pile: Pile,
    seen: bool,
}

impl Piles {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    /// The pile whose ledge has its top at `top` and spans `x` (within `reach`) takes a flake that landed on a corner of it.
    /// `Missed` when there is none (the flake is then absorbed).
    pub fn deposit(
        &mut self,
        x: f32,
        top: f32,
        reach: f32,
        r: f32,
        rng: &mut EffectsRng,
    ) -> Landing {
        for e in &mut self.entries {
            let g = e.pile.geom;
            if (g.top - top).abs() <= 1.0 && x >= g.x - reach && x <= g.x + g.w + reach {
                return e.pile.deposit(x, r, rng);
            }
        }
        Landing::Missed
    }

    /// The first pile whose surface the piece crossed decides.
    pub fn land(&mut self, x: f32, prev_y: f32, y: f32, r: f32, rng: &mut EffectsRng) -> Landing {
        for e in &mut self.entries {
            match e.pile.land(x, prev_y, y, r, rng) {
                Landing::Missed => {}
                other => return other,
            }
        }
        Landing::Missed
    }

    /// Brings the piles in line with this frame's ledges. A ledge that moved or changed shape, or went away, drops
    /// its pile as loose flakes into `out`; one narrower than `MIN_LEDGE_W` is never kept; a change of only `max` or
    /// `room` clamps the pile. Allocates only when a ledge first appears.
    pub fn sync(
        &mut self,
        now: impl Iterator<Item = (u64, LedgeGeom)>,
        rng: &mut EffectsRng,
        out: &mut Vec<Piece>,
    ) {
        for e in &mut self.entries {
            e.seen = false;
        }
        for (key, geom) in now {
            let found = self.entries.binary_search_by_key(&key, |e| e.key);
            let usable = geom.w >= MIN_LEDGE_W;
            match found {
                Ok(i) => {
                    let e = &mut self.entries[i];
                    if !usable {
                        continue; // unseen: removed below
                    }
                    e.seen = true;
                    if same_place(&e.pile.geom, &geom) {
                        // Keep the anchored x, top and w (a sub-threshold drift must not walk the pile off its
                        // edge); only the limits follow.
                        e.pile.geom.max = geom.max;
                        e.pile.geom.room = geom.room;
                        e.pile.clamp_to_cap(rng, out);
                    } else {
                        e.pile.drop_all(rng, out);
                        e.pile = Pile::new(geom);
                    }
                }
                Err(i) if usable => {
                    self.entries.insert(
                        i,
                        Entry {
                            key,
                            pile: Pile::new(geom),
                            seen: true,
                        },
                    );
                }
                Err(_) => {}
            }
        }
        for e in &mut self.entries {
            if !e.seen {
                e.pile.drop_all(rng, out);
            }
        }
        self.entries.retain(|e| e.seen);
    }

    pub fn knock_all(&mut self, share: f32, push: f32, rng: &mut EffectsRng, out: &mut Vec<Piece>) {
        for e in &mut self.entries {
            e.pile.knock(share, push, None, rng, out);
        }
    }

    /// The pointer at `(x, y)` takes `BRUSH_SHARE` of the snow within `BRUSH_REACH` of it.
    pub fn brush(&mut self, x: f32, y: f32, push: f32, rng: &mut EffectsRng, out: &mut Vec<Piece>) {
        for e in &mut self.entries {
            e.pile.knock(BRUSH_SHARE, push, Some((x, y)), rng, out);
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &Pile> {
        self.entries.iter().map(|e| &e.pile)
    }

    /// The piles with the key of the ledge each sits on.
    pub fn iter_keyed(&self) -> impl Iterator<Item = (u64, &Pile)> {
        self.entries.iter().map(|e| (e.key, &e.pile))
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Pile> {
        self.entries.iter_mut().map(|e| &mut e.pile)
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

impl Default for Piles {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
