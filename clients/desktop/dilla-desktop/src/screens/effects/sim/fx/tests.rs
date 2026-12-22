use super::*;

#[test]
fn a_spark_lives_its_life_and_ends() {
    let mut fx = Fx::new();
    assert!(fx.push(Spark {
        x: 10.0,
        y: 10.0,
        vx: 1.0,
        vy: -2.0,
        g: 0.1,
        drag: 0.9,
        life: 100.0,
        max: 100.0,
        r: 1.0,
        tag: 3,
        ..Spark::default()
    }));
    let mut ended = Vec::new();
    fx.step(16.7, 1.0, &mut ended);
    let s = *fx.iter().next().unwrap();
    assert_eq!((s.px, s.py), (10.0, 10.0), "where it was");
    assert!((s.x - 11.0).abs() < 1e-5 && (s.y - (10.0 - 1.9)).abs() < 1e-5);
    assert!((s.vx - 0.9).abs() < 1e-5 && (s.vy - (-1.9 * 0.9)).abs() < 1e-5);
    assert_eq!(s.alpha(), 1.0, "full for its first half");
    for _ in 0..4 {
        fx.step(16.7, 1.0, &mut ended);
    }
    assert!(ended.is_empty());
    assert!(fx.iter().next().unwrap().alpha() < 0.5);
    fx.step(16.7, 1.0, &mut ended);
    assert!(fx.is_empty());
    assert_eq!(ended.len(), 1);
    assert_eq!(ended[0].tag, 3, "a rocket knows it ended");
    // Without its own drag only the sideways speed slows.
    fx.push(Spark {
        vx: 1.0,
        vy: 1.0,
        life: 50.0,
        max: 50.0,
        ..Spark::default()
    });
    fx.step(16.7, 1.0, &mut ended);
    let s = *fx.iter().next().unwrap();
    assert!((s.vx - 0.985).abs() < 1e-5 && s.vy == 1.0);
}
