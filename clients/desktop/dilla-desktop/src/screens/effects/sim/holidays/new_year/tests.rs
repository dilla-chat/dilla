use super::*;
use crate::screens::effects::season::scene_for;
use crate::screens::effects::sim::Scene;
use crate::screens::effects::sim::bits::Bits;
use crate::screens::effects::sim::bodies::Bodies;
use crate::screens::effects::sim::field::Solids;
use crate::screens::effects::sim::fx::Fx;
use crate::screens::effects::sim::lying::Lying;
use crate::screens::effects::sim::motion::Bit;
use crate::screens::effects::sim::motion::spawn_bit;
use crate::screens::effects::sim::pile::Outline;
use crate::screens::effects::sim::spots::{Role, Spot};
use jiff::civil::date;

const W: f32 = 1200.0;
const H: f32 = 800.0;
const DT: f32 = 5.0;

fn world<'a>(ended: &'a [Spark]) -> World<'a> {
    World {
        w: W,
        h: H,
        ceiling: 37.0,
        wall: 72.0,
        spots: &[],
        t_ms: 0.0,
        ended,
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

    fn parts(&mut self, room: usize) -> Parts<'_> {
        Parts {
            bits: &mut self.bits,
            fx: &mut self.fx,
            bodies: &mut self.bodies,
            room,
        }
    }
}

fn rocket_spark(x: f32, y: f32) -> Spark {
    Spark {
        x,
        y,
        px: x,
        py: y,
        tag: ROCKET_TAG,
        color: ROCKET_COLOR,
        trail: true,
        ..Spark::default()
    }
}

/// One burst, from a rocket that ended at (600, 300), with `room` left.
fn one_burst(seed: u64, room: usize) -> Vec<Spark> {
    let mut rng = EffectsRng::new(seed);
    let mut pools = Pools::new();
    let mut s = State::new(&mut rng);
    s.next_rocket_ms = 1.0e9;
    let ended = [rocket_spark(600.0, 300.0)];
    s.step(
        DT,
        DT / 16.7,
        &world(&ended),
        &mut pools.parts(room),
        &mut rng,
    );
    pools.fx.iter().copied().collect()
}

#[test]
fn new_year_is_31_december_and_1_january() {
    const { assert!(READY) };
    assert_eq!(scene_for(date(2026, 12, 30)), Some(Scene::Winter));
    assert_eq!(scene_for(date(2026, 12, 31)), Some(Scene::NewYear));
    assert_eq!(scene_for(date(2027, 1, 1)), Some(Scene::NewYear));
    assert_eq!(scene_for(date(2027, 1, 2)), Some(Scene::Winter));
    assert_eq!(RECIPE.snow, 0);
    assert!(!RECIPE.piles && RECIPE.bit_count == 54 && RECIPE.bits.len() == 2);
    assert_eq!(RECIPE.bits[0], confetti_kind(CONFETTI_COLORS));
    assert_eq!((RECIPE.bits[0].weight, RECIPE.bits[1].weight), (8, 1));
}

#[test]
fn one_in_nine_is_a_streamer() {
    let mut rng = EffectsRng::new(11);
    let streamers = (0..9000)
        .filter(|_| spawn_bit(RECIPE.bits, W, H, false, &mut rng).kind == 1)
        .count();
    let share = streamers as f32 / 9000.0;
    assert!((0.10..=0.122).contains(&share), "{share}");
}

#[test]
fn streamers_never_land() {
    let kind = RECIPE.bits[1];
    assert!(!kind.settles && !kind.boxed, "{kind:?}");
    // Falling through a whole window of boxes and ledges, one never asks to land, and never fades on a box.
    let mut rng = EffectsRng::new(3);
    let mut bits = Bits::new(W, H);
    bits.set_target(30);
    let mut solids = Solids::default();
    solids.push(crate::screens::effects::sim::field::Solid {
        x0: 0.0,
        y0: 300.0,
        x1: W,
        y1: 500.0,
    });
    let only = [kind];
    let mut asked = 0;
    for _ in 0..600 {
        bits.step(
            16.7,
            &only,
            &solids,
            None,
            |_, _, _| {
                asked += 1;
                true
            },
            &mut rng,
        );
        assert!(bits.all().iter().all(|b| b.age == 0.0), "no fade");
    }
    assert_eq!(asked, 0, "never asked to land");
}

