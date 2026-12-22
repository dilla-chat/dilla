//! April Fools' Day's drawing. A stub (it draws nothing) until slice C4 fills it.

use gpui::Window;

use super::pen::Pen;
use crate::screens::effects::sim::holidays::World;
use crate::screens::effects::sim::holidays::april_fools::State;
use crate::screens::effects::sim::{Bit, BitKind, Body};

/// The holiday's decorations at tree level (ledge decorations, lights, webs, fire), under the pieces in the air. A
/// decoration on a spot of a layer above 0 (a dialog's) is not drawn here: [`paint_on`] draws it with its overlay.
pub fn paint(_state: &State, _world: &World, _pen: &mut Pen, _window: &mut Window, _t_ms: f64) {}

/// What sits on the overlay ledge `key` (a dialog's, a popover's), painted with that overlay. Whether anything was.
pub fn paint_on(
    _state: &State,
    _key: u64,
    _world: &World,
    _pen: &mut Pen,
    _window: &mut Window,
    _t_ms: f64,
) -> bool {
    false
}

/// One piece of `kind`, around (0, 0) with half-length `b.r`: the pen is already at its place, turned and (lying)
/// flattened. `alpha` is its own, with any fade.
pub fn bit(_pen: &mut Pen, _b: &Bit, _kind: &BitKind, _alpha: f32, _world: &World, _t_ms: f64) {}

/// A falling decoration, around (0, 0): the pen is at its place and turn.
pub fn body(_state: &State, _pen: &mut Pen, _b: &Body, _world: &World, _t_ms: f64) {}

/// The colour of a spark of palette index `color`.
pub fn spark_color(_color: u8) -> u32 {
    super::SPARK_DEFAULT
}
