//! The non-snow pieces in the air (spec §6): spawning by the holiday's recipe, the four motions, the wrap at the window's
//! edges, the box rule (For Jonas 4) and loose pieces.

use super::field::{MAX_PIECES, Solids};
use super::motion::{Bit, BitKind, SPAWN_X_MARGIN, frame_k, spawn_bit, step_bit};
use super::rng::EffectsRng;

/// A falling piece that met a box fades out where it was over this many ms, then comes back at the top.
pub const FADE_MS: f32 = 300.0;
/// A piece is out of the window this far below it, above it or beside it.
const OUT_BELOW: f32 = 40.0;
const OUT_ABOVE: f32 = 44.0;
const OUT_SIDE: f32 = 60.0;
/// Tries at a spawn spot that is not inside a box (a boxed kind).
const SPAWN_TRIES: usize = 6;
/// A riser from the source starts this far above it (`ref l.272`).
const SOURCE_LIFT: f32 = 8.0;

/// Where a share of the rising pieces start (Walpurgis Night's embers come from the fire, `ref l.272`): `share` of them at
/// `x` give or take `spread`, just above `y`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Source {
    pub x: f32,
    pub y: f32,
    pub spread: f32,
    pub share: f32,
}

/// The pieces in the air. Allocated once, at `MAX_PIECES`.
pub struct Bits {
    bits: Vec<Bit>,
    target: usize,
    /// How many more may be added this frame (the shared budget's room, set by the layer).
    room: usize,
    t_ms: f64,
    w: f32,
    h: f32,
}

impl Bits {
    pub fn new(w: f32, h: f32) -> Self {
        Self {
            bits: Vec::with_capacity(MAX_PIECES),
            target: 0,
            room: MAX_PIECES,
            t_ms: 0.0,
            w,
            h,
        }
    }

    pub fn resize(&mut self, w: f32, h: f32) {
        self.w = w;
        self.h = h;
    }

    /// How many falling (or rising) pieces are kept in the air.
    pub fn set_target(&mut self, n: usize) {
        self.target = n.min(MAX_PIECES);
    }

    pub fn target(&self) -> usize {
        self.target
    }

    /// How many pieces may still be added (the shared budget's room); every spawn and push takes one.
    pub fn set_room(&mut self, n: usize) {
        self.room = n;
    }

    /// Adds `b` (a holiday's loose piece: a shed petal, a popped balloon's confetti). `false` past the room.
    pub fn push(&mut self, b: Bit) -> bool {
        if self.room == 0 || self.bits.len() >= MAX_PIECES {
            return false;
        }
        self.room -= 1;
        self.bits.push(b);
        true
    }

    /// Takes the piece at `i` out (a heart that pops); the next step brings a new one in.
    pub fn remove(&mut self, i: usize) -> Bit {
        self.bits.swap_remove(i)
    }

    pub fn all(&self) -> &[Bit] {
        &self.bits
    }

    pub fn len(&self) -> usize {
        self.bits.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bits.is_empty()
    }

    /// The pieces that fall or rise (not loose).
    pub fn falling(&self) -> usize {
        self.bits.iter().filter(|b| !b.loose).count()
    }

    pub fn loose(&self) -> usize {
        self.bits.iter().filter(|b| b.loose).count()
    }

    pub fn capacity(&self) -> usize {
        self.bits.capacity()
    }

    /// The simulation time, ms (the motions' `t`).
    pub fn t_ms(&self) -> f64 {
        self.t_ms
    }

    pub fn clear(&mut self) {
        self.bits.clear();
    }

    /// Moves the falling pieces by exactly `(dx, dy)` (a window that moves by `m` passes `-m`).
    pub fn shift(&mut self, dx: f32, dy: f32) {
        for b in self.bits.iter_mut().filter(|b| !b.loose) {
            b.x += dx;
            b.y += dy;
        }
    }

    /// A new piece: over the height with `anywhere`, else at the top (falling, just above the ceiling) or the bottom
    /// (rising). Never left of the wall; a boxed kind never inside a box.
    fn spawn(
        &self,
        kinds: &[BitKind],
        solids: &Solids,
        source: Option<Source>,
        anywhere: bool,
        rng: &mut EffectsRng,
    ) -> Bit {
        let mut b = spawn_bit(kinds, self.w, self.h, anywhere, rng);
        let Some(kind) = kinds.get(usize::from(b.kind)) else {
            return b;
        };
        if kind.dir > 0.0 && !anywhere {
            b.y += solids.ceiling();
        }
        let lo = (-SPAWN_X_MARGIN).max(solids.wall());
        let hi = (self.w + SPAWN_X_MARGIN).max(lo + 1.0);
        if b.x < lo {
            b.x = rng.range(lo, hi);
        }
        if kind.dir < 0.0
            && let Some(src) = source
            && rng.chance(src.share)
        {
            b.x = src.x + rng.range(-src.spread, src.spread);
            b.y = if anywhere {
                src.y - rng.unit() * src.y.max(0.0)
            } else {
                src.y - SOURCE_LIFT
            };
            return b;
        }
        if kind.boxed {
            for _ in 0..SPAWN_TRIES {
                if !solids.contains(b.x, b.y) {
                    break;
                }
                b.x = rng.range(lo, hi);
                if anywhere {
                    b.y = rng.unit() * self.h;
                }
            }
        }
        b
    }

