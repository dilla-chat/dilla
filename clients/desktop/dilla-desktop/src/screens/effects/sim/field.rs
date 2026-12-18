//! Falling and loose snow pieces: spawning, drift, landing on piles, the 900 cap.

use super::pile::{Landing, Piles};
use super::rng::EffectsRng;

pub const WINTER_FLAKES: usize = 130;
/// The most loose pieces one frame may throw.
pub const THROW_CAP: usize = WINTER_FLAKES / 2;
pub const MAX_PIECES: usize = 900;
pub const MAX_DT_MS: f32 = 50.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    pub x: f32,
    pub y: f32,
    pub r: f32,
    pub alpha: f32,
    pub vx: f32,
    pub vy: f32,
    pub phase: f32,
    pub s: f32,
    pub loose: bool,
}

/// A solid box of the interface (a ledge's host, [`Solids`]), in window coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Solid {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

/// What the snow cannot enter: the boxes of the interface's ledge hosts, a left wall (the server rail's right edge: a
/// box from far left to `wall`), and a ceiling (the top bar's bottom edge: nothing is above it in view). Rebuilt each
/// frame in buffers that are reused. Snow falls only in the gaps.
#[derive(Debug)]
pub struct Solids {
    boxes: Vec<Solid>,
    ceiling: f32,
    wall: f32,
}

impl Default for Solids {
    fn default() -> Self {
        Self {
            boxes: Vec::new(),
            ceiling: 0.0,
            wall: f32::NEG_INFINITY,
        }
    }
}

/// Far enough to the left and up that no flake is beyond it.
const FAR: f32 = 1.0e5;

impl Solids {
    pub fn with_capacity(n: usize) -> Self {
        Self {
            boxes: Vec::with_capacity(n),
            ..Self::default()
        }
    }

    /// Forgets every box, the wall and the ceiling (the buffer stays).
    pub fn clear(&mut self) {
        self.boxes.clear();
        self.ceiling = 0.0;
        self.wall = f32::NEG_INFINITY;
    }

    pub fn push(&mut self, s: Solid) {
        self.boxes.push(s);
    }

    /// Everything left of `x` is solid (the rail).
    pub fn set_wall(&mut self, x: f32) {
        self.wall = x;
        self.boxes.push(Solid {
            x0: -FAR,
            y0: -FAR,
            x1: x,
            y1: FAR,
        });
    }

    /// Nothing is in view above `y` (the top bar).
    pub fn set_ceiling(&mut self, y: f32) {
        self.ceiling = y.max(0.0);
    }

    pub fn ceiling(&self) -> f32 {
        self.ceiling
    }

    pub fn wall(&self) -> f32 {
        self.wall
    }

    pub fn boxes(&self) -> &[Solid] {
        &self.boxes
    }

    pub fn capacity(&self) -> usize {
        self.boxes.capacity()
    }

    /// Whether `(x, y)` is strictly inside a box.
    pub fn contains(&self, x: f32, y: f32) -> bool {
        self.boxes
            .iter()
            .any(|s| x > s.x0 && x < s.x1 && y > s.y0 && y < s.y1)
    }
}

pub struct Field {
    pieces: Vec<Piece>,
    t_ms: f64,
    target: usize,
    w: f32,
    h: f32,
    /// Set by `resize`: the next step respawns out-of-bounds pieces over the height, not at the top.
    respread: bool,
    /// On the next step after growing, the chance that a falling piece is re-spread over the new area.
    grow_share: f32,
}

