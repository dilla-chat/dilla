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

/// A fragment of a flake that broke on a box's side: small, white, drifting out and down a few px and fading.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frag {
    pub x: f32,
    pub y: f32,
    pub r: f32,
    vx: f32,
    vy: f32,
    age_ms: f32,
}

impl Frag {
    /// 0.65 at the start, none at the end of its life.
    pub fn alpha(&self) -> f32 {
        FRAG_ALPHA * (1.0 - self.age_ms / FRAG_LIFE_MS).max(0.0)
    }
}

/// The most fragments alive at once (they count against the piece budget).
pub const MAX_FRAGS: usize = 96;
/// How long a fragment lives, ms.
pub const FRAG_LIFE_MS: f32 = 300.0;
const FRAG_ALPHA: f32 = 0.65;
const FRAG_GRAVITY: f32 = 0.012;
/// A flake that hits a wall within this many px below the top lands on the top, at that end.
pub const CORNER_BAND: f32 = 5.0;
/// A flake that left through a box comes back at the top after up to this many px more of fall (a random delay).
const LATE_Y: f32 = 110.0;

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
    frags: Vec<Frag>,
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
            frags: Vec::with_capacity(MAX_FRAGS),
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
            // Crowded: above the window is always free (a dialog may reach over the bar).
            y = ceiling.min(0.0) + SPAWN_Y.0;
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

    /// A flake that left through a box (it landed, broke, or was found inside one): a new one at the top after a random
    /// delay (more fall above the window) and at a random x, so many at once do not come back as a row.
    fn spawn_late(&self, rng: &mut EffectsRng, solids: &Solids) -> Piece {
        let mut p = self.spawn(false, rng, solids);
        p.y -= rng.range(0.0, LATE_Y);
        p
    }

    /// 2-3 small fragments of a flake that broke on the wall at `x` (`out` is the way away from the box).
    fn burst(&mut self, x: f32, y: f32, out: f32, rng: &mut EffectsRng, solids: &Solids) {
        let n = 2 + usize::from(rng.chance(0.5));
        for _ in 0..n {
            if self.frags.len() >= MAX_FRAGS || self.pieces.len() + self.frags.len() >= MAX_PIECES {
                return;
            }
            let r = rng.range(0.4, 0.8);
            let f = Frag {
                x: x + out * (r + 0.3),
                y: y + rng.range(-1.5, 1.5),
                r,
                vx: out * rng.range(0.25, 0.7),
                vy: rng.range(0.05, 0.3),
                age_ms: 0.0,
            };
            if !solids.contains(f.x, f.y) {
                self.frags.push(f);
            }
        }
    }

    pub fn frag_capacity(&self) -> usize {
        self.frags.capacity()
    }

    pub fn frags(&self) -> &[Frag] {
        &self.frags
    }

    fn is_dead(&self, p: &Piece, ceiling: f32) -> bool {
        p.y > self.h + DEAD_BELOW
            || (p.loose && p.y < ceiling + DEAD_ABOVE)
            || p.x < -DEAD_MARGIN_X
            || p.x > self.w + DEAD_MARGIN_X
    }

    pub fn step(&mut self, dt_ms: f32, piles: &mut Piles, rng: &mut EffectsRng) {
        self.step_in(dt_ms, piles, &Solids::default(), rng);
    }

    /// One step with `solids` in the way. A flake that reaches a top, or a wall within `CORNER_BAND` of it, lands there
    /// (and is absorbed quietly if the pile is full); one that hits a wall lower breaks into a few fragments. Both come
    /// back at the top, later, elsewhere. Nothing slides, rolls or rests on a box, and none is ever inside one (a flake
    /// found inside, because a box appeared or moved, is replaced the same way). Loose pieces bounce off boxes, and
    /// are dropped if boxes close them in; none goes over the ceiling.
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
        self.step_frags(dt, k, solids);
        let mut i = 0;
        while i < self.pieces.len() {
            let mut p = self.pieces[i];
            if solids.contains(p.x, p.y) {
                if p.loose {
                    // Thrown into a box (or boxed in by one that moved): gone.
                    self.pieces.swap_remove(i);
                } else {
                    // A box appeared (or moved, or the window resized) over it: it comes again at the top, out of view.
                    self.pieces[i] = self.spawn_late(rng, solids);
                    i += 1;
                }
                continue;
            }
            let (prev_x, prev_y) = (p.x, p.y);
            if p.loose {
                p.vy += LOOSE_GRAVITY * k;
                p.vx *= drag;
                p.x += p.vx * k;
                p.y += p.vy * k;
                if !push_out(&mut p, (prev_x, prev_y), solids) {
                    self.pieces.swap_remove(i);
                    continue;
                }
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
            let mut late = false;
            if !dead && !p.loose {
                match contact(&p, prev_y, solids) {
                    // (A flake that overlaps any box, overlapping hosts included, is always one of the other two: it is
                    // never left inside one.)
                    Contact::None => {}
                    Contact::Top { x, y } => {
                        // A full (or no) pile takes it quietly.
                        piles.deposit(x, y, EDGE_EPS, p.r, rng);
                        late = true;
                    }
                    Contact::Side { x, y, out } => {
                        self.burst(x, y, out, rng, solids);
                        late = true;
                    }
                }
                dead |= late;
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
                p = if late {
                    self.spawn_late(rng, solids)
                } else {
                    self.spawn(respread, rng, solids)
                };
            }
            self.pieces[i] = p;
            i += 1;
        }
    }

    fn step_frags(&mut self, dt: f32, k: f32, solids: &Solids) {
        self.frags.retain_mut(|f| {
            f.age_ms += dt;
            f.vy += FRAG_GRAVITY * k;
            f.x += f.vx * k;
            f.y += f.vy * k;
            f.age_ms < FRAG_LIFE_MS && !solids.contains(f.x, f.y)
        });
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
        self.frags.clear();
        self.pieces.retain(|p| p.loose);
    }
}

