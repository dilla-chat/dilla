//! The holiday registry (Phase C): one module per holiday with its `RECIPE` (what falls, data only), its pure `State`
//! (decorations, lights, fire...) and `READY`. A slice fills its own module and its painter (`paint/<holiday>.rs`) and
//! flips `READY`; nothing shared changes. Until then its days behave as before: winter snow inside 1 Dec - 6 Jan, nothing
//! outside it.

use super::bits::{Bits, Source};
use super::bodies::Bodies;
use super::fx::{Fx, Spark};
use super::motion::{Bit, BitKind};
use super::rng::EffectsRng;
use super::spots::Spot;
use super::{Scene, WINTER_FLAKES};

pub mod april_fools;
pub mod birthday;
pub mod christmas;
pub mod easter;
pub mod halloween;
pub mod lucia;
pub mod midsummer;
pub mod new_year;
pub mod valentines;
pub mod walpurgis;

/// What a scene puts in the air (spec §7, `ref THEMES`): how many flakes, whether they pile, whether everything goes up
/// (April Fools'; the layer reads it from C4), the other pieces' kinds and how many of them are in the air.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Recipe {
    pub snow: usize,
    pub piles: bool,
    pub up: bool,
    pub bits: &'static [BitKind],
    pub bit_count: usize,
}

/// Plain winter: 130 flakes that pile.
pub const WINTER: Recipe = Recipe {
    snow: WINTER_FLAKES,
    piles: true,
    up: false,
    bits: &[],
    bit_count: 0,
};

/// Runs `$body` with `$s` bound to the holiday's state in `$extra` and `$m` to that holiday's module under the path
/// `$base` (`self` here, `super` in `paint/`); `$none` for no holiday.
macro_rules! by_holiday {
    ($extra:expr, $none:expr, |$s:ident, $m:ident| $($base:ident)::+ => $body:expr) => {{
        use $crate::screens::effects::sim::holidays::Extra as E;
        match $extra {
            E::None => $none,
            E::Lucia($s) => {
                #[allow(unused_imports)]
                use $($base)::+::lucia as $m;
                $body
            }
            E::Christmas($s) => {
                #[allow(unused_imports)]
                use $($base)::+::christmas as $m;
                $body
            }
            E::NewYear($s) => {
                #[allow(unused_imports)]
                use $($base)::+::new_year as $m;
                $body
            }
            E::Valentines($s) => {
                #[allow(unused_imports)]
                use $($base)::+::valentines as $m;
                $body
            }
            E::AprilFools($s) => {
                #[allow(unused_imports)]
                use $($base)::+::april_fools as $m;
                $body
            }
            E::Easter($s) => {
                #[allow(unused_imports)]
                use $($base)::+::easter as $m;
                $body
            }
            E::Walpurgis($s) => {
                #[allow(unused_imports)]
                use $($base)::+::walpurgis as $m;
                $body
            }
            E::Midsummer($s) => {
                #[allow(unused_imports)]
                use $($base)::+::midsummer as $m;
                $body
            }
            E::Halloween($s) => {
                #[allow(unused_imports)]
                use $($base)::+::halloween as $m;
                $body
            }
            E::Birthday($s) => {
                #[allow(unused_imports)]
                use $($base)::+::birthday as $m;
                $body
            }
        }
    }};
}
pub(crate) use by_holiday;

/// Whether the scene's own effect has shipped: winter always; a holiday once its slice flips `READY`.
pub fn ready(scene: Scene) -> bool {
    match scene {
        Scene::Winter => true,
        Scene::Lucia => lucia::READY,
        Scene::Christmas => christmas::READY,
        Scene::NewYear => new_year::READY,
        Scene::Valentines => valentines::READY,
        Scene::AprilFools => april_fools::READY,
        Scene::Easter => easter::READY,
        Scene::Walpurgis => walpurgis::READY,
        Scene::Midsummer => midsummer::READY,
        Scene::Halloween => halloween::READY,
        Scene::Birthday => birthday::READY,
    }
}

pub fn recipe(scene: Scene) -> &'static Recipe {
    match scene {
        Scene::Winter => &WINTER,
        Scene::Lucia => &lucia::RECIPE,
        Scene::Christmas => &christmas::RECIPE,
        Scene::NewYear => &new_year::RECIPE,
        Scene::Valentines => &valentines::RECIPE,
        Scene::AprilFools => &april_fools::RECIPE,
        Scene::Easter => &easter::RECIPE,
        Scene::Walpurgis => &walpurgis::RECIPE,
        Scene::Midsummer => &midsummer::RECIPE,
        Scene::Halloween => &halloween::RECIPE,
        Scene::Birthday => &birthday::RECIPE,
    }
}

