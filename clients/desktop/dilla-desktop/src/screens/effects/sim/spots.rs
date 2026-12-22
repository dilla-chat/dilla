//! The ledges as the holidays see them (spec §5): where an avatar's rim is, how big it is, and the wide ledges that hold
//! eggs, pumpkins and growing flowers.

use super::pile::Outline;
use super::rng::EffectsRng;

/// "Wide": 200 px or more (§5).
pub const WIDE: f32 = 200.0;
/// Hats and crowns sit on round avatars of this size and up.
pub const WEARS_FROM: f32 = 26.0;
/// Sizes on avatars are given for a 36 px one: `s = w / 36`.
pub const AVATAR_REF: f32 = 36.0;
/// Tries at a place on a wide ledge before giving up (`ref l.219`).
const PLACE_TRIES: usize = 14;

/// What a ledge is, as far as the holidays care.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Avatar,
    Composer,
    VoicePanel,
    Other,
}

/// A ledge of this frame: its key, its top edge (`x`, `top`, `w`, the outline) in window coordinates, the free room above
/// it, what it is and the layer it is drawn in (0 in the tree; a dialog's or popover's above).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub key: u64,
    pub x: f32,
    pub top: f32,
    pub w: f32,
    /// The free room above the edge, px (an avatar reports 6).
    pub room: f32,
    pub outline: Outline,
    pub role: Role,
    pub layer: usize,
}

impl Spot {
    pub fn wide(&self) -> bool {
        self.w >= WIDE
    }

    /// Whether it wears a hat or a crown: a round avatar of 26 px or more.
    pub fn wears(&self) -> bool {
        self.role == Role::Avatar && self.outline == Outline::Circle && self.w >= WEARS_FROM
    }

    /// Sizes on it scale by this (`w / 36`).
    pub fn scale(&self) -> f32 {
        self.w / AVATAR_REF
    }

    /// The scale a worn item is drawn at (Jonas, 2026-12-22, "scale to fit"): `min(s, room / rise)`, where `rise` is how
    /// far the item reaches above a 36 px avatar's top at `s = 1`. Its top then never rises more than `room` above the rim.
    pub fn fit(&self, rise: f32) -> f32 {
        if rise <= 0.0 {
            return self.scale();
        }
        self.scale().min(self.room.max(0.0) / rise)
    }

    /// The point at `angle` (radians, 0 to the right, -π/2 up) on a circle `d` px outside the rim (inside for a negative
    /// `d`).
    pub fn rim_point(&self, angle: f32, d: f32) -> (f32, f32) {
        let r = self.w / 2.0;
        let (cx, cy) = (self.x + r, self.top + r);
        (cx + angle.cos() * (r + d), cy + angle.sin() * (r + d))
    }

    /// How far below the top the edge is at `px` from the left, inside a corner radius (`ref l.204`).
    pub fn dip_at(&self, px: f32) -> f32 {
        let r = match self.outline {
            Outline::Circle => self.w / 2.0,
            Outline::Rounded(r) => r,
        };
        let d = if px < r {
            r - px
        } else if px > self.w - r {
            px - (self.w - r)
        } else {
            0.0
        };
        if d > 0.0 {
            r - (r * r - d * d).max(0.0).sqrt()
        } else {
            0.0
        }
    }
}

/// A place on a wide spot (picked by width) at least `margin` in from its ends and `min_gap` from every place `taken` on
/// that spot (`(key, x from its left)`), as `(key, x from its left)`. `None` when there is no wide spot or no try fits.
pub fn place_on_wide(
    spots: &[Spot],
    taken: &[(u64, f32)],
    min_gap: f32,
    margin: f32,
    rng: &mut EffectsRng,
) -> Option<(u64, f32)> {
    let total: f32 = spots.iter().filter(|s| s.wide()).map(|s| s.w).sum();
    if total <= 0.0 {
        return None;
    }
    for _ in 0..PLACE_TRIES {
        let mut pick = rng.unit() * total;
        let mut chosen = None;
        for s in spots.iter().filter(|s| s.wide()) {
            chosen = Some(s);
            pick -= s.w;
            if pick < 0.0 {
                break;
            }
        }
        let s = chosen?;
        let x = rng.range(margin, (s.w - margin).max(margin));
        if taken
            .iter()
            .any(|(key, tx)| *key == s.key && (tx - x).abs() < min_gap)
        {
            continue;
        }
        return Some((s.key, x));
    }
    None
}

#[cfg(test)]
mod tests;
