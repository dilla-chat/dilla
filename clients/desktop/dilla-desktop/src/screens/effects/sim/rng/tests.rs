use super::*;

#[test]
fn the_same_seed_gives_the_same_draws() {
    let mut a = EffectsRng::new(7);
    let mut b = EffectsRng::new(7);
    for _ in 0..100 {
        assert_eq!(a.next_u64(), b.next_u64());
    }
}

#[test]
fn different_seeds_differ() {
    let mut a = EffectsRng::new(7);
    let mut b = EffectsRng::new(8);
    let same = (0..100).filter(|_| a.next_u64() == b.next_u64()).count();
    assert!(same < 3);
}

#[test]
fn unit_is_in_zero_one() {
    let mut r = EffectsRng::new(7);
    let mut sum = 0.0f64;
    for _ in 0..10_000 {
        let u = r.unit();
        assert!((0.0..1.0).contains(&u), "{u}");
        sum += f64::from(u);
    }
    let mean = sum / 10_000.0;
    assert!((0.45..0.55).contains(&mean), "{mean}");
}

#[test]
fn range_chance_and_pick_stay_inside() {
    let mut r = EffectsRng::new(7);
    for _ in 0..1000 {
        let v = r.range(-3.0, 5.0);
        assert!((-3.0..5.0).contains(&v));
    }
    assert!(!r.chance(0.0));
    assert!(r.chance(1.0));
    let xs = [1, 2, 3];
    for _ in 0..100 {
        assert!(xs.contains(r.pick(&xs)));
    }
}