/// Horizontal drift is `breeze + sway`; these are the prototype's numbers.
const BREEZE_BASE: f32 = 0.25;
const BREEZE_SWING: f32 = 0.2;
const BREEZE_RATE: f64 = 0.0004;
const SWAY_AMOUNT: f32 = 0.35;
const SWAY_RATE: f64 = 0.0012;
/// One frame of the prototype, in ms: `k = dt_ms / FRAME_MS`.
const FRAME_MS: f32 = 16.7;
const R_RANGE: (f32, f32) = (0.8, 2.5);
const ALPHA_RANGE: (f32, f32) = (0.45, 0.95);
const SWAY_SPEED_RANGE: (f32, f32) = (0.5, 1.1);
const SPAWN_X_MARGIN: f32 = 40.0;
const SPAWN_Y: (f32, f32) = (-42.0, -12.0);
const DEAD_MARGIN_X: f32 = 60.0;
const DEAD_ABOVE: f32 = -44.0;
const DEAD_BELOW: f32 = 40.0;
const LOOSE_GRAVITY: f32 = 0.14;
const LOOSE_DRAG: f32 = 0.985;
/// How far a flake that cannot land on a box's top rolls along it per frame, px (towards the nearer end).
const ROLL: f32 = 3.0;
/// A flake held on a top edge sits this far above it.
const HOLD: f32 = 0.01;
const EDGE_EPS: f32 = 0.01;
/// Tries at a spawn spot that is not inside a box before the top is taken.
const SPAWN_TRIES: usize = 6;

impl Field {
    /// A field with `target` falling pieces, spread over the whole height.
    pub fn new(target: usize, w: f32, h: f32, rng: &mut EffectsRng) -> Self {
        let target = target.min(MAX_PIECES);
        let mut f = Self {
            pieces: Vec::with_capacity(MAX_PIECES),
            t_ms: 0.0,
            target,
            w,
            h,
            respread: false,
            grow_share: 0.0,
        };
        for _ in 0..target {
            let p = f.spawn(true, rng, &Solids::default());
            f.pieces.push(p);
        }
        f
    }

    /// The window changed size. Count stays; falling pieces now outside the bounds are respawned, spread over the new
    /// height, on the next step.
    pub fn resize(&mut self, w: f32, h: f32) {
        if (w, h) != (self.w, self.h) {
            let (old, new) = (self.w * self.h, w * h);
            // Growing: the share of falling pieces that the new area would hold is spread into it at once.
            self.grow_share = if new > old && new > 0.0 {
                1.0 - old.max(0.0) / new
            } else {
                0.0
            };
            self.w = w;
            self.h = h;
            self.respread = true;
        }
    }

    pub fn set_target(&mut self, n: usize) {
        self.target = n.min(MAX_PIECES);
    }

    pub fn target(&self) -> usize {
        self.target
    }

    pub fn size(&self) -> (f32, f32) {
        (self.w, self.h)
    }

    /// The piece buffer's capacity (it is allocated once, at `MAX_PIECES`).
    pub fn capacity(&self) -> usize {
        self.pieces.capacity()
    }

    /// A new flake: at the top (just above the ceiling, out of view) or, with `start`, over the height below the ceiling.
    /// Never inside a box, nor left of the wall.
    fn spawn(&self, start: bool, rng: &mut EffectsRng, solids: &Solids) -> Piece {
        let r = rng.range(R_RANGE.0, R_RANGE.1);
        let vy = 0.35 + r.min(R_RANGE.1) * 0.38 + rng.unit() * 0.25;
        let ceiling = solids.ceiling();
        let lo = (-SPAWN_X_MARGIN).max(solids.wall() + r);
        let hi = (self.w + SPAWN_X_MARGIN).max(lo + 1.0);
        let mut x = rng.range(lo, hi);
        let mut y = if start {
            ceiling + rng.unit() * (self.h - ceiling).max(0.0)
        } else {
            ceiling + rng.range(SPAWN_Y.0, SPAWN_Y.1)
        };
        for _ in 0..SPAWN_TRIES {
            if !solids.contains(x, y) {
                break;
            }
            x = rng.range(lo, hi);
            y = if start {
                ceiling + rng.unit() * (self.h - ceiling).max(0.0)
            } else {
                y
            };
        }
        if solids.contains(x, y) {
            // Crowded: the top is always free.
            y = ceiling + SPAWN_Y.0;
        }
        Piece {
            x,
            y,
            r,
            alpha: rng.range(ALPHA_RANGE.0, ALPHA_RANGE.1),
            vx: 0.0,
            vy,
            phase: rng.range(0.0, std::f32::consts::TAU),
            s: rng.range(SWAY_SPEED_RANGE.0, SWAY_SPEED_RANGE.1),
            loose: false,
        }
    }

