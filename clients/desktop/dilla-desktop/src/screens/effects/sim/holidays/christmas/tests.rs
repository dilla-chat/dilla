use super::*;
use crate::screens::effects::season::scene_for;
use crate::screens::effects::sim::Scene;
use crate::screens::effects::sim::bits::Bits;
use crate::screens::effects::sim::bodies::Bodies;
use crate::screens::effects::sim::fx::Fx;
use crate::screens::effects::sim::pile::Outline;
use crate::screens::effects::sim::spots::{Role, Spot};
use jiff::civil::date;

const W: f32 = 1200.0;
const H: f32 = 800.0;
const CEILING: f32 = 37.0;
const WALL: f32 = 72.0;
const FRAME: f32 = 16.7;
/// Fine steps, so two times 1 ms apart fall in different steps.
const DT: f32 = 0.25;

fn avatar(key: u64, x: f32, top: f32, w: f32, room: f32) -> Spot {
    Spot {
        key,
        x,
        top,
        w,
        room,
        outline: Outline::Circle,
        role: Role::Avatar,
        layer: 0,
        opacity: 1.0,
    }
}

/// A column of `n` message avatars, 30 px, 48 px apart.
fn column(n: usize) -> Vec<Spot> {
    (0..n)
        .map(|i| avatar(i as u64 + 1, 300.0, 100.0 + 48.0 * i as f32, 30.0, 6.0))
        .collect()
}

fn world<'a>(spots: &'a [Spot], t_ms: f64) -> World<'a> {
    World {
        w: W,
        h: H,
        ceiling: CEILING,
        wall: WALL,
        spots,
        t_ms,
        ended: &[],
    }
}

/// The pools a step adds to.
struct Pools {
    bits: Bits,
    fx: Fx,
    bodies: Bodies,
}

impl Pools {
    fn new() -> Self {
        Self {
            bits: Bits::new(W, H),
            fx: Fx::new(),
            bodies: Bodies::new(),
        }
    }

    fn parts(&mut self) -> Parts<'_> {
        Parts {
            bits: &mut self.bits,
            fx: &mut self.fx,
            bodies: &mut self.bodies,
            room: 900,
        }
    }
}

fn step(s: &mut State, dt: f32, spots: &[Spot], t: f64, pools: &mut Pools, rng: &mut EffectsRng) {
    let w = world(spots, t);
    s.step(dt, dt / FRAME, &w, &mut pools.parts(), rng);
}

fn worn_keys(s: &State) -> Vec<u64> {
    let mut k: Vec<u64> = s.hats().map(|h| h.key).collect();
    k.sort();
    k
}

#[test]
fn christmas_is_24_to_26_december() {
    const { assert!(READY) };
    assert_eq!(scene_for(date(2026, 12, 23)), Some(Scene::Winter));
    for day in [24, 25, 26] {
        assert_eq!(
            scene_for(date(2026, 12, day)),
            Some(Scene::Christmas),
            "{day}"
        );
    }
    assert_eq!(scene_for(date(2026, 12, 27)), Some(Scene::Winter));
    assert_eq!(scene_for(date(2027, 12, 25)), Some(Scene::Christmas));
    assert_eq!(RECIPE.snow, 140);
    assert!(RECIPE.piles && RECIPE.bits.is_empty() && RECIPE.bit_count == 0);
}

#[test]
fn every_avatar_of_26_px_and_up_wears_a_hat() {
    let mut rng = EffectsRng::new(1);
    let mut pools = Pools::new();
    // With room enough above them, the hats are drawn at `s = w / 36`.
    let roomy = [
        avatar(1, 300.0, 100.0, 30.0, 20.0),
        avatar(2, 300.0, 160.0, 28.0, 20.0),
        avatar(3, 300.0, 220.0, 24.0, 20.0),
    ];
    let mut s = State::new(&mut rng);
    step(&mut s, FRAME, &roomy, 0.0, &mut pools, &mut rng);
    let mut hats: Vec<WornHat> = s.hats().collect();
    hats.sort_by_key(|h| h.key);
    assert_eq!(hats.len(), 2, "none on the 24 px avatar");
    assert_eq!((hats[0].key, hats[0].s), (1, 30.0 / 36.0));
    assert_eq!((hats[1].key, hats[1].s), (2, 28.0 / 36.0));
    assert!(s.refuses(1) && s.refuses(2) && !s.refuses(3));
    // In the avatar row's 6 px, at the same size (Jonas, 2026-12-22, after the first shot: "design size").
    let tight = [
        avatar(1, 300.0, 100.0, 30.0, 6.0),
        avatar(2, 300.0, 160.0, 28.0, 6.0),
    ];
    let mut s = State::new(&mut rng);
    step(&mut s, FRAME, &tight, 0.0, &mut pools, &mut rng);
    let mut sizes: Vec<(u64, f32)> = s.hats().map(|h| (h.key, h.s)).collect();
    sizes.sort_by_key(|(k, _)| *k);
    assert_eq!(sizes, vec![(1, 30.0 / 36.0), (2, 28.0 / 36.0)]);
    assert_eq!(s.hats().count(), 2);
}

