//! Christmas's drawing: the string of lights under the top bar (`ref lights`) and the Santa hats (`ref SIT.santa`), on the
//! avatars and falling off them.

use gpui::Window;

use super::pen::{Cmd, Pen, glow, glow_reach};
use crate::screens::effects::sim::hats::{WornHat, body_look};
use crate::screens::effects::sim::holidays::World;
use crate::screens::effects::sim::holidays::christmas::{SAG, State};
use crate::screens::effects::sim::{Bit, BitKind, Body};

/// The hat (`ref SIT.santa`, drawn at `s = 1`): its own turn, the red cap, its fold, the white brim and pompom, and the
/// brim's shadow.
const HAT_TURN: f32 = -0.3;
const CAP: u32 = 0xD8283A;
const FOLD: u32 = 0xA81B2B;
const FUR: u32 = 0xFFFFFF;
const BRIM_SHADOW: u32 = 0xA0BEDC;
const BRIM_SHADOW_ALPHA: f32 = 0.35;
/// The brim: a rounded bar from `BRIM_X` across `BRIM_W`, `BRIM_H` high from `BRIM_Y`, its ends round.
const BRIM_X: f32 = -10.5;
const BRIM_Y: f32 = -2.2;
const BRIM_W: f32 = 21.0;
const BRIM_H: f32 = 5.0;
const POMPOM: (f32, f32, f32) = (13.8, -4.4, 3.0);
const SHADOW: (f32, f32, f32, f32) = (0.0, 1.4, 9.0, 1.3);
const CAP_PATH: [Cmd; 6] = [
    Cmd::Move(-9.0, 0.0),
    Cmd::Quad(-5.0, -15.0, 6.0, -15.5),
    Cmd::Quad(13.0, -14.0, 13.5, -5.0),
    Cmd::Quad(10.0, -9.0, 8.0, -8.0),
    Cmd::Quad(9.0, -3.0, 9.0, 0.0),
    Cmd::Close,
];
const FOLD_PATH: [Cmd; 6] = [
    Cmd::Move(1.0, -14.6),
    Cmd::Quad(8.0, -12.0, 8.0, -8.0),
    Cmd::Quad(9.0, -3.0, 9.0, 0.0),
    Cmd::Line(4.0, 0.0),
    Cmd::Quad(5.0, -8.0, 1.0, -14.6),
    Cmd::Close,
];
/// A worn hat turns `tilt * HAT_TILT` and wobbles `sin(t * WOBBLE_RATE + variant) * WOBBLE * wobble` (`ref l.416`).
const HAT_TILT: f32 = 0.5;
const WOBBLE_RATE: f64 = 0.02;
const WOBBLE: f32 = 0.35;

/// The wire (`ref l.442`): 1.2 px of dark grey.
const WIRE: u32 = 0x3A4450;
const WIRE_W: f32 = 1.2;
/// A bulb (`ref l.449-453`), around its cap's top: the cap, the glass teardrop, a highlight, and a glow of `GLOW_R` at
/// `GLOW_Y` below the cap of `GLOW_ALPHA * tw`.
const BULB_CAP: u32 = 0x2A3038;
const BULB_CAP_RECT: (f32, f32, f32, f32) = (-1.7, -0.5, 3.4, 3.0);
const GLASS: [Cmd; 4] = [
    Cmd::Move(-2.6, 3.0),
    Cmd::Cubic(-3.6, 6.5, -1.6, 10.5, 0.0, 11.0),
    Cmd::Cubic(1.6, 10.5, 3.6, 6.5, 2.6, 3.0),
    Cmd::Close,
];
const GLASS_ALPHA: (f32, f32) = (0.55, 0.45);
const SHINE: u32 = 0xFFFFFF;
const SHINE_ELLIPSE: (f32, f32, f32, f32, f32) = (-0.9, 5.6, 0.6, 1.6, 0.2);
const SHINE_ALPHA: f32 = 0.7;
const GLOW_R: f32 = 20.0;
const GLOW_Y: f32 = 6.0;
const GLOW_ALPHA: f32 = 0.34;
/// A bulb's own box around its cap's top (the cap and the glass, any turn), and a hat's around its anchor at `s = 1` (the
/// pompom reaches furthest, any turn): what a call's picture must not show.
const BULB_REACH: f32 = 11.0;
const HAT_REACH: f32 = 17.5;

/// The hat's shapes around (0, 0) at `s = 1`; the pen is at its anchor, turned and scaled.
fn santa(pen: &mut Pen) {
    pen.bezier_shape(&CAP_PATH, CAP, 1.0);
    pen.bezier_shape(&FOLD_PATH, FOLD, 1.0);
    let r = BRIM_H / 2.0;
    pen.rect(BRIM_X + r, BRIM_Y, BRIM_W - 2.0 * r, BRIM_H, FUR, 1.0);
    pen.circle(BRIM_X + r, BRIM_Y + r, r, FUR, 1.0);
    pen.circle(BRIM_X + BRIM_W - r, BRIM_Y + r, r, FUR, 1.0);
    pen.circle(POMPOM.0, POMPOM.1, POMPOM.2, FUR, 1.0);
    let (x, y, rx, ry) = SHADOW;
    pen.ellipse(x, y, rx, ry, 0.0, BRIM_SHADOW, BRIM_SHADOW_ALPHA);
}

