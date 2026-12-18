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
            let p = f.spawn(true, rng);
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

    fn spawn(&self, start: bool, rng: &mut EffectsRng) -> Piece {
        let r = rng.range(R_RANGE.0, R_RANGE.1);
        let vy = 0.35 + r.min(R_RANGE.1) * 0.38 + rng.unit() * 0.25;
        let x = rng.range(-SPAWN_X_MARGIN, self.w + SPAWN_X_MARGIN);
        let y = if start {
            rng.unit() * self.h
        } else {
            rng.range(SPAWN_Y.0, SPAWN_Y.1)
        };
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

    fn is_dead(&self, p: &Piece) -> bool {
        p.y > self.h + DEAD_BELOW
            || p.y < DEAD_ABOVE
            || p.x < -DEAD_MARGIN_X
            || p.x > self.w + DEAD_MARGIN_X
    }

    pub fn step(&mut self, dt_ms: f32, piles: &mut Piles, rng: &mut EffectsRng) {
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
            let p = self.spawn(false, rng);
            self.pieces.push(p);
            live += 1;
        }
        let drag = LOOSE_DRAG.powf(k);
        let mut i = 0;
        while i < self.pieces.len() {
            let mut p = self.pieces[i];
            let prev_y = p.y;
            if p.loose {
                p.vy += LOOSE_GRAVITY * k;
                p.vx *= drag;
                p.x += p.vx * k;
                p.y += p.vy * k;
            } else {
                let sway = (t * SWAY_RATE * f64::from(p.s) + f64::from(p.phase)).sin() as f32;
                p.x += (breeze + sway * SWAY_AMOUNT) * k;
                p.y += p.vy * k;
            }
            let mut dead = self.is_dead(&p);
            if !dead && !p.loose {
                dead = matches!(
                    piles.land(p.x, prev_y, p.y, p.r, rng),
                    Landing::Settled | Landing::Absorbed
                );
            }
            if !dead && !p.loose && grow_share > 0.0 && rng.unit() < grow_share {
                p = self.spawn(true, rng);
            }
            if dead {
                if p.loose || live > self.target {
                    if !p.loose {
                        live -= 1;
                    }
                    self.pieces.swap_remove(i);
                    continue;
                }
                p = self.spawn(respread, rng);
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

#[cfg(test)]
mod tests;