/// Per hat, the time (ms after the knock) it left its avatar, over `ms` in fine steps.
fn leave_times(
    s: &mut State,
    spots: &[Spot],
    ms: f32,
    pools: &mut Pools,
    rng: &mut EffectsRng,
) -> Vec<(u64, f32)> {
    let mut out = Vec::new();
    let mut was = worn_keys(s);
    let mut t = 0.0;
    while t < ms {
        t += DT;
        step(s, DT, spots, f64::from(t), pools, rng);
        let now = worn_keys(s);
        for k in &was {
            if !now.contains(k) {
                out.push((*k, t));
            }
        }
        was = now;
    }
    out
}

#[test]
fn one_knock_sends_hats_at_distinct_times_within_60_to_620_ms() {
    let spots = column(12);
    let mut any = 0;
    for seed in 0..16 {
        let mut rng = EffectsRng::new(seed);
        let mut pools = Pools::new();
        let mut s = State::new(&mut rng);
        step(&mut s, FRAME, &spots, 0.0, &mut pools, &mut rng);
        let w = world(&spots, 0.0);
        s.knock(1.0, 1.2, &w, &mut pools.parts(), &mut rng);
        let times = leave_times(&mut s, &spots, 700.0, &mut pools, &mut rng);
        assert_eq!(times.len(), pools.bodies.len(), "each one flies as a body");
        for (k, t) in &times {
            assert!((60.0..=620.25).contains(t), "hat {k} left at {t}");
        }
        for (i, a) in times.iter().enumerate() {
            for b in &times[i + 1..] {
                assert!((a.1 - b.1).abs() >= 1.0 - DT, "{a:?} and {b:?} together");
            }
        }
        any += times.len();
    }
    assert!(any > 16, "a knock sends some: {any}");
}

#[test]
fn at_least_one_hat_stays() {
    for n in [1, 2, 3, 6] {
        let spots = column(n);
        for seed in 0..64 {
            let mut rng = EffectsRng::new(seed);
            let mut pools = Pools::new();
            let mut s = State::new(&mut rng);
            step(&mut s, FRAME, &spots, 0.0, &mut pools, &mut rng);
            let w = world(&spots, 0.0);
            // The hardest knock, and again before any is back.
            for _ in 0..4 {
                s.knock(1.0, 1.2, &w, &mut pools.parts(), &mut rng);
                for _ in 0..40 {
                    step(&mut s, FRAME, &spots, 0.0, &mut pools, &mut rng);
                }
            }
            assert!(s.hats().count() >= 1, "{n} hats, seed {seed}");
        }
    }
}

#[test]
fn a_hat_comes_back_after_2_6_to_6_2_s_with_a_new_tilt() {
    let spots = column(1);
    for seed in 0..16 {
        let mut rng = EffectsRng::new(seed);
        let mut pools = Pools::new();
        let mut s = State::new(&mut rng);
        step(&mut s, FRAME, &spots, 0.0, &mut pools, &mut rng);
        let before = s.hats().next().unwrap();
        let w = world(&spots, 0.0);
        s.brush((before.x, before.y), 1.2, &w, &mut pools.parts(), &mut rng);
        assert_eq!(s.hats().count(), 0, "brushed off");
        assert_eq!(pools.bodies.len(), 1);
        let mut t = 0.0;
        let back = loop {
            t += FRAME;
            step(&mut s, FRAME, &spots, f64::from(t), &mut pools, &mut rng);
            if let Some(h) = s.hats().next() {
                break h;
            }
            assert!(t < 6300.0, "seed {seed}: not back");
        };
        assert!((2600.0..=6200.0 + FRAME).contains(&t), "back at {t}");
        assert_ne!(back.tilt, before.tilt, "a new tilt");
        assert!(back.tilt.abs() <= 0.2);
        assert!(back.scale < 1.0, "it pops in");
    }
}