/// Whether the piles stay when the scene changes from `from` to `to` (midnight): both pile, the same way up. Otherwise
/// every pile is thrown, as a view change does.
pub fn keeps_piles(from: Scene, to: Scene) -> bool {
    let (a, b) = (recipe(from), recipe(to));
    a.piles && b.piles && a.up == b.up
}

/// A holiday's own state (decorations, lights, the fire...), beside the snow and the bits. A holiday boxes its big parts
/// in its own `State`, so the variants stay small.
pub enum Extra {
    None,
    Lucia(lucia::State),
    Christmas(christmas::State),
    NewYear(new_year::State),
    Valentines(valentines::State),
    AprilFools(april_fools::State),
    Easter(easter::State),
    Walpurgis(walpurgis::State),
    Midsummer(midsummer::State),
    Halloween(halloween::State),
    Birthday(birthday::State),
}

/// What a holiday sees of the window this frame: its size, the top bar's bottom edge (`ceiling`, where lights, webs and
/// balloons hang), the rail's right edge (`wall`, the content's left end; 0 without a rail), the ledges, the effect's time
/// (it stands still while the layer is paused, so flickers hold), and the sparks whose life ended this step (a rocket
/// bursts).
pub struct World<'a> {
    pub w: f32,
    pub h: f32,
    pub ceiling: f32,
    pub wall: f32,
    pub spots: &'a [Spot],
    pub t_ms: f64,
    pub ended: &'a [Spark],
}

/// The pieces a holiday may add to, and the budget's `room` when it was handed them. Add through [`Parts::bit`],
/// [`Parts::spark`] and [`Parts::throw`], which keep the three together within the room.
pub struct Parts<'a> {
    pub bits: &'a mut Bits,
    pub fx: &'a mut Fx,
    pub bodies: &'a mut Bodies,
    pub room: usize,
}

impl Parts<'_> {
    /// Adds a loose piece (a shed petal, a balloon's confetti). `false` past the room.
    pub fn bit(&mut self, b: Bit) -> bool {
        self.room > 0 && self.bits.push(b) && {
            self.room -= 1;
            true
        }
    }

    /// Adds a spark. `false` past the room.
    pub fn spark(&mut self, s: Spark) -> bool {
        self.room > 0 && self.fx.push(s) && {
            self.room -= 1;
            true
        }
    }

    /// Throws a decoration off. `false` past the room.
    pub fn throw(
        &mut self,
        x: f32,
        y: f32,
        rot: f32,
        dir: f32,
        item: u32,
        rng: &mut EffectsRng,
    ) -> bool {
        self.room > 0 && self.bodies.throw(x, y, rot, dir, item, rng) && {
            self.room -= 1;
            true
        }
    }
}

/// One decoration as the `decor` probe sees it (tests): what it is, its index in its group, the ledge it is on, where it
/// is, whether it is shown and how strongly.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DecorProbe {
    pub what: &'static str,
    pub i: usize,
    pub key: u64,
    pub at: (f32, f32),
    pub on: bool,
    /// How strongly it is drawn, 0 to 1: a hat is as faint as its avatar.
    pub opacity: f32,
}

impl Extra {
    pub fn new(scene: Scene, rng: &mut EffectsRng) -> Self {
        match scene {
            Scene::Winter => Extra::None,
            Scene::Lucia => Extra::Lucia(lucia::State::new(rng)),
            Scene::Christmas => Extra::Christmas(christmas::State::new(rng)),
            Scene::NewYear => Extra::NewYear(new_year::State::new(rng)),
            Scene::Valentines => Extra::Valentines(valentines::State::new(rng)),
            Scene::AprilFools => Extra::AprilFools(april_fools::State::new(rng)),
            Scene::Easter => Extra::Easter(easter::State::new(rng)),
            Scene::Walpurgis => Extra::Walpurgis(walpurgis::State::new(rng)),
            Scene::Midsummer => Extra::Midsummer(midsummer::State::new(rng)),
            Scene::Halloween => Extra::Halloween(halloween::State::new(rng)),
            Scene::Birthday => Extra::Birthday(birthday::State::new(rng)),
        }
    }

    /// One step of `dt_ms` (`k` frames).
    pub fn step(
        &mut self,
        dt_ms: f32,
        k: f32,
        world: &World,
        parts: &mut Parts,
        rng: &mut EffectsRng,
    ) {
        by_holiday!(self, (), |s, _m| self => s.step(dt_ms, k, world, parts, rng))
    }