/// What a falling flake met this step.
enum Contact {
    None,
    /// It came down on the top (or hit the wall within the corner band below it): it lands there, at `x` of the top at `y`.
    Top {
        x: f32,
        y: f32,
    },
    /// It hit a side, below the band: it breaks, at `(x, y)` on the wall of a box, `out` (-1 or 1) being the way away.
    Side {
        x: f32,
        y: f32,
        out: f32,
    },
}

/// The first box that a falling flake (moved from `(prev_x, prev_y)`) overlaps, and how. Nothing slides: every contact
/// ends the flake, so none is ever left against a wall (or between two close ones).
fn contact(p: &Piece, prev_y: f32, solids: &Solids) -> Contact {
    for s in solids.boxes() {
        if p.y <= s.y0 || p.y >= s.y1 || p.x <= s.x0 - p.r || p.x >= s.x1 + p.r {
            continue;
        }
        let end_x = p.x.clamp(s.x0 + EDGE_EPS, s.x1 - EDGE_EPS);
        if prev_y <= s.y0 || p.y - s.y0 <= CORNER_BAND {
            return Contact::Top { x: end_x, y: s.y0 };
        }
        let left = p.x - s.x0 < s.x1 - p.x;
        return Contact::Side {
            x: if left { s.x0 } else { s.x1 },
            y: p.y,
            out: if left { -1.0 } else { 1.0 },
        };
    }
    Contact::None
}

fn inside_box(p: &Piece, s: &Solid) -> bool {
    p.x > s.x0 && p.x < s.x1 && p.y > s.y0 && p.y < s.y1
}

/// A loose piece that moved from `prev` into a box is put back out on the side it came from (up to three passes, for
/// boxes that touch or overlap), bouncing a little; one that cannot be (it started inside, or boxes close it in) is
/// dropped: `false`. It never goes over the ceiling.
fn push_out(p: &mut Piece, prev: (f32, f32), solids: &Solids) -> bool {
    if p.y < solids.ceiling() {
        p.y = solids.ceiling();
        p.vy = p.vy.abs() * 0.3;
    }
    for _ in 0..3 {
        let mut moved = false;
        for s in solids.boxes() {
            if !inside_box(p, s) {
                continue;
            }
            moved = true;
            if prev.1 <= s.y0 {
                p.y = s.y0 - HOLD;
                p.vy = -p.vy.abs() * 0.2;
            } else if prev.1 >= s.y1 {
                p.y = s.y1 + HOLD;
                p.vy = p.vy.abs() * 0.3;
            } else if prev.0 <= s.x0 {
                p.x = s.x0 - HOLD;
                p.vx = -p.vx.abs() * 0.3;
            } else if prev.0 >= s.x1 {
                p.x = s.x1 + HOLD;
                p.vx = p.vx.abs() * 0.3;
            } else {
                return false;
            }
        }
        if !moved {
            return true;
        }
    }
    !solids.contains(p.x, p.y)
}

#[cfg(test)]
mod tests;