#[test]
fn brushing_knocks_off_exactly_the_hat_under_the_pointer() {
    let mut rng = EffectsRng::new(5);
    let mut pools = Pools::new();
    // Side by side and one below: three hats far enough apart.
    let spots = [
        avatar(1, 300.0, 100.0, 30.0, 6.0),
        avatar(2, 400.0, 100.0, 30.0, 6.0),
        avatar(3, 300.0, 160.0, 30.0, 6.0),
    ];
    let mut s = State::new(&mut rng);
    step(&mut s, FRAME, &spots, 0.0, &mut pools, &mut rng);
    let two = s.hats().find(|h| h.key == 2).unwrap();
    let w = world(&spots, 0.0);
    // Just outside the reach: 13 px aside, 24 px above, 8 px below.
    for (dx, dy) in [(13.0, 0.0), (-13.0, 0.0), (0.0, -24.0), (0.0, 8.0)] {
        s.brush(
            (two.x + dx, two.y + dy),
            1.2,
            &w,
            &mut pools.parts(),
            &mut rng,
        );
    }
    assert_eq!(worn_keys(&s), vec![1, 2, 3], "nothing outside the reach");
    // Above the anchor, where the cap is.
    s.brush(
        (two.x + 4.0, two.y - 12.0),
        1.2,
        &w,
        &mut pools.parts(),
        &mut rng,
    );
    assert_eq!(worn_keys(&s), vec![1, 3], "only that one");
    assert_eq!(pools.bodies.len(), 1);
}

#[test]
fn the_bright_bulbs_move_on_every_900_ms() {
    let spots: [Spot; 0] = [];
    let mut rng = EffectsRng::new(1);
    let mut pools = Pools::new();
    let mut s = State::new(&mut rng);
    step(&mut s, FRAME, &spots, 0.0, &mut pools, &mut rng);
    let brights = |t: f64| -> Vec<usize> {
        let w = world(&spots, t);
        s.bulbs(&w)
            .filter(|b| b.tw == 1.0)
            .map(|b| b.i)
            .take(4)
            .collect()
    };
    assert_eq!(brights(0.0), vec![0, 3, 6, 9]);
    assert_eq!(brights(899.0), vec![0, 3, 6, 9]);
    assert_eq!(brights(900.0), vec![2, 5, 8, 11]);
    assert_eq!(brights(1800.0), vec![1, 4, 7, 10]);
    assert_eq!(brights(2700.0), vec![0, 3, 6, 9]);
    // The others glow faintly, never as bright.
    let w = world(&spots, 450.0);
    for b in s.bulbs(&w).filter(|b| !bright(b.i, 450.0)) {
        assert!(
            (TW_BASE - TW_WAVE..=TW_BASE + TW_WAVE).contains(&b.tw),
            "{b:?}"
        );
    }
}

#[test]
fn bulbs_hang_from_the_wall_to_the_right_edge() {
    let spots: [Spot; 0] = [];
    let mut rng = EffectsRng::new(1);
    let s = State::new(&mut rng);
    let w = world(&spots, 0.0);
    let spans: Vec<Span> = s.spans(&w).collect();
    assert_eq!(spans.len(), 8);
    assert_eq!((spans[0].x0, spans[0].y), (WALL, CEILING));
    assert_eq!(spans[7].x1, W, "to the right edge");
    for p in spans.windows(2) {
        assert_eq!(p[0].x1, p[1].x0, "one wire");
    }
    let bulbs: Vec<Bulb> = s.bulbs(&w).collect();
    assert_eq!(bulbs.len(), 40);
    let first = bulbs[0];
    assert_eq!(first.x, WALL + SPAN / 6.0);
    assert!((first.y - (CEILING + 52.0 * (1.0 / 6.0) * (5.0 / 6.0))).abs() < 1e-4);
    // The middle bulb of a span is the lowest, at the wire's sag.
    assert!((bulbs[2].y - (CEILING + SAG / 2.0)).abs() < 1e-4);
    let colors: Vec<u32> = bulbs.iter().take(6).map(|b| b.color).collect();
    assert_eq!(
        colors,
        vec![BULBS[0], BULBS[1], BULBS[2], BULBS[3], BULBS[4], BULBS[0]]
    );
    // No rail: from the left edge; a window narrower than the rail: none.
    let w0 = World {
        wall: 0.0,
        ..world(&spots, 0.0)
    };
    assert_eq!(s.spans(&w0).next().unwrap().x0, 0.0);
    let narrow = World {
        w: 60.0,
        ..world(&spots, 0.0)
    };
    assert_eq!(s.bulbs(&narrow).count(), 0);
}

