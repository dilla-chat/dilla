//! Short-lived sparks: smoke puffs, fireworks and their flashes, a popped heart (`ref l.315-319`). They never land and pass
//! in front of boxes.

use super::field::MAX_PIECES;

/// The drag of a spark that gives none (`ref l.318`): its sideways speed only.
const DEFAULT_DRAG: f32 = 0.985;

/// A spark: where it is and was (a trail), its speed, gravity and drag a frame, its life left and in all (ms), its
/// radius, colour (the holiday's index), whether it draws a trail or is a flash, and a holiday tag (a rocket bursts when
/// it ends).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spark {
    pub x: f32,
    pub y: f32,
    pub px: f32,
    pub py: f32,
    pub vx: f32,
    pub vy: f32,
    pub g: f32,
    /// What is left of the speed after a frame; 0 means only the sideways speed slows, by 0.985.
    pub drag: f32,
    pub life: f32,
    pub max: f32,
    pub r: f32,
    pub color: u8,
    pub trail: bool,
    pub flash: bool,
    pub tag: u8,
}

impl Spark {
    /// Its alpha: full for the first half of its life, then fading (`ref l.432`).
    pub fn alpha(&self) -> f32 {
        (self.life / (self.max * 0.5).max(1.0)).clamp(0.0, 1.0)
    }
}

/// Every spark. Allocated once.
pub struct Fx {
    list: Vec<Spark>,
    /// How many more may be added this frame (the shared budget's room, set by the layer).
    room: usize,
}

impl Default for Fx {
    fn default() -> Self {
        Self::new()
    }
}

impl Fx {
    pub fn new() -> Self {
        Self {
            list: Vec::with_capacity(MAX_PIECES),
            room: MAX_PIECES,
        }
    }

    pub fn set_room(&mut self, n: usize) {
        self.room = n;
    }

    /// Adds `s`. `false` past the room.
    pub fn push(&mut self, s: Spark) -> bool {
        if self.room == 0 || self.list.len() >= MAX_PIECES {
            return false;
        }
        self.room -= 1;
        self.list.push(s);
        true
    }

    /// One step: each spark lives `dt_ms` less and moves; one whose life is over goes into `ended` (a rocket's burst).
    pub fn step(&mut self, dt_ms: f32, k: f32, ended: &mut Vec<Spark>) {
        self.list.retain_mut(|p| {
            p.life -= dt_ms;
            if p.life <= 0.0 {
                ended.push(*p);
                return false;
            }
            p.px = p.x;
            p.py = p.y;
            p.vy += p.g * k;
            p.x += p.vx * k;
            p.y += p.vy * k;
            if p.drag > 0.0 {
                let d = p.drag.powf(k);
                p.vx *= d;
                p.vy *= d;
            } else {
                p.vx *= DEFAULT_DRAG.powf(k);
            }
            true
        });
    }

    pub fn iter(&self) -> impl Iterator<Item = &Spark> {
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