    fn is_dead(&self, p: &Piece, ceiling: f32) -> bool {
        p.y > self.h + DEAD_BELOW
            || p.y < ceiling + DEAD_ABOVE
            || p.x < -DEAD_MARGIN_X
            || p.x > self.w + DEAD_MARGIN_X
    }

    pub fn step(&mut self, dt_ms: f32, piles: &mut Piles, rng: &mut EffectsRng) {
        self.step_in(dt_ms, piles, &Solids::default(), rng);
    }

    /// One step with `solids` in the way: a flake that meets a box's side stops there and slides down it; one that cannot
    /// land on a top rolls off its nearer end; none is ever inside a box (one found inside, because a box appeared or
    /// moved, is replaced at the top, out of view); loose pieces bounce off boxes and never go over the ceiling.
    pub fn step_in(
        &mut self,
        dt_ms: f32,
        piles: &mut Piles,
        solids: &Solids,
        rng: &mut EffectsRng,
    ) {
        let dt = if dt_ms.is_finite() {
            dt_ms.clamp(0.0, MAX_DT_MS)
        } else {
            0.0
        };
        let k = dt / FRAME_MS;
        self.t_ms += f64::from(dt);
        let t = self.t_ms;
        let breeze = BREEZE_BASE + BREEZE_SWING * (t * BREEZE_RATE).sin() as f32;
        let respread = std::mem::take(&mut self.respread);
        let grow_share = std::mem::take(&mut self.grow_share);
        let mut live = self.pieces.iter().filter(|p| !p.loose).count();
        while live < self.target && self.pieces.len() < MAX_PIECES {
            let p = self.spawn(false, rng, solids);
            self.pieces.push(p);
            live += 1;
        }
        let drag = LOOSE_DRAG.powf(k);
        let mut i = 0;
        while i < self.pieces.len() {
            let mut p = self.pieces[i];
            if !p.loose && solids.contains(p.x, p.y) {
                // A box appeared (or moved, or the window resized) over it: it goes, and comes again at the top.
                self.pieces[i] = self.spawn(false, rng, solids);
                i += 1;
                continue;
            }
            let (prev_x, prev_y) = (p.x, p.y);
            if p.loose {
                p.vy += LOOSE_GRAVITY * k;
                p.vx *= drag;
                p.x += p.vx * k;
                p.y += p.vy * k;
                bounce(&mut p, solids);
            } else {
                let sway = (t * SWAY_RATE * f64::from(p.s) + f64::from(p.phase)).sin() as f32;
                p.x += (breeze + sway * SWAY_AMOUNT) * k;
                p.y += p.vy * k;
            }
            let mut dead = self.is_dead(&p, solids.ceiling());
            if !dead && !p.loose {
                dead = matches!(
                    piles.land(p.x, prev_y, p.y, p.r, rng),
                    Landing::Settled | Landing::Absorbed
                );
            }
            if !dead && !p.loose {
                slide(&mut p, prev_x, k, solids);
            }
            if !dead && !p.loose && grow_share > 0.0 && rng.unit() < grow_share {
                p = self.spawn(true, rng, solids);
            }
            if dead {
                if p.loose || live > self.target {
                    if !p.loose {
                        live -= 1;
                    }
                    self.pieces.swap_remove(i);
                    continue;
                }
                p = self.spawn(respread, rng, solids);
            }
            self.pieces[i] = p;
            i += 1;
        }
    }

