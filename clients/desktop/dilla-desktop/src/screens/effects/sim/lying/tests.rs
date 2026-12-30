use super::*;
use crate::screens::effects::sim::spots::Role;

fn spot(key: u64, x: f32, w: f32, outline: Outline) -> Spot {
    Spot {
        key,
        x,
        top: 100.0,
        w,
        room: 40.0,
        outline,
        role: Role::Other,
        layer: 0,
        opacity: 1.0,
    }
}

fn wide() -> Spot {
    spot(1, 0.0, 200.0, Outline::Rounded(8.0))
}

fn piece(x: f32, y: f32, r: f32) -> Bit {
    Bit {
        x,
        y,
        r,
        z: 1.0,
        alpha: 1.0,
        kind: 0,
        color: 1,
        ..Bit::default()
    }
}

/// A piece that crosses the first spot's top line at `x` in one 2 px step.
fn cross(lying: &mut Lying, spots: &[Spot], x: f32, r: f32, rng: &mut EffectsRng) -> bool {
    let top = spots[0].top;
    lying.land(&piece(x, top + 1.0, r), top - 1.0, spots, |_| false, rng)
}

#[test]
fn a_crossing_piece_lies_down_70_percent_of_the_time() {
    let spots = [wide()];
    let mut rng = EffectsRng::new(9);
    let mut lay = 0;
    for _ in 0..10_000 {
        let mut lying = Lying::new();
        lay += usize::from(cross(&mut lying, &spots, 100.0, 2.0, &mut rng));
    }
    let share = lay as f32 / 10_000.0;
    assert!((0.68..=0.72).contains(&share), "{share}");
    // A step longer than 12 px, or one that does not cross, never lies.
    let mut lying = Lying::new();
    for _ in 0..50 {
        assert!(!lying.land(&piece(100.0, 110.0, 2.0), 97.0, &spots, |_| false, &mut rng));
        assert!(!lying.land(&piece(100.0, 98.0, 2.0), 96.0, &spots, |_| false, &mut rng));
    }
}

#[test]
fn insets_are_6_px_and_22_percent_on_a_circle() {
    let mut rng = EffectsRng::new(1);
    let spots = [wide()];
    let mut lying = Lying::new();
    for _ in 0..200 {
        assert!(!cross(&mut lying, &spots, 5.9, 1.0, &mut rng));
        assert!(!cross(&mut lying, &spots, 194.1, 1.0, &mut rng));
    }
    assert!((0..50).any(|_| cross(&mut lying, &spots, 6.5, 1.0, &mut rng)));
    // A 40 px circle: 8.8 px in from each end; its top there dips.
    let round = [spot(2, 0.0, 40.0, Outline::Circle)];
    let mut lying = Lying::new();
    let dip = round[0].dip_at(9.0);
    for _ in 0..200 {
        assert!(!lying.land(
            &piece(8.7, 100.0 + round[0].dip_at(8.7) + 1.0, 1.0),
            99.0,
            &round,
            |_| false,
            &mut rng
        ));
    }
    assert!((0..50).any(|_| lying.land(
        &piece(9.0, 100.0 + dip + 0.5, 1.0),
        99.0,
        &round,
        |_| false,
        &mut rng
    )));
}

#[test]
fn a_ledge_holds_width_over_len_times_1_1() {
    let spots = [wide()];
    let mut rng = EffectsRng::new(3);
    let mut lying = Lying::new();
    for _ in 0..2000 {
        cross(&mut lying, &spots, rng.range(10.0, 190.0), 5.0, &mut rng);
    }
    assert_eq!(lying.on(1).len(), 18);
    // A narrow one holds at least one.
    let narrow = [spot(3, 300.0, 20.0, Outline::Rounded(0.0))];
    let mut lying = Lying::new();
    for _ in 0..200 {
        cross(&mut lying, &narrow, 310.0, 9.0, &mut rng);
    }
    assert_eq!(lying.on(3).len(), 1);
}

