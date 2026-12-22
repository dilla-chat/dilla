//! Walpurgis Night (30 Apr): the pure part of its effect. A stub until slice C6 fills it and flips `READY`.

use super::{Parts, Recipe, World};
use crate::screens::effects::sim::bits::Source;
use crate::screens::effects::sim::motion::{BitKind, Motion, shape};
use crate::screens::effects::sim::rng::EffectsRng;

/// Whether the effect has shipped: until then the day behaves as before (winter snow inside winter, nothing outside).
pub const READY: bool = false;

/// Embers r 0.9 to 2 in four warm colours, rising fast (they pass in front of boxes).
const BITS: [BitKind; 1] = [BitKind {
    weight: 1,
    shape: shape::EMBER,
    dir: -1.0,
    size: (0.9, 2.0),
    colors: 4,
    alpha: (0.8, 1.0),
    settles: false,
    motion: Motion::Rise,
    slow: 1.5,
    sway: 1.0,
    boxed: false,
}];

/// 46 embers that rise from the fire and the bottom and land nowhere (§7 valborg; the bonfire comes with the slice).
pub const RECIPE: Recipe = Recipe {
    snow: 0,
    piles: false,
    up: false,
    bits: &BITS,
    bit_count: 46,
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
