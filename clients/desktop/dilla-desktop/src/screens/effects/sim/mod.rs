//! The pure simulation. It has no UI-toolkit imports and reads no clock or environment: time comes in as
//! `dt_ms`, and randomness only from an `&mut EffectsRng` passed in.

pub mod field;
pub mod pile;
pub mod rng;
pub mod rules;
pub mod shake;

pub use field::{
    CORNER_BAND, FRAG_LIFE_MS, Field, Frag, MAX_DT_MS, MAX_FRAGS, MAX_PIECES, Piece, Solid, Solids,
    THROW_CAP, WINTER_FLAKES,
};
pub use pile::{COLUMN_PX, Landing, LedgeGeom, MIN_LEDGE_W, Outline, Pile, Piles, STILL_SHARE};
pub use rng::EffectsRng;

/// Which scene is drawn. Phase C adds one variant per holiday.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scene {
    Winter,
}