#[test]
fn a_lying_piece_lies_flat_along_the_edge() {
    let spots = [wide()];
    let mut rng = EffectsRng::new(5);
    let mut halves = 0;
    for _ in 0..400 {
        let mut one = Lying::new();
        if cross(&mut one, &spots, 50.0, 3.0, &mut rng) {
            let l = one.on(1)[0];
            let turn = if l.rot > 1.0 {
                l.rot - std::f32::consts::PI
            } else {
                l.rot
            };
            assert!((-0.45..=0.45).contains(&turn), "{}", l.rot);
            halves += usize::from(l.rot > 1.0);
            assert_eq!((l.x, l.r, l.kind, l.color), (50.0, 3.0, 0, 1), "as itself");
            // Drawn at 58 % height, its centre a little under the top's line.
            let (x, y) = l.at(&spots[0]);
            assert_eq!(x, 50.0);
            assert!((y - (100.0 - 0.9)).abs() < 1e-4, "{y}");
            // A leaf lies a quarter turn further.
            assert!((l.angle(shape::MAPLE) - l.rot - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
            assert_eq!(l.angle(shape::CONFETTI), l.rot);
        }
    }
    assert!(
        halves > 100 && halves < 200,
        "half the time turned over: {halves}"
    );
    assert_eq!(FLAT, 0.58);
}

#[test]
fn an_avatar_that_refuses_takes_none() {
    let spots = [spot(7, 0.0, 30.0, Outline::Circle)];
    let mut rng = EffectsRng::new(2);
    let mut lying = Lying::new();
    for _ in 0..200 {
        let b = piece(15.0, 101.0, 1.0);
        assert!(!lying.land(&b, 99.0, &spots, |k| k == 7, &mut rng));
    }
    assert!(lying.on(7).is_empty());
    assert!((0..50).any(|_| lying.land(
        &piece(15.0, 101.0, 1.0),
        99.0,
        &spots,
        |_| false,
        &mut rng
    )));
}

/// §11: a loose piece never lands.
#[test]
fn a_loose_piece_never_lands() {
    let spots = [wide()];
    let mut rng = EffectsRng::new(8);
    let mut lying = Lying::new();
    for _ in 0..500 {
        let b = Bit {
            loose: true,
            ..piece(100.0, 101.0, 2.0)
        };
        assert!(!lying.land(&b, 99.0, &spots, |_| false, &mut rng));
    }
    assert!(lying.is_empty());
}

/// §11: a ledge that moves or disappears drops what it holds.
#[test]
fn a_ledge_that_moves_or_disappears_drops_what_it_holds() {
    let mut spots = vec![wide(), spot(2, 300.0, 200.0, Outline::Rounded(8.0))];
    let mut rng = EffectsRng::new(4);
    let mut lying = Lying::new();
    for _ in 0..400 {
        cross(&mut lying, &spots, rng.range(10.0, 190.0), 2.0, &mut rng);
        cross(&mut lying, &spots, rng.range(310.0, 490.0), 2.0, &mut rng);
    }
    let (one, two) = (lying.on(1).len(), lying.on(2).len());
    assert!(one > 5 && two > 5);
    let mut out = Vec::new();
    // Still: nothing falls.
    lying.sync(&spots, MAX_PIECES, false, &mut out, &mut rng);
    assert!(out.is_empty());
    // The first moves by 3 px, the second goes.
    spots[0].top += 3.0;
    spots.truncate(1);
    lying.sync(&spots, MAX_PIECES, false, &mut out, &mut rng);
    assert_eq!(out.len(), one + two);
    assert!(out.iter().all(|b| b.loose && b.vy < 0.0));
    assert!(
        lying.on(1).is_empty() && lying.on(2).is_empty(),
        "both start empty"
    );
    // A move under 0.05 px is no move; past the room the rest goes quietly.
    for _ in 0..400 {
        cross(&mut lying, &spots, rng.range(10.0, 190.0), 2.0, &mut rng);
    }
    let held = lying.on(1).len();
    spots[0].x += 0.04;
    out.clear();
    lying.sync(&spots, MAX_PIECES, false, &mut out, &mut rng);
    assert_eq!(lying.on(1).len(), held);
    spots[0].x += 1.0;
    lying.sync(&spots, 3, false, &mut out, &mut rng);
    assert_eq!(out.len(), 3);
    assert!(lying.is_empty());
}

#[test]
fn brushing_takes_80_percent_within_16_px() {
    let spots = [wide()];
    let mut rng = EffectsRng::new(6);
    let (mut near, mut taken) = (0, 0);
    for _ in 0..1000 {
        let mut lying = Lying::new();
        while lying.on(1).is_empty() {
            cross(&mut lying, &spots, 100.0, 2.0, &mut rng);
        }
        while lying.on(1).len() < 2 {
            cross(&mut lying, &spots, 150.0, 2.0, &mut rng);
        }
        let mut out = Vec::new();
        // 16 px from the first, 34 from the second, 10 px above the top.
        lying.brush(116.0, 90.0, 1.2, &mut rng, &mut out);
        near += 1;
        taken += out.len();
        assert!(
            lying.on(1).iter().any(|l| l.x == 150.0),
            "nothing past 16 px"
        );
    }
    let share = taken as f32 / near as f32;
    assert!((0.77..=0.83).contains(&share), "{share}");
    // Too far above the top: nothing.
    let mut lying = Lying::new();
    while lying.on(1).is_empty() {
        cross(&mut lying, &spots, 100.0, 2.0, &mut rng);
    }
    let mut out = Vec::new();
    for _ in 0..50 {
        lying.brush(100.0, 100.0 - 27.0, 1.2, &mut rng, &mut out);
        lying.brush(100.0, 100.0 + 23.0, 1.2, &mut rng, &mut out);
    }
    assert!(out.is_empty());
}

/// M-c: while nothing may shed (a viewer, a covering card), a moved ledge keeps what lies on it and a gone one is held,
/// as the piles are; the next sync without `hold` drops what is still gone.
#[test]
fn held_ledges_keep_what_lies_on_them() {
    let mut spots = vec![wide(), spot(2, 300.0, 200.0, Outline::Rounded(8.0))];
    let mut rng = EffectsRng::new(5);
    let mut lying = Lying::new();
    for _ in 0..400 {
        cross(&mut lying, &spots, rng.range(10.0, 190.0), 2.0, &mut rng);
        cross(&mut lying, &spots, rng.range(310.0, 490.0), 2.0, &mut rng);
    }
    let (one, two) = (lying.on(1).len(), lying.on(2).len());
    assert!(one > 5 && two > 5);
    let mut out = Vec::new();
    spots[0].top += 40.0;
    let gone = spots.pop().expect("two spots");
    lying.sync(&spots, MAX_PIECES, true, &mut out, &mut rng);
    assert!(out.is_empty(), "nothing falls");
    assert_eq!(lying.on(1).len(), one, "the moved ledge keeps its pieces");
    assert_eq!(lying.on(2).len(), two, "the gone ledge's are held");
    let (spot, _) = lying.iter().find(|(s, _)| s.key == 1).expect("ledge 1");
    assert_eq!(spot.top, spots[0].top, "they follow it");
    // Back again unmoved: nothing falls; then gone without `hold`: it drops.
    spots.push(gone);
    lying.sync(&spots, MAX_PIECES, false, &mut out, &mut rng);
    assert!(out.is_empty());
    spots.pop();
    lying.sync(&spots, MAX_PIECES, false, &mut out, &mut rng);
    assert_eq!(out.len(), two);
}

/// Review focus 5: a card that came in without moving again keeps its confetti, and the confetti comes in with it.
#[test]
fn what_lies_on_a_fading_ledge_comes_in_with_it() {
    let mut rng = EffectsRng::new(6);
    let mut lying = Lying::new();
    let faint = Spot {
        opacity: 0.2,
        ..wide()
    };
    for i in 0..30 {
        let b = piece(20.0 + i as f32 * 5.0, 101.0, 3.0);
        lying.land(&b, 99.0, &[faint], |_| false, &mut rng);
    }
    let n = lying.len();
    assert!(n > 0, "something lies there");
    for (opacity, hold) in [(0.6, true), (1.0, false)] {
        let mut out = Vec::new();
        let now = Spot { opacity, ..wide() };
        lying.sync(&[now], 100, hold, &mut out, &mut rng);
        assert_eq!(lying.iter().next().unwrap().0.opacity, opacity);
        assert!(
            out.is_empty() && lying.len() == n,
            "a fade shakes nothing off"
        );
    }
}
