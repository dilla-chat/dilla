use super::*;
use crate::screens::effects::sim::pile::{LedgeGeom, Outline};

fn piece(x: f32, y: f32, loose: bool) -> Piece {
    Piece {
        x,
        y,
        r: 1.5,
        alpha: 0.8,
        vx: 0.0,
        vy: 1.0,
        phase: 0.3,
        s: 0.8,
        loose,
    }
}

fn fixed(target_one: Piece) -> Field {
    let mut rng = EffectsRng::new(7);
    let mut f = Field::new(0, 400.0, 300.0, &mut rng);
    f.pieces.push(target_one);
    f.target = 1;
    f
}

#[test]
fn a_flake_steps_by_speed_breeze_and_sway() {
    let mut rng = EffectsRng::new(7);
    let mut piles = Piles::new();
    let p = piece(100.0, 50.0, false);
    let mut f = fixed(p);
    f.step(16.7, &mut piles, &mut rng);
    let t = 16.7f64;
    let breeze = 0.25 + 0.2 * (t * 0.0004).sin();
    let sway = (t * 0.0012 * f64::from(p.s) + f64::from(p.phase)).sin() * 0.35;
    let got = f.pieces()[0];
    assert!((got.y - (p.y + p.vy)).abs() < 1e-4, "{}", got.y);
    assert!(
        ((got.x - p.x) as f64 - (breeze + sway)).abs() < 1e-4,
        "{}",
        got.x - p.x
    );
}

#[test]
fn motion_is_scaled_by_time_and_capped_at_50_ms() {
    let mut rng = EffectsRng::new(7);
    let mut piles = Piles::new();
    let mut a = fixed(piece(100.0, 50.0, false));
    let mut b = fixed(piece(100.0, 50.0, false));
    a.step(100.0, &mut piles, &mut rng);
    b.step(50.0, &mut piles, &mut rng);
    assert_eq!(a.pieces()[0], b.pieces()[0]);
    let mut c = fixed(piece(100.0, 50.0, false));
    c.step(25.0, &mut piles, &mut rng);
    assert!((c.pieces()[0].y - (50.0 + 25.0 / 16.7)).abs() < 1e-4);
}

#[test]
fn a_flake_past_the_bottom_is_replaced_at_the_top() {
    let mut rng = EffectsRng::new(7);
    let mut piles = Piles::new();
    let mut f = fixed(piece(100.0, 300.0 + 39.5, false));
    f.step(50.0, &mut piles, &mut rng);
    assert_eq!(f.pieces().len(), 1);
    let p = f.pieces()[0];
    assert!((-42.0..-12.0).contains(&p.y), "{}", p.y);
    assert!((-40.0..440.0).contains(&p.x));
    assert!(!p.loose);
}

#[test]
fn the_count_never_passes_900() {
    let mut rng = EffectsRng::new(7);
    let mut f = Field::new(WINTER_FLAKES, 400.0, 300.0, &mut rng);
    let loose: Vec<Piece> = (0..2000)
        .map(|i| piece(i as f32 % 400.0, 10.0, true))
        .collect();
    f.throw(&loose);
    assert_eq!(f.pieces().len(), MAX_PIECES);
    f.set_target(5000);
    let mut piles = Piles::new();
    f.step(16.7, &mut piles, &mut rng);
    assert!(f.pieces().len() <= MAX_PIECES);
}

#[test]
fn loose_snow_never_lands() {
    let mut rng = EffectsRng::new(7);
    let mut out = Vec::new();
    let mut piles = Piles::new();
    let g = LedgeGeom {
        x: 0.0,
        top: 100.0,
        w: 100.0,
        max: 8.0,
        room: 100.0,
        outline: Outline::Rounded(8.0),
    };
    piles.sync([(1, g)].into_iter(), &mut rng, &mut out);
    let mut f = fixed(piece(50.0, 98.0, true));
    f.target = 0;
    f.pieces[0].vy = 5.0;
    for _ in 0..200 {
        f.step(16.7, &mut piles, &mut rng);
    }
    assert!(piles.iter().all(|p| p.heights().iter().all(|h| *h == 0.0)));
    assert!(f.pieces().is_empty());
}

#[test]
fn a_falling_flake_settles_on_a_pile() {
    let mut rng = EffectsRng::new(7);
    let mut out = Vec::new();
    let mut piles = Piles::new();
    let g = LedgeGeom {
        x: 0.0,
        top: 100.0,
        w: 100.0,
        max: 8.0,
        room: 100.0,
        outline: Outline::Rounded(0.0),
    };
    piles.sync([(1, g)].into_iter(), &mut rng, &mut out);
    let mut f = fixed(piece(50.0, 99.5, false));
    f.target = 0;
    f.step(16.7, &mut piles, &mut rng);
    assert!(piles.iter().next().unwrap().heights().iter().sum::<f32>() > 0.5);
    assert!(f.pieces().is_empty());
}

