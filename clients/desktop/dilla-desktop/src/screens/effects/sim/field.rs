//! Falling and loose snow pieces: spawning, drift, landing on piles, the 900 cap.

use super::pile::{Landing, Piles};
use super::rng::EffectsRng;

pub const WINTER_FLAKES: usize = 130;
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
    /// How long a loose piece has flown, ms.
    pub age: f32,
    /// The x span of the box a loose piece was lifted onto (it was thrown from inside or beside it): until it leaves the
    /// span, or `GRACE_MS` pass, that box is no obstacle to it. Empty (`gx1 <= gx0`) when it was not lifted.
    pub gx0: f32,
    pub gx1: f32,
    /// The top of that box (the grace is for that very box, not one stacked under it).
    pub gy0: f32,
}

/// How far above a box's top a pile's snow reaches, px (its tallest pile is 9).
const PILE_REACH: f32 = 14.0;

/// How long a lifted piece ignores the box it was lifted onto, ms.
pub const GRACE_MS: f32 = 600.0;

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
    /// 0.65 at the start, fading out quickly (squared) to none at the end of its life.
    pub fn alpha(&self) -> f32 {
        let left = (1.0 - self.age_ms / FRAG_LIFE_MS).max(0.0);
        FRAG_ALPHA * left * left
    }
}

