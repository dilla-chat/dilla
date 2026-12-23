use super::*;
use crate::screens::effects::sim::field::Solid;
use crate::screens::effects::sim::motion::{Motion, shape};

fn kind(dir: f32, boxed: bool) -> BitKind {
    BitKind {
        weight: 1,
        shape: shape::PETAL,
        dir,
        size: (2.0, 3.0),
        colors: 2,
        alpha: (0.9, 1.0),
        settles: false,
        motion: if dir > 0.0 {
            Motion::Drift
        } else {
            Motion::Rise
        },
        slow: 1.0,
        sway: 1.0,
        boxed,
    }
}

/// A box from (100, 100) to (200, 200).
fn boxed() -> Solids {
    let mut s = Solids::default();
    s.push(Solid {
        x0: 100.0,
        y0: 100.0,
        x1: 200.0,
        y1: 200.0,
    });
    s
}

fn held(x: f32, y: f32, vy: f32) -> Bit {
    Bit {
        x,
        y,
        r: 2.0,
        z: 1.0,
        vy,
        s: 1.0,
        alpha: 1.0,
        ..Bit::default()
    }
}

#[test]
fn a_boxed_bit_that_hits_a_side_fades_in_300_ms() {
    let k = [kind(1.0, true)];
    let solids = boxed();
    let mut rng = EffectsRng::new(4);
    let mut bits = Bits::new(800.0, 600.0);
    bits.set_target(1);
    // Just left of the box's side, the breeze pushes it in.
    bits.push(held(99.9, 150.0, 1.0));
    bits.step(16.7, &k, &solids, None, |_, _, _| false, &mut rng);
    let b = bits.all()[0];
    assert!(b.age > 0.0, "it fades");
    assert!(!solids.contains(b.x, b.y), "where it was, outside the box");
    assert_eq!((b.x, b.y), (99.9, 150.0), "in place");
    let at = (b.x, b.y);
    for _ in 0..17 {
        bits.step(16.7, &k, &solids, None, |_, _, _| false, &mut rng);
        let b = bits.all()[0];
        assert_eq!((b.x, b.y), at, "it stays while it fades");
        assert!(b.fade() < 1.0 && b.fade() > 0.0);
    }
    bits.step(16.7, &k, &solids, None, |_, _, _| false, &mut rng);
    let b = bits.all()[0];
    assert!(
        b.y < 0.0 && b.age == 0.0,
        "after 300 ms it is back at the top: {b:?}"
    );
}

#[test]
fn a_riser_passes_through_boxes() {
    let k = [kind(-1.0, false)];
    let solids = boxed();
    let mut rng = EffectsRng::new(5);
    let mut bits = Bits::new(800.0, 600.0);
    bits.set_target(1);
    bits.push(held(150.0, 190.0, -1.0));
    for _ in 0..60 {
        bits.step(16.7, &k, &solids, None, |_, _, _| false, &mut rng);
        assert_eq!(bits.all()[0].age, 0.0, "never fades");
    }
    let b = bits.all()[0];
    assert!(b.y < 140.0, "it went up through the box: {}", b.y);
    // A loose piece ends when it meets a box.
    let mut bits = Bits::new(800.0, 600.0);
    bits.push(Bit {
        loose: true,
        vy: 3.0,
        ..held(150.0, 95.0, 3.0)
    });
    for _ in 0..10 {
        bits.step(16.7, &k, &solids, None, |_, _, _| false, &mut rng);
    }
    assert!(bits.is_empty(), "the loose piece ended on the box");
}