    /// Moves the falling pieces by exactly `(dx, dy)`. A window that moves by `m` passes `-m`, so the snow stays put in
    /// screen space.
    pub fn shift(&mut self, dx: f32, dy: f32) {
        for p in self.pieces.iter_mut().filter(|p| !p.loose) {
            p.x += dx;
            p.y += dy;
        }
    }

    /// Adds loose pieces, never past `MAX_PIECES`.
    pub fn throw(&mut self, loose: &[Piece]) {
        let room = MAX_PIECES - self.pieces.len();
        self.pieces
            .extend(loose.iter().take(room).map(|p| Piece { loose: true, ..*p }));
    }

    /// [`Field::throw`] of at most `cap` of `loose`, thinned evenly (every n-th) so every pile keeps its share of snow: a
    /// reflow that moves every pile would otherwise throw up a blizzard. Allocates nothing.
    pub fn throw_capped(&mut self, loose: &[Piece], cap: usize) {
        let n = loose.len().min(cap).min(MAX_PIECES - self.pieces.len());
        // The k-th of `n` evenly spaced indices over the whole list: no pile is dropped whole.
        self.pieces.extend((0..n).map(|k| Piece {
            loose: true,
            ..loose[k * loose.len() / n]
        }));
    }

    pub fn pieces(&self) -> &[Piece] {
        &self.pieces
    }

    /// Still mode: nothing falls.
    pub fn clear_falling(&mut self) {
        self.pieces.retain(|p| p.loose);
    }
}

/// A falling flake that ended a move over a box: from above it is held on the top and rolls to the nearer end; from a
/// side it is put outside that wall (its drift into the wall stops, its fall goes on: it slides down the wall).
fn slide(p: &mut Piece, prev_x: f32, k: f32, solids: &Solids) {
    for _ in 0..2 {
        let mut moved = false;
        for s in solids.boxes() {
            if p.y <= s.y0 || p.y >= s.y1 + p.r || p.x <= s.x0 - p.r || p.x >= s.x1 + p.r {
                continue;
            }
            moved = true;
            if prev_x > s.x0 - p.r + EDGE_EPS && prev_x < s.x1 + p.r - EDGE_EPS {
                p.y = s.y0 - HOLD;
                let dir = if p.x - s.x0 < s.x1 - p.x { -1.0 } else { 1.0 };
                p.x += dir * ROLL * k;
            } else if prev_x <= s.x0 - p.r + EDGE_EPS {
                p.x = s.x0 - p.r;
            } else {
                p.x = s.x1 + p.r;
            }
        }
        if !moved {
            break;
        }
    }
}

/// A loose piece is pushed out of any box by its nearest side and bounces off it (a top gives it a nudge towards the
/// nearer end, so it slides off); it never goes over the ceiling.
fn bounce(p: &mut Piece, solids: &Solids) {
    if p.y < solids.ceiling() {
        p.y = solids.ceiling();
        p.vy = p.vy.abs() * 0.3;
    }
    for s in solids.boxes() {
        if !(p.x > s.x0 && p.x < s.x1 && p.y > s.y0 && p.y < s.y1) {
            continue;
        }
        let pens = [p.x - s.x0, s.x1 - p.x, p.y - s.y0, s.y1 - p.y];
        let mut side = 0;
        for (i, d) in pens.iter().enumerate() {
            if *d < pens[side] {
                side = i;
            }
        }
        match side {
            0 => {
                p.x = s.x0 - HOLD;
                p.vx = -p.vx.abs() * 0.3;
            }
            1 => {
                p.x = s.x1 + HOLD;
                p.vx = p.vx.abs() * 0.3;
            }
            2 => {
                p.y = s.y0 - HOLD;
                p.vy = -p.vy.abs() * 0.2;
                p.vx += if p.x - s.x0 < s.x1 - p.x { -0.4 } else { 0.4 };
            }
            _ => {
                p.y = s.y1 + HOLD;
                p.vy = p.vy.abs() * 0.3;
            }
        }
    }
}

#[cfg(test)]
mod tests;
