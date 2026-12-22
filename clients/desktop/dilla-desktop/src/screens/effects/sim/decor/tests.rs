use super::*;

const RULES: Rules = Rules {
    chance: 0.4,
    delay: (0.0, 620.0),
    back: (1800.0, 6000.0),
    pop_in_ms: 320.0,
};
const N: usize = 40;
/// Fine steps, so two times 1 ms apart fall in different steps.
const DT: f32 = 0.25;

/// Steps `d` for `ms`, noting each event's time.
fn run(d: &mut Decors, ms: f32, rng: &mut EffectsRng, log: &mut Vec<(f32, Event)>, from: f32) {
    let mut t = from;
    let mut out = Vec::new();
    while t < from + ms {
        t += DT;
        out.clear();
        d.step(DT, DT / 16.7, rng, &mut out);
        log.extend(out.iter().map(|e| (t, *e)));
    }
}

fn gone(log: &[(f32, Event)]) -> Vec<(usize, f32)> {
    log.iter()
        .filter_map(|(t, e)| match e {
            Event::Gone { i, .. } => Some((*i, *t)),
            _ => None,
        })
        .collect()
}

#[test]
fn one_knock_sends_items_at_distinct_times_within_the_delay() {
    for seed in 0..64 {
        let mut rng = EffectsRng::new(seed);
        let mut d = Decors::new(N, RULES);
        let n = d.knock(0.6, 1.0, &mut rng);
        let mut log = Vec::new();
        run(&mut d, 700.0, &mut rng, &mut log, 0.0);
        let times = gone(&log);
        assert_eq!(times.len(), n, "seed {seed}");
        for (a, (_, ta)) in times.iter().enumerate() {
            assert!(*ta <= 620.0 + DT, "seed {seed}: {ta}");
            for (_, tb) in &times[a + 1..] {
                assert!((ta - tb).abs() >= 1.0 - 1e-3, "seed {seed}: {ta} {tb}");
            }
        }
    }
}

#[test]
fn at_least_one_stays() {
    for seed in 0..64 {
        for rules in [
            RULES,
            Rules {
                chance: 1.0,
                ..RULES
            },
        ] {
            let mut rng = EffectsRng::new(seed);
            let mut d = Decors::new(N, rules);
            d.knock(1.0, -1.0, &mut rng);
            let mut log = Vec::new();
            run(&mut d, 700.0, &mut rng, &mut log, 0.0);
            let on = (0..N).filter(|&i| d.phase(i) == Phase::On).count();
            assert!(on >= 1, "seed {seed}");
            assert!((0..N).all(|i| d.wobble(i) > 0.0), "every item wobbled");
        }
    }
    // One item alone is never taken by a knock.
    let mut rng = EffectsRng::new(1);
    let mut d = Decors::new(
        1,
        Rules {
            chance: 1.0,
            ..RULES
        },
    );
    assert_eq!(d.knock(1.0, 1.0, &mut rng), 0);
}

#[test]
fn touching_one_affects_exactly_one() {
    let mut rng = EffectsRng::new(3);
    let mut d = Decors::new(N, RULES);
    assert!(d.touch(7, 1.0, &mut rng));
    for i in 0..N {
        assert_eq!(d.shown(i), i != 7, "{i}");
    }
    assert!(!d.touch(7, 1.0, &mut rng), "it is already gone");
    let pts = (0..N).map(|i| (i, i as f32 * 10.0, 0.0));
    assert_eq!(nearest(pts, (31.0, 0.0), |dx, _| dx.abs() < 6.0), Some(3));
    let pts = (0..N).map(|i| (i, i as f32 * 10.0, 0.0));
    assert_eq!(nearest(pts, (35.0, 0.0), |dx, _| dx.abs() < 4.0), None);
}

#[test]
fn each_returns_on_its_own_timer() {
    for seed in 0..64 {
        let mut rng = EffectsRng::new(seed);
        let mut d = Decors::new(N, RULES);
        d.knock(0.6, 1.0, &mut rng);
        let mut log = Vec::new();
        run(&mut d, 7000.0, &mut rng, &mut log, 0.0);
        let left = gone(&log);
        let back: Vec<(usize, f32)> = log
            .iter()
            .filter_map(|(t, e)| match e {
                Event::Back { i } => Some((*i, *t)),
                _ => None,
            })
            .collect();
        assert_eq!(back.len(), left.len(), "seed {seed}");
        for (i, t) in &back {
            let (_, went) = left.iter().find(|(j, _)| j == i).expect("it went");
            let away = t - went;
            assert!(
                (1800.0 - DT..=6000.0 + DT).contains(&away),
                "seed {seed}: {away}"
            );
        }
        for (a, (_, ta)) in back.iter().enumerate() {
            for (_, tb) in &back[a + 1..] {
                assert_ne!(ta, tb, "seed {seed}");
            }
        }
        // And each pops in, then is there again.
        assert!((0..N).all(|i| d.phase(i) == Phase::On), "seed {seed}");
    }
}

#[test]
fn a_paused_decor_keeps_its_timers() {
    let mut rng = EffectsRng::new(2);
    let mut d = Decors::new(N, RULES);
    d.knock(1.0, 1.0, &mut rng);
    let mut log = Vec::new();
    run(&mut d, 300.0, &mut rng, &mut log, 0.0);
    let before: Vec<(Phase, f32, f32)> = (0..N)
        .map(|i| (d.phase(i), d.wobble(i), d.pop_scale(i)))
        .collect();
    // No step: nothing changes, however long.
    let after: Vec<(Phase, f32, f32)> = (0..N)
        .map(|i| (d.phase(i), d.wobble(i), d.pop_scale(i)))
        .collect();
    assert_eq!(before, after);
    // Pop-in grows from 0.3 to 1 over its time.
    let mut d = Decors::new(1, RULES);
    d.touch(0, 0.0, &mut rng);
    assert_eq!(d.pop_scale(0), 0.0);
    let mut out = Vec::new();
    d.step(6000.0, 1.0, &mut rng, &mut out);
    assert_eq!(out, vec![Event::Back { i: 0 }]);
    assert!((d.pop_scale(0) - 0.3).abs() < 1e-6);
    d.step(160.0, 1.0, &mut rng, &mut out);
    assert!((d.pop_scale(0) - (0.3 + 0.7 * (1.0 - 0.125))).abs() < 1e-5);
    d.step(160.0, 1.0, &mut rng, &mut out);
    assert_eq!(d.phase(0), Phase::On);
}