#[test]
fn the_target_count_stays_in_the_air() {
    let k = [
        BitKind {
            settles: true,
            ..kind(1.0, true)
        },
        kind(-1.0, false),
    ];
    let solids = boxed();
    let mut rng = EffectsRng::new(6);
    let mut bits = Bits::new(800.0, 600.0);
    bits.set_target(30);
    bits.fill(&k, &solids, None, &mut rng);
    assert_eq!(bits.falling(), 30);
    for i in 0..3000 {
        // Every fourth step lands one that settles.
        let mut n = 0;
        bits.set_room(MAX_PIECES);
        bits.step(
            16.7,
            &k,
            &solids,
            None,
            |_, _, _| {
                n += 1;
                n % 4 == 0
            },
            &mut rng,
        );
        assert_eq!(bits.falling(), 30, "step {i}");
    }
    // Past the room nothing new comes.
    bits.clear();
    bits.set_room(5);
    bits.step(16.7, &k, &solids, None, |_, _, _| false, &mut rng);
    assert_eq!(bits.len(), 5);
}

/// Battery saver: only the loose pieces move, the effect's time holds, and a loose piece ends below the window.
#[test]
fn a_loose_only_step_moves_the_loose_pieces_alone() {
    let k = [kind(1.0, true)];
    let solids = Solids::default();
    let mut bits = Bits::new(800.0, 600.0);
    bits.set_room(MAX_PIECES);
    assert!(bits.push(held(400.0, 300.0, 0.0)));
    assert!(bits.push(Bit {
        loose: true,
        vy: -1.0,
        ..held(500.0, 300.0, -1.0)
    }));
    let t = bits.t_ms();
    let still = bits.all()[0];
    bits.step_loose(16.7, &k, &solids);
    assert_eq!(bits.all()[0], still, "the falling piece holds still");
    assert!(bits.all()[1].y < 300.0, "the loose one flies up first");
    assert_eq!(bits.t_ms(), t, "the time holds");
    for _ in 0..600 {
        bits.step_loose(16.7, &k, &solids);
    }
    assert_eq!(bits.loose(), 0, "it left below the window");
    assert_eq!(bits.falling(), 1);
}

/// C0 minor M-a (review I2): a settling piece that falls onto a box from above lies down when `land` takes it (a new one
/// comes at the top). When `land` refuses it (a full ledge, the ends, the failed roll, no spot) it passes the box top and
/// keeps falling in front of it: it neither fades nor vanishes. One that meets a side, or does not settle, still fades.
#[test]
fn a_refused_settling_bit_falls_on_through_the_box_top() {
    let mut settling = kind(1.0, true);
    settling.settles = true;
    let solids = boxed();
    let mut rng = EffectsRng::new(6);
    // Taken: gone from the air, a new one at the top.
    let mut bits = Bits::new(800.0, 600.0);
    bits.set_target(1);
    bits.push(held(150.0, 99.9, 3.0));
    bits.step(16.7, &[settling], &solids, None, |_, _, _| true, &mut rng);
    assert!(bits.all()[0].y < 0.0, "it lay down: {:?}", bits.all()[0]);
    // Refused (a full ledge): it enters the box and keeps falling, alive, never fading.
    let mut bits = Bits::new(800.0, 600.0);
    bits.set_target(1);
    bits.push(held(150.0, 99.9, 3.0));
    for _ in 0..6 {
        bits.step(16.7, &[settling], &solids, None, |_, _, _| false, &mut rng);
        let b = bits.all()[0];
        assert_eq!(b.age, 0.0, "it never fades: {b:?}");
    }
    let b = bits.all()[0];
    assert!(b.y > 100.0 && b.y < 200.0, "falling inside the box: {b:?}");
    assert_eq!(bits.len(), 1);
    // A side hit of the same kind still fades where it was.
    let mut bits = Bits::new(800.0, 600.0);
    bits.set_target(1);
    bits.push(held(99.9, 150.0, 1.0));
    bits.step(16.7, &[settling], &solids, None, |_, _, _| false, &mut rng);
    assert!(bits.all()[0].age > 0.0, "a side hit fades");
    // A piece that does not settle fades from above too.
    let plain = kind(1.0, true);
    let mut bits = Bits::new(800.0, 600.0);
    bits.set_target(1);
    bits.push(held(150.0, 99.9, 3.0));
    bits.step(16.7, &[plain], &solids, None, |_, _, _| false, &mut rng);
    assert!(bits.all()[0].age > 0.0, "a piece that never settles fades");
}
