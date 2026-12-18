//! Seasonal effects (spec `2026-12-18-seasonal-effects-design.md`): the temporary gate and the pure simulation.

pub mod gate;
pub mod sim;

impl gpui::Global for gate::EffectsGate {}
