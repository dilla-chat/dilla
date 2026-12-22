//! Midsummer: the pure part of its effect. A stub until slice C7 fills it and flips `READY`.

use super::{Parts, Recipe, World};
use crate::screens::effects::sim::bits::Source;
use crate::screens::effects::sim::motion::{BitKind, Motion, shape};
use crate::screens::effects::sim::rng::EffectsRng;

/// Whether the effect has shipped: until then the day behaves as before (winter snow inside winter, nothing outside).
pub const READY: bool = false;

/// Petals 2.6 to 3.8; birch leaves 3.8 to 5.2.
const BITS: [BitKind; 2] = [
    BitKind {
        weight: 3,
        shape: shape::PETAL,
        dir: 1.0,
        size: (2.6, 3.8),
        colors: 5,
        alpha: (0.9, 1.0),
        settles: true,
        motion: Motion::Flutter,
        slow: 0.5,
        sway: 0.9,
        boxed: true,
    },
    BitKind {
        weight: 2,
        shape: shape::BIRCH,
        dir: 1.0,
        size: (3.8, 5.2),
        colors: 3,
        alpha: (0.9, 1.0),
        settles: true,
        motion: Motion::Flutter,
        slow: 0.6,
        sway: 1.2,
        boxed: true,
    },
];

/// 30 pieces: 3 in 5 petals in five colours, the rest birch leaves in three greens; they flutter and land (§7 midsommar).
pub const RECIPE: Recipe = Recipe {
    snow: 0,
    piles: false,
    up: false,
    bits: &BITS,
    bit_count: 30,
};

/// The holiday's own state (decorations, timers).
#[derive(Default)]
pub struct State;

impl State {
    pub fn new(_rng: &mut EffectsRng) -> Self {
        Self
    }

    pub fn step(
        &mut self,
        _dt_ms: f32,
        _k: f32,
        _world: &World,
        _parts: &mut Parts,
        _rng: &mut EffectsRng,
    ) {
    }

    pub fn knock(
        &mut self,
        _part: f32,
        _push: f32,
        _world: &World,
        _parts: &mut Parts,
        _rng: &mut EffectsRng,
    ) {
    }

    pub fn brush(
        &mut self,
        _at: (f32, f32),
        _push: f32,
        _world: &World,
        _parts: &mut Parts,
        _rng: &mut EffectsRng,
    ) {
    }

    /// Worn and rooted decorations follow their ledges (no timer, no randomness): none yet.
    pub fn follow(&mut self, _spots: &[crate::screens::effects::sim::spots::Spot]) {}

    pub fn moved(&mut self, _dx: f32, _dy: f32) {}

    pub fn refuses(&self, _key: u64) -> bool {
        false
    }

    pub fn moving(&self) -> bool {
        false
    }

    pub fn source(&self, _world: &World) -> Option<Source> {
        None
    }

    #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
    pub fn probe(&self, _world: &World, _out: &mut Vec<super::DecorProbe>) {}
}
