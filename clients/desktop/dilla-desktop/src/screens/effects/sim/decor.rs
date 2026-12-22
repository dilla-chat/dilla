//! Decorations, one by one (spec §8, "Nothing happens in unison"): every candle, flower, bulb, hat, egg, pumpkin and
//! balloon draws its own chance and delay when knocked, and returns on its own timer. Generic: a holiday keeps its items'
//! looks in a parallel list and reacts to the [`Event`]s.

use super::rng::EffectsRng;

/// Two times of one knock (or two returns) are at least this far apart, ms.
const APART_MS: f32 = 1.0;
/// Redraws of a time that is too close to another, before it is nudged on by `APART_MS`.
const REDRAWS: usize = 8;
/// A wobble decays by this a frame (`ref l.323`).
const WOBBLE_DECAY: f32 = 0.96;
/// A returning item pops in from this share of its size (`ref l.418`).
const POP_FROM: f32 = 0.3;

/// How a holiday's decorations react: the chance a knock of `part` 1 takes one, the delay range it goes after (ms), how
/// long it stays away (ms), and how long it takes to pop back in (ms).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rules {
    pub chance: f32,
    pub delay: (f32, f32),
    pub back: (f32, f32),
    pub pop_in_ms: f32,
}

/// Where an item is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    /// There.
    On,
    /// Knocked: it goes in `in_ms`, pushed `push`.
    Going { in_ms: f32, push: f32 },
    /// Gone: it comes back in `back_in_ms`.
    Off { back_in_ms: f32 },
    /// Popping back in, `age_ms` into it.
    Back { age_ms: f32 },
}

/// What happened to an item in a step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    /// Item `i` went now, pushed `push` (the holiday throws it, puts it out, sheds it).
    Gone { i: usize, push: f32 },
    /// Item `i` is back (the holiday picks its new look and place here).
    Back { i: usize },
}

/// A group of decorations: each item's phase and wobble.
pub struct Decors {
    items: Vec<(Phase, f32)>,
    rules: Rules,
    /// The items one knock chose, in the order they were drawn (reused).
    chosen: Vec<usize>,
}

impl Decors {
    /// `n` items, all there.
    pub fn new(n: usize, rules: Rules) -> Self {
        Self {
            items: vec![(Phase::On, 0.0); n],
            rules,
            chosen: Vec::with_capacity(n),
        }
    }

    /// Grows to `n` items (the new ones there) or drops the last.
    pub fn resize(&mut self, n: usize) {
        self.items.resize(n, (Phase::On, 0.0));
    }

    /// Takes item `i` out of the group (its ledge went away); the later items move down by one.
    pub fn remove(&mut self, i: usize) {
        if i < self.items.len() {
            self.items.remove(i);
        }
    }

    /// Adds an item, there.
    pub fn push(&mut self) {
        self.items.push((Phase::On, 0.0));
    }

    pub fn rules(&self) -> Rules {
        self.rules
    }

    /// A delay within `range` that is at least 1 ms from each of `others` (redrawn up to 8 times, then nudged on).
    fn apart(range: (f32, f32), others: impl Fn(f32) -> bool, rng: &mut EffectsRng) -> f32 {
        let mut t = rng.range(range.0, range.1);
        let mut tries = 0;
        while others(t) {
            if tries < REDRAWS {
                t = rng.range(range.0, range.1);
                tries += 1;
            } else {
                t += APART_MS;
            }
        }
        t
    }

    /// A knock of `part`: every item that is there wobbles, and each goes with chance `chance * part` after its own delay,
    /// no two within 1 ms. It never takes every item that is there: if all were chosen, the last drawn stays. How many go.
    pub fn knock(&mut self, part: f32, push: f32, rng: &mut EffectsRng) -> usize {
        self.chosen.clear();
        let mut there = 0;
        for i in 0..self.items.len() {
            if self.items[i].0 != Phase::On {
                continue;
            }
            there += 1;
            self.items[i].1 = 1.0;
            if !rng.chance(self.rules.chance * part) {
                continue;
            }
            let (items, chosen) = (&self.items, &self.chosen);
            let close = |t: f32| {
                chosen.iter().any(|&j| match items[j].0 {
                    Phase::Going { in_ms, .. } => (in_ms - t).abs() < APART_MS,
                    _ => false,
                })
            };
            let in_ms = Self::apart(self.rules.delay, close, rng);
            self.items[i].0 = Phase::Going { in_ms, push };
            self.chosen.push(i);
        }
        if there > 0
            && self.chosen.len() == there
            && let Some(last) = self.chosen.pop()
        {
            self.items[last].0 = Phase::On;
        }
        self.chosen.len()
    }

