use super::*;
use crate::screens::effects::sim::bits::Bits;
use crate::screens::effects::sim::field::Solids;
use std::f32::consts::FRAC_PI_2;

const EPS: f32 = 1e-4;

fn kind(motion: Motion, dir: f32) -> BitKind {
    BitKind {
        weight: 1,
        shape: shape::PETAL,
        dir,
        size: (2.0, 2.0),
        colors: 1,
        alpha: (1.0, 1.0),
        settles: false,
        motion,
        slow: 1.0,
        sway: 1.0,
        boxed: false,
    }
}

fn bit(phase: f32, vy: f32) -> Bit {
    Bit {
        x: 100.0,
        y: 100.0,
        r: 2.0,
        z: 1.0,
        vy,
        phase,
        s: 1.0,
        rot0: 0.3,
        vs: 0.2,
        alpha: 1.0,
        ..Bit::default()
    }
}

/// With `t = 0`, `k = 1`, `s = 1`: the breeze is 0.25.
fn step(motion: Motion, phase: f32, vy: f32) -> (Bit, Bit) {
    let b = bit(phase, vy);
    let mut moved = b;
    step_bit(&mut moved, &kind(motion, vy.signum()), 0.0, 1.0);
    (b, moved)
}

#[test]
fn drift_moves_by_breeze_and_sway() {
    assert!((breeze(0.0) - 0.25).abs() < EPS);
    let (b, m) = step(Motion::Drift, 0.0, 1.0);
    assert!((m.x - b.x - 0.25).abs() < EPS, "{}", m.x - b.x);
    assert!((m.y - b.y - 1.0).abs() < EPS);
    let (b, m) = step(Motion::Drift, FRAC_PI_2, 1.0);
    assert!((m.x - b.x - (0.25 + 0.35)).abs() < EPS, "{}", m.x - b.x);
}

#[test]
fn flutter_swings_wide_and_slows_at_each_end() {
    let (b, m) = step(Motion::Flutter, 0.0, 1.0);
    assert!((m.x - b.x - 1.40).abs() < EPS, "{}", m.x - b.x);
    assert!((m.y - b.y - 1.0).abs() < EPS, "dy = vy");
    assert!((m.rot - b.rot0).abs() < EPS);
    let (b, m) = step(Motion::Flutter, FRAC_PI_2, 1.0);
    assert!((m.x - b.x - 0.15).abs() < EPS, "{}", m.x - b.x);
    assert!(
        (m.y - b.y - 0.5).abs() < EPS,
        "dy = vy / 2 at the swing's end"
    );
    assert!((m.rot - (b.rot0 + 0.85)).abs() < EPS);
}

#[test]
fn tumble_sways_and_shows_its_back() {
    let (b, m) = step(Motion::Tumble, FRAC_PI_2, 1.0);
    assert!((m.x - b.x - 0.80).abs() < EPS, "{}", m.x - b.x);
    assert!(
        (m.spin - (b.spin + b.vs)).abs() < EPS,
        "the spin grows by vs"
    );
    for spin in [0.0, 1.0, 1.6, 3.0, 4.6, 5.0] {
        let p = Bit { spin, ..b };
        assert_eq!(p.back_shows(), spin.cos() < 0.0, "{spin}");
    }
}

#[test]
fn rise_goes_up() {
    let (b, m) = step(Motion::Rise, FRAC_PI_2, -1.0);
    assert!(m.y < b.y, "up");
    assert!((m.x - b.x - 0.625).abs() < EPS, "{}", m.x - b.x);
    // Spawned risers move up too.
    let mut rng = EffectsRng::new(3);
    let k = kind(Motion::Rise, -1.0);
    let s = spawn_bit(&[k], 400.0, 300.0, false, &mut rng);
    assert!(s.vy < 0.0 && s.y > 300.0, "{s:?}");
}

#[test]
fn depth_scales_size_and_speed_not_snow() {
    let mut rng = EffectsRng::new(11);
    let k = kind(Motion::Flutter, 1.0);
    for _ in 0..1000 {
        let b = spawn_bit(&[k], 400.0, 300.0, true, &mut rng);
        assert!(b.z >= 0.72 && b.z <= 1.2, "{}", b.z);
        assert!((b.r / 2.0 - b.z).abs() < EPS, "r / size is z");
        assert!(b.s >= 0.5 && b.s <= 1.1);
        assert!(b.rot0 >= -0.5 && b.rot0 <= 0.5);
        assert!(b.vs.abs() >= 0.12 && b.vs.abs() <= 0.3);
        let v = fall_speed(2.0, 1.0, b.z, &mut rng);
        assert!((0.7992..=1.632).contains(&v), "{v}");
    }
}

fn one(b: Bit) -> Bits {
    let mut bits = Bits::new(400.0, 300.0);
    bits.set_target(1);
    assert!(bits.push(b));
    bits
}

#[test]
fn a_long_frame_moves_as_50_ms() {
    let k = [kind(Motion::Flutter, 1.0)];
    let mut rng = EffectsRng::new(1);
    let mut a = one(bit(0.4, 1.0));
    let mut b = one(bit(0.4, 1.0));
    a.step(
        100.0,
        &k,
        &Solids::default(),
        None,
        |_, _, _| false,
        &mut rng,
    );
    b.step(
        50.0,
        &k,
        &Solids::default(),
        None,
        |_, _, _| false,
        &mut rng,
    );
    assert_eq!(a.all(), b.all());
    assert_eq!(frame_k(100.0), frame_k(50.0));
    assert_eq!(frame_k(f32::NAN), (0.0, 0.0));
}

#[test]
fn a_bit_that_leaves_comes_back_on_its_far_side() {
    let mut rng = EffectsRng::new(2);
    let down = [kind(Motion::Drift, 1.0)];
    let mut bits = one(Bit {
        y: 300.0 + 41.0,
        ..bit(0.0, 1.0)
    });
    bits.step(
        16.7,
        &down,
        &Solids::default(),
        None,
        |_, _, _| false,
        &mut rng,
    );
    let b = bits.all()[0];
    assert!((-42.0..=-12.0).contains(&b.y), "back at the top: {}", b.y);
    assert!((-40.0..=440.0).contains(&b.x));
    let up = [kind(Motion::Rise, -1.0)];
    let mut bits = one(Bit {
        y: -45.0,
        ..bit(0.0, -1.0)
    });
    bits.step(
        16.7,
        &up,
        &Solids::default(),
        None,
        |_, _, _| false,
        &mut rng,
    );
    let b = bits.all()[0];
    assert!(
        (312.0..=342.0).contains(&b.y),
        "back at the bottom: {}",
        b.y
    );
    // A loose one is gone.
    let mut bits = one(Bit {
        y: 300.0 + 41.0,
        loose: true,
        ..bit(0.0, 1.0)
    });
    bits.set_target(0);
    bits.step(
        16.7,
        &down,
        &Solids::default(),
        None,
        |_, _, _| false,
        &mut rng,
    );
    assert!(bits.is_empty());
}
