//! Snow piles on ledges: columns, the tapered maximum, landing, knocking, the outline.

use super::field::Piece;
use super::rng::EffectsRng;

pub const COLUMN_PX: f32 = 2.0;
#[cfg(test)]
const STILL_SHARE: f32 = 0.4;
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
    /// The most pieces the `out` it sheds into may hold.
    out_limit: usize,
    /// Shedding only a share: a column's flakes round at random (not up), so they are as many as the snow.
    fuzzy: bool,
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
            out_limit: super::field::MAX_PIECES,
            fuzzy: false,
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

    /// Where column `c`'s snow is drawn: stored snow over the column's cap is not drawn (a pile reshaped narrower keeps
    /// its amount, and what is over the cap falls as room frees), so a flake meets the pile at the drawn surface.
    fn drawn_surface(&self, c: usize) -> f32 {
        self.geom.top + self.dip(c) - self.h[c].min(self.cap(c))
    }

    /// A falling piece of radius `r` moved from `prev_y` to `y` at `x`.
    pub fn land(&mut self, x: f32, prev_y: f32, y: f32, r: f32, rng: &mut EffectsRng) -> Landing {
        let g = &self.geom;
        if x < g.x || x >= g.x + g.w {
            return Landing::Missed;
        }
        let c = (((x - g.x) / self.col_w()) as usize).min(self.h.len() - 1);
        let s = self.drawn_surface(c);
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
            // (Snow already over the cap, waiting to fall after a narrowing, is never cut down to it: nothing is
            // thinned.)
            self.h[j] = self.h[j].max(self.cap(j).min(self.h[j] + r * LAND_GAIN * w));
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

    /// Takes `take` off column `i` and sends it falling as loose pieces (as many as `out` has room for: what does not fit stays in the column).
    fn shed(&mut self, i: usize, take: f32, push: f32, rng: &mut EffectsRng, out: &mut Vec<Piece>) {
        if take <= 0.0 {
            return;
        }
        let cw = self.col_w();
        let x = self.geom.x + (i as f32 + 0.5) * cw;
        let y0 = self.surface(i);
        // As many flakes as `out` has room for: the part of the snow they stand for leaves the column, the rest stays.
        let (plan, n) = if self.fuzzy {
            let plan = (take / SNOW_PER_FLAKE + rng.unit()).floor() as usize;
            (plan, plan.min(self.out_limit.saturating_sub(out.len())))
        } else {
            let plan = (take / SNOW_PER_FLAKE).ceil() as usize;
            (plan, plan.min(self.out_limit.saturating_sub(out.len())))
        };
        if n == 0 {
            return;
        }
        // (Random rounding never makes snow: a column cannot go below nothing.)
        self.h[i] = if self.fuzzy {
            (self.h[i] - n as f32 * SNOW_PER_FLAKE).max(0.0)
        } else {
            self.h[i] - take * n as f32 / plan as f32
        };
        for _ in 0..n {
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
                gy0: 0.0,
            });
        }
    }

    /// Everything falls off, with no push (the ledge moved or went away).
    pub fn drop_all(&mut self, rng: &mut EffectsRng, out: &mut Vec<Piece>) {
        self.knock(1.0, 0.0, None, rng, out);
        self.h.fill(0.0);
    }

    /// Tests: a pile at `STILL_SHARE` of each tapered maximum.
    #[cfg(test)]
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
        // (Snow over its cap, waiting to fall, is not drawn over the cap.)
        let at = |i: isize| {
            let i = i.clamp(0, n as isize - 1) as usize;
            self.h[i].min(self.cap(i))
        };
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
    fn clamp_to_cap(&mut self, share: f32, rng: &mut EffectsRng, out: &mut Vec<Piece>) {
        for c in 0..self.h.len() {
            let excess = self.h[c] - self.cap(c);
            if excess > 0.0 {
                self.shed(c, excess * share, 0.0, rng, out);
                if share >= 1.0 {
                    self.h[c] = self.h[c].min(self.cap(c));
                }
            }
        }
    }

    /// How many flakes shedding `share` of this pile's snow (or of its excess over the cap) makes, as `knock` and
    /// `clamp_to_cap` count them.
    fn flakes_at(&self, share: f32, excess_only: bool) -> usize {
        (0..self.h.len())
            .map(|c| {
                let amount = if excess_only {
                    (self.h[c] - self.cap(c)).max(0.0)
                } else if self.h[c] < KNOCK_MIN_H {
                    0.0
                } else {
                    self.h[c]
                };
                (amount * share / SNOW_PER_FLAKE).ceil() as usize
            })
            .sum()
    }

    /// The snow a knock can take: the columns at or above `KNOCK_MIN_H`.
    fn knockable(&self) -> f32 {
        self.h.iter().filter(|h| **h >= KNOCK_MIN_H).sum()
    }

    /// How many flakes this pile's snow makes.
    #[cfg(test)]
    fn flakes(&self) -> usize {
        self.flakes_at(1.0, false)
    }

    /// The snow over its cap, px.
    fn excess_snow(&self) -> f32 {
        (0..self.h.len())
            .map(|c| (self.h[c] - self.cap(c)).max(0.0))
            .sum()
    }

    /// Moves the pile to `geom` (its ledge moved or changed width) and takes the heights as they are in the same area:
    /// the snow keeps its amount (`sum(h * column width)`), so a narrower ledge makes taller columns and a wider one lower
    /// ones (A pile whose box changes width keeps the same amount of snow; what goes over the cap falls: Jonas, 2026-12-18).
    /// In place, within the columns' capacity, using `scratch`.
    fn reshape(&mut self, geom: LedgeGeom, scratch: &mut Vec<f32>) {
        let (m, n) = (self.h.len(), columns(geom.w));
        let scale = self.geom.w / geom.w;
        scratch.clear();
        scratch.resize(n, 0.0);
        let (mf, nf) = (m as f32, n as f32);
        for (i, &h) in self.h.iter().enumerate() {
            let (lo, hi) = (i as f32 / mf, (i + 1) as f32 / mf);
            let j0 = ((lo * nf).floor() as usize).min(n - 1);
            let j1 = ((hi * nf).ceil() as usize).min(n);
            for (j, v) in scratch.iter_mut().enumerate().take(j1).skip(j0) {
                let overlap = (hi.min((j + 1) as f32 / nf) - lo.max(j as f32 / nf)).max(0.0);
                *v += h * overlap;
            }
        }
        for v in scratch.iter_mut() {
            *v *= nf * scale;
        }
        self.h.clear();
        self.h.extend_from_slice(scratch);
        self.geom = geom;
    }
}