#[test]
fn confetti_shows_its_lighter_back_when_flipped() {
    let (flat, back) = confetti_look(0.0);
    assert_eq!((flat, back), (1.0, false));
    // Edge on: a tenth of the height; past a quarter turn the back shows.
    let (edge, _) = confetti_look(std::f32::consts::FRAC_PI_2);
    assert!((edge - FLIP_MIN).abs() < 1.0e-5, "{edge}");
    assert!(!confetti_look(1.5).1);
    assert!(confetti_look(1.7).1);
    let (flipped, back) = confetti_look(std::f32::consts::PI);
    assert!(back && (flipped - 1.0).abs() < 1.0e-5);
    // A tumbling piece shows both sides over a turn.
    let sides: Vec<bool> = (0..64).map(|i| confetti_look(i as f32 * 0.1).1).collect();
    assert!(sides.contains(&true) && sides.contains(&false));
    // And a bit knows it the same way.
    let b = Bit {
        spin: std::f32::consts::PI,
        ..Bit::default()
    };
    assert_eq!(b.back_shows(), confetti_look(b.spin).1);
}

#[test]
fn a_streamer_is_17_points_and_42_px_tall() {
    let pts = streamer_points(4.0, 0.3, 1234.0);
    assert_eq!(pts.len(), 17);
    assert_eq!(pts[0].1, -8.0 * 2.6);
    assert!((pts[16].1 - 8.0 * 2.6).abs() < 1.0e-4);
    assert!((pts[16].1 - pts[0].1 - 41.6).abs() < 1.0e-3);
    assert!(pts.iter().all(|p| p.0.abs() <= 4.0));
}

#[test]
fn a_rocket_every_0_9_to_2_4_s_from_14_to_86_percent() {
    for seed in 0..8 {
        let mut rng = EffectsRng::new(seed);
        let mut pools = Pools::new();
        let mut s = State::new(&mut rng);
        let mut launches = Vec::new();
        let mut seen = 0;
        let mut t = 0.0;
        while t < 120_000.0 {
            t += DT;
            s.step(DT, DT / 16.7, &world(&[]), &mut pools.parts(900), &mut rng);
            if pools.fx.len() > seen {
                launches.push(t);
                let r = pools.fx.iter().last().copied().expect("a rocket");
                assert_eq!((r.tag, r.y), (ROCKET_TAG, H + 4.0));
                assert!((0.14 * W..=0.86 * W).contains(&r.x), "x {}", r.x);
                assert!((-9.5..=-7.5).contains(&r.vy), "vy {}", r.vy);
                assert!(r.vx.abs() <= 0.5 && r.g == 0.11 && r.trail);
                assert!((620.0..=820.0).contains(&r.life), "life {}", r.life);
            }
            seen = pools.fx.len();
        }
        assert!(
            (500.0..500.0 + DT + 0.1).contains(&launches[0]),
            "the first rocket after 500 ms: {}",
            launches[0]
        );
        assert!(launches.len() > 40, "{}", launches.len());
        for pair in launches.windows(2) {
            let gap = pair[1] - pair[0];
            assert!((900.0 - DT..=2400.0 + DT).contains(&gap), "gap {gap}");
        }
    }
}

