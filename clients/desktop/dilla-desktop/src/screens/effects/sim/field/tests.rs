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

// ---- Solid boxes ---------------------------------------------------------------------------------------------------

fn boxed(x0: f32, y0: f32, x1: f32, y1: f32) -> Solids {
    let mut s = Solids::with_capacity(8);
    s.push(Solid { x0, y0, x1, y1 });
    s
}

fn inside(p: &Piece, solids: &Solids) -> bool {
    solids.contains(p.x, p.y)
}

/// A flake that drifts into a box's left wall stops there and slides down it (x stays outside, y keeps growing), then
/// drifts on, free, under the box.
#[test]
fn a_flake_drifting_into_a_wall_slides_down_the_outside() {
    let mut rng = EffectsRng::new(1);
    let solids = boxed(100.0, 100.0, 200.0, 300.0);
    let mut f = fixed(Piece {
        x: 98.0,
        y: 120.0,
        ..piece(0.0, 0.0, false)
    });
    f.target = 1;
    let mut piles = Piles::new();
    let mut last_y = 120.0;
    let mut touched = false;
    for _ in 0..400 {
        f.step_in(16.7, &mut piles, &solids, &mut rng);
        let p = f.pieces()[0];
        assert!(!inside(&p, &solids), "inside the box: {p:?}");
        if p.y > 120.0 && p.y < 300.0 {
            assert!(p.x <= 100.0 - p.r + 0.02, "into the wall: {p:?}");
            touched |= p.x >= 100.0 - p.r - 0.02;
            assert!(p.y > last_y, "it slides down");
        }
        last_y = p.y;
        if p.y > 305.0 {
            break;
        }
    }
    assert!(touched, "it reached the wall");
    assert!(last_y > 300.0, "it slid past the bottom");
    // Free again: it drifts on under the box.
    let x = f.pieces()[0].x;
    for _ in 0..30 {
        f.step_in(16.7, &mut piles, &solids, &mut rng);
    }
    assert!(f.pieces()[0].x != x || f.pieces()[0].y > 300.0);
}

/// With no pile to take it, a flake falling onto a top rolls to the nearer end and falls on outside, never in.
#[test]
fn a_flake_that_cannot_land_rolls_off_the_nearer_end() {
    let mut rng = EffectsRng::new(2);
    let solids = boxed(100.0, 100.0, 200.0, 300.0);
    let mut f = fixed(Piece {
        x: 120.0,
        y: 90.0,
        vy: 2.0,
        ..piece(0.0, 0.0, false)
    });
    let mut piles = Piles::new();
    let mut ended_left = false;
    for _ in 0..600 {
        f.step_in(16.7, &mut piles, &solids, &mut rng);
        let p = f.pieces()[0];
        assert!(!inside(&p, &solids), "inside the box: {p:?}");
        if p.y > 100.0 {
            ended_left = p.x < 100.0;
            assert!(ended_left || p.x > 200.0, "it fell through: {p:?}");
            break;
        }
    }
    assert!(ended_left, "the nearer end of 120 is the left one");
}

/// A box that appears over a flake removes it, and it comes again at the top, out of view.
#[test]
fn a_box_over_a_flake_sends_it_to_the_top() {
    let mut rng = EffectsRng::new(3);
    let mut f = fixed(piece(150.0, 150.0, false));
    let mut piles = Piles::new();
    let solids = boxed(100.0, 100.0, 200.0, 300.0);
    f.step_in(16.7, &mut piles, &solids, &mut rng);
    let p = f.pieces()[0];
    assert!(!inside(&p, &solids));
    assert!(p.y < 0.0, "out of view above: {p:?}");
    assert_eq!(f.pieces().len(), 1, "the count is the same");
}

