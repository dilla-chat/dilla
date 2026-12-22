//! Decorations knocked off (a hat, an egg, a pumpkin): they fall with gravity, turning, and leave below (`ref l.320`).

use super::field::MAX_PIECES;
use super::rng::EffectsRng;

/// Gravity a frame.
pub const BODY_GRAVITY: f32 = 0.2;
/// A body is gone this far below the window.
const OUT_BELOW: f32 = 40.0;
/// The throw (`ref l.231`): sideways `dir * PUSH + SCATTER`, up `LIFT`, turning `TURN` the way it goes.
const PUSH: (f32, f32) = (0.5, 1.4);
const SCATTER: f32 = 0.5;
const LIFT: (f32, f32) = (1.5, 3.4);
const TURN: (f32, f32) = (0.08, 0.2);

/// A falling decoration. `item` is the holiday's own (its look: kind, variant, size), opaque here.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Body {
    pub x: f32,
    pub y: f32,
    pub vx: f32,
    pub vy: f32,
    pub rot: f32,
    pub vr: f32,
    pub item: u32,
}

/// Every falling decoration. Allocated once.
pub struct Bodies {
    list: Vec<Body>,
    /// How many more may be thrown this frame (the shared budget's room, set by the layer).
    room: usize,
}

impl Default for Bodies {
    fn default() -> Self {
        Self::new()
    }
}

impl Bodies {
    pub fn new() -> Self {
        Self {
            list: Vec::with_capacity(MAX_PIECES),
            room: MAX_PIECES,
        }
    }

    pub fn set_room(&mut self, n: usize) {
        self.room = n;
    }

    /// Throws `item` from `(x, y)` turned `rot`, pushed the way `dir` goes. `false` past the room.
    pub fn throw(
        &mut self,
        x: f32,
        y: f32,
        rot: f32,
        dir: f32,
        item: u32,
        rng: &mut EffectsRng,
    ) -> bool {
        if self.room == 0 || self.list.len() >= MAX_PIECES {
            return false;
        }
        self.room -= 1;
        let way = if dir < 0.0 { -1.0 } else { 1.0 };
        self.list.push(Body {
            x,
            y,
            vx: dir * rng.range(PUSH.0, PUSH.1) + rng.range(-SCATTER, SCATTER),
            vy: -rng.range(LIFT.0, LIFT.1),
            rot,
            vr: way * rng.range(TURN.0, TURN.1),
            item,
        });
        true
    }

    /// One step, `k` frames long, in a window `h` high: gravity 0.2 a frame; a body below the window is gone.
    pub fn step(&mut self, k: f32, h: f32) {
        self.list.retain_mut(|b| {
            b.vy += BODY_GRAVITY * k;
            b.x += b.vx * k;
            b.y += b.vy * k;
            b.rot += b.vr * k;
            b.y <= h + OUT_BELOW
        });
    }

    pub fn iter(&self) -> impl Iterator<Item = &Body> {
        self.list.iter()
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn capacity(&self) -> usize {
        self.list.capacity()
    }

    pub fn clear(&mut self) {
        self.list.clear();
    }
}

#[cfg(test)]
mod tests;