#[test]
fn a_burst_is_a_flash_and_64_sparks_in_two_rings() {
    let mut full = 0;
    let (mut inner, mut outer) = (0.0, 0.0);
    for seed in 0..60 {
        let burst = one_burst(seed, 900);
        assert!(burst[0].flash && burst[0].r == 46.0 && burst[0].life == 260.0);
        let sparks = &burst[1..];
        assert!(sparks.len() == 64 || sparks.len() == 46, "{}", sparks.len());
        if sparks.len() != 64 {
            continue;
        }
        full += 1;
        for (i, p) in sparks.iter().enumerate() {
            let v = p.vx.hypot(p.vy);
            if i % 2 == 1 {
                assert!((3.4 - 0.01..=4.2 + 0.01).contains(&v), "outer {v}");
                outer += v;
            } else {
                assert!(
                    (3.4 * 0.62 - 0.01..=4.2 * 0.62 + 0.01).contains(&v),
                    "inner {v}"
                );
                inner += v;
            }
            assert!(p.trail && !p.flash && (p.g, p.drag) == (0.03, 0.955));
            assert!((900.0..=1300.0).contains(&p.life) && p.max == 1300.0);
            assert!((1.0..=1.7).contains(&p.r));
            assert_eq!(p.x, 600.0);
        }
        let lights = sparks.iter().filter(|p| p.color % 2 == 1).count();
        assert_eq!(
            lights,
            64usize.div_ceil(5),
            "every fifth in the light colour"
        );
    }
    assert!(full > 20, "{full}");
    let ratio = inner / outer;
    assert!((ratio - 0.62).abs() < 0.02, "the rings' ratio {ratio}");
}

#[test]
fn one_burst_in_three_is_a_willow() {
    let mut willows = 0;
    for seed in 0..3000 {
        let burst = one_burst(seed, 900);
        if burst.len() == 1 + WILLOW_SPARKS {
            willows += 1;
            let p = burst[1];
            assert_eq!((p.g, p.drag, p.max), (0.06, 0.972, 1800.0));
            assert!((900.0 * 1.4..=1300.0 * 1.4).contains(&p.life));
            assert!(
                burst[2..]
                    .iter()
                    .all(|p| p.vx.hypot(p.vy) <= 4.2 * 0.8 + 0.01)
            );
        } else {
            assert_eq!(burst.len(), 1 + SPARKS);
        }
    }
    let share = willows as f32 / 3000.0;
    assert!((0.30..=0.37).contains(&share), "{share}");
}

#[test]
fn a_burst_never_exceeds_the_budget() {
    for room in [0, 1, 2, 20, 63, 64, 65] {
        for seed in 0..10 {
            let burst = one_burst(seed, room);
            assert!(burst.len() <= room, "room {room}: {}", burst.len());
            if room >= 1 {
                assert!(burst[0].flash, "the flash goes first");
            }
        }
    }
    assert_eq!(one_burst(1, 20).len(), 20);
}

#[test]
fn a_shake_throws_lying_confetti_back_up() {
    let spot = Spot {
        key: 1,
        x: 0.0,
        top: 100.0,
        w: 200.0,
        room: 40.0,
        outline: Outline::Rounded(8.0),
        role: Role::Other,
        layer: 0,
        opacity: 1.0,
    };
    let spots = [spot];
    let mut rng = EffectsRng::new(5);
    let mut lying = Lying::new();
    let piece = Bit {
        x: 100.0,
        y: 101.0,
        r: 3.0,
        z: 1.0,
        alpha: 1.0,
        ..Bit::default()
    };
    let mut landed = 0;
    for i in 0..30 {
        let b = Bit {
            x: 20.0 + i as f32 * 5.0,
            ..piece
        };
        landed += usize::from(lying.land(&b, 99.0, &spots, |_| false, &mut rng));
    }
    assert!(landed > 5, "confetti lies on the ledge: {landed}");
    let mut out = Vec::new();
    lying.knock(1.0, 1.0, &mut rng, &mut out);
    assert_eq!(out.len(), landed, "all of it goes");
    assert!(lying.is_empty());
    assert!(out.iter().all(|b| b.loose && b.vy < 0.0), "thrown up");
}

#[test]
fn a_new_year_state_is_quiet() {
    let mut rng = EffectsRng::new(2);
    let s = State::new(&mut rng);
    assert!(!s.refuses(1) && !s.moving() && s.source(&world(&[])).is_none());
}