    /// A knock of `part`, pushed `push` (a shake, "Shake it off").
    pub fn knock(
        &mut self,
        part: f32,
        push: f32,
        world: &World,
        parts: &mut Parts,
        rng: &mut EffectsRng,
    ) {
        by_holiday!(self, (), |s, _m| self => s.knock(part, push, world, parts, rng))
    }

    /// The pointer moved to `at`, pushing `push`.
    pub fn brush(
        &mut self,
        at: (f32, f32),
        push: f32,
        world: &World,
        parts: &mut Parts,
        rng: &mut EffectsRng,
    ) {
        by_holiday!(self, (), |s, _m| self => s.brush(at, push, world, parts, rng))
    }

    /// Worn and rooted decorations follow their ledges this frame, with no timer and no randomness: the layer calls it
    /// every frame, paused or not (a scroll under battery saver moves the hats too). Each holiday's `State::follow`.
    pub fn follow(&mut self, spots: &[Spot]) {
        by_holiday!(self, (), |s, _m| self => s.follow(spots))
    }

    /// The window moved by `(dx, dy)` (lights swing, balloons lag).
    pub fn moved(&mut self, dx: f32, dy: f32) {
        by_holiday!(self, (), |s, _m| self => s.moved(dx, dy))
    }

    /// Whether the ledge with this key takes no lying piece (an avatar wearing a hat or a crown).
    pub fn refuses(&self, key: u64) -> bool {
        by_holiday!(self, false, |s, _m| self => s.refuses(key))
    }

    /// Whether it needs frames even with nothing in the air (a flicker, a hat on its way back).
    pub fn moving(&self) -> bool {
        by_holiday!(self, false, |s, _m| self => s.moving())
    }

    /// Where the rising pieces start (Walpurgis Night's embers).
    pub fn source(&self, world: &World) -> Option<Source> {
        by_holiday!(self, None, |s, _m| self => s.source(world))
    }

    /// Its decorations, for the `decor` probe (tests).
    #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
    pub fn probe(&self, world: &World, out: &mut Vec<DecorProbe>) {
        by_holiday!(self, (), |s, _m| self => s.probe(world, out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screens::effects::sim::MAX_PIECES;

    const ALL: [Scene; 11] = Scene::ALL;

    /// Review focus 1: midnight into Christmas keeps the snow, into New Year throws it.
    #[test]
    fn a_scene_change_keeps_piles_only_if_both_scenes_pile() {
        assert!(keeps_piles(Scene::Winter, Scene::Christmas));
        assert!(keeps_piles(Scene::Lucia, Scene::Winter));
        assert!(keeps_piles(Scene::Christmas, Scene::Winter));
        assert!(!keeps_piles(Scene::Christmas, Scene::NewYear));
        assert!(
            !keeps_piles(Scene::NewYear, Scene::Winter),
            "New Year has none"
        );
    }

    /// Half the budget is the most a scene keeps in the air (a shake needs the rest).
    #[test]
    fn every_recipe_fits_the_budget() {
        for scene in ALL {
            let r = recipe(scene);
            assert!(r.snow + r.bit_count <= MAX_PIECES / 2, "{scene:?}");
            assert_eq!(r.bits.is_empty(), r.bit_count == 0, "{scene:?}");
            for k in r.bits {
                assert!(k.weight > 0 && k.colors > 0, "{scene:?}");
                assert!(k.size.0 <= k.size.1 && k.alpha.0 <= k.alpha.1, "{scene:?}");
                assert!(k.dir == 1.0 || k.dir == -1.0, "{scene:?}");
                // Risers never settle, and pass in front of boxes.
                if k.dir < 0.0 {
                    assert!(!k.settles && !k.boxed, "{scene:?}");
                }
            }
        }
        assert_eq!(recipe(Scene::Winter), &WINTER);
        assert!(ready(Scene::Winter));
    }

    /// A stub holiday is inert: it refuses nothing, needs no frames and has no source.
    #[test]
    fn a_new_extra_is_quiet() {
        let mut rng = EffectsRng::new(1);
        let world = World {
            w: 800.0,
            h: 600.0,
            ceiling: 37.0,
            wall: 64.0,
            spots: &[],
            t_ms: 0.0,
            ended: &[],
        };
        for scene in ALL {
            let e = Extra::new(scene, &mut rng);
            assert_eq!(matches!(e, Extra::None), scene == Scene::Winter);
            if !ready(scene) {
                assert!(
                    !e.refuses(1) && !e.moving() && e.source(&world).is_none(),
                    "{scene:?}"
                );
            }
        }
    }
}