#[test]
fn a_bulb_within_9_px_goes_dark_for_0_9_to_2_2_s() {
    let spots: [Spot; 0] = [];
    for seed in 0..16 {
        let mut rng = EffectsRng::new(seed);
        let mut pools = Pools::new();
        let mut s = State::new(&mut rng);
        step(&mut s, FRAME, &spots, 0.0, &mut pools, &mut rng);
        let w = world(&spots, 0.0);
        let b7 = s.bulbs(&w).nth(7).unwrap();
        let hit = (b7.x, b7.y + BULB_HIT_DY);
        // 9.5 px away: nothing.
        s.brush((hit.0 + 9.5, hit.1), 1.2, &w, &mut pools.parts(), &mut rng);
        assert!(s.bulbs(&w).all(|b| b.lit), "seed {seed}");
        s.brush(
            (hit.0 + 6.0, hit.1 + 6.0),
            1.2,
            &w,
            &mut pools.parts(),
            &mut rng,
        );
        let dark: Vec<usize> = s.bulbs(&w).filter(|b| !b.lit).map(|b| b.i).collect();
        assert_eq!(dark, vec![7], "seed {seed}");
        assert_eq!(s.bulbs(&w).nth(7).unwrap().tw, TW_DARK);
        assert!(s.moving());
        let mut t = 0.0;
        while !s.bulbs(&w).nth(7).unwrap().lit {
            t += FRAME;
            step(&mut s, FRAME, &spots, 0.0, &mut pools, &mut rng);
            assert!(t < 2300.0, "seed {seed}: still dark");
        }
        assert!((900.0..=2200.0 + FRAME).contains(&t), "lit again at {t}");
    }
}

#[test]
fn a_knock_puts_some_bulbs_out_one_by_one() {
    let spots: [Spot; 0] = [];
    let mut rng = EffectsRng::new(3);
    let mut pools = Pools::new();
    let mut s = State::new(&mut rng);
    step(&mut s, FRAME, &spots, 0.0, &mut pools, &mut rng);
    let w = world(&spots, 0.0);
    s.knock(1.0, 1.2, &w, &mut pools.parts(), &mut rng);
    let mut most = 0;
    for _ in 0..40 {
        step(&mut s, FRAME, &spots, 0.0, &mut pools, &mut rng);
        most = most.max(s.bulbs(&w).filter(|b| !b.lit).count());
    }
    assert!((1..40).contains(&most), "some, not all: {most}");
    for _ in 0..120 {
        step(&mut s, FRAME, &spots, 0.0, &mut pools, &mut rng);
    }
    assert!(s.bulbs(&w).all(|b| b.lit), "all back within 2 s");
}

#[test]
fn a_shake_swings_the_wire_and_it_settles() {
    let spots: [Spot; 0] = [];
    let mut rng = EffectsRng::new(1);
    let mut pools = Pools::new();
    let mut s = State::new(&mut rng);
    step(&mut s, FRAME, &spots, 0.0, &mut pools, &mut rng);
    assert_eq!(s.swing(), 0.0);
    let w = world(&spots, 0.0);
    let rest: Vec<Bulb> = s.bulbs(&w).collect();
    s.knock(1.0, 1.2, &w, &mut pools.parts(), &mut rng);
    step(&mut s, FRAME, &spots, 0.0, &mut pools, &mut rng);
    assert!(s.swing().abs() > 0.0 && s.moving());
    for _ in 0..20 {
        step(&mut s, FRAME, &spots, 0.0, &mut pools, &mut rng);
    }
    let swung: Vec<Bulb> = s.bulbs(&w).collect();
    assert!(swung[2].x != rest[2].x, "the bulbs move with the wire");
    assert_eq!(swung[2].y, rest[2].y);
    for _ in 0..(5000.0 / FRAME) as usize {
        step(&mut s, FRAME, &spots, 0.0, &mut pools, &mut rng);
    }
    assert!(s.swing().abs() < 0.01, "settled: {}", s.swing());
    // A window move swings it the other way.
    s.moved(30.0, 0.0);
    step(&mut s, FRAME, &spots, 0.0, &mut pools, &mut rng);
    assert!(s.swing() < 0.0);
}