    /// Spreads new pieces over the whole height until `target` are in the air (a scene that starts).
    pub fn fill(
        &mut self,
        kinds: &[BitKind],
        solids: &Solids,
        source: Option<Source>,
        rng: &mut EffectsRng,
    ) {
        if kinds.is_empty() {
            return;
        }
        let mut live = self.falling();
        while live < self.target && self.room > 0 && self.bits.len() < MAX_PIECES {
            let b = self.spawn(kinds, solids, source, true, rng);
            self.room -= 1;
            self.bits.push(b);
            live += 1;
        }
    }

    fn out(&self, b: &Bit, dir: f32, ceiling: f32) -> bool {
        let side = b.x < -OUT_SIDE || b.x > self.w + OUT_SIDE;
        if b.loose {
            side || b.y > self.h + OUT_BELOW || b.y < ceiling - OUT_ABOVE
        } else if dir > 0.0 {
            side || b.y > self.h + OUT_BELOW
        } else {
            side || b.y < -OUT_ABOVE
        }
    }

    /// One step. New pieces come in until `target` are in the air (within the room). A settling piece asks `land`
    /// whether it lies down (it is gone from the air, and a new one comes). A piece that left the window comes back on
    /// its far side: a falling one at the top, a rising one at the bottom. A settling piece that falls onto a box from above
    /// lies down on it if `land` takes it, else passes the box top and keeps falling in front of it; any other falling boxed
    /// piece that meets a box fades out where it was over `FADE_MS`, then comes back at the top. Risers pass in front of boxes. A loose piece never lands:
    /// it ends when it meets a box or leaves the window.
    pub fn step(
        &mut self,
        dt_ms: f32,
        kinds: &[BitKind],
        solids: &Solids,
        source: Option<Source>,
        mut land: impl FnMut(&Bit, f32, &mut EffectsRng) -> bool,
        rng: &mut EffectsRng,
    ) {
        let (dt, k) = frame_k(dt_ms);
        self.t_ms += f64::from(dt);
        let t = self.t_ms;
        if kinds.is_empty() {
            self.bits.retain(|b| b.loose);
        }
        let mut live = self.falling();
        while !kinds.is_empty()
            && live < self.target
            && self.room > 0
            && self.bits.len() < MAX_PIECES
        {
            let b = self.spawn(kinds, solids, source, false, rng);
            self.room -= 1;
            self.bits.push(b);
            live += 1;
        }
        let ceiling = solids.ceiling();
        let mut i = 0;
        while i < self.bits.len() {
            let mut b = self.bits[i];
            let Some(kind) = kinds.get(usize::from(b.kind)).copied() else {
                if !b.loose {
                    live = live.saturating_sub(1);
                }
                self.bits.swap_remove(i);
                continue;
            };
            if b.loose {
                step_bit(&mut b, &kind, t, k);
                b.age += dt;
                if self.out(&b, kind.dir, ceiling) || solids.contains(b.x, b.y) {
                    self.bits.swap_remove(i);
                    continue;
                }
                self.bits[i] = b;
                i += 1;
                continue;
            }
            let gone = if b.age > 0.0 {
                // Fading where it met a box.
                b.age += dt;
                b.age >= FADE_MS
            } else {
                let (px, py) = (b.x, b.y);
                step_bit(&mut b, &kind, t, k);
                let mut gone = self.out(&b, kind.dir, ceiling);
                if !gone && kind.settles && kind.dir > 0.0 && land(&b, py, rng) {
                    gone = true;
                }
                // A settling piece that `land` refused passes a box's top (or is already inside one it passed) and keeps
                // falling in front of it; any other piece that meets a box fades where it was.
                let passes = kind.settles
                    && (solids.enters_from_above(px, py, b.x, b.y) || solids.contains(px, py));
                if !gone && kind.boxed && kind.dir > 0.0 && !passes && solids.contains(b.x, b.y) {
                    b.x = px;
                    b.y = py;
                    b.age = f32::MIN_POSITIVE;
                }
                gone
            };
            if gone {
                if live > self.target {
                    live -= 1;
                    self.bits.swap_remove(i);
                    continue;
                }
                b = self.spawn(kinds, solids, source, false, rng);
            }
            self.bits[i] = b;
            i += 1;
        }
    }

    /// One step of the loose pieces only (battery saver, own media full screen: what fell off a moved ledge keeps falling
    /// while everything else holds still). The effect's time does not move. A loose piece ends as in [`Bits::step`].
    pub fn step_loose(&mut self, dt_ms: f32, kinds: &[BitKind], solids: &Solids) {
        let (dt, k) = frame_k(dt_ms);
        let t = self.t_ms;
        let ceiling = solids.ceiling();
        let mut i = 0;
        while i < self.bits.len() {
            let mut b = self.bits[i];
            if !b.loose {
                i += 1;
                continue;
            }
            let Some(kind) = kinds.get(usize::from(b.kind)).copied() else {
                self.bits.swap_remove(i);
                continue;
            };
            step_bit(&mut b, &kind, t, k);
            b.age += dt;
            if self.out(&b, kind.dir, ceiling) || solids.contains(b.x, b.y) {
                self.bits.swap_remove(i);
                continue;
            }
            self.bits[i] = b;
            i += 1;
        }
    }

    /// Every piece in the air for which `ended` holds comes back as a new one (an ember that burnt out near the top).
    pub fn recycle(
        &mut self,
        kinds: &[BitKind],
        solids: &Solids,
        source: Option<Source>,
        rng: &mut EffectsRng,
        ended: impl Fn(&Bit) -> bool,
    ) {
        for i in 0..self.bits.len() {
            let b = self.bits[i];
            if !b.loose && ended(&b) {
                self.bits[i] = self.spawn(kinds, solids, source, false, rng);
            }
        }
    }
}

#[cfg(test)]
mod tests;
