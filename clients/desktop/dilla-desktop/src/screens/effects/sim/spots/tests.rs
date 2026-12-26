use super::*;
use crate::screens::effects::sim::hats::{HAT_RULES, Hats};

fn spot(key: u64, w: f32, outline: Outline, role: Role) -> Spot {
    Spot {
        key,
        x: 10.0,
        top: 50.0,
        w,
        room: 6.0,
        outline,
        role,
        layer: 0,
        opacity: 1.0,
    }
}

#[test]
fn hats_sit_only_on_round_avatars_of_26_px_and_up() {
    assert!(spot(1, 30.0, Outline::Circle, Role::Avatar).wears());
    assert!(spot(1, 28.0, Outline::Circle, Role::Avatar).wears());
    assert!(spot(1, 26.0, Outline::Circle, Role::Avatar).wears());
    assert!(!spot(1, 24.0, Outline::Circle, Role::Avatar).wears());
    assert!(!spot(1, 30.0, Outline::Rounded(8.0), Role::Avatar).wears());
    assert!(!spot(1, 30.0, Outline::Circle, Role::Other).wears());
}

#[test]
fn scale_is_width_over_36() {
    assert_eq!(spot(1, 36.0, Outline::Circle, Role::Avatar).scale(), 1.0);
    assert!((spot(1, 30.0, Outline::Circle, Role::Avatar).scale() - 30.0 / 36.0).abs() < 1e-6);
    // The rim: the top of the circle, and its left end.
    let s = spot(1, 30.0, Outline::Circle, Role::Avatar);
    let (x, y) = s.rim_point(-std::f32::consts::FRAC_PI_2, 0.0);
    assert!((x - 25.0).abs() < 1e-4 && (y - 50.0).abs() < 1e-4);
    let (x, y) = s.rim_point(std::f32::consts::PI, 2.0);
    assert!((x - 8.0).abs() < 1e-4 && (y - 65.0).abs() < 1e-4);
    // The dip follows the outline: none in the middle, the radius at the end.
    assert_eq!(s.dip_at(15.0), 0.0);
    assert!((s.dip_at(0.0) - 15.0).abs() < 1e-4);
    let r = spot(1, 200.0, Outline::Rounded(8.0), Role::Other);
    assert_eq!(r.dip_at(100.0), 0.0);
    assert!((r.dip_at(0.0) - 8.0).abs() < 1e-4);
}

/// Jonas, 2026-12-22, after the first shot ("design size"): a worn item is drawn at `s = w / 36` whatever the room above
/// the avatar: a Santa hat on a 30 px message avatar at 30/36, on a 28 px member avatar at 28/36.
#[test]
fn a_worn_item_is_drawn_at_the_design_size() {
    let mut rng = EffectsRng::new(1);
    let message = spot(1, 30.0, Outline::Circle, Role::Avatar);
    let member = Spot {
        key: 2,
        w: 28.0,
        ..message
    };
    assert_eq!(message.room, 6.0, "the avatar row's own room");
    let mut hats = Hats::new(HAT_RULES);
    hats.sync(&[message, member], &mut rng);
    let mut worn: Vec<(u64, f32)> = hats.worn().map(|h| (h.key, h.s)).collect();
    worn.sort_by_key(|(k, _)| *k);
    assert_eq!(worn, vec![(1, 30.0 / 36.0), (2, 28.0 / 36.0)]);
}

fn wide(key: u64, x: f32, w: f32) -> Spot {
    Spot {
        key,
        x,
        top: 100.0,
        w,
        room: 30.0,
        outline: Outline::Rounded(8.0),
        role: Role::Other,
        layer: 0,
        opacity: 1.0,
    }
}

#[test]
fn wide_placement_keeps_28_px_apart_and_18_px_from_the_ends() {
    let spots = [wide(1, 0.0, 300.0), wide(2, 400.0, 220.0)];
    for seed in 0..500 {
        let mut rng = EffectsRng::new(seed);
        let mut taken: Vec<(u64, f32)> = Vec::new();
        for _ in 0..9 {
            if let Some(p) = place_on_wide(&spots, &taken, 28.0, 18.0, &mut rng) {
                taken.push(p);
            }
        }
        assert!(taken.len() >= 6, "seed {seed}: {}", taken.len());
        for (a, (ka, xa)) in taken.iter().enumerate() {
            let w = spots.iter().find(|s| s.key == *ka).unwrap().w;
            assert!(*xa >= 18.0 && *xa <= w - 18.0, "seed {seed}: {xa}");
            for (kb, xb) in &taken[a + 1..] {
                assert!(
                    ka != kb || (xa - xb).abs() >= 28.0,
                    "seed {seed}: {xa} {xb}"
                );
            }
        }
    }
}

#[test]
fn placement_is_weighted_by_width() {
    let spots = [wide(1, 0.0, 200.0), wide(2, 300.0, 600.0)];
    let mut rng = EffectsRng::new(4);
    let n = 4000;
    let first = (0..n)
        .filter(|_| place_on_wide(&spots, &[], 28.0, 18.0, &mut rng).unwrap().0 == 1)
        .count();
    let share = first as f32 / n as f32;
    assert!((0.2..=0.3).contains(&share), "{share}");
}

#[test]
fn only_wide_spots_are_used() {
    let spots = [
        wide(1, 0.0, 199.0),
        Spot {
            outline: Outline::Circle,
            role: Role::Avatar,
            ..wide(2, 0.0, 30.0)
        },
        wide(3, 300.0, 240.0),
    ];
    let mut rng = EffectsRng::new(5);
    for _ in 0..500 {
        assert_eq!(
            place_on_wide(&spots, &[], 28.0, 18.0, &mut rng).unwrap().0,
            3
        );
    }
    assert_eq!(place_on_wide(&spots[..2], &[], 28.0, 18.0, &mut rng), None);
}