fn same_place(a: &LedgeGeom, b: &LedgeGeom) -> bool {
    (a.x - b.x).abs() <= SAME_PX
        && (a.top - b.top).abs() <= SAME_PX
        && (a.w - b.w).abs() <= SAME_PX
        && a.outline == b.outline
}

/// How many gone piles may wait to shed their snow at once: a view has a few dozen ledges (messages, cards, the members
/// list), so this is several views, and an entry is a pile's heights (a few hundred floats).
pub const MAX_ORPHANS: usize = 256;

/// All piles of one window, keyed by the ledge's id and kept sorted by key (so that iteration, and with it which pile
/// a piece lands on and what the rng draws, is the same on every run).
pub struct Piles {
    entries: Vec<Entry>,
    /// How many pieces `out` may hold in all (the field's room); set by the layer each frame.
    limit: usize,
    /// Snow released because more than `MAX_ORPHANS` gone piles waited, px (see `Piles::lost`, tests only): only that
    /// overflow.
    #[cfg_attr(not(test), allow(dead_code))]
    lost: f32,
    /// Column heights are resampled through this (no allocation once it has grown).
    scratch: Vec<f32>,
    seq: u64,
}

struct Entry {
    key: u64,
    pile: Pile,
    seen: bool,
    pend: Pend,
    /// Its ledge is gone, and its snow is still falling off where it lay (a view change); not drawn, not landed on.
    orphan: bool,
    /// The order orphans arose in (the oldest are the first to go if there are too many).
    seq: u64,
}