/// Over thousands of steps with boxes everywhere, a rail wall and a ceiling, no flake or loose piece is ever inside a box,
/// left of the wall, or (loose) over the ceiling; spawns never are inside either.
#[test]
fn nothing_is_ever_inside_a_box_over_2000_frames() {
    let mut rng = EffectsRng::new(4);
    let mut solids = Solids::with_capacity(64);
    solids.set_ceiling(40.0);
    solids.set_wall(56.0);
    for i in 0..30 {
        let (x, y) = (80.0 + (i % 6) as f32 * 60.0, 60.0 + (i / 6) as f32 * 50.0);
        solids.push(Solid {
            x0: x,
            y0: y,
            x1: x + 48.0,
            y1: y + 36.0,
        });
    }
    let mut f = Field::new(WINTER_FLAKES, 480.0, 320.0, &mut rng);
    let loose: Vec<Piece> = (0..60)
        .map(|i| Piece {
            vx: if i % 2 == 0 { 3.0 } else { -3.0 },
            vy: -2.0,
            ..piece(100.0 + i as f32 * 5.0, 110.0, true)
        })
        .collect();
    let mut piles = Piles::new();
    for n in 0..2000 {
        if n % 500 == 0 {
            f.throw(&loose);
        }
        f.step_in(16.7, &mut piles, &solids, &mut rng);
        for p in f.pieces() {
            assert!(!inside(p, &solids), "frame {n}: inside a box: {p:?}");
            if p.loose {
                assert!(
                    p.y >= 40.0 - 0.01,
                    "frame {n}: loose over the ceiling: {p:?}"
                );
            }
        }
    }
}

/// Spawns are at the top (just above the ceiling) or, over the height, under it; never inside a box nor left of the wall.
#[test]
fn spawns_keep_out_of_boxes_the_wall_and_the_bar() {
    let mut rng = EffectsRng::new(5);
    let mut solids = boxed(100.0, 100.0, 300.0, 250.0);
    solids.set_ceiling(40.0);
    solids.set_wall(56.0);
    let f = Field::new(0, 400.0, 300.0, &mut rng);
    for _ in 0..3000 {
        let top = f.spawn(false, &mut rng, &solids);
        assert!(
            (40.0 - 42.0..=40.0 - 12.0).contains(&top.y),
            "at the bar's edge: {top:?}"
        );
        assert!(top.x >= 56.0, "right of the wall: {top:?}");
        let spread = f.spawn(true, &mut rng, &solids);
        assert!(!inside(&spread, &solids), "{spread:?}");
        // (Crowded, it is at the top, above the bar's edge, out of view.)
        assert!(spread.y >= 40.0 || spread.y == 40.0 - 42.0, "{spread:?}");
        assert!(spread.x >= 56.0, "{spread:?}");
    }
    // No top bar: the window's own top.
    let free = f.spawn(false, &mut rng, &Solids::default());
    assert!((-42.0..=-12.0).contains(&free.y));
}

/// The snow's collision costs little: 900 pieces against 200 boxes.
#[test]
fn nine_hundred_pieces_against_two_hundred_boxes_is_cheap() {
    let mut rng = EffectsRng::new(6);
    let mut solids = Solids::with_capacity(256);
    for i in 0..200 {
        let (x, y) = ((i % 20) as f32 * 60.0, 40.0 + (i / 20) as f32 * 55.0);
        solids.push(Solid {
            x0: x + 4.0,
            y0: y,
            x1: x + 50.0,
            y1: y + 30.0,
        });
    }
    let mut f = Field::new(MAX_PIECES, 1200.0, 640.0, &mut rng);
    let mut piles = Piles::new();
    for _ in 0..20 {
        f.step_in(16.7, &mut piles, &solids, &mut rng);
    }
    let t = std::time::Instant::now();
    let n = 100;
    for _ in 0..n {
        f.step_in(16.7, &mut piles, &solids, &mut rng);
    }
    let per = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
    eprintln!("SOLIDS step at 900 x 200: {per:.3} ms per frame (this build)");
    assert!(per < 8.0, "{per} ms per frame");
}
