//! The pure simulation. It has no UI-toolkit imports and reads no clock or environment: time comes in as
//! `dt_ms`, and randomness only from an `&mut EffectsRng` passed in.

pub mod bits;
pub mod bodies;
pub mod budget;
pub mod decor;
pub mod field;
pub mod fx;
pub mod hats;
pub mod holidays;
pub mod lying;
pub mod motion;
pub mod pile;
pub mod rng;
pub mod rules;
pub mod shake;
pub mod spots;

pub use bits::{Bits, Source};
pub use bodies::{Bodies, Body};
pub use decor::{Decors, Event, Phase, Rules};
pub use field::{
    CORNER_BAND, FRAG_LIFE_MS, Field, Frag, MAX_DT_MS, MAX_FRAGS, MAX_PIECES, Piece, Solid, Solids,
    WINTER_FLAKES,
};
pub use fx::{Fx, Spark};
pub use hats::{Hats, WornHat};
pub use holidays::{DecorProbe, Extra, Parts, Recipe, World};
pub use lying::{Lie, Lying};
pub use motion::{Bit, BitKind, Motion};
pub use pile::{COLUMN_PX, Landing, LedgeGeom, MIN_LEDGE_W, Outline, Pile, Piles};
pub use rng::EffectsRng;
pub use spots::{Role, Spot};

/// Which scene is drawn: plain winter, or a holiday's own (spec §7).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scene {
    Winter,
    Lucia,
    Christmas,
    NewYear,
    Valentines,
    AprilFools,
    Easter,
    Walpurgis,
    Midsummer,
    Halloween,
    Birthday,
}

impl Scene {
    /// Every scene, in the calendar's order (`ref ORDER`).
    pub const ALL: [Scene; 11] = [
        Scene::Winter,
        Scene::Lucia,
        Scene::Christmas,
        Scene::NewYear,
        Scene::Valentines,
        Scene::AprilFools,
        Scene::Easter,
        Scene::Walpurgis,
        Scene::Midsummer,
        Scene::Halloween,
        Scene::Birthday,
    ];
}