/// What a pile has to do this pass: shed (and stay, or follow its ledge), or nothing.
#[derive(Clone, Copy)]
enum Pend {
    None,
    Clamp,
    Move(LedgeGeom),
}

impl Piles {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            limit: super::field::MAX_PIECES,
            lost: 0.0,
            scratch: Vec::new(),
            seq: 0,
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
        for e in self.entries.iter_mut().filter(|e| !e.orphan) {
            let g = e.pile.geom;
            if (g.top - top).abs() <= 1.0 && x >= g.x - reach && x <= g.x + g.w + reach {
                return e.pile.deposit(x, r, rng);
            }
        }
        Landing::Missed
    }

    /// The first pile whose surface the piece crossed decides.
    pub fn land(&mut self, x: f32, prev_y: f32, y: f32, r: f32, rng: &mut EffectsRng) -> Landing {
        for e in self.entries.iter_mut().filter(|e| !e.orphan) {
            match e.pile.land(x, prev_y, y, r, rng) {
                Landing::Missed => {}
                other => return other,
            }
        }
        Landing::Missed
    }

    /// How many pieces `out` may hold in all (the field's room): what is shed never takes it past this.
    pub fn set_limit(&mut self, n: usize) {
        self.limit = n;
    }

    /// Snow lost, px: only when more than `MAX_ORPHANS` gone views' piles wait to fall, and the oldest are released.
    #[cfg(test)]
    pub fn lost(&self) -> f32 {
        self.lost
    }

    /// All the snow piled, in px: the piles' and the gone piles' that still shed.
    pub fn total_snow(&self) -> f32 {
        self.entries
            .iter()
            .map(|e| e.pile.h.iter().sum::<f32>())
            .sum()
    }

    /// Drops the film no knock takes (columns under `KNOCK_MIN_H`), in every pile, gone ones included; the thicker columns
    /// stay.
    pub fn trim_film(&mut self) {
        for e in &mut self.entries {
            for h in e.pile.h.iter_mut().filter(|h| **h < KNOCK_MIN_H) {
                *h = 0.0;
            }
        }
    }

    /// How many gone piles still shed their snow (a view change that has not finished falling).
    pub fn orphans(&self) -> usize {
        self.entries.iter().filter(|e| e.orphan).count()
    }

    /// Forgets the snow of gone piles.
    #[cfg(test)]
    pub fn drop_orphans(&mut self) {
        self.entries.retain(|e| !e.orphan);
    }

    /// Brings the piles in line with this frame's ledges. A ledge that moved or changed shape sheds its pile as loose
    /// flakes into `out`; one that went away (or shrank below `MIN_LEDGE_W`) leaves an orphan, the same, from where its snow
    /// lay; a change of only `max` or `room` clamps the pile. All of it falls when `out` has room for it (up to
    /// `self.limit`, which is 0 while nothing may fall: then the piles only follow their boxes). When it has not, every
    /// pile that sheds gives the same share of its snow (none is favoured by its key), and what is left is NOT thrown or
    /// thinned: a pile that still has its box keeps the rest piled there, following the ledge, until the next reflow (only
    /// snow over the cap falls as room frees); the snow of a gone view stays in its orphan and falls over the next frames as
    /// room frees, none is lost (Jonas, 2026-12-18), unless more than `MAX_ORPHANS` wait. Allocates only when a ledge first
    /// appears (and when a ledge gets wider than any before, for the columns).
    pub fn sync(
        &mut self,
        now: impl Iterator<Item = (u64, LedgeGeom)>,
        rng: &mut EffectsRng,
        out: &mut Vec<Piece>,
    ) {
        for e in &mut self.entries {
            e.seen = false;
            e.pend = Pend::None;
        }
        for (key, geom) in now {
            let found = self.entries.binary_search_by_key(&key, |e| e.key);
            let usable = geom.w >= MIN_LEDGE_W;
            match found {
                Ok(i) => {
                    let e = &mut self.entries[i];
                    if !usable {
                        continue; // gone (an orphan) below
                    }
                    e.seen = true;
                    if same_place(&e.pile.geom, &geom) {
                        // Keep the anchored x, top and w (a sub-threshold drift must not walk the pile off its
                        // edge); only the limits follow.
                        e.pile.geom.max = geom.max;
                        e.pile.geom.room = geom.room;
                        e.pend = Pend::Clamp;
                    } else {
                        e.pend = Pend::Move(geom);
                    }
                    // (A key that comes back takes its snow back.)
                    e.orphan = false;
                }
                Err(i) if usable => {
                    self.entries.insert(
                        i,
                        Entry {
                            key,
                            pile: Pile::new(geom),
                            seen: true,
                            pend: Pend::None,
                            orphan: false,
                            seq: 0,
                        },
                    );
                }
                Err(_) => {}
            }
        }
        for e in &mut self.entries {
            if !e.seen && !e.orphan {
                e.orphan = true;
                e.seq = self.seq;
                self.seq += 1;
            }
        }
        // The share of every shedding pile's snow that the room takes: all of it if it fits, else the largest share whose
        // flakes still fit, so no pile runs out of room before the others.
        let room = self.limit.saturating_sub(out.len());
        let count = |entries: &[Entry]| -> usize {
            entries
                .iter()
                .map(|e| match (e.seen, e.pend) {
                    (true, Pend::None) => 0,
                    (true, Pend::Clamp) => e.pile.flakes_at(1.0, true),
                    _ => e.pile.flakes_at(1.0, false),
                })
                .sum()
        };
        let snow = |entries: &[Entry]| -> f32 {
            entries
                .iter()
                .map(|e| match (e.seen, e.pend) {
                    (true, Pend::None) => 0.0,
                    (true, Pend::Clamp) => e.pile.excess_snow(),
                    _ => e.pile.h.iter().sum::<f32>(),
                })
                .sum()
        };
        let mut share = 1.0;
        if count(&self.entries) > room {
            // (Below a whole share a column rounds at random, so the flakes are as many as the snow, not one per column.)
            share =
                (0.95 * room as f32 * SNOW_PER_FLAKE / snow(&self.entries).max(1e-3)).min(0.999);
        }
        let n = self.entries.len();
        let fuzzy = share < 1.0;
        for pass in 0..if fuzzy { 2 } else { 1 } {
            if pass == 1 {
                // The room the first pass left (its rounding is random): handed on, from a random pile on.
                let left = self.limit.saturating_sub(out.len());
                if left == 0 {
                    break;
                }
                share =
                    (0.9 * left as f32 * SNOW_PER_FLAKE / snow(&self.entries).max(1e-3)).min(0.999);
            }
            let start = if pass == 1 && n > 0 {
                (rng.unit() * n as f32) as usize % n
            } else {
                0
            };
            for k in 0..n {
                let e = &mut self.entries[(start + k) % n];
                e.pile.out_limit = self.limit;
                e.pile.fuzzy = fuzzy;
                match (e.seen, e.pend) {
                    (true, Pend::None) => {}
                    (true, Pend::Clamp) => e.pile.clamp_to_cap(share, rng, out),
                    _ => e.pile.knock(share, 0.0, None, rng, out),
                }
            }
        }
        let scratch = &mut self.scratch;
        for e in &mut self.entries {
            e.pile.fuzzy = false;
            if let (true, Pend::Move(geom)) = (e.seen, e.pend) {
                if !fuzzy {
                    e.pile.h.fill(0.0);
                }
                // It stays on its box: what is left follows it to the new place, the same amount of snow.
                e.pile.reshape(geom, scratch);
            } else if !e.seen && !fuzzy {
                e.pile.h.fill(0.0);
            }
        }
        // Orphans with nothing left to fall (a hair) are done; too many waiting: the oldest are released.
        self.entries
            .retain(|e| e.seen || e.pile.h.iter().any(|h| *h >= KNOCK_MIN_H));
        while self.entries.iter().filter(|e| e.orphan).count() > MAX_ORPHANS {
            let oldest = self
                .entries
                .iter()
                .enumerate()
                .filter(|(_, e)| e.orphan)
                .min_by_key(|(_, e)| e.seq)
                .map(|(i, _)| i);
            if let Some(i) = oldest {
                self.lost += self.entries[i].pile.h.iter().sum::<f32>();
                self.entries.remove(i);
            }
        }
    }

    /// (The caller sets `set_limit` to the field's room first: the limit is the most `out` may hold, not what is left.)
    ///
    /// When the snow a knock would take is more than the room has, every pile takes the same smaller share (as `sync` does),
    /// not the first piles everything and the last nothing.
    pub fn knock_all(&mut self, share: f32, push: f32, rng: &mut EffectsRng, out: &mut Vec<Piece>) {
        let room = self.limit.saturating_sub(out.len());
        let knockable = |e: &[Entry]| e.iter().map(|e| e.pile.knockable()).sum::<f32>();
        // (Below a whole share a column rounds at random, so the flakes are as many as the snow, not one per column. Decided
        // on the flakes a whole share would make, as `sync` does, so a room between the snow and the flake count stays fair.)
        let fuzzy = self
            .entries
            .iter()
            .map(|e| e.pile.flakes_at(share, false))
            .sum::<usize>()
            > room;
        let mut share = share;
        if fuzzy {
            share = (0.95 * room as f32 * SNOW_PER_FLAKE / knockable(&self.entries).max(1e-3))
                .min(share);
        }
        let n = self.entries.len();
        for pass in 0..if fuzzy { 2 } else { 1 } {
            if pass == 1 {
                // The room the first pass left (its rounding is random): handed on, from a random pile on.
                let left = self.limit.saturating_sub(out.len());
                if left == 0 {
                    break;
                }
                share = (0.9 * left as f32 * SNOW_PER_FLAKE / knockable(&self.entries).max(1e-3))
                    .min(0.999);
            }
            let start = if pass == 1 && n > 0 {
                (rng.unit() * n as f32) as usize % n
            } else {
                0
            };
            for k in 0..n {
                let e = &mut self.entries[(start + k) % n];
                e.pile.out_limit = self.limit;
                e.pile.fuzzy = fuzzy;
                e.pile.knock(share, push, None, rng, out);
            }
        }
        for e in &mut self.entries {
            e.pile.fuzzy = false;
        }
    }

    /// The pointer at `(x, y)` takes `BRUSH_SHARE` of the snow within `BRUSH_REACH` of it.
    pub fn brush(&mut self, x: f32, y: f32, push: f32, rng: &mut EffectsRng, out: &mut Vec<Piece>) {
        // (A gone pile is not under the pointer: it is not there to brush.)
        for e in self.entries.iter_mut().filter(|e| !e.orphan) {
            e.pile.out_limit = self.limit;
            e.pile.knock(BRUSH_SHARE, push, Some((x, y)), rng, out);
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &Pile> {
        self.entries.iter().filter(|e| !e.orphan).map(|e| &e.pile)
    }

    /// The piles with the key of the ledge each sits on.
    pub fn iter_keyed(&self) -> impl Iterator<Item = (u64, &Pile)> {
        self.entries
            .iter()
            .filter(|e| !e.orphan)
            .map(|e| (e.key, &e.pile))
    }

    /// The pile on the ledge with this key, if it is there (a gone pile is not).
    pub fn get(&self, key: u64) -> Option<&Pile> {
        let i = self.entries.binary_search_by_key(&key, |e| e.key).ok()?;
        let e = &self.entries[i];
        (!e.orphan).then_some(&e.pile)
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Pile> {
        self.entries
            .iter_mut()
            .filter(|e| !e.orphan)
            .map(|e| &mut e.pile)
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