#[test]
fn the_first_frame_is_spread_over_the_height() {
    let mut rng = EffectsRng::new(7);
    let f = Field::new(WINTER_FLAKES, 400.0, 300.0, &mut rng);
    assert_eq!(f.pieces().len(), WINTER_FLAKES);
    let low = f.pieces().iter().filter(|p| p.y > 150.0).count();
    assert!((30..100).contains(&low), "{low}");
    assert!(
        f.pieces()
            .iter()
            .all(|p| (0.0..300.0).contains(&p.y) && !p.loose)
    );
}

#[test]
fn resizing_keeps_the_count_and_the_bounds() {
    let mut rng = EffectsRng::new(7);
    let mut piles = Piles::new();
    let mut f = Field::new(WINTER_FLAKES, 800.0, 600.0, &mut rng);
    f.resize(400.0, 300.0);
    f.step(16.7, &mut piles, &mut rng);
    assert_eq!(f.pieces().len(), WINTER_FLAKES);
    for p in f.pieces() {
        assert!((-60.0..=460.0).contains(&p.x), "x {}", p.x);
        assert!((-44.0..=340.0).contains(&p.y), "y {}", p.y);
    }
    // the respawned pieces are spread over the new height, not queued in the spawn band above the top
    let in_band = f.pieces().iter().filter(|p| p.y < -10.0).count();
    assert!(
        in_band * 5 < WINTER_FLAKES,
        "{in_band} of {WINTER_FLAKES} above the top"
    );
    // growing again spreads a share into the new area at once, without losing any
    f.resize(1200.0, 900.0);
    f.step(16.7, &mut piles, &mut rng);
    assert_eq!(f.pieces().len(), WINTER_FLAKES);
    let new_area = f
        .pieces()
        .iter()
        .filter(|p| p.x > 460.0 || p.y > 340.0)
        .count();
    assert!(
        new_area * 4 > WINTER_FLAKES,
        "only {new_area} in the grown area"
    );
}

#[test]
fn step_does_not_grow_the_buffer() {
    let mut rng = EffectsRng::new(7);
    let mut piles = Piles::new();
    let mut f = Field::new(WINTER_FLAKES, 400.0, 300.0, &mut rng);
    let cap = f.pieces.capacity();
    assert!(cap >= MAX_PIECES);
    for _ in 0..1000 {
        f.step(16.7, &mut piles, &mut rng);
    }
    assert_eq!(f.pieces.capacity(), cap);
}

#[test]
fn shift_moves_only_falling_pieces_and_clear_falling_keeps_loose() {
    let mut rng = EffectsRng::new(7);
    let mut f = fixed(piece(10.0, 10.0, false));
    f.throw(&[piece(20.0, 20.0, true)]);
    f.shift(-3.0, 2.0);
    assert_eq!((f.pieces()[0].x, f.pieces()[0].y), (7.0, 12.0));
    assert_eq!((f.pieces()[1].x, f.pieces()[1].y), (20.0, 20.0));
    f.clear_falling();
    assert_eq!(f.pieces().len(), 1);
    assert!(f.pieces()[0].loose);
    let _ = &mut rng;
}

#[test]
fn a_nan_dt_moves_nothing() {
    let mut rng = EffectsRng::new(7);
    let mut piles = Piles::new();
    let mut f = Field::new(WINTER_FLAKES, 400.0, 300.0, &mut rng);
    f.step(f32::NAN, &mut piles, &mut rng);
    f.step(16.7, &mut piles, &mut rng);
    assert!(
        f.pieces()
            .iter()
            .all(|p| p.x.is_finite() && p.y.is_finite())
    );
}

/// A reflow's throw is capped at the call site, thinned evenly: every pile keeps its share, none is dropped whole. The
/// plain throw (a shake) takes them all, up to the maximum.
#[test]
fn a_capped_throw_is_even_across_the_piles() {
    let mut rng = EffectsRng::new(3);
    let mut f = Field::new(0, 400.0, 300.0, &mut rng);
    // 700 pieces from 4 piles, in key order: x ranges 0-100, 100-200, 200-300, 300-400.
    let loose: Vec<Piece> = (0..700)
        .map(|i| {
            piece(
                (i / 175) as f32 * 100.0 + (i % 175) as f32 * 100.0 / 175.0,
                10.0,
                true,
            )
        })
        .collect();
    f.throw_capped(&loose, THROW_CAP);
    assert_eq!(f.pieces().len(), THROW_CAP);
    for range in 0..4 {
        let (lo, hi) = (range as f32 * 100.0, (range + 1) as f32 * 100.0);
        let n = f.pieces().iter().filter(|p| p.x >= lo && p.x < hi).count();
        assert!(n >= THROW_CAP / 4 - 2, "range {range} kept {n}");
    }
    let mut g = Field::new(0, 400.0, 300.0, &mut rng);
    g.throw(&loose);
    assert_eq!(g.pieces().len(), 700, "a plain throw takes every piece");
}