/// The most fragments alive at once (they count against the piece budget). Past this a flake that hits a side is removed
/// with no burst.
pub const MAX_FRAGS: usize = 96;
/// How long a fragment lives, ms.
pub const FRAG_LIFE_MS: f32 = 300.0;
const FRAG_ALPHA: f32 = 0.65;
const FRAG_GRAVITY: f32 = 0.012;
/// What is left of a fragment's sideways speed after a frame.
const FRAG_DRAG: f32 = 0.92;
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

    /// Whether a flake of radius `r` at `(x, y)` touches a box's side or is inside it (a box inflated by `r` sideways).
    pub fn near(&self, x: f32, y: f32, r: f32) -> bool {
        self.boxes
            .iter()
            .any(|s| x > s.x0 - r && x < s.x1 + r && y > s.y0 && y < s.y1)
    }

    /// Whether a move from `(px, py)` to `(x, y)` goes into a box through its top: the new place is inside a box that the
    /// old place was above and between the sides of (not a hit on a side, and not a start inside it).
    pub fn enters_from_above(&self, px: f32, py: f32, x: f32, y: f32) -> bool {
        self.boxes.iter().any(|s| {
            x > s.x0 && x < s.x1 && y > s.y0 && y < s.y1 && px > s.x0 && px < s.x1 && py <= s.y0
        })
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
    /// The pieces of the other kinds (bits, sparks, bodies) that count against the same `MAX_PIECES` (`sim::budget`).
    others: usize,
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
/// A bottom break's fragments are centred this far under the box (their y spreads +-1.5, so none starts inside it).
const BOTTOM_BURST: f32 = 1.6;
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
            others: 0,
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
            if !solids.near(x, y, r) {
                break;
            }
            x = rng.range(lo, hi);
            y = if start {
                ceiling + rng.unit() * (self.h - ceiling).max(0.0)
            } else {
                y
            };
        }
        if solids.near(x, y, r) {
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
            age: 0.0,
            gx0: 0.0,
            gx1: 0.0,
            gy0: 0.0,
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
            if self.frags.len() >= MAX_FRAGS || self.room() == 0 {
                return;
            }
            let r = rng.range(0.4, 0.8);
            let f = Frag {
                x: x + out * (r + 0.3),
                y: y + rng.range(-1.5, 1.5),
                r,
                vx: out * rng.range(0.1, 0.3),
                vy: rng.range(0.04, 0.15),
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
    /// found inside, because a box appeared or moved, is replaced the same way). Loose pieces break on the sides and bottoms of boxes like flakes, end on a top
    /// and are dropped if boxes close them in; none goes over the ceiling.
    pub fn step_in(
        &mut self,
        dt_ms: f32,
        piles: &mut Piles,
        solids: &Solids,
        rng: &mut EffectsRng,
    ) {
        self.step_impl(dt_ms, piles, solids, rng, false);
    }

    /// [`Field::step_in`] for the thrown (loose) pieces and the fragments only: the falling flakes stay where they are
    /// and none is added. A paused window (battery saver, own media full screen) lets its piled snow fall, and nothing
    /// else moves.
    pub fn step_loose(
        &mut self,
        dt_ms: f32,
        piles: &mut Piles,
        solids: &Solids,
        rng: &mut EffectsRng,
    ) {
        self.step_impl(dt_ms, piles, solids, rng, true);
    }

    fn step_impl(
        &mut self,
        dt_ms: f32,
        piles: &mut Piles,
        solids: &Solids,
        rng: &mut EffectsRng,
        only_loose: bool,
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
        let (respread, grow_share) = if only_loose {
            (false, 0.0)
        } else {
            (
                std::mem::take(&mut self.respread),
                std::mem::take(&mut self.grow_share),
            )
        };
        let mut live = self.pieces.iter().filter(|p| !p.loose).count();
        while !only_loose && live < self.target && self.room() > 0 {
            let p = self.spawn(false, rng, solids);
            self.pieces.push(p);
            live += 1;
        }
        let drag = LOOSE_DRAG.powf(k);
        self.step_frags(dt, k, solids);
        let mut i = 0;
        while i < self.pieces.len() {
            let mut p = self.pieces[i];
            if only_loose && !p.loose {
                i += 1;
                continue;
            }
            if p.loose {
                if p.age == 0.0 && p.gx1 <= p.gx0 {
                    // Just thrown: from inside a box (or within its radius of one), it starts above it and arcs off.
                    if !lift(&mut p, solids, rng) {
                        self.pieces.swap_remove(i);
                        continue;
                    }
                } else if still_inside(&p, solids) {
                    // Boxed in by one that appeared or moved after it flew: gone.
                    self.pieces.swap_remove(i);
                    continue;
                }
                p.age += dt;
            } else if solids.contains(p.x, p.y) {
                // A box appeared (or moved, or the window resized) over it: it comes again at the top, out of view.
                self.pieces[i] = self.spawn_late(rng, solids);
                i += 1;
                continue;
            }
            let (prev_x, prev_y) = (p.x, p.y);
            if p.loose {
                p.vy += LOOSE_GRAVITY * k;
                p.vx *= drag;
                p.x += p.vx * k;
                p.y += p.vy * k;
                match push_out(&mut p, (prev_x, prev_y), solids) {
                    Pushed::Keep => {}
                    Pushed::Gone => {
                        self.pieces.swap_remove(i);
                        continue;
                    }
                    Pushed::Break { x, y, out } => {
                        // (The piece is gone first, so the break makes at most the one slot it frees when the field
                        // is full.)
                        self.pieces.swap_remove(i);
                        self.burst(x, y, out, rng, solids);
                        continue;
                    }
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
                match contact(&p, prev_x, prev_y, solids) {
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
                    // The box moved into it: it is replaced quietly.
                    Contact::Moved => late = true,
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
            f.vx *= FRAG_DRAG.powf(k);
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

    /// Adds loose pieces, never past `MAX_PIECES` (the fragments count). There is no other cap: when the layout or the view
    /// changes, all of the piled snow falls off.
    pub fn throw(&mut self, loose: &[Piece]) {
        // (The piles shed no more than `room`, so this never cuts anything off; it is only the budget's guard.)
        let room = self.room();
        self.pieces
            .extend(loose.iter().take(room).map(|p| Piece { loose: true, ..*p }));
    }

    /// How many more pieces fit in the budget: the fragments count, and so do the other kinds (`set_others`).
    pub fn room(&self) -> usize {
        MAX_PIECES.saturating_sub(self.pieces.len() + self.frags.len() + self.others)
    }

    /// How many pieces of the other kinds (bits, sparks, bodies) exist now: they share the budget.
    pub fn set_others(&mut self, n: usize) {
        self.others = n;
    }

    /// How many pieces are loose (thrown off a pile).
    pub fn loose_count(&self) -> usize {
        self.pieces.iter().filter(|p| p.loose).count()
    }

    pub fn pieces(&self) -> &[Piece] {
        &self.pieces
    }

    /// Nothing falls but what was thrown: the falling flakes and the fragments go quietly (a scene with no snow, tests).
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
    /// A box moved onto it (it was already touching one): it goes quietly.
    Moved,
}

fn overlaps(x: f32, y: f32, r: f32, s: &Solid) -> bool {
    y > s.y0 && y < s.y1 && x > s.x0 - r && x < s.x1 + r
}

/// What a falling flake (moved from `(prev_x, prev_y)`) met: every box it overlaps is looked at, and a top beats a side
/// (a flake between a low box and a tall neighbour lands on the low one). Nothing slides: every contact ends the flake, so
/// none is ever left against a wall (or between two close ones).
fn contact(p: &Piece, prev_x: f32, prev_y: f32, solids: &Solids) -> Contact {
    let mut other = Contact::None;
    for s in solids.boxes() {
        if !overlaps(p.x, p.y, p.r, s) {
            continue;
        }
        let end_x = p.x.clamp(s.x0 + EDGE_EPS, s.x1 - EDGE_EPS);
        if prev_y <= s.y0 {
            return Contact::Top { x: end_x, y: s.y0 };
        }
        let was_in = overlaps(prev_x, prev_y, p.r, s);
        if !was_in && p.y - s.y0 <= CORNER_BAND {
            // A hit within the corner band lands on that top, whatever box was met first.
            return Contact::Top { x: end_x, y: s.y0 };
        }
        if !matches!(other, Contact::None) {
            continue;
        }
        if was_in {
            other = Contact::Moved;
        } else {
            let left = p.x - s.x0 < s.x1 - p.x;
            other = Contact::Side {
                x: if left { s.x0 } else { s.x1 },
                y: p.y,
                out: if left { -1.0 } else { 1.0 },
            };
        }
    }
    other
}

fn inside_box(p: &Piece, s: &Solid) -> bool {
    p.x > s.x0 && p.x < s.x1 && p.y > s.y0 && p.y < s.y1
}

/// Whether `s` is the box the loose piece `p` was lifted onto, and it is still in its grace.
fn graced(p: &Piece, s: &Solid) -> bool {
    p.gx1 > p.gx0
        && p.age < GRACE_MS
        && p.x > p.gx0
        && p.x < p.gx1
        && (s.x0 - p.gx0).abs() < 1.0
        && (s.x1 - p.gx1).abs() < 1.0
        && (s.y0 - p.gy0).abs() < 1.0
}

/// Whether a loose piece is inside a box that is an obstacle to it.
fn still_inside(p: &Piece, solids: &Solids) -> bool {
    solids
        .boxes()
        .iter()
        .any(|s| inside_box(p, s) && !graced(p, s))
}

/// A piece thrown from inside a box (or within its radius of one) is put just above that box's top, then kicked: sideways
/// towards the nearer end of the box, a little up. It ignores that box for `GRACE_MS` (or until it leaves its span), so it
/// arcs off visibly. `false` if boxes close it in (it cannot be lifted clear in four tries).
fn lift(p: &mut Piece, solids: &Solids, rng: &mut EffectsRng) -> bool {
    for _ in 0..4 {
        let Some(s) = solids.boxes().iter().find(|s| overlaps(p.x, p.y, p.r, s)) else {
            // Thrown from a pile on a box (just above its top, within its span): it falls off that box, which is no
            // obstacle to it for its grace, so it does not end at once on the top it was sitting on.
            if p.gx1 <= p.gx0
                && let Some(s) = solids
                    .boxes()
                    .iter()
                    .find(|s| p.x > s.x0 && p.x < s.x1 && p.y <= s.y0 && p.y > s.y0 - PILE_REACH)
            {
                p.gx0 = s.x0;
                p.gx1 = s.x1;
                p.gy0 = s.y0;
            }
            return true;
        };
        let dir = if p.x - s.x0 < s.x1 - p.x { -1.0 } else { 1.0 };
        if p.x <= s.x0 || p.x >= s.x1 || s.y0 - p.r - HOLD < solids.ceiling() {
            // Within its radius of the side (not over the box), or under a top at the bar (nothing is put over the
            // ceiling): nudged out sideways, not put on the top.
            let nx = if dir < 0.0 {
                s.x0 - p.r - HOLD
            } else {
                s.x1 + p.r + HOLD
            };
            if (nx - p.x).abs() > 2.0 * p.r {
                // (Far from either end: it would jump, so it just ends.)
                return false;
            }
            p.x = nx;
            p.vx += dir * rng.range(0.8, 1.6);
            continue;
        }
        p.y = s.y0 - p.r - HOLD;
        p.vx += dir * rng.range(0.8, 1.6);
        p.vy = -rng.range(0.6, 1.4);
        p.gx0 = s.x0;
        p.gx1 = s.x1;
        p.gy0 = s.y0;
    }
    !solids.boxes().iter().any(|s| overlaps(p.x, p.y, p.r, s))
}

/// What a loose piece that moved from `prev` came to.
#[derive(Debug, PartialEq)]
enum Pushed {
    /// It is where it may be (outside every box, or in its own box's grace).
    Keep,
    /// It reached a top or a side's corner band (it ends there, quietly), started inside, or boxes close it in.
    Gone,
    /// It hit a side (below the corner band) or a bottom: it breaks there, like a flake (`out` is the way away from the
    /// box), and is gone.
    Break { x: f32, y: f32, out: f32 },
}

/// A loose piece that moved from `prev` into a box breaks on its side or bottom, like a falling flake (Jonas, 2026-12-18),
/// and one that reaches a top ends there, quietly: loose snow never lands, rests, slides or bounces on a box (except the box
/// it was lifted onto, in its grace). One that cannot be put back (it started inside, or boxes close it in) is gone. It never
/// goes over the ceiling.
fn push_out(p: &mut Piece, prev: (f32, f32), solids: &Solids) -> Pushed {
    if p.y < solids.ceiling() {
        p.y = solids.ceiling();
        p.vy = p.vy.abs() * 0.3;
    }
    for s in solids.boxes() {
        if !inside_box(p, s) || graced(p, s) {
            continue;
        }
        return if prev.1 <= s.y0 {
            Pushed::Gone
        } else if prev.1 >= s.y1 {
            Pushed::Break {
                x: p.x,
                y: s.y1 + BOTTOM_BURST,
                out: if p.x < (s.x0 + s.x1) / 2.0 { -1.0 } else { 1.0 },
            }
        } else if (prev.0 <= s.x0 || prev.0 >= s.x1) && p.y - s.y0 <= CORNER_BAND {
            // The corner lands, like a flake's: a loose piece ends there, quietly.
            Pushed::Gone
        } else if prev.0 <= s.x0 {
            Pushed::Break {
                x: s.x0 - HOLD,
                y: p.y,
                out: -1.0,
            }
        } else if prev.0 >= s.x1 {
            Pushed::Break {
                x: s.x1 + HOLD,
                y: p.y,
                out: 1.0,
            }
        } else {
            Pushed::Gone
        };
    }
    // (No box holds it now: the passes above leave it outside every one or return.)
    Pushed::Keep
}

#[cfg(test)]
mod tests;