    /// When an item that goes now is back: within `rules.back`, at least 1 ms from every other item's return.
    fn back_in(&self, rng: &mut EffectsRng) -> f32 {
        let items = &self.items;
        let close = |t: f32| {
            items.iter().any(|(p, _)| match p {
                Phase::Off { back_in_ms } => (back_in_ms - t).abs() < APART_MS,
                _ => false,
            })
        };
        Self::apart(self.rules.back, close, rng)
    }

    /// The pointer touched item `i`: it goes now (the caller makes it go) and comes back on its own timer. `false` when it
    /// was not there.
    pub fn touch(&mut self, i: usize, _push: f32, rng: &mut EffectsRng) -> bool {
        if !matches!(
            self.items.get(i).map(|it| it.0),
            Some(Phase::On | Phase::Back { .. })
        ) {
            return false;
        }
        let back_in_ms = self.back_in(rng);
        self.items[i].0 = Phase::Off { back_in_ms };
        true
    }

    /// One step: wobbles decay, knocked items go when their delay is up ([`Event::Gone`]), gone items come back when
    /// their time is up ([`Event::Back`]) and pop in. Nothing changes without a step (a paused layer keeps every timer).
    pub fn step(&mut self, dt_ms: f32, k: f32, rng: &mut EffectsRng, out: &mut Vec<Event>) {
        let decay = WOBBLE_DECAY.powf(k);
        for i in 0..self.items.len() {
            self.items[i].1 *= decay;
            match self.items[i].0 {
                Phase::On => {}
                Phase::Going { in_ms, push } => {
                    let left = in_ms - dt_ms;
                    if left <= 0.0 {
                        let back_in_ms = self.back_in(rng);
                        self.items[i].0 = Phase::Off { back_in_ms };
                        out.push(Event::Gone { i, push });
                    } else {
                        self.items[i].0 = Phase::Going { in_ms: left, push };
                    }
                }
                Phase::Off { back_in_ms } => {
                    let left = back_in_ms - dt_ms;
                    if left <= 0.0 {
                        self.items[i].0 = Phase::Back { age_ms: 0.0 };
                        out.push(Event::Back { i });
                    } else {
                        self.items[i].0 = Phase::Off { back_in_ms: left };
                    }
                }
                Phase::Back { age_ms } => {
                    let age_ms = age_ms + dt_ms;
                    self.items[i].0 = if age_ms >= self.rules.pop_in_ms {
                        Phase::On
                    } else {
                        Phase::Back { age_ms }
                    };
                }
            }
        }
    }

    pub fn phase(&self, i: usize) -> Phase {
        self.items.get(i).map_or(Phase::On, |it| it.0)
    }

    /// Whether item `i` is shown (there, about to go, or popping in).
    pub fn shown(&self, i: usize) -> bool {
        !matches!(self.phase(i), Phase::Off { .. })
    }

    /// How much item `i` wobbles, 1 right after a knock, decaying.
    pub fn wobble(&self, i: usize) -> f32 {
        self.items.get(i).map_or(0.0, |it| it.1)
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The size item `i` is drawn at: popping in `0.3 + 0.7 * (1 - (1 - age / pop)^3)`, else 1 (0 while gone).
    pub fn pop_scale(&self, i: usize) -> f32 {
        match self.phase(i) {
            Phase::Back { age_ms } => {
                let t = (age_ms / self.rules.pop_in_ms.max(1.0)).clamp(0.0, 1.0);
                POP_FROM + (1.0 - POP_FROM) * (1.0 - (1.0 - t).powi(3))
            }
            Phase::Off { .. } => 0.0,
            _ => 1.0,
        }
    }
}

/// Of `points` (`(i, x, y)`), the nearest to `at` that `reach(dx, dy)` accepts, `dx, dy` being the point minus `at`.
pub fn nearest(
    points: impl Iterator<Item = (usize, f32, f32)>,
    at: (f32, f32),
    reach: impl Fn(f32, f32) -> bool,
) -> Option<usize> {
    points
        .filter_map(|(i, x, y)| {
            let (dx, dy) = (x - at.0, y - at.1);
            reach(dx, dy).then_some((i, dx * dx + dy * dy))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

#[cfg(test)]
mod tests;