/// A worn hat, as faint as its avatar.
fn hat(pen: &mut Pen, h: &WornHat, t_ms: f64) {
    let wob = ((t_ms * WOBBLE_RATE + f64::from(h.variant)).sin() as f32) * WOBBLE * h.wobble;
    let s = h.s * h.scale;
    pen.at(h.x, h.y, HAT_TURN + h.tilt * HAT_TILT + wob, s, s);
    pen.fade(h.opacity);
    santa(pen);
    pen.fade(1.0);
}

/// The layer `key`'s spot is drawn in (0 for the tree); `None` when the spot is not drawn this frame (its hat is not).
fn layer_of(world: &World, key: u64) -> Option<usize> {
    world.spots.iter().find(|s| s.key == key).map(|s| s.layer)
}

/// Whether a call's picture hides a bulb's glow centred at `(gx, gy)`: by all it paints (core and blur).
pub(super) fn glow_hidden(pen: &Pen, gx: f32, gy: f32) -> bool {
    let reach = glow_reach(GLOW_R);
    pen.hides(gx - reach, gy - reach, 2.0 * reach, 2.0 * reach)
}

fn lights(state: &State, world: &World, pen: &mut Pen, window: &mut Window) {
    pen.at(0.0, 0.0, 0.0, 1.0, 1.0);
    for s in state.spans(world) {
        let cmds = [Cmd::Move(s.x0, s.y), Cmd::Quad(s.cx, s.y + SAG, s.x1, s.y)];
        pen.stroke(&cmds, WIRE_W, WIRE, 1.0);
    }
    for b in state.bulbs(world) {
        let (sin, cos) = b.rot.sin_cos();
        let (gx, gy) = (b.x - sin * GLOW_Y, b.y + cos * GLOW_Y);
        if !glow_hidden(pen, gx, gy) {
            glow(window, gx, gy, GLOW_R, b.color, GLOW_ALPHA * b.tw);
        }
        if pen.hides(
            b.x - BULB_REACH,
            b.y - BULB_REACH,
            2.0 * BULB_REACH,
            2.0 * BULB_REACH,
        ) {
            continue;
        }
        pen.at(b.x, b.y, b.rot, 1.0, 1.0);
        let (x, y, w, h) = BULB_CAP_RECT;
        pen.rect(x, y, w, h, BULB_CAP, 1.0);
        pen.bezier_shape(&GLASS, b.color, GLASS_ALPHA.0 + GLASS_ALPHA.1 * b.tw);
        let (x, y, rx, ry, rot) = SHINE_ELLIPSE;
        pen.ellipse(x, y, rx, ry, rot, SHINE, SHINE_ALPHA * b.tw);
    }
}

/// The lights, and the hats on the tree's avatars.
pub fn paint(state: &State, world: &World, pen: &mut Pen, window: &mut Window, t_ms: f64) {
    lights(state, world, pen, window);
    for h in state.hats() {
        if layer_of(world, h.key) == Some(0) {
            hat(pen, &h, t_ms);
        }
    }
}

/// The hat on an overlay's avatar `key`, if it wears one.
pub fn paint_on(
    state: &State,
    key: u64,
    world: &World,
    pen: &mut Pen,
    _window: &mut Window,
    t_ms: f64,
) -> bool {
    if !layer_of(world, key).is_some_and(|l| l > 0) {
        return false;
    }
    let mut any = false;
    for h in state.hats().filter(|h| h.key == key) {
        hat(pen, &h, t_ms);
        any = true;
    }
    any
}

/// Christmas has no pieces of its own in the air (its snow is winter's).
pub fn bit(_pen: &mut Pen, _b: &Bit, _kind: &BitKind, _alpha: f32, _world: &World, _t_ms: f64) {}

/// A hat falling off: the pen is at its place and turn; it is drawn at the size it was worn at.
pub fn body(_state: &State, pen: &mut Pen, b: &Body, _world: &World, _t_ms: f64) {
    let (_, s) = body_look(b.item);
    let r = HAT_REACH * s;
    if pen.hides(b.x - r, b.y - r, 2.0 * r, 2.0 * r) {
        return;
    }
    pen.at(b.x, b.y, b.rot + HAT_TURN, s, s);
    santa(pen);
}

/// Christmas has no sparks.
pub fn spark_color(_color: u8) -> u32 {
    super::SPARK_DEFAULT
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The whole hat fades as one, and what is drawn after it does not.
    #[test]
    fn every_part_of_a_hat_is_as_faint_as_its_avatar() {
        let mut pen = Pen::new();
        let worn = WornHat {
            key: 1,
            x: 50.0,
            y: 50.0,
            s: 1.0,
            tilt: 0.0,
            wobble: 0.0,
            variant: 0,
            scale: 1.0,
            opacity: 0.5,
        };
        hat(&mut pen, &worn, 0.0);
        // (The shadow's 0.35 is 3 of the pen's 8 steps.)
        let faint = vec![(CAP, 0.5), (FOLD, 0.5), (FUR, 0.5), (BRIM_SHADOW, 0.1875)];
        assert_eq!(pen.inks(), faint);
        pen.circle(0.0, 0.0, 3.0, CAP, 1.0);
        assert_eq!(pen.inks()[4], (CAP, 1.0));
    }
}
