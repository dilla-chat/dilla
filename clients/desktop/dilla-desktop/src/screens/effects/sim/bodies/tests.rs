use super::*;

#[test]
fn a_body_falls_with_gravity_0_2_and_leaves_below() {
    let mut rng = EffectsRng::new(1);
    let mut bodies = Bodies::new();
    assert!(bodies.throw(100.0, 50.0, 0.1, 1.0, 42, &mut rng));
    let b0 = *bodies.iter().next().unwrap();
    assert!(b0.vy < -1.4 && b0.vy > -3.5, "a kick up: {}", b0.vy);
    assert!(b0.vx > 0.0 && b0.vr > 0.0, "the way it was pushed");
    assert_eq!(b0.item, 42);
    bodies.step(1.0, 300.0);
    let b1 = *bodies.iter().next().unwrap();
    assert!((b1.vy - (b0.vy + 0.2)).abs() < 1e-6);
    assert!((b1.y - (b0.y + b1.vy)).abs() < 1e-5);
    assert!((b1.rot - (b0.rot + b0.vr)).abs() < 1e-6);
    for _ in 0..400 {
        bodies.step(1.0, 300.0);
    }
    assert!(bodies.is_empty(), "it left below");
    bodies.set_room(0);
    assert!(!bodies.throw(1.0, 1.0, 0.0, -1.0, 0, &mut rng));
}
